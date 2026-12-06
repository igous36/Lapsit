//! 真的 Krita 插件代码（krita-plugin/lapsit 的 core.py 和 ws.py，在普通 Python 里跑，Krita 的部分换成假的）
//! 连真的录制服务。机器上没有 Python 3 时跳过。

mod common;

use common::{wait_for, Fake};
use lapsit_core::activity::{Presence, RecState};
use lapsit_core::protocol::{Request, Response, Status};
use lapsit_core::store::Store;
use lapsit_recorder::config::Config;
use lapsit_recorder::ipc::{self, Client};
use lapsit_recorder::platform::TargetWindow;
use lapsit_recorder::plugin::{KritaPace, PluginApp, PluginHub, Wire, WithPlugin};
use lapsit_recorder::service::{Service, ServiceOptions};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn python() -> Option<&'static str> {
    ["python3", "python"].into_iter().find(|p| {
        Command::new(p)
            .args(["-c", "import sys; sys.exit(0 if sys.version_info >= (3, 8) else 3)"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

struct Running {
    store: Arc<Store>,
    world: Fake,
    client: Client,
    ps: PluginHub,
    krita: PluginHub,
    port: u16,
    svc: std::thread::JoinHandle<()>,
    _dir: tempfile::TempDir,
}

fn start(title: &str, tag: &str) -> Running {
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path().join("store")).unwrap();
    let store = Arc::new(store);
    let mut cfg = Config::default();
    cfg.gate.min_interval_ms = 300;
    let world = Fake::default();
    {
        let mut w = world.0.lock().unwrap();
        w.window = Some(TargetWindow { handle: 9, process: "krita.exe".into(), title: title.into() });
        w.presence = Presence { input_idle_ms: 0, target_foreground: true, blocked_foreground: false };
    }
    // PS 和 Krita 各一个端口，同时开着
    let ps = PluginHub::new(PluginApp::Photoshop);
    let krita = PluginHub::new(PluginApp::Krita);
    let wire = Wire { min_interval_ms: 300, max_edge: 2560, pace: Some(KritaPace::Balanced) };
    ps.serve_on(TcpListener::bind("127.0.0.1:0").unwrap(), wire).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    krita.serve_on(listener, wire).unwrap();
    let capture = WithPlugin { hubs: vec![ps.clone(), krita.clone()], fallback: world.clone() };
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100, title_settle_ms: 300 };
    let (svc, handle) = Service::new(cfg, opts, store.clone(), world.clone(), capture);
    let name = format!("lapsit-test-krita-{tag}-{}.sock", std::process::id());
    ipc::serve(&name, handle).unwrap();
    let svc = std::thread::spawn(move || svc.run());
    let mut client = Client::connect(&name).unwrap();
    wait_for(&mut client, "开录", |s| s.state == RecState::Recording);
    Running { store, world, client, ps, krita, port, svc, _dir: dir }
}

fn harness(py: &str, port: u16, doc: &str) -> std::process::Child {
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../krita-plugin/test/harness.py");
    Command::new(py).arg(&script).arg(port.to_string()).arg(doc).spawn().unwrap()
}

fn wait_long(c: &mut Client, f: impl Fn(&Status) -> bool) -> Status {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        if let Response::Status(s) = c.request(&Request::Status).unwrap() {
            if f(&s) {
                return s;
            }
            assert!(Instant::now() < deadline, "等不到插件的帧，现在是 {s:?}");
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn krita_plugin_replaces_window_capture() {
    let Some(py) = python() else {
        eprintln!("没有 Python 3，跳过");
        return;
    };
    let mut r = start("cat.kra (3.5 MiB) * - Krita", "saved");
    assert_eq!(wait_long(&mut r.client, |s| s.source.is_some()).source.as_deref(), Some("window"));

    let mut child = harness(py, r.port, "cat.kra");
    let s = wait_long(&mut r.client, |s| s.source.as_deref() == Some("krita-plugin") && s.frames >= 4);
    assert!(r.world.0.lock().unwrap().sink.is_none(), "窗口捕获应该被插件取代");
    assert!(r.krita.connected() && !r.ps.connected(), "Krita 插件连的是 Krita 的端口");
    // 插件报上来的文档，界面能列出来选
    let docs = r.krita.documents().expect("插件报了文档");
    assert_eq!(docs.docs.len(), 1);
    assert_eq!(docs.docs[0].name, "cat.kra");
    let _ = child.kill();
    let _ = child.wait();

    // 插件断开：退回窗口捕获，接着录
    wait_long(&mut r.client, |s| s.source.as_deref() == Some("window"));

    assert_eq!(r.client.request(&Request::Shutdown).unwrap(), Response::Ok);
    r.svc.join().unwrap();
    let frames = r.store.frames(&s.artwork.unwrap().id).unwrap();
    let canvas: Vec<_> = frames.iter().filter(|f| f.source == "krita-plugin").collect();
    assert!(canvas.len() >= 4);
    assert!(canvas.iter().all(|f| (f.width, f.height) == (120, 80)), "帧是画布本身的尺寸");
}

#[test]
fn unsaved_krita_canvas_is_recorded() {
    let Some(py) = python() else {
        eprintln!("没有 Python 3，跳过");
        return;
    };
    // 没保存的画：窗口标题里只有“[未保存]”，插件里叫“未保存画布 1”，对不上名字也照收
    let mut r = start(" [未保存]  (1.2 MiB) * - Krita", "unsaved");
    let mut child = harness(py, r.port, "未保存画布 1");
    let s = wait_long(&mut r.client, |s| s.source.as_deref() == Some("krita-plugin") && s.frames >= 3);
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(r.client.request(&Request::Shutdown).unwrap(), Response::Ok);
    r.svc.join().unwrap();
    assert!(r.store.frames(&s.artwork.unwrap().id).unwrap().iter().filter(|f| f.source == "krita-plugin").count() >= 3);
}
