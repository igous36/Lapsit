// Minimal file logger

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static LOG: OnceLock<Mutex<File>> = OnceLock::new();

pub fn init(path: &Path) -> Option<PathBuf> {
    let fallback = std::env::temp_dir().join("lapsit-recorder.log");
    for p in [path, fallback.as_path()] {
        if std::fs::metadata(p).map(|m| m.len() > 1 << 20).unwrap_or(false) {
            let _ = std::fs::remove_file(p);
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
            if f.metadata().map(|m| m.len() == 0).unwrap_or(false) {
                let _ = f.write_all("\u{feff}".as_bytes());
            }
            let _ = LOG.set(Mutex::new(f));
            return Some(p.to_path_buf());
        }
    }
    None
}

pub fn write(msg: std::fmt::Arguments<'_>) {
    let line = format!("{} {msg}\n", lapsit_core::store::format_utc_compact(lapsit_core::now_ms()));
    if let Some(f) = LOG.get() {
        if let Ok(mut f) = f.lock() {
            let _ = f.write_all(line.as_bytes());
        }
    }
    let _ = std::io::stderr().write_all(line.as_bytes());
}

#[macro_export]
macro_rules! log {
    ($($t:tt)*) => { $crate::log::write(format_args!($($t)*)) };
}

#[cfg(test)]
mod tests {
    #[test]
    fn writing_never_panics() {
        super::write(format_args!("测试 {}", 1));
    }
}
