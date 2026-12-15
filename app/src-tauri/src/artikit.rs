//! 接入 Artikit（画师工具箱）。Lapsit 自己单独用，Artikit 没装也完全不受影响。
//!
//! - 启动时登记：公共目录 `apps/lapsit.json`（exe 路径、磁贴尺寸），Artikit 主页上就能放 Lapsit 的磁贴
//! - 录制状态由录制服务写到 `status/lapsit.json`（见 lapsit-recorder 的 artikit.rs），应用关着也能更新
//! - 小组件摘要 `shared/lapsit/feed.json`（作品、时长、缩略图）也由录制服务写；应用在改了作品库（重命名、合并、删除）后
//!   和启动时再写一次（[`refresh_feed`]）
//! - 磁贴上的按钮带参数启动 Lapsit：`--pause`、`--resume`、`--stop` 直接转给录制服务，不打开界面；
//!   `--open-artwork <id>` 打开作品（已经开着就转给开着的那个）
//!
//! 公共目录和 Artikit 仓库 crates/artikit-link 一致，这里直接写 JSON，不依赖那个仓库。

use lapsit_core::protocol::Request;
use serde::Serialize;
use std::sync::Mutex;
use tauri::AppHandle;

const ID: &str = "lapsit";

/// 不开界面、直接转给录制服务的参数
pub fn quick_request(args: &[String]) -> Option<Request> {
    args.iter().find_map(|a| match a.as_str() {
        "--pause" => Some(Request::Pause),
        "--resume" => Some(Request::Resume),
        "--stop" => Some(Request::Stop),
        "--start" => Some(Request::Start {
            binding: None,
            window: None,
            documents: None,
        }),
        _ => None,
    })
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Link {
    pub artwork: String,
}

/// 启动时带的跳转，前端准备好后来取
#[derive(Default)]
pub struct PendingLink(pub Mutex<Option<Link>>);

pub fn parse_link(args: &[String]) -> Option<Link> {
    args.windows(2).find_map(|p| {
        let ok = p[0] == "--open-artwork"
            && !p[1].is_empty()
            && p[1].len() <= 64
            && p[1].bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-');
        ok.then(|| Link {
            artwork: p[1].clone(),
        })
    })
}

pub fn register(app: &AppHandle) {
    let Some(root) = lapsit_recorder::artikit::root() else {
        return;
    };
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let reg = serde_json::json!({
        "id": ID,
        "name": "Lapsit",
        "summary": "延时录制",
        "version": app.package_info().version.to_string(),
        "hostApi": 1,
        "kind": "app",
        "exec": exe,
        "args": [],
        "provides": ["events"],
        "tile": { "sizes": ["1x1", "2x1", "2x2"], "default": "2x1" },
        "homepage": "https://github.com/igous36/lapsit",
        "license": "GPL-3.0-or-later",
    });
    let bytes = serde_json::to_vec_pretty(&reg).unwrap_or_default();
    let path = root.join("apps").join(format!("{ID}.json"));
    if std::fs::read(&path).is_ok_and(|old| old == bytes) {
        return;
    }
    if let Err(e) = crate::paths::write_atomic(&path, &bytes) {
        eprintln!("[lapsit] 登记到 Artikit 失败：{e}");
    }
}

/// 在后台重写一次 Artikit 小组件摘要（没装 Artikit 时什么都不做）
pub fn refresh_feed() {
    std::thread::spawn(|| {
        let Some(root) = lapsit_recorder::artikit::root() else {
            return;
        };
        let Ok(cfg) = crate::paths::load_config() else {
            return;
        };
        let store = crate::paths::store_dir(&cfg);
        if !store.join("artworks").is_dir() {
            return;
        }
        if let Err(e) = lapsit_recorder::feed::refresh(&root, &crate::paths::data_dir(), &store) {
            eprintln!("[lapsit] 写 Artikit 小组件摘要失败：{e:#}");
        }
    });
}

/// 已经开着时又被启动（single-instance 转过来的参数）
pub fn on_second_instance(app: &AppHandle, argv: Vec<String>) {
    if let Some(req) = quick_request(&argv) {
        std::thread::spawn(move || {
            let _ = crate::recorder::call(&req);
        });
        return;
    }
    match parse_link(&argv) {
        // 从 Artikit 小组件打开某张作品：直接开它的详情窗口
        Some(link) => {
            let app = app.clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) =
                    crate::windows::open_window(app, "artwork".into(), Some(link.artwork), None)
                        .await
                {
                    eprintln!("[lapsit] 打开作品窗口失败：{e}");
                }
            });
        }
        None => crate::tray::show_main(app),
    }
}

#[tauri::command]
pub fn take_link(state: tauri::State<'_, PendingLink>) -> Option<Link> {
    state.0.lock().expect("锁").take()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn args() {
        assert_eq!(quick_request(&v(&["--pause"])), Some(Request::Pause));
        assert_eq!(quick_request(&v(&["--open-artwork", "x"])), None);
        assert_eq!(
            parse_link(&v(&["--open-artwork", "0123abcd"])),
            Some(Link {
                artwork: "0123abcd".into()
            })
        );
        assert_eq!(parse_link(&v(&["--open-artwork", "../x"])), None);
        assert_eq!(parse_link(&v(&["--open-artwork"])), None);
    }
}
