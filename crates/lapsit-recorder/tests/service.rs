//! 录制服务整条链路：假的窗口和捕获，真的变化门、写入线程、帧仓库和 IPC。

mod common;

use common::{draw, wait_for, Fake};
use lapsit_core::activity::{PauseReason, Presence, RecState};
use lapsit_core::frame::{Frame, PixelFormat};
use lapsit_core::protocol::{DocRef, Event, Request, Response};
use lapsit_core::store::Store;
use lapsit_recorder::config::Config;
use lapsit_recorder::ipc::{self, Client};
use lapsit_recorder::platform::TargetWindow;
use lapsit_recorder::service::{Service, ServiceOptions};
use std::sync::Arc;
use std::time::{Duration, Instant};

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
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100, title_settle_ms: 500 };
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

    // 4. 在 PS 里换了文档：标题稳定一会儿后自动换作品，捕获不重开。
    //    标题刚变时画的那笔先压着，换好后存进新作品
    world.0.lock().unwrap().window.as_mut().unwrap().title = "moon.psd @ 25% (Layer 1, RGB/8)".into();
    std::thread::sleep(Duration::from_millis(60));
    draw(&world, &mut canvas, 20);
    assert_eq!(wait_for(&mut c, "状态", |_| true).artwork.unwrap().name, "sky.psd", "标题还没稳定");
    let s = wait_for(&mut c, "换作品", |s| s.artwork.as_ref().is_some_and(|a| a.name == "moon.psd"));
    assert_eq!(world.0.lock().unwrap().captures_started, 1);
    let s = wait_for(&mut c, "压着的那帧进了新作品", |x| x.frames >= 1 && x.session_id == s.session_id);
    let moon_session = s.session_id.clone();

    // 只是缩放比例、图层名变了：同一个作品，不用等
    world.0.lock().unwrap().window.as_mut().unwrap().title = "moon.psd @ 50% (Layer 2, RGB/8)".into();
    std::thread::sleep(Duration::from_millis(60));
    draw(&world, &mut canvas, 21);
    wait_for(&mut c, "同一文档照常存帧", |x| x.frames >= 2);

    // 标题闪成应用名又回来：不切断
    world.0.lock().unwrap().window.as_mut().unwrap().title = "Adobe Photoshop 2027".into();
    std::thread::sleep(Duration::from_millis(60));
    world.0.lock().unwrap().window.as_mut().unwrap().title = "moon.psd @ 50% (Layer 2, RGB/8)".into();
    std::thread::sleep(Duration::from_millis(400));
    let s = wait_for(&mut c, "状态", |_| true);
    assert_eq!((s.state, s.session_id.as_deref()), (RecState::Recording, moon_session.as_deref()));

    // 5. 切到别的软件：自动暂停；切回来恢复
    world.0.lock().unwrap().presence.target_foreground = false;
    wait_for(&mut c, "失焦暂停", |s| s.state == RecState::Paused(PauseReason::Unfocused));
    // 暂停时捕获那边不用再读画面
    assert!(!world.0.lock().unwrap().sink.as_ref().unwrap().wanted());
    world.0.lock().unwrap().presence.target_foreground = true;
    wait_for(&mut c, "恢复", |s| s.state == RecState::Recording);
    assert!(world.0.lock().unwrap().sink.as_ref().unwrap().wanted());

    // 5b. 一直认不出当前文档（比如文档全关了）：稳定后才结束；文档回来又自动开录
    world.0.lock().unwrap().window.as_mut().unwrap().title = "Adobe Photoshop 2027".into();
    wait_for(&mut c, "认不出文档后结束", |s| s.state == RecState::Idle);
    world.0.lock().unwrap().window.as_mut().unwrap().title = "moon.psd @ 50% (Layer 2, RGB/8)".into();
    let s = wait_for(&mut c, "文档回来后自动开录", |s| s.state == RecState::Recording);
    assert_ne!(s.session_id, moon_session);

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

    // 仓库里：两张作品，sky 有两次会话，moon 也是两次，全部正常结束
    let arts = store.artworks().unwrap();
    assert_eq!(arts.len(), 2);
    let moon = arts.iter().find(|a| a.name == "moon.psd").unwrap();
    assert_eq!(store.sessions(&moon.id).unwrap().len(), 2);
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
    assert_eq!(closed, 4);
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
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100, title_settle_ms: 300 };
    let (svc, handle) = Service::new(cfg, opts, store.clone(), world.clone(), world.clone());
    let name = format!("lapsit-test-death-{}.sock", std::process::id());
    ipc::serve(&name, handle).unwrap();
    let svc_thread = std::thread::spawn(move || svc.run());
    let mut c = Client::connect(&name).unwrap();

    let first = wait_for(&mut c, "自动开录", |s| s.state == RecState::Recording).session_id.unwrap();
    // 比如系统休眠醒来后捕获线程没了：重开捕获，会话不断
    world.0.lock().unwrap().capture_died = true;
    let deadline = Instant::now() + Duration::from_secs(5);
    while world.0.lock().unwrap().captures_started < 2 {
        assert!(Instant::now() < deadline, "没有重开捕获");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut canvas = Frame::solid(320, 240, PixelFormat::Bgra8, [255, 255, 255, 255]);
    draw(&world, &mut canvas, 1);
    let s = wait_for(&mut c, "重开后存帧", |s| s.frames >= 1);
    assert_eq!(s.session_id.as_deref(), Some(first.as_str()));

    // 10 秒内又断：不再硬撑，结束这次会话，稍等一会儿自动开录新会话
    world.0.lock().unwrap().capture_died = true;
    let s = wait_for(&mut c, "新会话", |s| s.state == RecState::Recording && s.session_id.as_deref() != Some(first.as_str()));

    assert_eq!(c.request(&Request::Shutdown).unwrap(), Response::Ok);
    svc_thread.join().unwrap();
    let id = s.artwork.unwrap().id;
    let sessions = store.sessions(&id).unwrap();
    assert_eq!(sessions.len(), 2);
    assert!(sessions[0].frames >= 1);
    assert!(sessions.iter().all(|s| s.closed));
}

