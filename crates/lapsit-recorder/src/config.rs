// Recorder config

use lapsit_core::activity::ActivityConfig;
use lapsit_core::frame::RelRect;
use crate::plugin::PluginConfig;
use crate::sai::SaiConfig;
use lapsit_core::gate::GateConfig;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub name: String,
    pub process: String,
    #[serde(default)]
    pub crop: Option<RelRect>,
    #[serde(default = "yes")]
    pub auto_start: bool,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub store_dir: Option<PathBuf>,
    pub bindings: Vec<Binding>,
    pub gate: GateConfig,
    pub activity: ActivityConfig,
    pub blocked_apps: Vec<String>,
    pub jpeg_quality: u8,
    pub max_edge: u32,
    pub capture_interval_ms: u64,
    pub plugin: PluginConfig,
    pub sai: SaiConfig,
    pub exit_after_idle_secs: u64,
}

impl Default for Config {
    fn default() -> Self {
        let b = |name: &str, process: &str| Binding { name: name.into(), process: process.into(), crop: None, auto_start: true };
        Self {
            store_dir: None,
            bindings: vec![
                b("Photoshop", "Photoshop.exe"),
                b("PaintTool SAI 2", "sai2.exe"),
                b("Krita", "krita.exe"),
            ],
            gate: GateConfig::default(),
            activity: ActivityConfig::default(),
            blocked_apps: vec!["1Password.exe".into(), "KeePass.exe".into(), "KeePassXC.exe".into(), "Bitwarden.exe".into()],
            jpeg_quality: 90,
            max_edge: 3840,
            capture_interval_ms: 250,
            plugin: PluginConfig::default(),
            sai: SaiConfig::default(),
            exit_after_idle_secs: 120,
        }
    }
}

pub fn default_data_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("Artikit").join("Lapsit")
}

pub const UPDATING_MARKER: &str = "updating.json";

pub const UPDATING_MARKER_TTL: std::time::Duration = std::time::Duration::from_secs(300);

pub fn update_in_progress(data_dir: &Path) -> bool {
    std::fs::metadata(data_dir.join(UPDATING_MARKER))
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .is_some_and(|age| age < UPDATING_MARKER_TTL)
}

fn is_old_csp_default(b: &Binding) -> bool {
    b.name == "Clip Studio Paint" && b.process.eq_ignore_ascii_case("CLIPStudioPaint.exe") && b.crop.is_none()
}

impl Config {
    pub fn store_dir(&self, data_dir: &Path) -> PathBuf {
        self.store_dir.clone().unwrap_or_else(|| data_dir.join("store"))
    }

    pub fn load_or_init(path: &Path) -> anyhow::Result<Config> {
        if path.exists() {
            let bytes = std::fs::read(path)?;
            let mut cfg: Config = serde_json::from_slice(&bytes)?;
            cfg.bindings.retain(|b| !is_old_csp_default(b));
            return Ok(cfg);
        }
        let cfg = Config::default();
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, serde_json::to_vec_pretty(&cfg)?)?;
        Ok(cfg)
    }

    pub fn binding(&self, name: &str) -> Option<&Binding> {
        self.bindings.iter().find(|b| b.name.eq_ignore_ascii_case(name) || b.process.eq_ignore_ascii_case(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn update_marker_blocks_start_until_it_expires() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!update_in_progress(dir.path()));
        let marker = dir.path().join(UPDATING_MARKER);
        std::fs::write(&marker, "{}").unwrap();
        assert!(update_in_progress(dir.path()));
        let old = std::time::SystemTime::now() - UPDATING_MARKER_TTL - std::time::Duration::from_secs(1);
        std::fs::File::options().write(true).open(&marker).unwrap().set_modified(old).unwrap();
        assert!(!update_in_progress(dir.path()));
    }

    #[test]
    fn writes_defaults_and_reads_partial() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.json");
        let c = Config::load_or_init(&p).unwrap();
        assert!(p.exists());
        assert!(c.bindings.iter().all(|b| b.auto_start));
        assert_eq!(c.store_dir(dir.path()), dir.path().join("store"));
        std::fs::write(&p, r#"{"store_dir":"D:/Lapsit","bindings":[{"name":"PS","process":"Photoshop.exe"}]}"#).unwrap();
        let c = Config::load_or_init(&p).unwrap();
        assert_eq!(c.store_dir(dir.path()), PathBuf::from("D:/Lapsit"));
        assert!(c.binding("photoshop.exe").unwrap().auto_start);
        assert_eq!(c.gate.min_interval_ms, 2000);
    }

    #[test]
    fn drops_old_csp_default() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.json");
        std::fs::write(
            &p,
            r#"{"bindings":[{"name":"Photoshop","process":"Photoshop.exe"},{"name":"Clip Studio Paint","process":"CLIPStudioPaint.exe"}]}"#,
        )
        .unwrap();
        let c = Config::load_or_init(&p).unwrap();
        assert_eq!(c.bindings.len(), 1);
        assert!(c.binding("CLIPStudioPaint.exe").is_none());
        assert!(Config::default().binding("CLIPStudioPaint.exe").is_none());
    }
}
