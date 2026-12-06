//! 录制服务主循环。
//!
//! 一个线程跑这个循环，等三样东西：捕获线程送来的新画面、客户端的请求、定时心跳。
//! 编码和写盘交给写入线程，这里只做轻活：变化门比对、状态判断。
//!
//! 心跳里做：检查窗口还在不在、标题变没变（换了文档就换作品）、输入和前台情况（自动暂停）、
//! 把变化门里待收的帧收下；没在录的时候，每隔一会儿找一次已绑定软件的窗口，找到就自动开录。
//!
//! 标题变成别的文档或认不出的样子时，要稳定一会儿才算数：PS 的标题偶尔会闪成应用名。
//! 这期间送来的画面先压着，定下来之后再交给对应的会话。
//!
//! 录制范围：用户选了画布，就只录选中的那几张，切到范围外的画布马上暂停，切回来接着录；
//! 没选（自动开录、只开着一张画时开录）就每张画各录进自己的作品。换了画布就换作品。
//! PS 插件连着时按插件给的文档 ID 认画布。

use crate::broadcast::Broadcaster;
use crate::capture::{CaptureBackend, CaptureSession, OpenDocuments};
use crate::config::{Binding, Config};
use crate::platform::{Platform, TargetWindow};
use crate::plugin::{is_photoshop, PluginApp};
use crate::sink::{frame_channel, FrameSink, FrameSource};
use crate::writer::{EncodeSettings, Writer};
use crossbeam_channel::{select, tick, unbounded, Receiver, Sender};
use lapsit_core::activity::{Activity, Interval, PauseReason, RecState};
use lapsit_core::artwork::{guess_from_title, looks_like_file, ps_document_name, same_document, ArtworkGuess};
use lapsit_core::frame::Frame;
use lapsit_core::gate::{ChangeGate, Kept};
use lapsit_core::now_ms;
use lapsit_core::protocol::{ArtworkRef, DocRef, Event, Request, Response, Status, WindowInfo};
use lapsit_core::store::{ArtworkMeta, Store};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct ServiceOptions {
    pub tick_ms: u64,
    pub auto_start_every_ms: u64,
    pub checkpoint_every_ms: u64,
    /// 标题换成别的文档（或认不出）要保持这么久才换作品或停录。
    pub title_settle_ms: u64,
}

impl Default for ServiceOptions {
    fn default() -> Self {
        Self { tick_ms: 500, auto_start_every_ms: 2000, checkpoint_every_ms: 60_000, title_settle_ms: 3000 }
    }
}

/// 给 IPC 层和测试用的句柄。
#[derive(Clone)]
pub struct ServiceHandle {
    pub requests: Sender<(Request, Sender<Response>)>,
    pub events: Broadcaster,
}

impl ServiceHandle {
    /// 发请求并等回复。
    pub fn call(&self, req: Request) -> Response {
        let (tx, rx) = crossbeam_channel::bounded(1);
        if self.requests.send((req, tx)).is_err() {
            return Response::Error { message: "录制服务已退出".into() };
        }
        rx.recv().unwrap_or(Response::Error { message: "录制服务已退出".into() })
    }
}

struct Recording {
    binding: Binding,
    window: TargetWindow,
    artwork: ArtworkMeta,
    /// 从窗口标题认出的键。作品合并过时，它和 `artwork.key` 不一样（见 `Store::merge_artworks`）。
    key: String,
    /// 正在录的画布（PS 是标题里的完整文件名，插件连着时带文档 ID）。PS 插件只发这张画的画面。
    document: DocRef,
    /// 窗口标题刚变成范围内的另一张画、还在等标题稳定（`title_pending`）时的画布。
    /// 插件马上按这个取图，稳定前送来的画面先压着，免得切标签后头 3 秒画的东西丢掉。
    pending_document: Option<DocRef>,
    /// 录制范围：只录这几张画布，切到别的画布时暂停。空的表示不限（每张画各录进自己的作品）。
    scope: Vec<DocRef>,
    session_id: String,
    /// 这次会话的开始时间。
    session_started_ms: u64,
    /// 这次会话的画面来源（`window`、`ps-plugin`），换来源就另起一次会话。
    source: &'static str,
    capture: Option<Box<dyn CaptureSession>>,
    frames: u64,
}

impl Recording {
    /// 插件该按哪个文档取图：标题刚变成别的文档、还没稳定时先按新的，稳定前的画面压着等换会话。
    fn plugin_document(&self) -> &DocRef {
        self.pending_document.as_ref().unwrap_or(&self.document)
    }
}

