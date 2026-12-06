//! ffmpeg：导出时才用，不随安装包附带（安装包要小）。
//!
//! 找的顺序：设置里指定的 → 数据目录里下载好的（`ffmpeg\ffmpeg.exe`，命令行也找这里）→ 环境变量 LAPSIT_FFMPEG → PATH。
//! 都没有时在设置里点“下载”：从 GitHub 上 gyan.dev 的发布版下载 essentials 包（GPL，带 libx264 和显卡编码器），
//! 核对 sha256，只解压 ffmpeg.exe 和许可证。

use crate::prefs;
use futures_util::StreamExt;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use tauri::{AppHandle, Emitter};

const VERSION: &str = "9.0.2";
const URL: &str = "https://github.com/GyanD/codexffmpeg/releases/download/9.0.2/ffmpeg-9.0.2-essentials_build.zip";
const SHA256: &str = "60f467265b1e312373dbcd92200c2618a74850f98d3d078e94296bb3fa2047ba";
const SIZE: u64 = 114_768_076;

static DOWNLOADING: AtomicBool = AtomicBool::new(false);

fn exe_name() -> &'static str {
    if cfg!(windows) {
        "ffmpeg.exe"
    } else {
        "ffmpeg"
    }
}

pub fn downloaded_path() -> PathBuf {
    crate::paths::ffmpeg_dir().join(exe_name())
}

/// 现在用哪个 ffmpeg，和它是怎么来的
pub fn resolve() -> Option<(PathBuf, &'static str)> {
    if let Some(p) = prefs::load()
        .ffmpeg_path
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return Some((p, "custom"));
    }
    let d = downloaded_path();
    if d.is_file() {
        return Some((d, "downloaded"));
    }
    lapsit_core::ffmpeg::locate(&[]).map(|p| (p, "system"))
}

pub fn current() -> Option<PathBuf> {
    resolve().map(|(p, _)| p)
}

