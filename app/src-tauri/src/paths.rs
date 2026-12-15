// File locations

use lapsit_recorder::config::{default_data_dir, Config};
use std::path::{Path, PathBuf};

pub fn data_dir() -> PathBuf {
    default_data_dir()
}

pub fn config_path() -> PathBuf {
    data_dir().join("config.json")
}

pub fn load_config() -> Result<Config, String> {
    Config::load_or_init(&config_path()).map_err(|e| format!("读取设置失败：{e:#}"))
}

pub fn store_dir(cfg: &Config) -> PathBuf {
    cfg.store_dir(&data_dir())
}

pub fn open_store() -> Result<Option<lapsit_core::store::Store>, String> {
    let cfg = load_config()?;
    let dir = store_dir(&cfg);
    if !dir.join("artworks").is_dir() {
        return Ok(None);
    }
    lapsit_core::store::Store::open_read_only(dir)
        .map(Some)
        .map_err(|e| e.to_string())
}

pub fn ffmpeg_dir() -> PathBuf {
    data_dir().join("ffmpeg")
}

fn exe_name(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    }
}

pub fn recorder_exe() -> Option<PathBuf> {
    let name = exe_name("lapsit-recorder");
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let beside = dir.join(&name);
    if beside.is_file() {
        return Some(beside);
    }
    let mut d: Option<&Path> = Some(dir);
    while let Some(p) = d {
        for profile in ["release", "debug"] {
            let c = p.join("target").join(profile).join(&name);
            if c.is_file() && p.join("crates").join("lapsit-recorder").is_dir() {
                return Some(c);
            }
        }
        d = p.parent();
    }
    None
}

pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path
        .parent()
        .ok_or_else(|| std::io::Error::other("路径没有上级目录"))?;
    std::fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}