pub struct Service<P: Platform, C: CaptureBackend> {
    cfg: Config,
    opts: ServiceOptions,
    store: Arc<Store>,
    platform: P,
    capture: C,
    gate: ChangeGate,
    activity: Activity,
    writer: Writer,
    events: Broadcaster,
    sink: FrameSink,
    frames: FrameSource,
    requests: Receiver<(Request, Sender<Response>)>,
    rec: Option<Recording>,
    /// 用户手动停掉的窗口和作品，不要马上又自动开录。
    suppress: Option<(u64, String)>,
    last_auto_ms: u64,
    last_checkpoint_ms: u64,
    /// 上一次写进日志的状态，只在变化时记一行。
    logged_state: RecState,
    /// 上一次因为捕获中断而重开捕获的时间，短时间内又断就不再重开。
    last_capture_restart_ms: u64,
    /// 上一次自动开录失败的原因。同样的错误只记一次日志（比如 PS 刚启动、窗口还没准备好时会连续失败）。
    last_auto_error: Option<String>,
    /// 标题变成了别的文档或认不出的样子，还没稳定：新标题和第一次看到的时间。
    title_pending: Option<(String, u64)>,
    /// 标题没稳定时送来的最新画面，定下来以后再交给变化门。
    held: Option<(Frame, u64)>,
    /// 上一次看到绑定的软件在运行的时间，太久没看到就退出（见 `exit_after_idle_secs`）。
    last_app_seen_ms: u64,
    /// 上一次检查前台是不是同一软件里另一个装着范围内画布的窗口（浮动文档窗口）。
    last_retarget_ms: u64,
}

enum Flow {
    Continue,
    Exit,
}

impl<P: Platform, C: CaptureBackend> Service<P, C> {
    pub fn new(cfg: Config, opts: ServiceOptions, store: Arc<Store>, platform: P, capture: C) -> (Self, ServiceHandle) {
        let events = Broadcaster::default();
        let writer = Writer::spawn(
            store.clone(),
            EncodeSettings { jpeg_quality: cfg.jpeg_quality, max_edge: cfg.max_edge },
            events.clone(),
        );
        let (sink, frames) = frame_channel();
        let (req_tx, req_rx) = unbounded();
        let svc = Service {
            gate: ChangeGate::new(cfg.gate.clone()),
            activity: Activity::new(cfg.activity.clone()),
            cfg,
            opts,
            store,
            platform,
            capture,
            writer,
            events: events.clone(),
            sink,
            frames,
            requests: req_rx,
            rec: None,
            suppress: None,
            last_auto_ms: 0,
            last_checkpoint_ms: 0,
            logged_state: RecState::Idle,
            last_capture_restart_ms: 0,
            last_auto_error: None,
            title_pending: None,
            held: None,
            last_app_seen_ms: now_ms(),
            last_retarget_ms: 0,
        };
        (svc, ServiceHandle { requests: req_tx, events })
    }

    /// 跑到收到 shutdown 或所有句柄都没了为止。退出前正常结束会话。
    pub fn run(mut self) {
        let ticker = tick(Duration::from_millis(self.opts.tick_ms.max(10)));
        let notify = self.frames.notify.clone();
        loop {
            select! {
                recv(notify) -> _ => self.on_frames(),
                recv(self.requests) -> msg => match msg {
                    Ok((req, reply)) => {
                        let (resp, flow) = self.handle(req);
                        let _ = reply.send(resp);
                        if let Flow::Exit = flow { break; }
                    }
                    Err(_) => break,
                },
                recv(ticker) -> _ => if let Flow::Exit = self.on_tick(now_ms()) { break; },
            }
        }
        self.stop_recording(now_ms(), false);
        // 写入线程里排队的会话结束事件先发出去，再断开订阅
        drop(self.writer);
        self.events.close_all();
    }

    pub fn status(&self) -> Status {
        let now = now_ms();
        Status {
            state: self.activity.state(),
            app: self.rec.as_ref().map(|r| r.window.process.clone()),
            artwork: self.rec.as_ref().map(|r| ArtworkRef { id: r.artwork.id.clone(), name: r.artwork.name.clone() }),
            session_id: self.rec.as_ref().map(|r| r.session_id.clone()),
            source: self.rec.as_ref().map(|r| r.source.to_string()),
            session_started_ms: self.rec.as_ref().map(|r| r.session_started_ms),
            frames: self.rec.as_ref().map(|r| r.frames).unwrap_or(0),
            active_ms: if self.rec.is_some() { self.activity.active_ms(now) } else { 0 },
            scope: self.rec.as_ref().map(|r| r.scope.clone()).unwrap_or_default(),
            store_dir: self.store.root().to_string_lossy().into_owned(),
            version: env!("CARGO_PKG_VERSION").into(),
        }
    }

    /// 状态变了：暂停时让捕获线程别再读画面，记一行日志，通知订阅者。
    fn state_changed(&mut self) {
        let state = self.activity.state();
        self.frames.set_wanted(self.rec.is_some() && self.activity.is_capturing());
        // PS 插件只取正在录的这个文档，切到别的画布时不发帧
        self.sync_plugin_document();
        if state != self.logged_state {
            crate::log!("状态：{}", describe(state));
            self.logged_state = state;
        }
        self.events.send(Event::State(self.status()));
    }

    /// 现在该让插件录哪个文档：标题刚变成别的文档时先按新的（画面会压着等稳定），否则按当前文档。
    fn sync_plugin_document(&self) {
        self.capture.set_document(self.rec.as_ref().map(|r| r.plugin_document()));
    }