fn version_of(p: &Path) -> Option<String> {
    let mut c = std::process::Command::new(p);
    c.arg("-version").stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let out = c.output().ok()?;
    let first = String::from_utf8_lossy(&out.stdout)
        .lines()
        .next()?
        .to_string();
    // "ffmpeg version 9.0.2-essentials_build-www.gyan.dev Copyright ..." → "9.0.2-essentials_build-www.gyan.dev"
    first
        .strip_prefix("ffmpeg version ")
        .map(|r| r.split_whitespace().next().unwrap_or("").to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FfmpegInfo {
    path: Option<String>,
    /// custom / downloaded / system
    source: Option<&'static str>,
    version: Option<String>,
    encoders: Vec<&'static str>,
    can_download: bool,
    download_version: &'static str,
    download_bytes: u64,
}

#[tauri::command]
pub async fn ffmpeg_info() -> FfmpegInfo {
    tauri::async_runtime::spawn_blocking(|| {
        let found = resolve();
        let (version, encoders) = match &found {
            Some((p, _)) => (
                version_of(p),
                lapsit_core::ffmpeg::probe_encoders(p)
                    .map(|v| v.into_iter().map(|e| e.ffmpeg_name()).collect())
                    .unwrap_or_default(),
            ),
            None => (None, Vec::new()),
        };
        FfmpegInfo {
            path: found
                .as_ref()
                .map(|(p, _)| p.to_string_lossy().into_owned()),
            source: found.map(|(_, s)| s),
            version,
            encoders,
            can_download: cfg!(windows),
            download_version: VERSION,
            download_bytes: SIZE,
        }
    })
    .await
    .unwrap_or(FfmpegInfo {
        path: None,
        source: None,
        version: None,
        encoders: Vec::new(),
        can_download: false,
        download_version: VERSION,
        download_bytes: SIZE,
    })
}

/// 指定一个 ffmpeg（空字符串表示取消指定）
#[tauri::command]
pub async fn ffmpeg_set_path(path: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut p = prefs::load();
        if path.trim().is_empty() {
            p.ffmpeg_path = None;
        } else {
            let pb = PathBuf::from(&path);
            if version_of(&pb).is_none() {
                return Err("所选文件不是有效的 ffmpeg".to_string());
            }
            p.ffmpeg_path = Some(path);
        }
        prefs::save(&p)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct DownloadProgress {
    /// download / verify / extract
    stage: &'static str,
    done: u64,
    total: u64,
}

#[tauri::command]
pub async fn ffmpeg_download(app: AppHandle) -> Result<String, String> {
    if !cfg!(windows) {
        return Err("自动下载仅支持 Windows，请使用系统包管理器安装 ffmpeg".into());
    }
    if DOWNLOADING.swap(true, Ordering::SeqCst) {
        return Err("下载正在进行".into());
    }
    let r = download(&app).await;
    DOWNLOADING.store(false, Ordering::SeqCst);
    r
}

async fn download(app: &AppHandle) -> Result<String, String> {
    let dir = crate::paths::ffmpeg_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("无法创建 {}：{e}", dir.display()))?;
    let zip_path = dir.join("download.zip.part");
    let emit = |stage, done, total| {
        let _ = app.emit("ffmpeg-progress", DownloadProgress { stage, done, total });
    };

    let client = reqwest::Client::builder()
        .user_agent(concat!("Lapsit/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(URL)
        .send()
        .await
        .map_err(|e| format!("无法连接下载地址：{e}"))?;
    if !resp.status().is_success() {
        return Err(format!("下载失败：HTTP {}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(SIZE);
    let mut file = std::fs::File::create(&zip_path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut done = 0u64;
    let mut last_emit = 0u64;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| format!("下载中断：{e}"))?;
        hasher.update(&chunk);
        file.write_all(&chunk)
            .map_err(|e| format!("写入磁盘失败：{e}"))?;
        done += chunk.len() as u64;
        if done - last_emit > 512 * 1024 {
            last_emit = done;
            emit("download", done, total);
        }
    }
    file.flush().map_err(|e| e.to_string())?;
    drop(file);
    emit("verify", done, total);
    let got = format!("{:x}", hasher.finalize());
    if got != SHA256 {
        let _ = std::fs::remove_file(&zip_path);
        return Err("文件校验失败，已删除，请重试".into());
    }
    emit("extract", done, total);
    let dir2 = dir.clone();
    let zp = zip_path.clone();
    tauri::async_runtime::spawn_blocking(move || extract(&zp, &dir2))
        .await
        .map_err(|e| e.to_string())??;
    let _ = std::fs::remove_file(&zip_path);
    // 用下载的这份：取消之前指定的路径
    let mut p = prefs::load();
    p.ffmpeg_path = None;
    prefs::save(&p)?;
    Ok(downloaded_path().to_string_lossy().into_owned())
}

/// 只解压 bin/ffmpeg.exe 和 LICENSE
fn extract(zip_path: &Path, dir: &Path) -> Result<(), String> {
    let f = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut z = zip::ZipArchive::new(f).map_err(|e| format!("解压失败：{e}"))?;
    let mut got_exe = false;
    for i in 0..z.len() {
        let mut entry = z.by_index(i).map_err(|e| e.to_string())?;
        let name = entry.name().to_string();
        let target = if name.ends_with("/bin/ffmpeg.exe") {
            dir.join("ffmpeg.exe")
        } else if name.ends_with("/LICENSE") && name.matches('/').count() == 1 {
            dir.join("LICENSE.txt")
        } else {
            continue;
        };
        let tmp = target.with_extension("part");
        let mut out = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| format!("解压失败：{e}"))?;
        drop(out);
        std::fs::rename(&tmp, &target).map_err(|e| e.to_string())?;
        got_exe |= target.ends_with("ffmpeg.exe");
    }
    if !got_exe {
        return Err("压缩包中未找到 ffmpeg.exe".into());
    }
    std::fs::write(dir.join("SOURCE.txt"), format!("ffmpeg {VERSION} essentials build by gyan.dev\n{URL}\nsha256 {SHA256}\nSource: https://github.com/FFmpeg/FFmpeg\nLicense: GPL-3.0 (see LICENSE.txt)\n"))
        .map_err(|e| e.to_string())?;
    Ok(())
}
