//! 录制服务的设置，存在 `<数据目录>/config.json`。
//!
//! 数据目录默认是 `%LOCALAPPDATA%\Artikit\Lapsit`（在 C 盘），帧仓库默认放在它下面的 `store`，
//! 用户可以在设置里把 `store_dir` 改到别的盘。

use lapsit_core::activity::ActivityConfig;
use lapsit_core::frame::RelRect;
use crate::plugin::PluginConfig;
use lapsit_core::gate::GateConfig;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// 绑定：哪个绘画软件、录窗口里的哪一块、打开时要不要自动开录。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Binding {
    pub name: String,
    /// 进程名，比如 Photoshop.exe，不区分大小写。
    pub process: String,
    /// 画布在窗口里的位置（相对坐标）。不设就录整个窗口。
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
    /// 帧仓库位置，不设就用默认位置。
    pub store_dir: Option<PathBuf>,
    pub bindings: Vec<Binding>,
    pub gate: GateConfig,
    pub activity: ActivityConfig,
    /// 这些应用在前台时一律暂停（进程名）。
    pub blocked_apps: Vec<String>,
    pub jpeg_quality: u8,
    /// 存帧时长边超过这个才缩小，保证以后能导出 4K。
    pub max_edge: u32,
    /// 窗口捕获时，两次读画面之间至少隔多久，毫秒。
    pub capture_interval_ms: u64,
    /// Photoshop 插件：直接从 PS 读画布。
    pub plugin: PluginConfig,
    /// 绑定的软件都没在运行这么久（秒）后，录制服务自己退出；0 表示一直运行。
    /// PS 插件会在 PS 启动时把录制服务拉起来，所以平时不用常驻。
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
                b("Clip Studio Paint", "CLIPStudioPaint.exe"),
                b("Krita", "krita.exe"),
            ],
            gate: GateConfig::default(),
            activity: ActivityConfig::default(),
            blocked_apps: vec!["1Password.exe".into(), "KeePass.exe".into(), "KeePassXC.exe".into(), "Bitwarden.exe".into()],
            jpeg_quality: 90,
            max_edge: 3840,
            capture_interval_ms: 250,
            plugin: PluginConfig::default(),
            exit_after_idle_secs: 120,
        }
    }
}

/// 默认数据目录。
pub fn default_data_dir() -> PathBuf {
    dirs::data_local_dir().unwrap_or_else(std::env::temp_dir).join("Artikit").join("Lapsit")
}

impl Config {
    pub fn store_dir(&self, data_dir: &Path) -> PathBuf {
        self.store_dir.clone().unwrap_or_else(|| data_dir.join("store"))
    }

    /// 读设置；没有就写一份默认的。
    pub fn load_or_init(path: &Path) -> anyhow::Result<Config> {
        if path.exists() {
            let bytes = std::fs::read(path)?;
            return Ok(serde_json::from_slice(&bytes)?);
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
    fn writes_defaults_and_reads_partial() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("config.json");
        let c = Config::load_or_init(&p).unwrap();
        assert!(p.exists());
        assert!(c.bindings.iter().all(|b| b.auto_start));
        assert_eq!(c.store_dir(dir.path()), dir.path().join("store"));
        // 只写了部分字段的设置也能读，其余用默认
        std::fs::write(&p, r#"{"store_dir":"D:/Lapsit","bindings":[{"name":"PS","process":"Photoshop.exe"}]}"#).unwrap();
        let c = Config::load_or_init(&p).unwrap();
        assert_eq!(c.store_dir(dir.path()), PathBuf::from("D:/Lapsit"));
        assert!(c.binding("photoshop.exe").unwrap().auto_start);
        assert_eq!(c.gate.min_interval_ms, 2000);
    }
}
