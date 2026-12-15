// App preferences

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Prefs {
    pub ffmpeg_path: Option<String>,
    pub close_to_tray: bool,
    pub auto_update: bool,
    pub export_dir: Option<String>,
    pub plugin_prompt_dismissed: Option<String>,
    pub krita_prompt_dismissed: Option<String>,
    pub always_on_top: bool,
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
        let p: Prefs = serde_json::from_str(r#"{"ffmpegPath":null,"closeToTray":true}"#).unwrap();
        assert!(p.auto_update);
        assert!(p.close_to_tray);
        assert!(p.export_dir.is_none() && p.plugin_prompt_dismissed.is_none());
    }
}
