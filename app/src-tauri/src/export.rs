//! 导出：算计划给界面预估，在后台线程里跑 ffmpeg，进度用事件推给界面，可以取消。
//! 同一时间只导一个（ffmpeg 很占内存，画师一般开着绘画软件）。

use crate::{ffmpeg_setup, paths};
use lapsit_core::ffmpeg::{self, Encoder, FfmpegError};
use lapsit_core::plan::{plan, ExportOptions, RenderPlan};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Emitter, Manager};

#[derive(Default)]
pub struct ExportState {
    cancel: Mutex<Option<Arc<AtomicBool>>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Mp4,
    Gif,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EncoderChoice {
    /// 显卡优先，失败退回 x264
    Auto,
    /// 只用 x264
    Software,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportRequest {
    pub artwork_id: String,
    pub format: Format,
    pub options: ExportOptions,
    #[serde(default = "auto")]
    pub encoder: EncoderChoice,
}

fn auto() -> EncoderChoice {
    EncoderChoice::Auto
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    /// 作品一共多少帧
    total: usize,
    /// 用上的帧数
    used: usize,
    width: u32,
    height: u32,
    secs: f64,
}

fn make_plan(req: &ExportRequest) -> Result<(RenderPlan, usize), String> {
    let store = paths::open_store()?.ok_or("帧仓库为空")?;
    let frames = store.frames(&req.artwork_id).map_err(|e| e.to_string())?;
    let mut opts = req.options.clone();
    if req.format == Format::Gif {
        // GIF 帧率高了文件很大，播放器也跟不上
        opts.fps = opts.fps.min(15);
    }
    let p = plan(&frames, &opts).map_err(|e| e.to_string())?;
    Ok((p, frames.len()))
}

#[tauri::command]
pub async fn export_estimate(req: ExportRequest) -> Result<Estimate, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let (p, total) = make_plan(&req)?;
        Ok(Estimate {
            total,
            used: p.frames.len(),
            width: p.out_width,
            height: p.out_height,
            secs: p.total_secs,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 导出的默认文件夹：设置里指定的，没指定就是“视频\Lapsit”
pub fn export_dir(app: &AppHandle) -> PathBuf {
    match crate::prefs::load()
        .export_dir
        .filter(|d| Path::new(d).is_absolute())
    {
        Some(d) => PathBuf::from(d),
        None => default_export_dir(app),
    }
}

fn default_export_dir(app: &AppHandle) -> PathBuf {
    app.path()
        .video_dir()
        .or_else(|_| app.path().download_dir())
        .unwrap_or_else(|_| std::env::temp_dir())
        .join("Lapsit")
}

/// 设置页显示用：当前的导出文件夹，以及是不是自己指定的
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportDir {
    path: String,
    custom: bool,
}

#[tauri::command]
pub fn export_dir_get(app: AppHandle) -> ExportDir {
    let custom = crate::prefs::load()
        .export_dir
        .is_some_and(|d| Path::new(&d).is_absolute());
    ExportDir {
        path: export_dir(&app).display().to_string(),
        custom,
    }
}

/// 默认的输出位置：“<导出文件夹>\<作品名>-<日期>.mp4”，重名自动加序号
#[tauri::command]
pub fn export_default_path(app: AppHandle, name: String, format: Format) -> String {
    let dir = export_dir(&app);
    let stem: String = name
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(&name)
        .chars()
        .map(|c| {
            if "\\/:*?\"<>|".contains(c) || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let stem = if stem.trim().is_empty() {
        "lapsit".to_string()
    } else {
        stem.trim().to_string()
    };
    let ext = match format {
        Format::Mp4 => "mp4",
        Format::Gif => "gif",
    };
    let date = lapsit_core::store::format_utc_compact(lapsit_core::now_ms());
    let date = &date[..8];
    let mut path = dir.join(format!("{stem}-{date}.{ext}"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{stem}-{date}-{n}.{ext}"));
        n += 1;
    }
    path.to_string_lossy().into_owned()
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    progress: f32,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Done {
    path: String,
    encoder: String,
    bytes: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Failed {
    message: String,
    cancelled: bool,
}

#[tauri::command]
pub fn export_start(
    app: AppHandle,
    state: tauri::State<'_, ExportState>,
    req: ExportRequest,
    out: String,
) -> Result<(), String> {
    let mut slot = state.cancel.lock().expect("锁");
    if slot.is_some() {
        return Err("已有导出任务正在进行".into());
    }
    let ff = ffmpeg_setup::current().ok_or("未找到 ffmpeg，请在设置中下载或指定")?;
    let out = PathBuf::from(out);
    if let Some(dir) = out.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("无法创建输出文件夹：{e}"))?;
    }
    let cancel = Arc::new(AtomicBool::new(false));
    *slot = Some(cancel.clone());
    drop(slot);
    std::thread::Builder::new()
        .name("lapsit-export".into())
        .spawn(move || {
            let result = make_plan(&req).and_then(|(p, _)| {
                let encoders: Vec<Encoder> = match (req.format, req.encoder) {
                    (Format::Gif, _) => vec![Encoder::Gif],
                    (Format::Mp4, EncoderChoice::Software) => vec![Encoder::X264],
                    (Format::Mp4, EncoderChoice::Auto) => ffmpeg::VIDEO_PREFERENCE.to_vec(),
                };
                let mut last = -1.0f32;
                ffmpeg::export_cancellable(&ff, &p, &out, &encoders, &cancel, |v| {
                    // 进度变了 0.5% 以上才推，界面不用每行都重画
                    if v - last >= 0.005 || v >= 1.0 {
                        last = v;
                        let _ = app.emit("export-progress", Progress { progress: v });
                    }
                })
                .map_err(|e| match e {
                    FfmpegError::Cancelled => "cancelled".to_string(),
                    e => e.to_string(),
                })
            });
            match result {
                Ok(enc) => {
                    let bytes = std::fs::metadata(&out).map(|m| m.len()).unwrap_or(0);
                    let _ = app.emit(
                        "export-done",
                        Done {
                            path: out.to_string_lossy().into_owned(),
                            encoder: enc.ffmpeg_name().into(),
                            bytes,
                        },
                    );
                }
                Err(message) => {
                    let cancelled = message == "cancelled";
                    let _ = app.emit("export-failed", Failed { message, cancelled });
                }
            }
            if let Some(st) = app.try_state::<ExportState>() {
                *st.cancel.lock().expect("锁") = None;
            }
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 取消正在进行的导出（没有就什么都不做）
pub fn cancel(state: &ExportState) {
    if let Some(c) = state.cancel.lock().expect("锁").as_ref() {
        c.store(true, Ordering::Relaxed);
    }
}

#[tauri::command]
pub fn export_cancel(state: tauri::State<'_, ExportState>) {
    cancel(&state);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_from_ui_json() {
        // 界面发来的格式（见 src/api.ts 的 ExportRequest）
        let r: ExportRequest = serde_json::from_str(
            r##"{"artworkId":"abc","format":"gif","encoder":"software","options":{"target_secs":20,"aspect":"9:16","fill":{"color":"#ffffff"},"range":[1,2],"long_edge":720,"prefer_canvas":false}}"##,
        )
        .unwrap();
        assert_eq!(r.format, Format::Gif);
        assert_eq!(r.encoder, EncoderChoice::Software);
        assert_eq!(r.options.long_edge, Some(720));
        assert_eq!(r.options.range, Some((1, 2)));
        assert_eq!(r.options.fps, 30, "没给的用默认值");
        let r: ExportRequest =
            serde_json::from_str(r#"{"artworkId":"abc","format":"mp4","options":{"aspect":"Original","fill":"blur","target_secs":null,"speed":120}}"#)
                .unwrap();
        assert_eq!(r.options.target_secs, None);
        assert_eq!(r.encoder, EncoderChoice::Auto);
    }
}
