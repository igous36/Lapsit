//! 录制服务整条链路：假的窗口和捕获，真的变化门、写入线程、帧仓库和 IPC。

use lapsit_core::activity::{PauseReason, Presence, RecState};
use lapsit_core::frame::{Frame, PixelFormat, RelRect};
use lapsit_core::protocol::{Event, Request, Response, Status};
use lapsit_core::store::Store;
use lapsit_recorder::capture::{CaptureBackend, CaptureSession};
use lapsit_recorder::config::Config;
use lapsit_recorder::ipc::{self, Client};
use lapsit_recorder::platform::{Platform, TargetWindow};
use lapsit_recorder::service::{Service, ServiceOptions};
use lapsit_recorder::sink::FrameSink;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct World {
    window: Option<TargetWindow>,
    presence: Presence,
    sink: Option<FrameSink>,
    captures_started: u32,
    /// 设成 true 模拟捕获线程自己停了。
    capture_died: bool,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<World>>);

impl Platform for Fake {
    fn find_window(&self, process: &str) -> Option<TargetWindow> {
        self.0.lock().unwrap().window.clone().filter(|w| w.process.eq_ignore_ascii_case(process))
    }
    fn window_title(&self, handle: u64) -> Option<String> {
        self.0.lock().unwrap().window.as_ref().filter(|w| w.handle == handle).map(|w| w.title.clone())
    }
    fn presence(&self, _t: &TargetWindow, _b: &[String]) -> Presence {
        self.0.lock().unwrap().presence
    }
}

struct FakeSession(Fake);
impl CaptureSession for FakeSession {
    fn stop(self: Box<Self>) {
        self.0 .0.lock().unwrap().sink = None;
    }
    fn is_alive(&self) -> bool {
        !self.0 .0.lock().unwrap().capture_died
    }
}

impl CaptureBackend for Fake {
    fn start(&self, _t: &TargetWindow, _c: Option<RelRect>, _i: u64, sink: FrameSink) -> anyhow::Result<Box<dyn CaptureSession>> {
        let mut w = self.0.lock().unwrap();
        w.sink = Some(sink);
        w.captures_started += 1;
        w.capture_died = false;
        Ok(Box::new(FakeSession(self.clone())))
    }
}

