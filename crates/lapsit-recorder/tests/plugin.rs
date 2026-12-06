//! PS 插件来源：真的 WebSocket 连接（测试里扮演插件），真的服务、变化门、写入线程和仓库，假的窗口捕获。

mod common;

use common::{wait_for, Fake};
use lapsit_core::activity::{PauseReason, Presence, RecState};
use lapsit_core::protocol::{DocRef, Request, Response};
use lapsit_core::store::Store;
use lapsit_recorder::config::Config;
use lapsit_recorder::ipc::{self, Client};
use lapsit_recorder::platform::TargetWindow;
use lapsit_recorder::plugin::{PluginHub, Wire, WithPlugin};
use lapsit_recorder::service::{Service, ServiceOptions};
use serde_json::Value;
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

fn connect(port: u16) -> Ws {
    let (ws, _) = tungstenite::connect(format!("ws://127.0.0.1:{port}")).expect("连上");
    if let MaybeTlsStream::Plain(s) = ws.get_ref() {
        s.set_read_timeout(Some(Duration::from_millis(50))).unwrap();
    }
    ws
}

/// 读到满足条件的 JSON 消息为止。
fn expect_msg(ws: &mut Ws, what: &str, f: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(Instant::now() < deadline, "等不到插件消息：{what}");
        match ws.read() {
            Ok(Message::Text(t)) => {
                let v: Value = serde_json::from_str(t.as_str()).unwrap();
                if f(&v) {
                    return v;
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => panic!("{what}：{e}"),
        }
    }
}

fn is_state(capturing: bool) -> impl Fn(&Value) -> bool {
    move |v| v["type"] == "state" && v["capturing"] == capturing
}

/// 一张 w×h 的 RGB 画布，左上角画了 `strokes` 道竖线。
fn canvas(w: u32, h: u32, strokes: u32) -> Vec<u8> {
    let mut px = vec![255u8; (w * h * 3) as usize];
    for s in 0..strokes {
        for y in 0..h / 2 {
            for x in s * 6..s * 6 + 3 {
                let i = ((y * w + x) * 3) as usize;
                px[i..i + 3].copy_from_slice(&[20, 40, 200]);
            }
        }
    }
    px
}

fn send_frame(ws: &mut Ws, w: u32, h: u32, px: Vec<u8>) {
    send_frame_as(ws, "sea.psd", w, h, px);
}

/// 插件发一帧，说这是哪个文档（PS 里 `document.title`）。
fn send_frame_as(ws: &mut Ws, doc: &str, w: u32, h: u32, px: Vec<u8>) {
    let header = serde_json::json!({"type": "frame", "width": w, "height": h, "components": 3, "doc_id": 1, "doc_title": doc});
    ws.send(Message::text(header.to_string())).unwrap();
    ws.send(Message::binary(px)).unwrap();
}

/// 插件上报 PS 里打开的文档。
fn send_docs(ws: &mut Ws, active: u64, docs: &[(u64, &str)]) {
    let docs: Vec<Value> = docs.iter().map(|(id, t)| serde_json::json!({"id": id, "title": t})).collect();
    ws.send(Message::text(serde_json::json!({"type": "documents", "active": active, "docs": docs}).to_string())).unwrap();
}

/// 插件发一帧，带文档 ID。
fn send_doc_frame(ws: &mut Ws, id: u64, doc: &str, strokes: u32) {
    let header = serde_json::json!({"type": "frame", "width": 96, "height": 64, "components": 3, "doc_id": id, "doc_title": doc});
    ws.send(Message::text(header.to_string())).unwrap();
    ws.send(Message::binary(canvas(96, 64, strokes))).unwrap();
}

fn doc(name: &str, id: u64) -> DocRef {
    DocRef { name: name.into(), id: Some(id) }
}

#[test]
fn plugin_records_only_selected_documents() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path().join("store")).unwrap();
    let store = Arc::new(store);
    let mut cfg = Config::default();
    cfg.gate.min_interval_ms = 60;

    let world = Fake::default();
    world.0.lock().unwrap().presence = Presence { input_idle_ms: 0, target_foreground: true, blocked_foreground: false };
    let hub = PluginHub::default();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    hub.serve_on(listener, Wire { min_interval_ms: 60, max_edge: 2560, pace: None }).unwrap();
    let capture = WithPlugin { hubs: vec![hub.clone()], fallback: world.clone() };
    // 标题稳定时间给长一点，好在稳定的这一秒里往插件发帧
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100, title_settle_ms: 1000 };
    let (svc, handle) = Service::new(cfg, opts, store.clone(), world.clone(), capture);
    let name = format!("lapsit-test-plugin-scope-{}.sock", std::process::id());
    ipc::serve(&name, handle).unwrap();
    let svc_thread = std::thread::spawn(move || svc.run());
    let mut c = Client::connect(&name).unwrap();

    // PS 选项卡模式：三张画在同一个窗口里；文件名带“ - ”的那张，标题里认出的作品名会短一截
    const DRAFT: &str = "角色 - 草稿.psd";
    let mut ws = connect(port);
    expect_msg(&mut ws, "设置", |v| v["type"] == "config");
    send_docs(&mut ws, 1, &[(1, "sea.psd"), (2, "moon.psd"), (3, DRAFT)]);
    let deadline = Instant::now() + Duration::from_secs(5);
    while hub.documents().is_none() {
        assert!(Instant::now() < deadline, "服务没收到文档列表");
        std::thread::sleep(Duration::from_millis(10));
    }
    let set_title = |t: &str| {
        let mut w = world.0.lock().unwrap();
        match w.window.as_mut() {
            Some(win) => win.title = t.into(),
            None => w.window = Some(TargetWindow { handle: 3, process: "Photoshop.exe".into(), title: t.into() }),
        }
    };
    set_title("sea.psd @ 33.3% (Layer 1, RGB/8)");

    // 1. 界面列出的是三张画（不是一个窗口），PS 里激活的那张标为当前
    match c.request(&Request::Windows { process: None }).unwrap() {
        Response::Windows { windows } => {
            let docs: Vec<_> = windows.iter().map(|w| (w.doc_id, w.document.clone().unwrap(), w.foreground, w.handle)).collect();
            assert_eq!(docs.len(), 3, "{docs:?}");
            assert_eq!(docs[0], (Some(1), "sea.psd".into(), true, 3));
            assert!(docs.contains(&(Some(3), DRAFT.into(), false, 3)), "{docs:?}");
        }
        other => panic!("{other:?}"),
    }

    // 2. 自动开录（不限范围），用户再选定只录 sea
    let s = wait_for(&mut c, "自动开录", |s| s.state == RecState::Recording);
    let sea = s.artwork.unwrap();
    assert!(s.scope.is_empty());
    let r = c.request(&Request::Start { binding: None, window: None, documents: Some(vec![doc("sea.psd", 1)]) }).unwrap();
    let Response::Status(s) = r else { panic!("{r:?}") };
    assert_eq!((s.scope, s.artwork.unwrap().id), (vec![doc("sea.psd", 1)], sea.id.clone()));
    let st = expect_msg(&mut ws, "开始取图", is_state(true));
    assert_eq!((st["doc_title"].as_str(), st["doc_id"].as_u64()), (Some("sea.psd"), Some(1)));
    send_doc_frame(&mut ws, 1, "sea.psd", 1);
    wait_for(&mut c, "sea 有帧", |s| s.frames >= 1);

    // 3. 切到没选的 moon：马上暂停，插件不再取图；moon 的画面就算发来了也不收
    send_docs(&mut ws, 2, &[(1, "sea.psd"), (2, "moon.psd"), (3, DRAFT)]);
    set_title("moon.psd @ 50% (RGB/8)");
    wait_for(&mut c, "范围外暂停", |s| s.state == RecState::Paused(PauseReason::OtherDocument));
    expect_msg(&mut ws, "暂停取图", is_state(false));
    send_doc_frame(&mut ws, 2, "moon.psd", 9);
    std::thread::sleep(Duration::from_millis(200));
    let s = wait_for(&mut c, "状态", |_| true);
    assert_eq!((s.artwork.unwrap().id, s.frames), (sea.id.clone(), 1), "moon 不能进 sea");

    // 4. 用户把 moon 也选上：不打断会话，当前就是 moon，换到 moon 的作品接着录
    let r = c.request(&Request::Start { binding: None, window: Some(3), documents: Some(vec![doc("sea.psd", 1), doc("moon.psd", 2)]) });
    assert!(matches!(r.unwrap(), Response::Status(_)));
    let s = wait_for(&mut c, "录 moon", |s| s.state == RecState::Recording && s.artwork.as_ref().is_some_and(|a| a.name == "moon.psd"));
    assert_eq!(s.scope.len(), 2);
    let moon = s.artwork.unwrap();
    let st = expect_msg(&mut ws, "按 moon 取图", |v| v["type"] == "state" && v["capturing"] == true && v["doc_id"] == 2);
    assert_eq!(st["doc_title"], "moon.psd");
    send_doc_frame(&mut ws, 2, "moon.psd", 2);
    wait_for(&mut c, "moon 有帧", |s| s.frames >= 1);

    // 5. 文件名带“ - ”的画：选上以后插件拿到的是完整文件名，能录到
    send_docs(&mut ws, 3, &[(1, "sea.psd"), (2, "moon.psd"), (3, DRAFT)]);
    set_title(&format!("{DRAFT} @ 25% (RGB/8) *"));
    wait_for(&mut c, "草稿不在范围内", |s| s.state == RecState::Paused(PauseReason::OtherDocument));
    let all = vec![doc("sea.psd", 1), doc("moon.psd", 2), doc(DRAFT, 3)];
    assert!(matches!(c.request(&Request::Start { binding: None, window: None, documents: Some(all) }).unwrap(), Response::Status(_)));
    let st = expect_msg(&mut ws, "按草稿取图", |v| v["type"] == "state" && v["capturing"] == true && v["doc_id"] == 3);
    assert_eq!(st["doc_title"], DRAFT);
    let s = wait_for(&mut c, "录草稿", |s| s.state == RecState::Recording && s.artwork.as_ref().is_some_and(|a| a.id != moon.id));
    let draft = s.artwork.unwrap();
    send_doc_frame(&mut ws, 3, DRAFT, 3);
    wait_for(&mut c, "草稿有帧", |s| s.frames >= 1);

    // 6. 切到 sea 又在标题稳定前切回草稿：插件跟过去取的 sea 的那帧压着，切回来要丢掉，不能进草稿
    send_docs(&mut ws, 1, &[(1, "sea.psd"), (2, "moon.psd"), (3, DRAFT)]);
    set_title("sea.psd @ 33.3% (Layer 1, RGB/8)");
    expect_msg(&mut ws, "插件跟到 sea", |v| v["type"] == "state" && v["doc_id"] == 1);
    let before = wait_for(&mut c, "状态", |_| true).frames;
    send_doc_frame(&mut ws, 1, "sea.psd", 30);
    std::thread::sleep(Duration::from_millis(200));
    send_docs(&mut ws, 3, &[(1, "sea.psd"), (2, "moon.psd"), (3, DRAFT)]);
    set_title(&format!("{DRAFT} @ 25% (RGB/8) *"));
    expect_msg(&mut ws, "插件回到草稿", |v| v["type"] == "state" && v["doc_id"] == 3);
    std::thread::sleep(Duration::from_millis(200));
    let s = wait_for(&mut c, "状态", |_| true);
    assert_eq!((s.artwork.unwrap().id, s.frames), (draft.id.clone(), before), "sea 的画面不能进草稿");

    assert_eq!(c.request(&Request::Shutdown).unwrap(), Response::Ok);
    svc_thread.join().unwrap();
    assert_eq!(store.frames(&sea.id).unwrap().len(), 1);
    assert_eq!(store.frames(&moon.id).unwrap().len(), 1);
    assert_eq!(store.frames(&draft.id).unwrap().len(), 1);
}