    /// 窗口标题对应的画布。PS 取标题里 ` @ ` 前的完整文件名（和插件里的文档名一致），
    /// 插件连着时再配上文档 ID；别的软件用从标题认出的名字。
    ///
    /// Krita 没保存的画，标题里只有“[未保存]”（跟着界面语言），插件那边对不上这个名字：
    /// 插件连着、当前激活的也是没保存的画时，直接用插件报的那张（带 ID）。
    fn doc_of(&self, process: &str, title: &str, g: &ArtworkGuess) -> DocRef {
        let Some(app) = PluginApp::of(process) else {
            return DocRef::named(g.name.clone());
        };
        let open = self.capture.documents(process);
        if app == PluginApp::Krita && !g.saved {
            if let Some(a) = open.as_ref().and_then(|o| o.active_doc()).filter(|a| !looks_like_file(&a.name)) {
                return a.clone();
            }
        }
        let name = title_document_name(process, title, g);
        let id = open.and_then(|open| match_open_document(&open, &name));
        DocRef { name, id }
    }

    /// 当前画布换到了录制范围外（或者又回来了）。范围外暂停，别的画布的画面一帧都不收。
    fn set_other_document(&mut self, other: bool, now: u64) {
        if other && self.activity.is_capturing() {
            if let Some(k) = self.gate.flush(now) {
                self.save(k);
            }
        }
        if let Some(state) = self.activity.set_other_document(other, now) {
            if state != RecState::Recording {
                self.writer.checkpoint(self.activity.active_ms(now), self.activity.intervals().to_vec());
            }
            self.state_changed();
        }
    }

    /// 回到了范围内的一张画：换了画就换作品，然后接着录。
    fn enter_scope(&mut self, g: ArtworkGuess, d: DocRef, now: u64) -> anyhow::Result<()> {
        let r = self.rec.as_mut().expect("在录");
        // 另存为、改名后：范围里记的名字跟着改；先前只按名字选的，补上插件给的 ID
        if let Some(s) = r.scope.iter_mut().find(|s| s.same(&d)) {
            if s.id.is_none() {
                s.id = d.id;
            }
            if s.id.is_some() && s.id == d.id {
                s.name = d.name.clone();
            }
        }
        if g.key != r.key {
            self.switch_artwork(g, d, now)?;
        } else {
            r.document = d;
        }
        self.set_other_document(false, now);
        Ok(())
    }

    fn save(&mut self, k: Kept) {
        // 用抓帧那一刻算活跃时长，和帧上的时间对得上
        let active = self.activity.active_ms_at(k.t_ms);
        if self.writer.frame(k, active) {
            if let Some(r) = self.rec.as_mut() {
                r.frames += 1;
            }
        } else {
            crate::log!("写盘跟不上，丢了一帧");
        }
    }

    fn on_frames(&mut self) {
        let (frame, closed) = self.frames.take();
        if closed {
            crate::log!("被录的窗口关掉了");
            self.stop_recording(now_ms(), false);
            return;
        }
        let Some((frame, t)) = frame else { return };
        if self.rec.is_none() || !self.activity.is_capturing() {
            return;
        }
        if self.title_pending.is_some() {
            // 可能已经是新文档的画面了，先压着
            self.held = Some((frame, t));
            return;
        }
        if let Some(k) = self.gate.offer(frame, t) {
            self.save(k);
        }
    }

    /// 标题定下来了：压着的画面交给（可能已经换了的）当前会话。
    fn release_held(&mut self) {
        if let Some((frame, t)) = self.held.take() {
            if self.rec.is_some() && self.activity.is_capturing() {
                if let Some(k) = self.gate.offer(frame, t) {
                    self.save(k);
                }
            }
        }
    }

    fn on_tick(&mut self, now: u64) -> Flow {
        if self.rec.is_none() {
            if now.saturating_sub(self.last_auto_ms) >= self.opts.auto_start_every_ms {
                self.last_auto_ms = now;
                if self.cfg.bindings.iter().any(|b| self.platform.find_window(&b.process).is_some()) {
                    self.last_app_seen_ms = now;
                }
                self.try_auto_start(now);
            }
            let idle_ms = self.cfg.exit_after_idle_secs.saturating_mul(1000);
            if self.rec.is_none() && idle_ms > 0 && now.saturating_sub(self.last_app_seen_ms) >= idle_ms {
                crate::log!("绑定的软件已经 {} 秒没在运行，录制服务退出", self.cfg.exit_after_idle_secs);
                return Flow::Exit;
            }
            return Flow::Continue;
        }
        self.last_app_seen_ms = now;
        self.tick_recording(now);
        Flow::Continue
    }

