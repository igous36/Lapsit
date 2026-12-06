//! 绘画软件插件来源：Photoshop（UXP 插件）和 Krita（Python 插件）在软件里取整张画布的合成图，通过本机 WebSocket 发过来。
//!
//! 和窗口捕获比：只有画布本身，不带界面，也不受缩放、平移、旋转影响。插件连着的时候，录这个软件优先用它，
//! 断开了就退回窗口捕获（见 [`WithPlugin`]）。每个软件一个 [`PluginHub`]、一个端口（PS 47810，Krita 47811），
//! 两个软件可以同时连着，互不顶替。
//!
//! 连接上的消息（一行 JSON 一条，帧数据是紧跟在 `frame` 后面的一条二进制消息），两个插件一样：
//!
//! - 插件 → 服务：`{"type":"hello","ps_version":"..","plugin_version":".."}`（Krita 插件发 `app_version`），
//!   `{"type":"documents","active":1,"docs":[{"id":1,"title":"sea.psd"}]}`（打开的文档有变化时发，供用户选录哪几张），
//!   `{"type":"frame","width":w,"height":h,"components":3|4,"doc_id":1,"doc_title":".."}` + 像素（RGB 或 RGBA，逐行紧排）
//! - 服务 → 插件：`{"type":"config","min_interval_ms":2000,"max_edge":3072,"pace":"balanced"（只发给 Krita：smooth / balanced / frames）,"recorder_path":"C:\\..\\lapsit-recorder.exe"}`，
//!   `{"type":"state","capturing":true,"doc_title":"sea.psd","doc_id":1}`（只有在录、没暂停时才取图；`doc_title` / `doc_id`
//!   是正在录的那个文档，插件只发这张画的画面，切到别的画布时不发，多开文档时不会串到一张作品里）
//!
//! `recorder_path` 是录制服务自己的位置，插件记下来，下次 PS 启动时连不上就用它把录制服务拉起来。

use crate::capture::{CaptureBackend, CaptureSession, OpenDocuments};
use crate::platform::TargetWindow;
use crate::sink::FrameSink;
use lapsit_core::frame::{Frame, PixelFormat, RelRect};
use lapsit_core::protocol::DocRef;
use serde::{Deserialize, Serialize};
use std::io;
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Error as WsError, Message};

/// 插件相关设置。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginConfig {
    pub enabled: bool,
    /// PS 插件的端口，只监听 127.0.0.1。
    pub port: u16,
    /// Krita 插件的端口，只监听 127.0.0.1。
    pub krita_port: u16,
    /// 插件取图的长边上限。PS 插件按缩略层级取不超过它的最大一层（长宽逐次减半），越大 PS 每次占用越久；
    /// Krita 插件直接缩到不超过它。
    pub max_edge: u32,
    /// Krita 插件读画布的时机。
    pub krita_pace: KritaPace,
}

/// Krita 插件什么时候读画布。每次读画布占 Krita 主线程约几十毫秒，正好碰上落笔那一笔会顿一下。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KritaPace {
    /// 流畅优先：停笔 0.4 秒后才读，快速连画时帧少。
    Smooth,
    /// 均衡：抬笔 0.15 秒后读；一直在画时，满了取帧间隔就在下一次抬笔时读。笔按着时不读。
    #[default]
    Balanced,
    /// 帧数优先：笔按着也按取帧间隔读，帧最全，每次会让 Krita 顿一下。
    Frames,
}

impl KritaPace {
    fn wire(self) -> &'static str {
        match self {
            KritaPace::Smooth => "smooth",
            KritaPace::Balanced => "balanced",
            KritaPace::Frames => "frames",
        }
    }
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self { enabled: true, port: 47810, krita_port: 47811, max_edge: 3072, krita_pace: KritaPace::Balanced }
    }
}

/// 哪个软件的插件。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginApp {
    #[default]
    Photoshop,
    Krita,
}

impl PluginApp {
    /// 这个进程是不是这个软件。
    pub fn matches(self, process: &str) -> bool {
        match self {
            PluginApp::Photoshop => is_photoshop(process),
            PluginApp::Krita => is_krita(process),
        }
    }

