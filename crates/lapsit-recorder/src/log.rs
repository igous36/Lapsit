//! 极简日志：录制服务没有控制台窗口，出问题时看 `<数据目录>/recorder.log`。

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

static LOG: OnceLock<Mutex<File>> = OnceLock::new();

/// 打开日志文件。超过 1 MB 先清空，不会无限长。
pub fn init(path: &Path) {
    if std::fs::metadata(path).map(|m| m.len() > 1 << 20).unwrap_or(false) {
        let _ = std::fs::remove_file(path);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        // 新文件先写 BOM，Windows PowerShell 5.1 的 Get-Content 才不会读成乱码
        if f.metadata().map(|m| m.len() == 0).unwrap_or(false) {
            let _ = f.write_all("\u{feff}".as_bytes());
        }
        let _ = LOG.set(Mutex::new(f));
    }
}

pub fn write(msg: std::fmt::Arguments<'_>) {
    let line = format!("{} {msg}\n", lapsit_core::store::format_utc_compact(lapsit_core::now_ms()));
    eprint!("{line}");
    if let Some(f) = LOG.get() {
        if let Ok(mut f) = f.lock() {
            let _ = f.write_all(line.as_bytes());
        }
    }
}

#[macro_export]
macro_rules! log {
    ($($t:tt)*) => { $crate::log::write(format_args!($($t)*)) };
}