    fn tick_recording(&mut self, now: u64) {

        // 窗口还在吗，标题变没变
        let (handle, process, old_title, old_key) = {
            let r = self.rec.as_ref().expect("在录");
            (r.window.handle, r.window.process.clone(), r.window.title.clone(), r.key.clone())
        };
        let Some(title) = self.platform.window_title(handle) else {
            crate::log!("窗口没了，结束录制");
            self.stop_recording(now, false);
            return;
        };
        let guess = identify(&process, handle, &title);
        let doc = guess.as_ref().map(|g| self.doc_of(&process, &title, g));
        let outside = doc.as_ref().is_some_and(|d| !in_scope(&self.rec.as_ref().expect("在录").scope, d));
        if outside {
            // 切到了录制范围外的画布：马上暂停，不等标题稳定，这张画的画面一帧都不收
            if !self.activity.other_document() {
                crate::log!("当前画布（{}）不在录制范围内，暂停", doc.as_ref().map_or("", |d| d.name.as_str()));
            }
            self.title_pending = None;
            self.held = None;
            {
                let r = self.rec.as_mut().expect("在录");
                r.pending_document = None;
                r.window.title = title.clone();
            }
            self.set_other_document(true, now);
            self.sync_plugin_document();
        } else if title == old_title {
            if self.title_pending.take().is_some() {
                // 闪了一下又回来了：接着录。插件已经跟到了另一张画的话，压着的就是那张画，丢掉
                let followed = self.rec.as_mut().is_some_and(|r| r.pending_document.take().is_some());
                if followed {
                    self.held = None;
                } else {
                    self.release_held();
                }
            }
            // 范围外的画布回到了范围内，标题却没变：同名的另一份文件切回来，或者另存为后插件报了新名字
            if self.activity.other_document() {
                if let (Some(g), Some(d)) = (guess, doc) {
                    if let Err(e) = self.enter_scope(g, d, now) {
                        crate::log!("换作品失败：{e}");
                        self.stop_recording(now, false);
                        return;
                    }
                }
            }
            self.sync_plugin_document();
        } else {
            // 插件马上跟到窗口里现在显示的这张（范围内的）画，不等标题稳定：切标签后这 3 秒画的东西先压着，
            // 稳定后交给新会话。认不出（标题闪成应用名）时保持原来的文档。
            if let Some(d) = &doc {
                self.rec.as_mut().expect("在录").pending_document = Some(d.clone());
            }
            self.sync_plugin_document();
            // 还是同一个文档（缩放比例、图层名变了）就不用等
            let settled = guess.as_ref().is_some_and(|g| g.key == old_key) || {
                let since = match &self.title_pending {
                    Some((t, since)) if *t == title => *since,
                    _ => {
                        self.title_pending = Some((title.clone(), now));
                        now
                    }
                };
                now.saturating_sub(since) >= self.opts.title_settle_ms
            };
            if settled {
                self.title_pending = None;
                {
                    let r = self.rec.as_mut().expect("在录");
                    r.pending_document = None;
                    r.window.title = title.clone();
                }
                let (Some(g), Some(d)) = (guess, doc) else {
                    crate::log!("认不出当前文档（{title}），结束录制");
                    self.stop_recording(now, false);
                    return;
                };
                if let Err(e) = self.enter_scope(g, d, now) {
                    crate::log!("换作品失败：{e}");
                    self.stop_recording(now, false);
                    return;
                }
                self.release_held();
                self.sync_plugin_document();
            }
        }

        // 浮动文档窗口：用户点到了同一软件里另一个装着范围内画布的窗口，就改录那个窗口
        if let Err(e) = self.retarget(now) {
            crate::log!("改录另一个窗口失败，结束这次会话：{e}");
            self.stop_recording(now, false);
            return;
        }

        // 捕获自己停了（系统休眠醒来、显卡驱动重置、PS 插件断开），或者有更好的来源了（插件连上）：
        // 换一个捕获接着录（来源变了就另起一次会话）
        let (dead, superseded) = match self.rec.as_ref().and_then(|r| r.capture.as_ref()) {
            Some(c) => (!c.is_alive(), c.superseded()),
            None => (false, false),
        };
        if dead || superseded {
            let again = dead && now.saturating_sub(self.last_capture_restart_ms) < 10_000;
            if dead {
                self.last_capture_restart_ms = now;
            }
            let result = if again { Err(anyhow::anyhow!("10 秒内又断了")) } else { self.restart_capture(now) };
            if let Err(e) = result {
                crate::log!("捕获中断，结束这次会话，稍后自动重新开始：{e}");
                self.stop_recording(now, false);
                // 多等一会儿再自动开录，万一捕获一开就断，不会每 2 秒开一个空会话
                self.last_auto_ms = now + 4 * self.opts.auto_start_every_ms;
                return;
            }
        }

        // 自动暂停
        let window = self.rec.as_ref().expect("在录").window.clone();
        let presence = self.platform.presence(&window, &self.cfg.blocked_apps);
        if let Some(state) = self.activity.update(now, presence) {
            if state != RecState::Recording {
                if let Some(k) = self.gate.flush(now) {
                    self.save(k);
                }
                self.writer.checkpoint(self.activity.active_ms(now), self.activity.intervals().to_vec());
            }
            self.state_changed();
        }

        if self.activity.is_capturing() {
            if let Some(k) = self.gate.tick(now) {
                self.save(k);
            }
        }
        if now.saturating_sub(self.last_checkpoint_ms) >= self.opts.checkpoint_every_ms {
            self.last_checkpoint_ms = now;
            self.writer.checkpoint(self.activity.active_ms(now), self.activity.intervals().to_vec());
        }
    }

    fn try_auto_start(&mut self, now: u64) {
        let bindings: Vec<Binding> = self.cfg.bindings.iter().filter(|b| b.auto_start).cloned().collect();
        for b in bindings {
            let Some((w, g)) = self.recordable_windows(&b).into_iter().next() else { continue };
            if self.suppress.as_ref() == Some(&(w.handle, g.key.clone())) {
                continue;
            }
            match self.start_with(&b, w, g, None, now) {
                Ok(()) => {
                    crate::log!("自动开录：{}", b.name);
                    self.last_auto_error = None;
                }
                Err(e) => {
                    let msg = format!("自动开录失败（{}）：{e}", b.name);
                    if self.last_auto_error.as_deref() != Some(msg.as_str()) {
                        crate::log!("{msg}，稍后再试");
                        self.last_auto_error = Some(msg);
                    }
                }
            }
            return;
        }
    }