    /// 记在会话里的来源名。
    pub fn source(self) -> &'static str {
        match self {
            PluginApp::Photoshop => "ps-plugin",
            PluginApp::Krita => "krita-plugin",
        }
    }

    /// 日志里的称呼。
    pub fn label(self) -> &'static str {
        match self {
            PluginApp::Photoshop => "PS 插件",
            PluginApp::Krita => "Krita 插件",
        }
    }

    /// 这个进程对应的插件。
    pub fn of(process: &str) -> Option<PluginApp> {
        [PluginApp::Photoshop, PluginApp::Krita].into_iter().find(|a| a.matches(process))
    }
}

/// 发给插件的设置。
#[derive(Clone, Copy, Debug)]
pub struct Wire {
    pub min_interval_ms: u64,
    pub max_edge: u32,
    /// 读画布的时机（只发给 Krita 插件）。
    pub pace: Option<KritaPace>,
}

/// 单帧最多这么多像素（16384²），防止坏数据把内存吃光。
const MAX_PIXELS: u64 = 16384 * 16384;

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum FromPlugin {
    Hello {
        #[serde(default, alias = "app_version")]
        ps_version: String,
        #[serde(default)]
        plugin_version: String,
    },
    Frame(FrameHeader),
    Documents {
        #[serde(default)]
        active: Option<u64>,
        #[serde(default)]
        docs: Vec<PluginDoc>,
    },
}

#[derive(Debug, Deserialize)]
struct PluginDoc {
    id: u64,
    #[serde(default)]
    title: String,
}

#[derive(Debug, Deserialize)]
struct FrameHeader {
    width: u32,
    height: u32,
    components: u32,
    /// 这张画是哪个文档。不带也能收（老版本插件）。
    #[serde(default)]
    doc_title: Option<String>,
    #[serde(default)]
    doc_id: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ToPlugin {
    Config {
        min_interval_ms: u64,
        max_edge: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        pace: Option<&'static str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        recorder_path: Option<String>,
    },
    State {
        capturing: bool,
        /// 正在录的文档名。插件只取这个文档；切到别的画布时不发帧。
        #[serde(skip_serializing_if = "Option::is_none")]
        doc_title: Option<String>,
        /// 正在录的文档 ID（插件上报过时才有），比名字准：同名文件、另存为都不会认错。
        #[serde(skip_serializing_if = "Option::is_none")]
        doc_id: Option<u64>,
    },
}

#[derive(Default)]
struct HubState {
    /// 当前连着的插件（只认最新连上的那个）。
    client: Option<u64>,
    next_id: u64,
    /// 录 PS 并且用插件来源时，帧送到这里。
    sink: Option<FrameSink>,
    /// 正在录的文档：插件只发这张画，服务也只收这张画（多开文档时防串帧）。
    document: Option<DocRef>,
    /// 当前插件上报的打开的文档。
    docs: Option<OpenDocuments>,
}

/// 一个软件的插件连接的共享状态。克隆出来的都指向同一份。`default()` 是 PS 的。
#[derive(Clone, Default)]
pub struct PluginHub {
    inner: Arc<Mutex<HubState>>,
    app: PluginApp,
}

impl PluginHub {
    pub fn new(app: PluginApp) -> Self {
        Self { inner: Arc::default(), app }
    }

    pub fn app(&self) -> PluginApp {
        self.app
    }

    pub fn connected(&self) -> bool {
        self.inner.lock().expect("锁").client.is_some()
    }

    fn attach(&self, sink: FrameSink) {
        self.inner.lock().expect("锁").sink = Some(sink);
    }

    fn detach(&self) {
        self.inner.lock().expect("锁").sink = None;
    }

    /// 插件现在该不该取图：在用插件来源录，而且没暂停。
    fn capturing(&self) -> bool {
        self.inner.lock().expect("锁").sink.as_ref().is_some_and(|s| s.wanted())
    }

    /// 现在录的是哪个文档。换作品、换窗口时由服务更新；`None` 表示还没定下来。
    fn document(&self) -> Option<DocRef> {
        self.inner.lock().expect("锁").document.clone()
    }

    /// 服务开始录另一张画时，告诉插件该取哪张。
    pub fn set_document(&self, document: Option<&DocRef>) {
        self.inner.lock().expect("锁").document = document.cloned();
    }

    /// 插件上报的打开的文档。插件没连着、或者还没报过（老版本插件）时是 `None`。
    pub fn documents(&self) -> Option<OpenDocuments> {
        let s = self.inner.lock().expect("锁");
        s.client?;
        s.docs.clone()
    }

    fn set_documents(&self, docs: Option<OpenDocuments>) {
        self.inner.lock().expect("锁").docs = docs;
    }

