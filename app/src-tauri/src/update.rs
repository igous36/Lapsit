//! 自动更新（和 Peekit 一样用 tauri-plugin-updater，地址和公钥在 tauri.conf.json）。
//!
//! 检查、下载、验签都在前端（src/updater.ts）通过插件做；这里只处理 Lapsit 特有的一件事：
//! 安装包里有录制服务 lapsit-recorder.exe，安装程序要覆盖它，所以交给安装程序之前要先让录制服务退出，
//! 并留下标记（`updating.json`）挡住 PS 插件在安装中途重新拉起旧的 exe。新版应用启动时删掉标记，
//! 更新前录制服务在运行的话再把它拉起来。

use crate::{export, paths, recorder};
use lapsit_recorder::config::UPDATING_MARKER;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Default, Serialize, Deserialize)]
struct Marker {
    /// 更新前录制服务在运行：装完重新拉起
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

/// 删掉标记；更新前录制服务在运行的话重新拉起
fn finish() {
    if take_marker().is_some_and(|m| m.relaunch) {
        if let Err(e) = recorder::launch() {
            eprintln!("[lapsit] 更新后重新启动录制服务失败：{e}");
        }
    }
}

/// 应用启动时：上次是装更新关掉的，收尾
pub fn on_startup() {
    if marker_path().exists() {
        std::thread::spawn(finish);
    }
}

/// 交给安装程序之前：取消导出，留标记，让录制服务退出（正在录的会话会正常结束）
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

/// 安装程序没起来（下载后安装失败）：撤掉标记，恢复录制服务
#[tauri::command]
pub async fn update_abort() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(finish)
        .await
        .map_err(|e| e.to_string())
}

/// 更新自测（发版前用）：LAPSIT_UPDATE_PROBE=check 只检查；=download 检查并下载、验签，不安装；
/// =install 下载后直接安装。结果打到终端，见前端 update.ts 的 runProbe
#[tauri::command]
pub fn update_probe() -> String {
    std::env::var("LAPSIT_UPDATE_PROBE").unwrap_or_default()
}

/// 装完更新后重启。Windows 上用不到（安装程序会先关掉应用、装完自己重新打开）
#[tauri::command]
pub fn restart_app(app: tauri::AppHandle) {
    app.restart();
}