    /// 某个绑定现在能录的窗口：认得出文档的那些。PS 多开文档窗口时前台窗口排最前（用户正在画的这张），
    /// 其余按窗口大小；其他软件保持原来的“最大的窗口”，免得把前台的文件对话框当成画布。
    fn recordable_windows(&self, b: &Binding) -> Vec<(TargetWindow, ArtworkGuess)> {
        let mut list: Vec<(TargetWindow, ArtworkGuess)> = self
            .platform
            .windows(&b.process)
            .into_iter()
            .filter_map(|w| identify(&w.process, w.handle, &w.title).map(|g| (w, g)))
            .collect();
        if is_photoshop(&b.process) {
            if let Some(foreground) = self.platform.foreground_window() {
                if let Some(i) = list.iter().position(|(w, _)| w.handle == foreground) {
                    let front = list.remove(i);
                    list.insert(0, front);
                }
            }
        }
        list
    }

    /// 前台是同一软件里另一个窗口、里面是范围内的画布（浮动的文档窗口）：改录那个窗口。
    /// 只在暂停时看（在录的窗口不在前台，或者里面是范围外的画），每隔一会儿看一次。
    fn retarget(&mut self, now: u64) -> anyhow::Result<()> {
        let paused_here = matches!(self.activity.state(), RecState::Paused(PauseReason::OtherDocument | PauseReason::Unfocused));
        if !paused_here || now.saturating_sub(self.last_retarget_ms) < self.opts.auto_start_every_ms {
            return Ok(());
        }
        self.last_retarget_ms = now;
        let (handle, process) = {
            let r = self.rec.as_ref().expect("在录");
            (r.window.handle, r.window.process.clone())
        };
        let Some(fg) = self.platform.foreground_window().filter(|&fg| fg != handle) else { return Ok(()) };
        let Some(w) = self.platform.windows(&process).into_iter().find(|w| w.handle == fg) else { return Ok(()) };
        let Some(g) = identify(&w.process, w.handle, &w.title) else { return Ok(()) };
        let d = self.doc_of(&w.process, &w.title, &g);
        if !in_scope(&self.rec.as_ref().expect("在录").scope, &d) {
            return Ok(());
        }
        crate::log!("改录窗口 0x{:x}（{}）", w.handle, d.name);
        {
            // 标题先记成旧的：下一次心跳会按“标题变了”的流程换画、换作品
            let r = self.rec.as_mut().expect("在录");
            r.window = TargetWindow { title: r.window.title.clone(), ..w };
        }
        self.restart_capture(now)
    }

    /// 给界面列可录的画布：每个已绑定软件现在开着的窗口，认得出文档的在前、前台窗口排最前。
    /// PS、Krita 插件连着时改成每个打开的文档一条（选项卡模式下所有文档都在一个窗口里，只列窗口就选不了）。
    fn list_windows(&self, only_process: Option<&str>) -> Vec<WindowInfo> {
        let foreground = self.platform.foreground_window();
        let mut out: Vec<WindowInfo> = Vec::new();
        for b in &self.cfg.bindings {
            if only_process.is_some_and(|p| !b.process.eq_ignore_ascii_case(p)) {
                continue;
            }
            let windows = self.platform.windows(&b.process);
            if PluginApp::of(&b.process).is_some() {
                if let (Some(open), Some(main)) = (self.capture.documents(&b.process), windows.first()) {
                    if !open.docs.is_empty() {
                        for d in &open.docs {
                            // 浮动的文档窗口标题就是这张画；找不到（选项卡模式、Krita 的主窗口）就用主窗口
                            let w = windows
                                .iter()
                                .find(|w| {
                                    identify(&w.process, w.handle, &w.title)
                                        .is_some_and(|g| same_document(&title_document_name(&w.process, &w.title, &g), &d.name))
                                })
                                .unwrap_or(main);
                            out.push(WindowInfo {
                                handle: w.handle,
                                process: w.process.clone(),
                                title: d.name.clone(),
                                document: Some(d.name.clone()),
                                foreground: d.id.is_some() && open.active == d.id,
                                doc_id: d.id,
                            });
                        }
                        continue;
                    }
                }
            }
            for w in windows {
                let document = identify(&w.process, w.handle, &w.title).map(|g| self.doc_of(&w.process, &w.title, &g).name);
                out.push(WindowInfo {
                    handle: w.handle,
                    process: w.process,
                    title: w.title,
                    document,
                    foreground: foreground == Some(w.handle),
                    doc_id: None,
                });
            }
        }
        out.sort_by_key(|w| (w.document.is_none(), !w.foreground));
        out
    }

