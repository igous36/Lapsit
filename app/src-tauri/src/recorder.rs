//! 和录制服务打交道：订阅它的事件推给界面，转发控制请求，需要时把它拉起来。
//!
//! 录制服务是独立的后台进程（`lapsit-recorder.exe`），Lapsit 应用关掉、崩溃都不影响录制。
//! 应用只是一个遥控器和作品库：连得上就显示状态，连不上就显示“录制服务未运行”，每 1.5 秒重试一次。

use crate::paths;
use lapsit_core::protocol::{Event, Request, Response, Status, SOCKET_NAME};
use lapsit_recorder::ipc::Client;
use serde::Serialize;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

/// 最近一次收到的状态（托盘、作品库判断“正在录这张”时用）
#[derive(Default)]
pub struct RecorderState {
    pub last: Mutex<Option<Status>>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub running: bool,
    pub status: Option<Status>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FrameSavedPayload {
    artwork_id: String,
    session_id: String,
    seq: u64,
    t_ms: u64,
    thumb: String,
}

fn publish(app: &AppHandle, status: Option<Status>) {
    let running = status.is_some();
    if let Some(st) = app.try_state::<RecorderState>() {
        *st.last.lock().expect("锁") = status.clone();
    }
    crate::tray::update(app, status.as_ref());
    let _ = app.emit("recorder", Snapshot { running, status });
}

/// 后台线程：一直订阅录制服务的事件
pub fn spawn_watcher(app: AppHandle) {
    std::thread::Builder::new()
        .name("lapsit-watch".into())
        .spawn(move || {
            // 启动时、以及每次断开时告诉界面一次“未运行”，之后安静地重试
            let mut announced = false;
            loop {
                let was_connected = watch_once(&app);
                if was_connected || !announced {
                    publish(&app, None);
                    announced = true;
                }
                std::thread::sleep(Duration::from_millis(1500));
            }
        })
        .expect("开线程");
}

/// 连上并读事件，直到断开。连上过返回 true
fn watch_once(app: &AppHandle) -> bool {
    let Ok(mut c) = Client::connect(SOCKET_NAME) else {
        return false;
    };
    let store_dir = match c.request(&Request::Subscribe) {
        Ok(Response::Status(s)) => {
            let dir = PathBuf::from(&s.store_dir);
            crate::assets::allow_store(app, &dir);
            publish(app, Some(s));
            dir
        }
        _ => return false,
    };
    while let Ok(msg) = c.read_message() {
        match msg {
            Response::Event(Event::State(s)) => publish(app, Some(s)),
            Response::Event(Event::FrameSaved {
                artwork_id,
                session_id,
                seq,
                t_ms,
            }) => {
                let thumb = store_dir
                    .join("artworks")
                    .join(&artwork_id)
                    .join("sessions")
                    .join(&session_id)
                    .join("thumbs")
                    .join(format!("{seq:06}.jpg"));
                if let Some(st) = app.try_state::<RecorderState>() {
                    if let Some(s) = st.last.lock().expect("锁").as_mut() {
                        s.frames = s.frames.max(seq);
                    }
                }
                let _ = app.emit(
                    "frame-saved",
                    FrameSavedPayload {
                        artwork_id,
                        session_id,
                        seq,
                        t_ms,
                        thumb: thumb.to_string_lossy().into_owned(),
                    },
                );
            }
            Response::Event(Event::SessionClosed { .. }) => {
                let _ = app.emit("session-closed", ());
            }
            _ => {}
        }
    }
    true
}

/// 发一个请求，等回复
pub fn call(req: &Request) -> Result<Response, String> {
    let mut c = Client::connect(SOCKET_NAME).map_err(|_| "录制服务未运行".to_string())?;
    match c.request(req).map_err(|e| format!("录制服务无响应：{e}"))? {
        Response::Error { message } => Err(message),
        r => Ok(r),
    }
}

pub fn is_running() -> bool {
    Client::connect(SOCKET_NAME).is_ok()
}

/// 当前状态（没运行返回 None）
pub fn status() -> Option<Status> {
    match call(&Request::Status) {
        Ok(Response::Status(s)) => Some(s),
        _ => None,
    }
}

/// 录制服务正在录这张作品时不能改它
pub fn ensure_not_recording(app: &AppHandle, artwork_id: &str) -> Result<(), String> {
    let busy = app
        .state::<RecorderState>()
        .last
        .lock()
        .expect("锁")
        .as_ref()
        .and_then(|s| s.artwork.as_ref().map(|a| a.id == artwork_id))
        .unwrap_or(false);
    if busy {
        return Err("该作品正在录制，请先停止录制".into());
    }
    Ok(())
}

/// 启动录制服务（独立进程，Lapsit 关掉后照常运行）
pub fn launch() -> Result<(), String> {
    if is_running() {
        return Ok(());
    }
    let exe = paths::recorder_exe().ok_or("未找到 lapsit-recorder.exe，请重新安装 Lapsit")?;
    let mut cmd = std::process::Command::new(&exe);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    cmd.spawn()
        .map_err(|e| format!("启动录制服务失败（{}）：{e}", exe.display()))?;
    // 等它把 IPC 建好
    for _ in 0..40 {
        if is_running() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("录制服务启动后无响应，详见录制日志".into())
}

/// 退出录制服务并等它真的退出
pub fn shutdown_and_wait() -> Result<(), String> {
    if !is_running() {
        return Ok(());
    }
    let _ = call(&Request::Shutdown);
    for _ in 0..50 {
        if !is_running() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Err("录制服务未能退出".into())
}

#[tauri::command]
pub fn recorder_snapshot(app: AppHandle) -> Snapshot {
    let status = status();
    if let Some(s) = &status {
        crate::assets::allow_store(&app, &PathBuf::from(&s.store_dir));
    }
    Snapshot {
        running: status.is_some(),
        status,
    }
}

/// 控制请求：`{"cmd":"pause"}` 这样的 JSON，格式见 lapsit-core 的 protocol.rs
#[tauri::command]
pub async fn recorder_call(req: Request) -> Result<Response, String> {
    if matches!(req, Request::Subscribe) {
        return Err("当前系统不支持".into());
    }
    tauri::async_runtime::spawn_blocking(move || call(&req))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn recorder_launch() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(launch)
        .await
        .map_err(|e| e.to_string())?
}

/// 改了设置以后重启录制服务，让它读到新设置
#[tauri::command]
pub async fn recorder_restart() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        shutdown_and_wait()?;
        launch()
    })
    .await
    .map_err(|e| e.to_string())?
}
