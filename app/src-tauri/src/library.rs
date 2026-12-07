//! 作品库：列作品、看一张作品的全部帧和会话、重命名、合并、删除。
//!
//! 读仓库用只读方式（不拿锁），录制服务在写也能读。改动（重命名、合并、删除）不经过录制服务，
//! 所以正在录的那张作品不让改（见 recorder::ensure_not_recording）。

use crate::{assets, paths, recorder};
use lapsit_core::store::{ArtworkMeta, SessionMeta, Store, StoredFrame};
use serde::Serialize;
use std::path::Path;
use tauri::AppHandle;

/// 画布帧（PS 插件读的）。作品里有画布帧时，封面和导出默认只用它们
pub fn is_canvas(source: &str) -> bool {
    source != "window"
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtworkSummary {
    pub id: String,
    pub name: String,
    pub app: String,
    pub created_ms: u64,
    pub last_ms: u64,
    pub sessions: usize,
    pub frames: usize,
    pub active_ms: u64,
    pub bytes: u64,
    /// 封面：最后一帧的缩略图
    pub cover: Option<String>,
    pub width: u32,
    pub height: u32,
    pub has_canvas: bool,
    pub has_window: bool,
}

fn summarize(store: &Store, a: &ArtworkMeta) -> Result<ArtworkSummary, String> {
    let sessions = store.sessions(&a.id).map_err(|e| e.to_string())?;
    let frames = store.frames(&a.id).map_err(|e| e.to_string())?;
    let has_canvas = frames.iter().any(|f| is_canvas(&f.source));
    let has_window = frames.iter().any(|f| !is_canvas(&f.source));
    let cover: Option<&StoredFrame> = frames
        .iter()
        .rev()
        .find(|f| !has_canvas || is_canvas(&f.source));
    let last_ms = sessions
        .iter()
        .map(|s| s.ended_ms.unwrap_or(s.started_ms))
        .max()
        .unwrap_or(a.created_ms);
    Ok(ArtworkSummary {
        id: a.id.clone(),
        name: a.name.clone(),
        app: a.app.clone(),
        created_ms: a.created_ms,
        last_ms: last_ms.max(frames.last().map(|f| f.t_ms).unwrap_or(0)),
        sessions: sessions.len(),
        frames: frames.len(),
        active_ms: frames
            .last()
            .map(|f| f.active_ms)
            .unwrap_or(0)
            .max(sessions.iter().map(|s| s.active_ms).sum()),
        bytes: store.usage_bytes(&a.id).unwrap_or(0),
        cover: cover.map(|f| f.thumb_path.to_string_lossy().into_owned()),
        width: cover.map(|f| f.width).unwrap_or(0),
        height: cover.map(|f| f.height).unwrap_or(0),
        has_canvas,
        has_window,
    })
}

#[tauri::command]
pub async fn library_list(app: AppHandle) -> Result<Vec<ArtworkSummary>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(store) = paths::open_store()? else {
            return Ok(Vec::new());
        };
        assets::allow_store(&app, store.root());
        let mut out = Vec::new();
        for a in store.artworks().map_err(|e| e.to_string())? {
            // 某张作品读坏了不影响其他作品
            match summarize(&store, &a) {
                Ok(s) => out.push(s),
                Err(e) => eprintln!("[lapsit] 读作品 {} 失败：{e}", a.id),
            }
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.last_ms));
        Ok(out)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 一帧，字段名缩短（一张作品可能有上万帧）