#[test]
fn untitled_documents_are_per_window() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path().join("store")).unwrap();
    let store = Arc::new(store);
    let world = Fake::default();
    let untitled = |handle| TargetWindow { handle, process: "Photoshop.exe".into(), title: "未标题-1 @ 100%(RGB/8) *".into() };
    {
        let mut w = world.0.lock().unwrap();
        w.window = Some(untitled(11));
        w.presence = Presence { input_idle_ms: 0, target_foreground: true, blocked_foreground: false };
    }
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100, title_settle_ms: 300 };
    let (svc, handle) = Service::new(Config::default(), opts, store.clone(), world.clone(), world.clone());
    let name = format!("lapsit-test-untitled-{}.sock", std::process::id());
    ipc::serve(&name, handle).unwrap();
    let svc_thread = std::thread::spawn(move || svc.run());
    let mut c = Client::connect(&name).unwrap();

    let first = wait_for(&mut c, "自动开录", |s| s.state == RecState::Recording).artwork.unwrap();
    assert_eq!(first.name, "未标题-1");

    // PS 关掉重开，新建的文档又叫“未标题-1”：是另一张画
    world.0.lock().unwrap().window = None;
    wait_for(&mut c, "窗口关掉后结束", |s| s.state == RecState::Idle);
    world.0.lock().unwrap().window = Some(untitled(12));
    let second = wait_for(&mut c, "重开后自动开录", |s| s.state == RecState::Recording).artwork.unwrap();
    assert_eq!(second.name, "未标题-1");
    assert_ne!(second.id, first.id);

    // 保存过的文件重开 PS 还是同一张
    world.0.lock().unwrap().window.as_mut().unwrap().title = "sea.psd @ 100%(RGB/8)".into();
    let sea = wait_for(&mut c, "换到 sea", |s| s.artwork.as_ref().is_some_and(|a| a.name == "sea.psd")).artwork.unwrap();
    world.0.lock().unwrap().window = None;
    wait_for(&mut c, "窗口关掉后结束", |s| s.state == RecState::Idle);
    world.0.lock().unwrap().window = Some(TargetWindow { title: "sea.psd @ 50%(RGB/8)".into(), ..untitled(13) });
    let again = wait_for(&mut c, "重开 sea", |s| s.state == RecState::Recording).artwork.unwrap();
    assert_eq!(again.id, sea.id);

    assert_eq!(c.request(&Request::Shutdown).unwrap(), Response::Ok);
    svc_thread.join().unwrap();
    assert_eq!(store.artworks().unwrap().len(), 3);
}

