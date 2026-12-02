//! 极简日志：录制服务没有控制台窗口，出问题时看 `<数据目录>/recorder.log`。

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

static LOG: OnceLock<Mutex<File>> = OnceLock::new();

/// 打开日志文件。超过 1 MB 先清空，不会无限长。打不开就退到临时目录，返回实际用的路径。
pub fn init(path: &Path) -> Option<PathBuf> {
    let fallback = std::env::temp_dir().join("lapsit-recorder.log");
    for p in [path, fallback.as_path()] {
        if std::fs::metadata(p).map(|m| m.len() > 1 << 20).unwrap_or(false) {
            let _ = std::fs::remove_file(p);
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
            // 新文件先写 BOM，Windows PowerShell 5.1 的 Get-Content 才不会读成乱码
            if f.metadata().map(|m| m.len() == 0).unwrap_or(false) {
                let _ = f.write_all("\u{feff}".as_bytes());
            }
            let _ = LOG.set(Mutex::new(f));
            return Some(p.to_path_buf());
        }
    }
    None
}

/// 记一行。先写文件；控制台可能根本没有，或者已经断开（启动它的终端关了），写不进去就算了。
/// 不能用 `eprint!`：它写失败会 panic，panic 钩子里又记日志，再 panic，进程就一声不响地没了。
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
        // 没 init 也能记，不 panic
        super::write(format_args!("测试 {}", 1));
    }
}