#[derive(Serialize)]
pub struct FrameRow {
    /// 会话序号（sessions 数组里的下标）
    s: usize,
    /// 帧号
    q: u64,
    /// 时间（Unix 毫秒）
    t: u64,
    /// 作品累计活跃时长
    a: u64,
    w: u32,
    h: u32,
    /// 视图跳动（缩放、平移）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    j: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionRow {
    #[serde(flatten)]
    meta: SessionMeta,
    /// 会话目录，界面拼帧路径用：`<dir>/thumbs/000001.jpg`
    dir: String,
    canvas: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArtworkDetail {
    summary: ArtworkSummary,
    sessions: Vec<SessionRow>,
    frames: Vec<FrameRow>,
    sep: &'static str,
}

#[tauri::command]
pub async fn artwork_detail(app: AppHandle, id: String) -> Result<ArtworkDetail, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let store = paths::open_store()?.ok_or("帧仓库为空")?;
        assets::allow_store(&app, store.root());
        let meta = store.artwork(&id).map_err(|e| e.to_string())?;
        let summary = summarize(&store, &meta)?;
        let sessions = store.sessions(&id).map_err(|e| e.to_string())?;
        let frames = store.frames(&id).map_err(|e| e.to_string())?;
        let root = store.root().join("artworks").join(&id).join("sessions");
        let rows = frames
            .iter()
            .map(|f| FrameRow {
                s: sessions
                    .iter()
                    .position(|s| s.id == f.session_id)
                    .unwrap_or(0),
                q: f.seq,
                t: f.t_ms,
                a: f.active_ms,
                w: f.width,
                h: f.height,
                j: f.view_jump,
            })
            .collect();
        let sessions = sessions
            .into_iter()
            .map(|s| SessionRow {
                dir: root.join(&s.id).to_string_lossy().into_owned(),
                canvas: is_canvas(&s.source),
                meta: s,
            })
            .collect();
        Ok(ArtworkDetail {
            summary,
            sessions,
            frames: rows,
            sep: std::path::MAIN_SEPARATOR_STR,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn writable_store() -> Result<Store, String> {
    paths::open_store()?.ok_or_else(|| "帧仓库为空".to_string())
}

#[tauri::command]
pub fn artwork_rename(id: String, name: String) -> Result<String, String> {
    let store = writable_store()?;
    let name = store
        .rename_artwork(&id, &name)
        .map(|m| m.name)
        .map_err(|e| e.to_string())?;
    crate::artikit::refresh_feed();
    Ok(name)
}

#[tauri::command]
pub async fn artwork_delete(app: AppHandle, id: String) -> Result<(), String> {
    recorder::ensure_not_recording(&app, &id)?;
    tauri::async_runtime::spawn_blocking(move || {
        writable_store()?
            .delete_artwork(&id)
            .map_err(|e| e.to_string())
            .inspect(|_| crate::artikit::refresh_feed())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn artwork_merge(app: AppHandle, src: String, dst: String) -> Result<usize, String> {
    recorder::ensure_not_recording(&app, &src)?;
    tauri::async_runtime::spawn_blocking(move || {
        writable_store()?
            .merge_artworks(&src, &dst)
            .map_err(|e| e.to_string())
            .inspect(|_| crate::artikit::refresh_feed())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn session_delete(artwork_id: String, session_id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        writable_store()?
            .delete_session(&artwork_id, &session_id)
            .map_err(|e| e.to_string())
            .inspect(|_| crate::artikit::refresh_feed())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CropPreview {
    path: String,
    width: u32,
    height: u32,
    artwork: String,
}

/// 画布区域框选用的底图：这个软件最近一次窗口录制的最后一帧（整窗、不裁剪时才是完整窗口）
#[tauri::command]
pub async fn binding_preview(
    app: AppHandle,
    process: String,
) -> Result<Option<CropPreview>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let Some(store) = paths::open_store()? else {
            return Ok(None);
        };
        let mut best: Option<(StoredFrame, String)> = None;
        for a in store.artworks().map_err(|e| e.to_string())? {
            if !a.app.eq_ignore_ascii_case(&process) {
                continue;
            }
            let frames = store.frames(&a.id).map_err(|e| e.to_string())?;
            if let Some(f) = frames.into_iter().rev().find(|f| !is_canvas(&f.source)) {
                if best.as_ref().is_none_or(|(b, _)| f.t_ms > b.t_ms) {
                    best = Some((f, a.name.clone()));
                }
            }
        }
        Ok(best.map(|(f, name)| {
            assets::allow_file(&app, &f.path);
            CropPreview {
                path: f.path.to_string_lossy().into_owned(),
                width: f.width,
                height: f.height,
                artwork: name,
            }
        }))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 总占用（设置页显示）
#[tauri::command]
pub async fn store_usage() -> Result<u64, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let Some(store) = paths::open_store()? else {
            return Ok(0);
        };
        Ok(dir_size(&store.root().join("artworks")))
    })
    .await
    .map_err(|e| e.to_string())?
}

pub fn dir_size(p: &Path) -> u64 {
    let Ok(rd) = std::fs::read_dir(p) else {
        return 0;
    };
    rd.flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => dir_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}