    /// 录制中改录制范围（同一个软件里选了别的画布）：不打断会话，当前画布不在新范围里就暂停。
    fn set_scope(&mut self, documents: Vec<DocRef>, now: u64) -> anyhow::Result<()> {
        if documents.is_empty() {
            anyhow::bail!("请至少选择一张画布");
        }
        let (handle, process) = {
            let r = self.rec.as_mut().expect("在录");
            r.scope = documents;
            (r.window.handle, r.window.process.clone())
        };
        crate::log!("录制范围：{}", self.rec.as_ref().expect("在录").scope.iter().map(|d| d.name.as_str()).collect::<Vec<_>>().join("、"));
        let title = self.platform.window_title(handle).unwrap_or_default();
        if let Some(g) = identify(&process, handle, &title) {
            let d = self.doc_of(&process, &title, &g);
            if in_scope(&self.rec.as_ref().expect("在录").scope, &d) {
                self.title_pending = None;
                self.rec.as_mut().expect("在录").window.title = title;
                self.enter_scope(g, d, now)?;
            } else {
                self.held = None;
                self.set_other_document(true, now);
            }
        }
        self.sync_plugin_document();
        self.state_changed();
        Ok(())
    }

    /// 开始录。`window` 给了句柄就录那个窗口；`documents` 是录制范围（不给就只录开始时窗口里的那张）。
    ///
    /// 已经在录：同一个软件里改选画布时只改录制范围；只给了另一个窗口（或者选了别的软件）就结束这次会话再换过去，
    /// 换不过去时恢复原来的录制。
    fn start(&mut self, binding: Option<String>, window: Option<u64>, documents: Option<Vec<DocRef>>, now: u64) -> anyhow::Result<()> {
        if let Some(r) = &self.rec {
            let same_app = match window {
                None => true,
                Some(h) => h == r.window.handle || self.platform.windows(&r.window.process).iter().any(|w| w.handle == h),
            };
            let current = r.window.handle;
            return match (documents, window) {
                (Some(docs), _) if same_app => self.set_scope(docs, now),
                (None, Some(h)) if h == current => Ok(()), // 已经在录这个窗口
                (None, None) => anyhow::bail!("已在录制中"),
                (docs, _) => self.switch_window(binding, window, docs, now),
            };
        }
        let (b, w, g) = self.find_target(binding, window)?;
        self.start_with(&b, w, g, documents, now)
    }

    /// 要录哪个窗口：给了句柄就找那个，否则第一个找得到的已绑定软件（多开窗口时优先前台那个）。
    fn find_target(&self, binding: Option<String>, window: Option<u64>) -> anyhow::Result<(Binding, TargetWindow, ArtworkGuess)> {
        let candidates: Vec<Binding> = match &binding {
            Some(name) => vec![self.cfg.binding(name).cloned().ok_or_else(|| anyhow::anyhow!("未找到名为 {name} 的绑定"))?],
            None => self.cfg.bindings.clone(),
        };
        match window {
            // 用户选了一个窗口：录它
            Some(handle) => {
                let found = candidates
                    .iter()
                    .find_map(|b| self.platform.windows(&b.process).into_iter().find(|w| w.handle == handle).map(|w| (b.clone(), w)));
                let Some((b, w)) = found else {
                    anyhow::bail!("所选窗口已经不在了，请重新选择要录制的画布")
                };
                let g = identify(&w.process, w.handle, &w.title)
                    .ok_or_else(|| anyhow::anyhow!("所选窗口里没有打开的文档，请先在软件里打开要录的画"))?;
                Ok((b, w, g))
            }
            None => {
                let found = candidates.iter().find_map(|b| self.recordable_windows(b).into_iter().next().map(|(w, g)| (b.clone(), w, g)));
                found.ok_or_else(|| {
                    let msg = candidates
                        .first()
                        .map(|b| format!("无法识别 {} 中的当前文档，请先打开或保存文件", b.name))
                        .unwrap_or_else(|| "未找到已绑定软件的窗口".into());
                    anyhow::anyhow!("{msg}")
                })
            }
        }
    }

    /// 录制中换到另一个窗口：结束当前会话，从新窗口开始；手动暂停照旧。新窗口开不起来就恢复原来的录制。
    fn switch_window(&mut self, binding: Option<String>, window: Option<u64>, documents: Option<Vec<DocRef>>, now: u64) -> anyhow::Result<()> {
        let (b, w, g) = self.find_target(binding, window)?;
        let (old_binding, old_window, old_scope) = {
            let r = self.rec.as_ref().expect("在录");
            (r.binding.clone(), r.window.clone(), r.scope.clone())
        };
        let keep_paused = matches!(self.activity.state(), RecState::Paused(PauseReason::Manual));
        self.stop_recording(now, false);
        let result = self.start_with(&b, w, g, documents, now);
        if let Err(e) = &result {
            crate::log!("换窗口失败（{e}），恢复原来的录制");
            let title = self.platform.window_title(old_window.handle).unwrap_or(old_window.title.clone());
            if let Some(g) = identify(&old_window.process, old_window.handle, &title) {
                let w = TargetWindow { title, ..old_window };
                if let Err(e) = self.start_with(&old_binding, w, g, Some(old_scope), now) {
                    crate::log!("恢复原来的录制也失败了：{e}");
                }
            }
        }
        if keep_paused && self.rec.is_some() && self.activity.set_manual_pause(true, now).is_some() {
            self.state_changed();
        }
        result
    }