#[test]
fn exits_after_apps_are_closed() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path().join("store")).unwrap();
    let cfg = Config { exit_after_idle_secs: 1, ..Config::default() };
    let world = Fake::default();
    // PS 开着，但还没打开文档：不录，也不退出
    world.0.lock().unwrap().window = Some(TargetWindow { handle: 21, process: "Photoshop.exe".into(), title: "Adobe Photoshop 2027".into() });
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100, title_settle_ms: 300 };
    let (svc, _handle) = Service::new(cfg, opts, Arc::new(store), world.clone(), world.clone());
    let svc_thread = std::thread::spawn(move || svc.run());
    std::thread::sleep(Duration::from_millis(1600));
    assert!(!svc_thread.is_finished(), "PS 还开着，不该退出");

    // PS 关了：约 1 秒后自己退出
    world.0.lock().unwrap().window = None;
    let deadline = Instant::now() + Duration::from_secs(5);
    while !svc_thread.is_finished() {
        assert!(Instant::now() < deadline, "软件都关了还没退出");
        std::thread::sleep(Duration::from_millis(20));
    }
    svc_thread.join().unwrap();
}

#[test]
fn picks_foreground_window_and_switches() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path().join("store")).unwrap();
    let store = Arc::new(store);
    let mut cfg = Config::default();
    cfg.gate.min_interval_ms = 60;
    let ps = |handle: u64, title: &str| TargetWindow { handle, process: "Photoshop.exe".into(), title: title.into() };
    let world = Fake::default();
    {
        let mut w = world.0.lock().unwrap();
        // 多开文档窗口：大一点的 sky 在后台，小一点的 moon 是前台（用户正在画的）
        w.window = Some(ps(31, "sky.psd @ 50% (RGB/8)"));
        w.others = vec![ps(32, "moon.psd @ 50% (RGB/8)")];
        w.foreground = Some(32);
        w.presence = Presence { input_idle_ms: 0, target_foreground: true, blocked_foreground: false };
    }
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100, title_settle_ms: 300 };
    let (svc, handle) = Service::new(cfg, opts, store.clone(), world.clone(), world.clone());
    let name = format!("lapsit-test-windows-{}.sock", std::process::id());
    ipc::serve(&name, handle).unwrap();
    let svc_thread = std::thread::spawn(move || svc.run());
    let mut c = Client::connect(&name).unwrap();

    // 1. 自动开录选前台那个窗口（moon），不是最大的
    let s = wait_for(&mut c, "自动开录", |s| s.state == RecState::Recording);
    assert_eq!(s.artwork.as_ref().unwrap().name, "moon.psd");

    // 2. 界面能列出两个窗口，前台的在第一个
    match c.request(&Request::Windows { process: None }).unwrap() {
        Response::Windows { windows } => {
            assert_eq!(windows.len(), 2, "{windows:?}");
            assert_eq!((windows[0].handle, windows[0].document.as_deref(), windows[0].foreground), (32, Some("moon.psd"), true));
            assert_eq!((windows[1].handle, windows[1].document.as_deref(), windows[1].foreground), (31, Some("sky.psd"), false));
        }
        other => panic!("{other:?}"),
    }

    // 3. 用户选了另一个窗口：结束当前会话，改录那张画
    match c.request(&Request::Start { binding: None, window: Some(31), documents: None }).unwrap() {
        Response::Status(s) => assert_eq!(s.artwork.unwrap().name, "sky.psd"),
        other => panic!("{other:?}"),
    }
    let s = wait_for(&mut c, "换到 sky", |s| s.state == RecState::Recording && s.artwork.as_ref().is_some_and(|a| a.name == "sky.psd"));
    assert_eq!(s.frames, 0, "新窗口从新会话开始");
    let sky_session = s.session_id.clone();

    // 4. 再选一次同一个窗口：不打断
    assert!(matches!(c.request(&Request::Start { binding: None, window: Some(31), documents: None }).unwrap(), Response::Status(_)));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(wait_for(&mut c, "状态", |_| true).session_id, sky_session);

    // 5. 选了已经关掉的窗口：报错，当前会话照常
    assert!(matches!(
        c.request(&Request::Start { binding: None, window: Some(999), documents: None }).unwrap(),
        Response::Error { .. }
    ));
    assert_eq!(wait_for(&mut c, "状态", |_| true).session_id, sky_session);

    // 6. 正在录的窗口关掉：会话结束（把窗口都关掉，免得又自动开录另一个）
    {
        let mut w = world.0.lock().unwrap();
        w.window = None;
        w.others.clear();
    }
    wait_for(&mut c, "窗口关掉后结束", |s| s.state == RecState::Idle);

    assert_eq!(c.request(&Request::Shutdown).unwrap(), Response::Ok);
    svc_thread.join().unwrap();

    // 两个作品各一次会话
    let arts = store.artworks().unwrap();
    assert_eq!(arts.len(), 2);
    let sky = arts.iter().find(|a| a.name == "sky.psd").unwrap();
    let moon = arts.iter().find(|a| a.name == "moon.psd").unwrap();
    assert_eq!(store.sessions(&sky.id).unwrap().len(), 1);
    assert_eq!(store.sessions(&moon.id).unwrap().len(), 1);
    assert!(store.sessions(&sky.id).unwrap()[0].closed);
    assert!(store.sessions(&moon.id).unwrap()[0].closed);
}