#[test]
fn plugin_source_takes_over_and_falls_back() {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path().join("store")).unwrap();
    let store = Arc::new(store);
    let mut cfg = Config::default();
    cfg.gate.min_interval_ms = 60;

    let world = Fake::default();
    world.0.lock().unwrap().presence = Presence { input_idle_ms: 0, target_foreground: true, blocked_foreground: false };
    let hub = PluginHub::default();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    hub.serve_on(listener, Wire { min_interval_ms: 60, max_edge: 2560, pace: None }).unwrap();

    let capture = WithPlugin { hubs: vec![hub.clone()], fallback: world.clone() };
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100, title_settle_ms: 300 };
    let (svc, handle) = Service::new(cfg, opts, store.clone(), world.clone(), capture);
    let name = format!("lapsit-test-plugin-{}.sock", std::process::id());
    ipc::serve(&name, handle).unwrap();
    let svc_thread = std::thread::spawn(move || svc.run());
    let mut c = Client::connect(&name).unwrap();

    // 1. 插件先连上（PS 启动时插件就加载了），这时还没在录，不该取图
    let mut ws = connect(port);
    let config = expect_msg(&mut ws, "设置", |v| v["type"] == "config");
    assert_eq!(config["max_edge"], 2560);
    // 插件记下录制服务的位置，下次 PS 启动时用它拉起录制服务
    assert_eq!(config["recorder_path"].as_str().map(std::path::PathBuf::from), std::env::current_exe().ok());
    expect_msg(&mut ws, "不取图", is_state(false));
    ws.send(Message::text(r#"{"type":"hello","ps_version":"27.0.0","plugin_version":"0.1.0"}"#)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !hub.connected() {
        assert!(Instant::now() < deadline, "服务没认到插件");
        std::thread::sleep(Duration::from_millis(10));
    }

    // 2. 打开文档：自动开录，直接用插件，不开窗口捕获
    world.0.lock().unwrap().window =
        Some(TargetWindow { handle: 3, process: "Photoshop.exe".into(), title: "sea.psd @ 33.3% (Layer 1, RGB/8)".into() });
    let s = wait_for(&mut c, "自动开录", |s| s.state == RecState::Recording);
    let session = s.session_id.clone().unwrap();
    expect_msg(&mut ws, "开始取图", is_state(true));
    assert_eq!(world.0.lock().unwrap().captures_started, 0);

    // 3. 画几笔，插件每次发整张画布
    for i in 1..=4 {
        send_frame(&mut ws, 96, 64, canvas(96, 64, i));
        std::thread::sleep(Duration::from_millis(90));
    }
    wait_for(&mut c, "插件的帧存下来", |s| s.frames >= 3);

    // 3b. 同一个 PS 里切换到别的画布（另一个文档窗口）：插件发来的别的文档的画面不能混进这张作品
    let before = wait_for(&mut c, "状态", |_| true).frames;
    send_frame_as(&mut ws, "moon.psd", 96, 64, canvas(96, 64, 40));
    std::thread::sleep(Duration::from_millis(250));
    assert_eq!(wait_for(&mut c, "状态", |_| true).frames, before, "别的画布不能串进来");
    // 切回正在录的那张：照常收
    send_frame_as(&mut ws, "Sea.PSD", 96, 64, canvas(96, 64, 41));
    wait_for(&mut c, "切回后继续收", |s| s.frames > before);

    // 4. 切走：暂停，插件收到不用取图
    world.0.lock().unwrap().presence.target_foreground = false;
    wait_for(&mut c, "失焦暂停", |s| s.state == RecState::Paused(PauseReason::Unfocused));
    expect_msg(&mut ws, "暂停取图", is_state(false));
    world.0.lock().unwrap().presence.target_foreground = true;
    wait_for(&mut c, "恢复", |s| s.state == RecState::Recording);
    expect_msg(&mut ws, "恢复取图", is_state(true));

    // 5. 插件断开：退回窗口捕获，来源变了，另起一次会话
    ws.close(None).unwrap();
    drop(ws);
    let deadline = Instant::now() + Duration::from_secs(5);
    while world.0.lock().unwrap().captures_started < 1 {
        assert!(Instant::now() < deadline, "没退回窗口捕获");
        std::thread::sleep(Duration::from_millis(10));
    }
    let s = wait_for(&mut c, "窗口捕获的会话", |s| s.session_id.as_deref() != Some(session.as_str()));
    assert_eq!(s.state, RecState::Recording);
    let window_session = s.session_id.unwrap();

    // 6. 插件又连上：换回插件，窗口捕获停掉，又是一次新会话
    let mut ws = connect(port);
    expect_msg(&mut ws, "换回插件后取图", is_state(true));
    assert!(world.0.lock().unwrap().sink.is_none(), "窗口捕获应该停了");
    let s = wait_for(&mut c, "状态", |_| true);
    assert!(s.session_id.as_deref() != Some(window_session.as_str()));
    send_frame(&mut ws, 96, 64, canvas(96, 64, 9));
    wait_for(&mut c, "换回插件后存帧", |x| x.frames > s.frames);

    // 7. 网页不能连
    let mut req = tungstenite::client::IntoClientRequest::into_client_request(format!("ws://127.0.0.1:{port}")).unwrap();
    req.headers_mut().insert("Origin", "https://example.com".parse().unwrap());
    assert!(tungstenite::connect(req).is_err());

    assert_eq!(c.request(&Request::Shutdown).unwrap(), Response::Ok);
    svc_thread.join().unwrap();

    // 仓库里：三次会话，按来源分开；插件的帧是画布本身的尺寸
    let s = &store.artworks().unwrap()[0];
    let sessions = store.sessions(&s.id).unwrap();
    let sources: Vec<&str> = sessions.iter().map(|x| x.source.as_str()).collect();
    assert_eq!(sources, ["ps-plugin", "window", "ps-plugin"]);
    assert!(sessions.iter().all(|x| x.closed));
    let frames = store.frames(&s.id).unwrap();
    assert!(frames.len() >= 4);
    assert!(frames.iter().all(|f| f.source == "ps-plugin" && (f.width, f.height) == (96, 64)));
}