    /// 插件发来的这张画是不是正在录的那个文档。
    /// 服务还没定文档、或者插件没说是哪张（老版本插件）时照收。
    fn accepts(&self, title: Option<&str>, id: Option<u64>) -> bool {
        let s = self.inner.lock().expect("锁");
        let Some(want) = s.document.as_ref() else { return true };
        if title.is_none() && id.is_none() {
            return true;
        }
        // Krita 没保存的画：服务只从窗口标题知道是“[未保存]”，对不上插件里的名字。
        // Krita 只有一个主窗口、插件只取当前激活的画，这时照收
        if self.app == PluginApp::Krita && want.id.is_none() && !lapsit_core::artwork::looks_like_file(&want.name) {
            return true;
        }
        want.same(&DocRef { name: title.unwrap_or_default().to_string(), id })
    }

    fn deliver(&self, frame: Frame) {
        let sink = self.inner.lock().expect("锁").sink.clone();
        if let Some(s) = sink {
            s.put(frame, lapsit_core::now_ms());
        }
    }

    fn register(&self) -> u64 {
        let mut s = self.inner.lock().expect("锁");
        s.next_id += 1;
        s.client = Some(s.next_id);
        s.docs = None;
        s.next_id
    }

    fn unregister(&self, id: u64) {
        let mut s = self.inner.lock().expect("锁");
        if s.client == Some(id) {
            s.client = None;
            s.docs = None;
        }
    }

    fn is_current(&self, id: u64) -> bool {
        self.inner.lock().expect("锁").client == Some(id)
    }

    /// 在 127.0.0.1 上监听插件连接。端口被占用时返回错误。
    pub fn serve(&self, port: u16, wire: Wire) -> io::Result<JoinHandle<()>> {
        self.serve_on(TcpListener::bind(("127.0.0.1", port))?, wire)
    }