#[test]
fn floating_windows_follow_selection_and_restore_on_failed_switch() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path().join("store")).unwrap();
    let store = Arc::new(store);
    let mut cfg = Config::default();
    cfg.gate.min_interval_ms = 60;
    let ps = |handle: u64, title: &str| TargetWindow { handle, process: "Photoshop.exe".into(), title: title.into() };
    let world = Fake::default();
    {
        let mut w = world.0.lock().unwrap();
        // 浮动文档窗口：sky、moon、sun 各一个窗口，用户在画 moon
        w.window = Some(ps(31, "sky.psd @ 50% (RGB/8)"));
        w.others = vec![ps(32, "moon.psd @ 50% (RGB/8)"), ps(33, "sun.psd @ 50% (RGB/8)")];
        w.foreground = Some(32);
        w.presence = Presence { input_idle_ms: 0, target_foreground: true, blocked_foreground: false };
    }
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100, title_settle_ms: 200 };
    let (svc, handle) = Service::new(cfg, opts, store.clone(), world.clone(), world.clone());
    let name = format!("lapsit-test-floating-{}.sock", std::process::id());
    ipc::serve(&name, handle).unwrap();
    let svc_thread = std::thread::spawn(move || svc.run());
    let mut c = Client::connect(&name).unwrap();

    let s = wait_for(&mut c, "自动开录 moon", |s| s.state == RecState::Recording);
    assert_eq!(s.artwork.unwrap().name, "moon.psd");
    assert!(s.scope.is_empty(), "自动开录不限范围");

    // 1. 选上 moon 和 sky：录制范围变了，会话不断
    let session = s.session_id.clone();
    let docs = vec![DocRef::named("moon.psd"), DocRef::named("sky.psd")];
    assert!(matches!(c.request(&Request::Start { binding: None, window: None, documents: Some(docs) }).unwrap(), Response::Status(_)));
    let s = wait_for(&mut c, "范围改了", |s| s.scope.len() == 2);
    assert_eq!(s.session_id, session);

    // 2. 用户点到 sky 的窗口：改录那个窗口，换到 sky 的作品
    {
        let mut w = world.0.lock().unwrap();
        w.foreground = Some(31);
        w.presence.target_foreground = false;
    }
    wait_for(&mut c, "改录 sky", |s| s.artwork.as_ref().is_some_and(|a| a.name == "sky.psd"));
    world.0.lock().unwrap().presence.target_foreground = true;
    wait_for(&mut c, "录 sky", |s| s.state == RecState::Recording);

    // 3. 点到没选的 sun：不改录，sun 不会出现
    {
        let mut w = world.0.lock().unwrap();
        w.foreground = Some(33);
        w.presence.target_foreground = false;
    }
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(wait_for(&mut c, "状态", |_| true).artwork.unwrap().name, "sky.psd");
    {
        let mut w = world.0.lock().unwrap();
        w.foreground = Some(31);
        w.presence.target_foreground = true;
    }

    // 4. 换录 sun 的窗口但开不起来：报错，恢复录 sky
    world.0.lock().unwrap().fail_starts = 1;
    assert!(matches!(
        c.request(&Request::Start { binding: None, window: Some(33), documents: None }).unwrap(),
        Response::Error { .. }
    ));
    let s = wait_for(&mut c, "恢复录 sky", |s| s.state == RecState::Recording);
    assert_eq!(s.artwork.unwrap().name, "sky.psd");
    assert_eq!(s.scope.len(), 2, "录制范围也恢复");

    assert_eq!(c.request(&Request::Shutdown).unwrap(), Response::Ok);
    svc_thread.join().unwrap();
    let names: Vec<String> = store.artworks().unwrap().into_iter().map(|a| a.name).collect();
    assert!(!names.iter().any(|n| n == "sun.psd"), "{names:?}");
}