    fn start_with(&mut self, b: &Binding, w: TargetWindow, g: ArtworkGuess, scope: Option<Vec<DocRef>>, now: u64) -> anyhow::Result<()> {
        let current = self.doc_of(&w.process, &w.title, &g);
        let scope = scope.unwrap_or_default();
        // 窗口里现在的画不在所选范围内：先记到范围里第一张画名下，暂停着等用户切过去
        let (g, document, outside) = if in_scope(&scope, &current) {
            (g, current, false)
        } else {
            match identify(&w.process, w.handle, &scope[0].name) {
                Some(first) => (first, scope[0].clone(), true),
                None => (g, current, true),
            }
        };
        self.frames.clear();
        // 先打开，捕获一开始送来的那帧才不会被丢掉
        self.frames.set_wanted(!outside);
        // 插件可能马上就送帧，先告诉它该取哪张画
        self.capture.set_document(Some(&document));
        let capture = self.capture.start(&w, b.crop, self.cfg.capture_interval_ms, self.sink.clone())?;
        // 捕获开起来了再建作品，开不起来不留空作品
        let artwork = match self.store.find_or_create_artwork(&w.process, &g.key, &g.name, now) {
            Ok(a) => a,
            Err(e) => {
                capture.stop();
                return Err(e.into());
            }
        };
        let meta = match self.writer.begin(&artwork.id, capture.kind(), now) {
            Ok(m) => m,
            Err(e) => {
                capture.stop();
                return Err(e.into());
            }
        };
        self.gate.reset();
        self.activity.start(now);
        self.last_checkpoint_ms = now;
        self.suppress = None;
        crate::log!(
            "开始录制：{} / {}（窗口 0x{:x}，会话 {}，来源 {}）",
            w.process,
            artwork.name,
            w.handle,
            meta.id,
            capture.kind()
        );
        self.title_pending = None;
        self.held = None;
        self.rec = Some(Recording {
            binding: b.clone(),
            window: w,
            artwork,
            key: g.key,
            document,
            pending_document: None,
            scope,
            session_id: meta.id,
            session_started_ms: now,
            source: capture.kind(),
            capture: Some(capture),
            frames: 0,
        });
        if outside {
            crate::log!("窗口里现在的画不在录制范围内，等切到所选的画布再录");
            self.set_other_document(true, now);
        }
        self.state_changed();
        Ok(())
    }

    /// 停掉当前捕获，重新开一个。来源变了（插件连上或断开）就另起一次会话：
    /// 窗口截图带着界面、尺寸也不同，和画布帧分开放，导出时才好挑。
    fn restart_capture(&mut self, now: u64) -> anyhow::Result<()> {
        let r = self.rec.as_mut().expect("在录");
        if let Some(c) = r.capture.take() {
            c.stop();
        }
        let (window, crop, old) = (r.window.clone(), r.binding.crop, r.source);
        self.frames.clear();
        self.held = None;
        self.frames.set_wanted(self.activity.is_capturing());
        let c = self.capture.start(&window, crop, self.cfg.capture_interval_ms, self.sink.clone())?;
        let kind = c.kind();
        self.rec.as_mut().expect("在录").capture = Some(c);
        if kind == old {
            crate::log!("重新开始捕获（{kind}）");
            return Ok(());
        }
        crate::log!("画面来源换成 {kind}，另起一次会话");
        let artwork = self.rec.as_ref().expect("在录").artwork.clone();
        self.rotate_session(artwork, kind, now)
    }

    /// 同一个窗口里换了文档：结束旧作品的会话，接着录新作品，捕获不停。
    fn switch_artwork(&mut self, g: ArtworkGuess, d: DocRef, now: u64) -> anyhow::Result<()> {
        let (process, source) = {
            let r = self.rec.as_ref().expect("在录");
            (r.window.process.clone(), r.source)
        };
        let artwork = self.store.find_or_create_artwork(&process, &g.key, &g.name, now)?;
        crate::log!("换到作品 {}", artwork.name);
        {
            let r = self.rec.as_mut().expect("在录");
            r.key = g.key;
            r.document = d;
        }
        // 换会话时会把新的文档名推给插件（state_changed），之后只收新画布
        self.rotate_session(artwork, source, now)?;
        Ok(())
    }

    /// 结束当前会话，马上接着开下一次（换了作品或画面来源）。录制状态照旧，手动暂停也保留。
    fn rotate_session(&mut self, artwork: ArtworkMeta, source: &'static str, now: u64) -> anyhow::Result<()> {
        if let Some(k) = self.gate.flush(now) {
            self.save(k);
        }
        let intervals = self.activity.split(now);
        self.finish_session(now, intervals);
        let meta = self.writer.begin(&artwork.id, source, now)?;
        let r = self.rec.as_mut().expect("在录");
        r.artwork = artwork;
        r.session_id = meta.id;
        r.session_started_ms = now;
        r.source = source;
        r.frames = 0;
        self.gate.reset();
        self.state_changed();
        Ok(())
    }

    fn close_session(&mut self, now: u64) {
        let intervals = self.activity.stop(now);
        self.finish_session(now, intervals);
    }

    fn finish_session(&mut self, now: u64, intervals: Vec<Interval>) {
        let active: u64 = intervals.iter().map(|i| i.end_ms - i.start_ms).sum();
        if let Some(r) = &self.rec {
            crate::log!("会话结束：{}，{} 帧，活跃 {} 秒，{} 段", r.artwork.name, r.frames, active / 1000, intervals.len());
        }
        self.writer.close(now, active, intervals);
    }

