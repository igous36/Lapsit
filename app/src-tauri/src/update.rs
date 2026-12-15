// Auto-update helpers

use crate::{export, paths, recorder};
use lapsit_recorder::config::UPDATING_MARKER;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Default, Serialize, Deserialize)]
struct Marker {
    relaunch: bool,
}

fn marker_path() -> PathBuf {
    paths::data_dir().join(UPDATING_MARKER)
}

fn take_marker() -> Option<Marker> {
    let path = marker_path();
    let bytes = std::fs::read(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    Some(serde_json::from_slice(&bytes).unwrap_or_default())
}

fn finish() {
    if take_marker().is_some_and(|m| m.relaunch) {
        if let Err(e) = recorder::launch() {
            eprintln!("[lapsit] 更新后重新启动录制服务失败：{e}");
        }
    }
}

pub fn on_startup() {
    if marker_path().exists() {
        std::thread::spawn(finish);
    }
}

#[tauri::command]
pub async fn update_prepare(state: tauri::State<'_, export::ExportState>) -> Result<(), String> {
    export::cancel(&state);
    tauri::async_runtime::spawn_blocking(|| {
        let marker = Marker {
            relaunch: recorder::is_running(),
        };
        let bytes = serde_json::to_vec(&marker).map_err(|e| e.to_string())?;
        paths::write_atomic(&marker_path(), &bytes).map_err(|e| format!("写更新标记失败：{e}"))?;
        if let Err(e) = recorder::shutdown_and_wait() {
            finish();
            return Err(format!("{e}，没有安装更新"));
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn update_abort() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(finish)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn update_probe() -> String {
    std::env::var("LAPSIT_UPDATE_PROBE").unwrap_or_default()
}

#[tauri::command]
pub fn restart_app(app: tauri::AppHandle) {
    app.restart();
}