    /// 在已经绑好的端口上监听（测试用随机端口）。
    pub fn serve_on(&self, listener: TcpListener, wire: Wire) -> io::Result<JoinHandle<()>> {
        let hub = self.clone();
        std::thread::Builder::new().name("lapsit-plugin".into()).spawn(move || {
            for conn in listener.incoming() {
                match conn {
                    Ok(stream) => {
                        let hub = hub.clone();
                        let _ = std::thread::Builder::new().name("lapsit-plugin-conn".into()).spawn(move || {
                            if let Err(e) = handle(stream, &hub, wire) {
                                crate::log!("{}连接出错：{e}", hub.app.label());
                            }
                        });
                    }
                    Err(e) => crate::log!("{}连接失败：{e}", hub.app.label()),
                }
            }
        })
    }
}

/// 网页也能连本机的 WebSocket：带 http(s) 来源的一律拒绝，只给插件和本机程序用。
#[allow(clippy::result_large_err)] // 签名是 tungstenite 定的
fn check_origin(req: &Request, resp: Response) -> Result<Response, ErrorResponse> {
    let origin = req.headers().get("origin").and_then(|o| o.to_str().ok()).unwrap_or("");
    let o = origin.to_ascii_lowercase();
    if o.starts_with("http://") || o.starts_with("https://") {
        let mut e = ErrorResponse::new(Some("forbidden".into()));
        *e.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
        return Err(e);
    }
    Ok(resp)
}

fn send(ws: &mut tungstenite::WebSocket<TcpStream>, msg: &ToPlugin) -> anyhow::Result<()> {
    Ok(ws.send(Message::text(serde_json::to_string(msg).expect("能序列化")))?)
}

fn handle(stream: TcpStream, hub: &PluginHub, wire: Wire) -> anyhow::Result<()> {
    stream.set_nodelay(true)?;
    let cfg = WebSocketConfig::default().max_message_size(Some(1 << 30)).max_frame_size(Some(1 << 30));
    let mut ws = tungstenite::accept_hdr_with_config(stream, check_origin, Some(cfg)).map_err(|e| anyhow::anyhow!("握手失败：{e}"))?;
    // 读超时让循环能定期把“该不该取图”推给插件
    ws.get_ref().set_read_timeout(Some(Duration::from_millis(200)))?;
    let id = hub.register();
    crate::log!("{}连上了", hub.app.label());
    let result = serve_conn(&mut ws, hub, id, wire);
    hub.unregister(id);
    crate::log!("{}断开了", hub.app.label());
    result
}

fn serve_conn(ws: &mut tungstenite::WebSocket<TcpStream>, hub: &PluginHub, id: u64, wire: Wire) -> anyhow::Result<()> {
    let recorder_path = std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned());
    send(ws, &ToPlugin::Config { min_interval_ms: wire.min_interval_ms, max_edge: wire.max_edge, pace: wire.pace.map(KritaPace::wire), recorder_path })?;
    let mut told: Option<(bool, Option<DocRef>)> = None;
    let mut header: Option<FrameHeader> = None;
    // 上一次因为不是正在录的文档而丢帧的文档名，同一张只记一行日志
    let mut rejected: Option<String> = None;
    loop {
        // 又连上了一个新的插件（比如插件重载），旧连接就不用了
        if !hub.is_current(id) {
            let _ = ws.close(None);
            return Ok(());
        }
        let capturing = hub.capturing();
        let document = hub.document();
        if told.as_ref() != Some(&(capturing, document.clone())) {
            let (doc_title, doc_id) = document.as_ref().map_or((None, None), |d| (Some(d.name.clone()), d.id));
            send(ws, &ToPlugin::State { capturing, doc_title, doc_id })?;
            told = Some((capturing, document));
        }
        match ws.read() {
            Ok(Message::Text(t)) => match serde_json::from_str::<FromPlugin>(t.as_str()) {
                Ok(FromPlugin::Hello { ps_version, plugin_version }) => {
                    let app = match hub.app {
                        PluginApp::Photoshop => "Photoshop",
                        PluginApp::Krita => "Krita",
                    };
                    crate::log!("{} {plugin_version}，{app} {ps_version}", hub.app.label());
                }
                Ok(FromPlugin::Frame(h)) => header = Some(h),
                Ok(FromPlugin::Documents { active, docs }) => {
                    let docs = docs.into_iter().map(|d| DocRef { name: d.title, id: Some(d.id) }).collect();
                    hub.set_documents(Some(OpenDocuments { active, docs }));
                }
                Err(e) => crate::log!("看不懂插件的消息：{e}"),
            },
            Ok(Message::Binary(data)) => {
                let Some(h) = header.take() else { continue };
                // 多开文档窗口时插件只看得到 PS 当前激活的那张画：不是正在录的这张就丢掉，
                // 免得切换画布时把别的画布混进同一张作品（新插件会自己先挡住，这里是兜底）
                if !hub.accepts(h.doc_title.as_deref(), h.doc_id) {
                    let got = h.doc_title.clone().unwrap_or_default();
                    if rejected.as_deref() != Some(got.as_str()) {
                        crate::log!("插件发来了别的画布（{got}）的画面，丢弃");
                        rejected = Some(got);
                    }
                    continue;
                }
                rejected = None;
                match to_frame(&h, &data) {
                    Ok(f) => hub.deliver(f),
                    Err(e) => crate::log!("插件发来的画面不对：{e}"),
                }
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(WsError::Io(e)) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(WsError::ConnectionClosed | WsError::AlreadyClosed) => return Ok(()),
            Err(e) => return Err(e.into()),
        }
    }
}

/// 插件发来的 RGB / RGBA 像素 → 帧。带透明的铺在白底上（和 PS 里看到的棋盘格不同，但导出更干净）。
fn to_frame(h: &FrameHeader, data: &[u8]) -> anyhow::Result<Frame> {
    let (w, hgt, c) = (h.width, h.height, h.components);
    anyhow::ensure!(w > 0 && hgt > 0 && (w as u64) * (hgt as u64) <= MAX_PIXELS, "尺寸 {w}×{hgt}");
    anyhow::ensure!(c == 3 || c == 4, "{c} 个通道");
    let n = w as usize * hgt as usize;
    anyhow::ensure!(data.len() == n * c as usize, "数据 {} 字节，应为 {}", data.len(), n * c as usize);
    let mut rgba = Vec::with_capacity(n * 4);
    if c == 3 {
        for p in data.as_chunks::<3>().0 {
            rgba.extend_from_slice(&[p[0], p[1], p[2], 255]);
        }
    } else {
        for p in data.as_chunks::<4>().0 {
            let a = p[3] as u32;
            let over_white = |v: u8| ((v as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
            rgba.extend_from_slice(&[over_white(p[0]), over_white(p[1]), over_white(p[2]), 255]);
        }
    }
    Ok(Frame::new(w, hgt, PixelFormat::Rgba8, rgba)?)
}

pub(crate) fn is_photoshop(process: &str) -> bool {
    process.eq_ignore_ascii_case("Photoshop.exe") || process.eq_ignore_ascii_case("Photoshop")
}

pub(crate) fn is_krita(process: &str) -> bool {
    process.eq_ignore_ascii_case("krita.exe") || process.eq_ignore_ascii_case("krita")
}

/// 录有插件的软件（PS、Krita）时插件连着就用插件，否则用窗口捕获；用窗口捕获时插件一连上就让服务换过来。
pub struct WithPlugin<C> {
    pub hubs: Vec<PluginHub>,
    pub fallback: C,
}

impl<C> WithPlugin<C> {
    fn hub_for(&self, process: &str) -> Option<&PluginHub> {
        self.hubs.iter().find(|h| h.app.matches(process))
    }
}

struct PluginSession(PluginHub);

impl CaptureSession for PluginSession {
    fn stop(self: Box<Self>) {
        self.0.detach();
    }
    fn is_alive(&self) -> bool {
        self.0.connected()
    }
    fn kind(&self) -> &'static str {
        self.0.app.source()
    }
}

/// 有插件的软件的窗口捕获：插件连上了就算被取代。
struct WindowWhilePluginAway {
    inner: Box<dyn CaptureSession>,
    hub: PluginHub,
}

impl CaptureSession for WindowWhilePluginAway {
    fn stop(self: Box<Self>) {
        self.inner.stop();
    }
    fn is_alive(&self) -> bool {
        self.inner.is_alive()
    }
    fn superseded(&self) -> bool {
        self.hub.connected()
    }
    fn kind(&self) -> &'static str {
        self.inner.kind()
    }
}

impl<C: CaptureBackend> CaptureBackend for WithPlugin<C> {
    fn start(
        &self,
        target: &TargetWindow,
        crop: Option<RelRect>,
        interval_ms: u64,
        sink: FrameSink,
    ) -> anyhow::Result<Box<dyn CaptureSession>> {
        let Some(hub) = self.hub_for(&target.process) else {
            return self.fallback.start(target, crop, interval_ms, sink);
        };
        if hub.connected() {
            hub.attach(sink);
            return Ok(Box::new(PluginSession(hub.clone())));
        }
        let inner = self.fallback.start(target, crop, interval_ms, sink)?;
        Ok(Box::new(WindowWhilePluginAway { inner, hub: hub.clone() }))
    }