fn wait_for(client: &mut Client, what: &str, f: impl Fn(&Status) -> bool) -> Status {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Response::Status(s) = client.request(&Request::Status).unwrap() {
            if f(&s) {
                return s;
            }
            assert!(Instant::now() < deadline, "等不到：{what}，现在是 {s:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn draw(world: &Fake, canvas: &mut Frame, step: u32) {
    for x in (step * 7) % 200..(step * 7) % 200 + 20 {
        for y in 50..56 {
            canvas.set_rgb(x, y + step % 100, [10, 20, 200]);
        }
    }
    if let Some(s) = &world.0.lock().unwrap().sink {
        s.put(canvas.clone(), lapsit_core::now_ms());
    }
}

#[test]
fn auto_start_switch_pause_stop() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path().join("store")).unwrap();
    let store = Arc::new(store);
    let mut cfg = Config::default();
    cfg.gate.min_interval_ms = 60;
    cfg.activity.idle_timeout_ms = 10_000;

    let world = Fake::default();
    {
        let mut w = world.0.lock().unwrap();
        w.window = Some(TargetWindow { handle: 7, process: "Photoshop.exe".into(), title: "sky.psd @ 50% (RGB/8) *".into() });
        w.presence = Presence { input_idle_ms: 0, target_foreground: true, blocked_foreground: false };
    }
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100 };
    let (svc, handle) = Service::new(cfg, opts, store.clone(), world.clone(), world.clone());
    let name = format!("lapsit-test-{}.sock", std::process::id());
    ipc::serve(&name, handle).unwrap();
    let svc_thread = std::thread::spawn(move || svc.run());

    let mut events = Client::connect(&name).unwrap();
    assert!(matches!(events.request(&Request::Subscribe).unwrap(), Response::Status(_)));
    let mut c = Client::connect(&name).unwrap();

    // 1. 打开 PS 就自动开录
    let s = wait_for(&mut c, "自动开录", |s| s.state == RecState::Recording);
    assert_eq!(s.artwork.as_ref().unwrap().name, "sky.psd");

    // 2. 画几笔
    let mut canvas = Frame::solid(320, 240, PixelFormat::Bgra8, [255, 255, 255, 255]);
    for i in 0..8 {
        draw(&world, &mut canvas, i);
        std::thread::sleep(Duration::from_millis(80));
    }
    let s = wait_for(&mut c, "存下帧", |s| s.frames >= 5);
    let sky_id = s.artwork.unwrap().id;

    // 3. 一样的画面不会再存
    let before = s.frames;
    for _ in 0..3 {
        if let Some(sink) = &world.0.lock().unwrap().sink {
            sink.put(canvas.clone(), lapsit_core::now_ms());
        }
        std::thread::sleep(Duration::from_millis(80));
    }
    assert_eq!(wait_for(&mut c, "状态", |_| true).frames, before);

    // 4. 在 PS 里换了文档：自动换作品，捕获不重开
    world.0.lock().unwrap().window.as_mut().unwrap().title = "moon.psd @ 25% (Layer 1, RGB/8)".into();
    let s = wait_for(&mut c, "换作品", |s| s.artwork.as_ref().is_some_and(|a| a.name == "moon.psd"));
    assert_eq!(s.frames, 0);
    assert_eq!(world.0.lock().unwrap().captures_started, 1);
    draw(&world, &mut canvas, 20);
    wait_for(&mut c, "新作品的第一帧", |s| s.frames >= 1);

    // 5. 切到别的软件：自动暂停；切回来恢复
    world.0.lock().unwrap().presence.target_foreground = false;
    wait_for(&mut c, "失焦暂停", |s| s.state == RecState::Paused(PauseReason::Unfocused));
    // 暂停时捕获那边不用再读画面
    assert!(!world.0.lock().unwrap().sink.as_ref().unwrap().wanted());
    world.0.lock().unwrap().presence.target_foreground = true;
    wait_for(&mut c, "恢复", |s| s.state == RecState::Recording);
    assert!(world.0.lock().unwrap().sink.as_ref().unwrap().wanted());

    // 6. 手动停：不会马上又自动开录
    assert!(matches!(c.request(&Request::Stop).unwrap(), Response::Status(s) if s.state == RecState::Idle));
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(wait_for(&mut c, "状态", |_| true).state, RecState::Idle);

    // 7. 换了文档后又会自动开录
    world.0.lock().unwrap().window.as_mut().unwrap().title = "sky.psd @ 50% (RGB/8)".into();
    let s = wait_for(&mut c, "再次自动开录", |s| s.state == RecState::Recording);
    assert_eq!(s.artwork.unwrap().id, sky_id);

    // 8. 关掉窗口：会话结束
    world.0.lock().unwrap().window = None;
    wait_for(&mut c, "窗口关掉后结束", |s| s.state == RecState::Idle);

    // 9. Blinkit 取帧
    match c.request(&Request::FrameAt { artwork_id: sky_id.clone(), t_ms: lapsit_core::now_ms() }).unwrap() {
        Response::Frame { path: Some(p), .. } => assert!(std::path::Path::new(&p).exists()),
        other => panic!("{other:?}"),
    }

    assert_eq!(c.request(&Request::Shutdown).unwrap(), Response::Ok);
    svc_thread.join().unwrap();

    // 仓库里：两张作品，sky 有两次会话，全部正常结束
    let arts = store.artworks().unwrap();
    assert_eq!(arts.len(), 2);
    let sessions = store.sessions(&sky_id).unwrap();
    assert_eq!(sessions.len(), 2);
    assert!(sessions.iter().all(|s| s.closed && !s.recovered));
    assert!(sessions[0].frames >= 5);
    assert!(sessions[0].active_ms > 0);
    assert!(std::fs::read_dir(dir.path().join("store/artworks").join(&sky_id).join("sessions").join(&sessions[0].id).join("thumbs")).unwrap().count() >= 5);

    // 订阅的连接收到了状态、存帧和会话结束
    let mut got_saved = false;
    let mut closed = 0;
    let mut paused = false;
    while let Ok(Response::Event(e)) = events.read_message() {
        match e {
            Event::FrameSaved { .. } => got_saved = true,
            Event::SessionClosed { .. } => closed += 1,
            Event::State(s) if s.state == RecState::Paused(PauseReason::Unfocused) => paused = true,
            _ => {}
        }
    }
    assert!(got_saved && paused);
    assert_eq!(closed, 3);
}

#[test]
fn capture_dying_restarts_recording() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path().join("store")).unwrap();
    let store = Arc::new(store);
    let mut cfg = Config::default();
    cfg.gate.min_interval_ms = 60;
    let world = Fake::default();
    {
        let mut w = world.0.lock().unwrap();
        w.window = Some(TargetWindow { handle: 9, process: "Photoshop.exe".into(), title: "sea.psd @ 50% (RGB/8)".into() });
        w.presence = Presence { input_idle_ms: 0, target_foreground: true, blocked_foreground: false };
    }
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100 };
    let (svc, handle) = Service::new(cfg, opts, store.clone(), world.clone(), world.clone());
    let name = format!("lapsit-test-death-{}.sock", std::process::id());
    ipc::serve(&name, handle).unwrap();
    let svc_thread = std::thread::spawn(move || svc.run());
    let mut c = Client::connect(&name).unwrap();

    let first = wait_for(&mut c, "自动开录", |s| s.state == RecState::Recording).session_id.unwrap();
    // 比如系统休眠醒来后捕获线程没了
    world.0.lock().unwrap().capture_died = true;
    let s = wait_for(&mut c, "重新开录", |s| s.state == RecState::Recording && s.session_id.as_deref() != Some(first.as_str()));
    assert_eq!(world.0.lock().unwrap().captures_started, 2);
    let mut canvas = Frame::solid(320, 240, PixelFormat::Bgra8, [255, 255, 255, 255]);
    draw(&world, &mut canvas, 1);
    wait_for(&mut c, "新会话存帧", |s| s.frames >= 1);

    assert_eq!(c.request(&Request::Shutdown).unwrap(), Response::Ok);
    svc_thread.join().unwrap();
    let id = s.artwork.unwrap().id;
    let sessions = store.sessions(&id).unwrap();
    assert_eq!(sessions.len(), 2, "同一张画接成两次会话");
    assert!(sessions.iter().all(|s| s.closed));
}
