// 发布版没有控制台窗口，在后台安静地跑
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use lapsit_core::protocol::SOCKET_NAME;
use lapsit_core::store::Store;
use lapsit_recorder::config::{default_data_dir, Config};
use lapsit_recorder::plugin::{PluginApp, PluginHub, Wire, WithPlugin};
use lapsit_recorder::sai::WithSai;
use lapsit_recorder::service::{Service, ServiceOptions};
use lapsit_recorder::{ipc, log};
use std::path::PathBuf;
use std::sync::Arc;

fn main() {
    let mut data_dir = default_data_dir();
    let mut socket = SOCKET_NAME.to_string();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--data-dir" => data_dir = PathBuf::from(args.next().expect("--data-dir 后面要跟目录")),
            "--socket" => socket = args.next().expect("--socket 后面要跟名字"),
            "--version" => {
                println!("lapsit-recorder {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            other => {
                eprintln!("不认识的参数 {other}\n用法：lapsit-recorder [--data-dir 目录] [--socket 名字]");
                std::process::exit(2);
            }
        }
    }
    // 应用正在装更新（要覆盖这个 exe）：不启动，装完应用会再拉起
    if lapsit_recorder::config::update_in_progress(&data_dir) {
        return;
    }
    if let Err(e) = run(data_dir, &socket) {
        lapsit_recorder::log!("录制服务退出：{e:#}");
        std::process::exit(1);
    }
}

fn run(data_dir: PathBuf, socket: &str) -> anyhow::Result<()> {
    std::fs::create_dir_all(&data_dir)?;
    let log_path = log::init(&data_dir.join("recorder.log"));
    lapsit_recorder::log!(
        "录制服务 {} 启动中（PID {}），日志 {}",
        env!("CARGO_PKG_VERSION"),
        std::process::id(),
        log_path.as_deref().map(|p| p.display().to_string()).unwrap_or_else(|| "写不了".into())
    );
    // 哪个线程崩了都记进日志：发布版没有控制台，不记就什么都看不到
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current().name().unwrap_or("?").to_string();
        lapsit_recorder::log!("线程 {thread} 崩溃：{info}");
        default_hook(info);
    }));
    let cfg = Config::load_or_init(&data_dir.join("config.json"))?;
    let store_dir = cfg.store_dir(&data_dir);
    let (store, report) = Store::open(&store_dir)?;
    if report.sessions_recovered > 0 {
        lapsit_recorder::log!(
            "上次没正常结束的会话已修好：{} 个，去掉坏帧 {} 张",
            report.sessions_recovered,
            report.frames_dropped
        );
    }
    let store = Arc::new(store);

    #[cfg(windows)]
    let (platform, capture) = (lapsit_recorder::platform::WindowsPlatform, lapsit_recorder::capture::WgcBackend);
    #[cfg(not(windows))]
    let (platform, capture) = {
        lapsit_recorder::log!("这个系统还不支持窗口捕获，录制服务只提供 IPC");
        (lapsit_recorder::platform::UnsupportedPlatform, lapsit_recorder::capture::UnsupportedCapture)
    };
    // 录 PS、Krita 时优先用插件读画布，插件没连上就用窗口捕获
    let hub = PluginHub::new(PluginApp::Photoshop);
    let krita = PluginHub::new(PluginApp::Krita);
    let plugin_cfg = cfg.plugin.clone();
    let wire = Wire { min_interval_ms: cfg.gate.min_interval_ms, max_edge: plugin_cfg.max_edge, pace: None };
    let krita_wire = Wire { pace: Some(plugin_cfg.krita_pace), ..wire };
    let capture = WithPlugin { hubs: vec![hub.clone(), krita.clone()], fallback: capture };
    // 录 SAI 时直接读 SAI 内存里的画布，版本不认得就用窗口捕获
    #[cfg(windows)]
    let opener = lapsit_recorder::sai::WinOpener;
    #[cfg(not(windows))]
    let opener = lapsit_recorder::sai::UnsupportedOpener;
    let capture = WithSai::new(opener, cfg.sai.clone(), capture);
    let (svc, handle) = Service::new(cfg, ServiceOptions::default(), store, platform, capture);
    // Artikit 主页上的 Lapsit 磁贴（装了 Artikit 或 Lapsit 应用时才写）
    let tile_events = handle.events.subscribe();

    match ipc::serve(socket, handle) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            lapsit_recorder::log!("已经有一个录制服务在运行");
            return Ok(());
        }
        // 另一个录制服务在不同的权限环境里占着这个名字（比如应用容器里启动的那个）时，Windows 报的是拒绝访问
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            lapsit_recorder::log!("IPC 名字 {socket} 被占用（{e}），多半已经有一个录制服务在运行，这个退出");
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    }
    if plugin_cfg.enabled {
        if let Err(e) = hub.serve(plugin_cfg.port, wire) {
            lapsit_recorder::log!("PS 插件端口 {} 用不了（{e}），录 PS 只用窗口捕获", plugin_cfg.port);
        }
        if let Err(e) = krita.serve(plugin_cfg.krita_port, krita_wire) {
            lapsit_recorder::log!("Krita 插件端口 {} 用不了（{e}），录 Krita 只用窗口捕获", plugin_cfg.krita_port);
        }
    }
    lapsit_recorder::artikit::spawn(tile_events, store_dir.clone(), data_dir.clone());
    lapsit_recorder::log!("录制服务启动，帧仓库在 {}", store_dir.display());
    svc.run();
    lapsit_recorder::log!("录制服务正常退出");
    Ok(())
}