#[test]
fn other_apps_keep_biggest_window_when_dialog_is_foreground() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path().join("store")).unwrap();
    let world = Fake::default();
    {
        let mut w = world.0.lock().unwrap();
        // Krita 开着画，前台是它的“另存为”对话框：不能把对话框当成画布
        w.window = Some(TargetWindow { handle: 51, process: "krita.exe".into(), title: "[*]sky.kra - Krita".into() });
        w.others = vec![TargetWindow { handle: 52, process: "krita.exe".into(), title: "Save As".into() }];
        w.foreground = Some(52);
        w.presence = Presence { input_idle_ms: 0, target_foreground: true, blocked_foreground: false };
    }
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100, title_settle_ms: 300 };
    let (svc, handle) = Service::new(Config::default(), opts, Arc::new(store), world.clone(), world.clone());
    let name = format!("lapsit-test-dialog-{}.sock", std::process::id());
    ipc::serve(&name, handle).unwrap();
    let svc_thread = std::thread::spawn(move || svc.run());
    let mut c = Client::connect(&name).unwrap();

    let s = wait_for(&mut c, "自动开录", |s| s.state == RecState::Recording);
    assert_eq!(s.artwork.as_ref().unwrap().name, "sky.kra");
    assert_eq!(s.app.as_deref(), Some("krita.exe"));

    assert_eq!(c.request(&Request::Shutdown).unwrap(), Response::Ok);
    svc_thread.join().unwrap();
}

#[test]
fn merged_artwork_keeps_recording_into_target() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path().join("store")).unwrap();
    // 先在仓库里造两张画，再把 moon 并进 sky（界面里“合并作品”做的事）
    let sky = store.find_or_create_artwork("Photoshop.exe", "sky.psd", "sky.psd", 0).unwrap();
    let moon = store.find_or_create_artwork("Photoshop.exe", "moon.psd", "moon.psd", 0).unwrap();
    store.begin_session(&moon.id, "window", 1).unwrap().close(2, 1, vec![]).unwrap();
    store.merge_artworks(&moon.id, &sky.id).unwrap();
    let store = Arc::new(store);
    let mut cfg = Config::default();
    cfg.gate.min_interval_ms = 60;

    let world = Fake::default();
    {
        let mut w = world.0.lock().unwrap();
        w.window = Some(TargetWindow { handle: 9, process: "Photoshop.exe".into(), title: "moon.psd @ 50% (RGB/8)".into() });
        w.presence = Presence { input_idle_ms: 0, target_foreground: true, blocked_foreground: false };
    }
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100, title_settle_ms: 300 };
    let (svc, handle) = Service::new(cfg, opts, store.clone(), world.clone(), world.clone());
    let name = format!("lapsit-test-merge-{}.sock", std::process::id());
    ipc::serve(&name, handle).unwrap();
    let svc_thread = std::thread::spawn(move || svc.run());
    let mut c = Client::connect(&name).unwrap();

    let s = wait_for(&mut c, "自动开录", |s| s.state == RecState::Recording);
    assert_eq!(s.artwork.as_ref().unwrap().id, sky.id, "录到合并后的作品");
    assert_eq!(s.source.as_deref(), Some("window"));
    assert!(s.session_started_ms.is_some());
    let session = s.session_id.clone();
    // 缩放比例变了还是同一张，不另起会话
    world.0.lock().unwrap().window.as_mut().unwrap().title = "moon.psd @ 25% (RGB/8)".into();
    std::thread::sleep(Duration::from_millis(500));
    let s = wait_for(&mut c, "状态", |_| true);
    assert_eq!(s.session_id, session);
    assert_eq!(s.state, RecState::Recording);

    c.request(&Request::Shutdown).unwrap();
    svc_thread.join().unwrap();
    assert_eq!(store.sessions(&sky.id).unwrap().len(), 2);
}