    fn set_document(&self, document: Option<&DocRef>) {
        // 没在录的那个软件的插件不取图（capturing 是 false），文档设成什么都不影响
        for h in &self.hubs {
            h.set_document(document);
        }
    }

    fn documents(&self, process: &str) -> Option<OpenDocuments> {
        self.hub_for(process)?.documents()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_and_rgba_become_frames() {
        let f = to_frame(&FrameHeader { width: 2, height: 1, components: 3, doc_title: None, doc_id: None }, &[1, 2, 3, 4, 5, 6]).unwrap();
        assert_eq!((f.width, f.height, f.format), (2, 1, PixelFormat::Rgba8));
        assert_eq!(f.rgb_at(1, 0), [4, 5, 6]);
        // 全透明 → 白，半透明黑 → 灰，不透明照旧
        let f = to_frame(&FrameHeader { width: 3, height: 1, components: 4, doc_title: None, doc_id: None }, &[9, 9, 9, 0, 0, 0, 0, 128, 10, 20, 30, 255]).unwrap();
        assert_eq!(f.rgb_at(0, 0), [255, 255, 255]);
        assert_eq!(f.rgb_at(1, 0), [127, 127, 127]);
        assert_eq!(f.rgb_at(2, 0), [10, 20, 30]);
    }

    #[test]
    fn bad_frames_are_rejected() {
        assert!(to_frame(&FrameHeader { width: 2, height: 2, components: 3, doc_title: None, doc_id: None }, &[0; 11]).is_err());
        assert!(to_frame(&FrameHeader { width: 0, height: 2, components: 3, doc_title: None, doc_id: None }, &[]).is_err());
        assert!(to_frame(&FrameHeader { width: 1, height: 1, components: 2, doc_title: None, doc_id: None }, &[0, 0]).is_err());
        assert!(to_frame(&FrameHeader { width: 20000, height: 20000, components: 3, doc_title: None, doc_id: None }, &[]).is_err());
    }
}
