// 发布版没有控制台窗口，在后台安静地跑
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use lapsit_core::protocol::SOCKET_NAME;
use lapsit_core::store::Store;
use lapsit_recorder::config::{default_data_dir, Config};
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
    if let Err(e) = run(data_dir, &socket) {
        lapsit_recorder::log!("录制服务退出：{e:#}");
        std::process::exit(1);
    }
}

fn run(data_dir: PathBuf, socket: &str) -> anyhow::Result<()> {
    std::fs::create_dir_all(&data_dir)?;
    log::init(&data_dir.join("recorder.log"));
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
    let (svc, handle) = Service::new(cfg, ServiceOptions::default(), store, platform, capture);

    match ipc::serve(socket, handle) {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AddrInUse => {
            lapsit_recorder::log!("已经有一个录制服务在运行");
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    }
    lapsit_recorder::log!("录制服务启动，帧仓库在 {}", store_dir.display());
    svc.run();
    lapsit_recorder::log!("录制服务正常退出");
    Ok(())
}
