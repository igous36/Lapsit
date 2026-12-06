//! 应用自己的偏好（和录制服务的 config.json 分开）：`<数据目录>/app.json`

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    /// 手动指定的 ffmpeg
    pub ffmpeg_path: Option<String>,
    /// 关窗口时缩到托盘（默认直接退出：录制服务是独立进程，关掉界面不影响录制）
    pub close_to_tray: bool,
    /// 启动时自动检查更新（默认开；只查不下载，见 src/updater.ts）
    pub auto_update: bool,
    /// 导出视频的默认文件夹（没设就是“视频\Lapsit”，见 export::export_dir）
    pub export_dir: Option<String>,
    /// 启动时提示安装 PS 插件，用户选了“暂不安装”时记下当时的插件版本，同一版本不再提示
    pub plugin_prompt_dismissed: Option<String>,
    /// 同上，Krita 插件
    pub krita_prompt_dismissed: Option<String>,
    /// 主窗口置顶
    pub always_on_top: bool,
    /// 上次是深色：新窗口和下次启动先用深色底，避免闪一下浅灰（见 windows.rs）
    pub dark_hint: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs {
            ffmpeg_path: None,
            close_to_tray: false,
            auto_update: true,
            export_dir: None,
            plugin_prompt_dismissed: None,
            krita_prompt_dismissed: None,
            always_on_top: false,
            dark_hint: false,
        }
    }
}

fn path() -> std::path::PathBuf {
    crate::paths::data_dir().join("app.json")
}

pub fn load() -> Prefs {
    std::fs::read(path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn save(p: &Prefs) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(p).map_err(|e| e.to_string())?;
    crate::paths::write_atomic(&path(), &bytes).map_err(|e| format!("保存偏好失败：{e}"))
}

#[tauri::command]
pub fn prefs_get() -> Prefs {
    load()
}

#[tauri::command]
pub fn prefs_set(prefs: Prefs) -> Result<(), String> {
    save(&prefs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_update_defaults_on_for_old_files() {
        // 加这个字段之前存的 app.json
        let p: Prefs = serde_json::from_str(r#"{"ffmpegPath":null,"closeToTray":true}"#).unwrap();
        assert!(p.auto_update);
        assert!(p.close_to_tray);
        assert!(p.export_dir.is_none() && p.plugin_prompt_dismissed.is_none());
    }
}
