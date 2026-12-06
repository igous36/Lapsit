//! 界面用 asset 协议直接读帧仓库里的缩略图和原图。仓库位置是用户选的，所以启动时、改位置后动态加进访问范围。
//!
//! Tauri 比对前会把路径规范化（解开符号链接、目录联接；从 MSIX 容器里启动时 %LOCALAPPDATA% 还会被重定向），
//! 所以规范路径和原路径不一样时两条都加（Peekit 的 asset_scope.rs 踩过这个坑）。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Manager};

#[derive(Default)]
pub struct Allowed(Mutex<HashSet<PathBuf>>);

fn add(app: &AppHandle, p: &Path) {
    if let Err(e) = app.asset_protocol_scope().allow_directory(p, true) {
        eprintln!("[lapsit] asset 访问范围加入 {} 失败：{e}", p.display());
    }
}

fn strip_verbatim(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => PathBuf::from(rest),
        _ => p.to_path_buf(),
    }
}

/// 把帧仓库目录加进访问范围（同一个目录只加一次）
pub fn allow_store(app: &AppHandle, dir: &Path) {
    let Some(st) = app.try_state::<Allowed>() else {
        return;
    };
    if !st.0.lock().expect("锁").insert(dir.to_path_buf()) {
        return;
    }
    add(app, dir);
    if let Ok(real) = std::fs::canonicalize(dir) {
        if strip_verbatim(&real) != dir {
            add(app, &real);
            add(app, &strip_verbatim(&real));
        }
    }
}

/// 单独一个文件（比如画布区域框选时用的窗口截图，它可能不在当前仓库里）
pub fn allow_file(app: &AppHandle, path: &Path) {
    let _ = app.asset_protocol_scope().allow_file(path);
    if let Ok(real) = std::fs::canonicalize(path) {
        let _ = app.asset_protocol_scope().allow_file(&real);
    }
}
