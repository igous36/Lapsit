// Adds the frame store to the asset protocol scope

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

pub fn allow_file(app: &AppHandle, path: &Path) {
    let _ = app.asset_protocol_scope().allow_file(path);
    if let Ok(real) = std::fs::canonicalize(path) {
        let _ = app.asset_protocol_scope().allow_file(&real);
    }
}
