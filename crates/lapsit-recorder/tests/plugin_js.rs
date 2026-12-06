//! 真的插件代码（ps-plugin/lapsit.js，在 Node 里跑，PS 的部分换成假的）连真的录制服务。
//! 机器上没有 Node 22+（自带 WebSocket）时跳过。

mod common;

use common::{wait_for, Fake};
use lapsit_core::activity::{Presence, RecState};
use lapsit_core::protocol::{Request, Response};
use lapsit_core::store::Store;
use lapsit_recorder::config::Config;
use lapsit_recorder::ipc::{self, Client};
use lapsit_recorder::platform::TargetWindow;
use lapsit_recorder::plugin::{PluginHub, Wire, WithPlugin};
use lapsit_recorder::service::{Service, ServiceOptions};
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Arc;

fn node_with_websocket() -> bool {
    Command::new("node")
        .args(["-e", "process.exit(typeof WebSocket === 'function' ? 0 : 3)"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

#[test]
fn real_plugin_code_against_real_service() {
    if !node_with_websocket() {
        eprintln!("没有 Node 22+，跳过");
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path().join("store")).unwrap();
    let store = Arc::new(store);
    let mut cfg = Config::default();
    cfg.gate.min_interval_ms = 300;

    // PS 已经开着文档，录制先用窗口捕获开始
    let world = Fake::default();
    {
        let mut w = world.0.lock().unwrap();
        w.window = Some(TargetWindow { handle: 5, process: "Photoshop.exe".into(), title: "sea.psd @ 100% (RGB/8)".into() });
        w.presence = Presence { input_idle_ms: 0, target_foreground: true, blocked_foreground: false };
    }
    let hub = PluginHub::default();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    hub.serve_on(listener, Wire { min_interval_ms: 300, max_edge: 2560, pace: None }).unwrap();
    let capture = WithPlugin { hubs: vec![hub.clone()], fallback: world.clone() };
    let opts = ServiceOptions { tick_ms: 15, auto_start_every_ms: 30, checkpoint_every_ms: 100, title_settle_ms: 300 };
    let (svc, handle) = Service::new(cfg, opts, store.clone(), world.clone(), capture);
    let name = format!("lapsit-test-pluginjs-{}.sock", std::process::id());
    ipc::serve(&name, handle).unwrap();
    let svc_thread = std::thread::spawn(move || svc.run());
    let mut c = Client::connect(&name).unwrap();
    wait_for(&mut c, "开录", |s| s.state == RecState::Recording);

    // 插件连上：换成插件，开始收画布
    let harness = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ps-plugin/test/harness.js");
    let mut node = Command::new("node").arg(&harness).arg(port.to_string()).stdout(Stdio::null()).spawn().unwrap();
    let s = wait_for_long(&mut c, |s| s.frames >= 4);
    assert!(world.0.lock().unwrap().sink.is_none(), "窗口捕获应该被插件取代");
    let _ = node.kill();
    let _ = node.wait();

    assert_eq!(c.request(&Request::Shutdown).unwrap(), Response::Ok);
    svc_thread.join().unwrap();
    let frames = store.frames(&s.artwork.unwrap().id).unwrap();
    assert!(frames.len() >= 4);
    assert!(frames.iter().all(|f| (f.width, f.height) == (120, 80)), "帧是画布本身的尺寸");
}

/// 插件要先连上、再按 300ms 的间隔发几帧，给长一点的时间。
fn wait_for_long(c: &mut Client, f: impl Fn(&lapsit_core::protocol::Status) -> bool) -> lapsit_core::protocol::Status {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        if let Response::Status(s) = c.request(&Request::Status).unwrap() {
            if f(&s) {
                return s;
            }
            assert!(std::time::Instant::now() < deadline, "等不到插件的帧，现在是 {s:?}");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}