    fn stop_recording(&mut self, now: u64, manual: bool) {
        if self.rec.is_none() {
            return;
        }
        if self.activity.is_capturing() {
            if let Some(k) = self.gate.flush(now) {
                self.save(k);
            }
        }
        if let Some(c) = self.rec.as_mut().and_then(|r| r.capture.take()) {
            c.stop();
        }
        self.close_session(now);
        let rec = self.rec.take().expect("在录");
        self.frames.clear();
        self.title_pending = None;
        self.held = None;
        if manual {
            self.suppress = Some((rec.window.handle, rec.key.clone()));
        }
        let _ = rec.binding;
        self.state_changed();
    }

    fn handle(&mut self, req: Request) -> (Response, Flow) {
        let now = now_ms();
        let resp = match req {
            Request::Status => Response::Status(self.status()),
            Request::Start { binding, window, documents } => match self.start(binding, window, documents, now) {
                Ok(()) => Response::Status(self.status()),
                Err(e) => Response::Error { message: e.to_string() },
            },
            Request::Windows { process } => Response::Windows { windows: self.list_windows(process.as_deref()) },
            Request::Stop => {
                self.stop_recording(now, true);
                Response::Status(self.status())
            }
            Request::Pause | Request::Resume => {
                let pause = matches!(req, Request::Pause);
                if pause {
                    if let Some(k) = self.gate.flush(now) {
                        self.save(k);
                    }
                }
                if self.activity.set_manual_pause(pause, now).is_some() {
                    self.state_changed();
                }
                Response::Status(self.status())
            }
            Request::DropRecent { minutes } => {
                if self.rec.is_none() {
                    Response::Error { message: "当前未在录制".into() }
                } else {
                    let cutoff = now.saturating_sub(minutes as u64 * 60_000);
                    match self.writer.drop_since(cutoff) {
                        Ok(n) => {
                            if let Some(r) = self.rec.as_mut() {
                                r.frames = r.frames.saturating_sub(n as u64);
                            }
                            self.gate.reset();
                            crate::log!("删掉了最近 {minutes} 分钟的 {n} 帧");
                            Response::Status(self.status())
                        }
                        Err(e) => Response::Error { message: e.to_string() },
                    }
                }
            }
            Request::FrameAt { artwork_id, t_ms } => match self.store.frame_at(&artwork_id, t_ms) {
                Ok(f) => Response::Frame {
                    path: f.as_ref().map(|f| f.path.to_string_lossy().into_owned()),
                    thumb_path: f.as_ref().map(|f| f.thumb_path.to_string_lossy().into_owned()),
                    t_ms: f.as_ref().map(|f| f.t_ms),
                },
                Err(e) => Response::Error { message: e.to_string() },
            },
            Request::Subscribe => Response::Error { message: "订阅要走 IPC 连接".into() },
            Request::Shutdown => {
                self.stop_recording(now, false);
                return (Response::Ok, Flow::Exit);
            }
        };
        (resp, Flow::Continue)
    }
}

/// 认当前文档。没保存过的文档只在同一个窗口里算同一张：PS 每次启动都从“未标题-1”重新编号，
/// 不同的画会撞名。窗口句柄在软件重启后会变，录制服务自己重启时不变，还能接着录。
/// 画布在不在录制范围里。范围是空的表示不限。
fn in_scope(scope: &[DocRef], d: &DocRef) -> bool {
    scope.is_empty() || scope.iter().any(|s| s.same(d))
}

/// 插件上报的打开的文档里，哪一个是这个名字：激活的那个优先，否则名字只对得上一个时用它。
fn match_open_document(open: &OpenDocuments, name: &str) -> Option<u64> {
    if let Some(a) = open.active_doc() {
        if same_document(&a.name, name) {
            return a.id;
        }
    }
    let mut m = open.docs.iter().filter(|d| same_document(&d.name, name));
    match (m.next(), m.next()) {
        (Some(d), None) => d.id,
        _ => None,
    }
}

/// 窗口标题里的文档名：PS 取 ` @ ` 前面的完整文件名，别的软件用认作品时认出的名字。
fn title_document_name(process: &str, title: &str, g: &ArtworkGuess) -> String {
    if is_photoshop(process) {
        ps_document_name(title)
    } else {
        g.name.clone()
    }
}

fn identify(process: &str, handle: u64, title: &str) -> Option<ArtworkGuess> {
    let mut g = guess_from_title(process, title)?;
    if !g.saved {
        g.key = format!("{}#{handle:x}", g.key);
    }
    Some(g)
}

fn describe(state: RecState) -> &'static str {
    match state {
        RecState::Idle => "当前未在录制",
        RecState::Recording => "录制中",
        RecState::Paused(PauseReason::Manual) => "暂停（手动）",
        RecState::Paused(PauseReason::BlockedApp) => "暂停（隐私应用在前台）",
        RecState::Paused(PauseReason::Unfocused) => "暂停（绘画软件不在前台）",
        RecState::Paused(PauseReason::NoInput) => "暂停（一段时间没有输入）",
        RecState::Paused(PauseReason::OtherDocument) => "暂停（当前画布不在录制范围内）",
    }
}
