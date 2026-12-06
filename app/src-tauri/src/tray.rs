//! 托盘：图标和提示跟着录制状态变，菜单里能暂停、继续、停止，打开主窗口，退出。

use lapsit_core::activity::RecState;
use lapsit_core::protocol::{Request, Status};
use std::sync::Mutex;
use tauri::image::Image;
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

const ICON_IDLE: &[u8] = include_bytes!("../icons/tray.png");
const ICON_REC: &[u8] = include_bytes!("../icons/tray-rec.png");

pub struct Tray {
    icon: TrayIcon,
    status: MenuItem<tauri::Wry>,
    toggle: MenuItem<tauri::Wry>,
    stop: MenuItem<tauri::Wry>,
    last: Mutex<Option<(RecState, Option<String>)>>,
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

pub fn setup(app: &AppHandle) -> tauri::Result<()> {
    let status = MenuItem::with_id(app, "status", "录制服务未运行", false, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", "暂停", false, None::<&str>)?;
    let stop = MenuItem::with_id(app, "stop", "停止录制", false, None::<&str>)?;
    let open = MenuItem::with_id(app, "open", "打开 Lapsit", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "退出 Lapsit", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&status, &sep, &toggle, &stop, &sep2, &open, &quit])?;
    let icon = TrayIconBuilder::with_id("lapsit")
        .icon(Image::from_bytes(ICON_IDLE)?)
        .tooltip("Lapsit")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id.as_ref() {
            "open" => show_main(app),
            "quit" => app.exit(0),
            "toggle" | "stop" => {
                let paused = app
                    .try_state::<crate::recorder::RecorderState>()
                    .and_then(|s| {
                        s.last.lock().ok().and_then(|l| {
                            l.as_ref().map(|s| matches!(s.state, RecState::Paused(_)))
                        })
                    })
                    .unwrap_or(false);
                let req = match e.id.as_ref() {
                    "stop" => Request::Stop,
                    _ if paused => Request::Resume,
                    _ => Request::Pause,
                };
                std::thread::spawn(move || {
                    let _ = crate::recorder::call(&req);
                });
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                show_main(tray.app_handle());
            }
        })
        .build(app)?;
    app.manage(Tray {
        icon,
        status,
        toggle,
        stop,
        last: Mutex::new(None),
    });
    Ok(())
}

/// 录制状态变了：换图标、提示和菜单
pub fn update(app: &AppHandle, s: Option<&Status>) {
    let Some(t) = app.try_state::<Tray>() else {
        return;
    };
    let key = s.map(|s| (s.state, s.artwork.as_ref().map(|a| a.name.clone())));
    {
        let mut last = t.last.lock().expect("锁");
        if *last == key && key.is_some() {
            return;
        }
        *last = key;
    }
    let name = s
        .and_then(|s| s.artwork.as_ref().map(|a| a.name.clone()))
        .unwrap_or_default();
    let (line, tip, rec) = match s.map(|s| s.state) {
        None => (
            "录制服务未运行".to_string(),
            "Lapsit · 录制服务未运行".to_string(),
            false,
        ),
        Some(RecState::Idle) => ("待机".to_string(), "Lapsit · 待机".to_string(), false),
        Some(RecState::Recording) => (
            format!("录制中 · {name}"),
            format!("Lapsit · 录制中\n{name}"),
            true,
        ),
        Some(RecState::Paused(r)) => {
            let why = lapsit_recorder::artikit::pause_label(r);
            (
                format!("已暂停（{why}）· {name}"),
                format!("Lapsit · 已暂停（{why}）\n{name}"),
                false,
            )
        }
    };
    let active = matches!(
        s.map(|s| s.state),
        Some(RecState::Recording | RecState::Paused(_))
    );
    let paused = matches!(s.map(|s| s.state), Some(RecState::Paused(_)));
    let _ = t.status.set_text(line);
    let _ = t.toggle.set_text(if paused { "继续" } else { "暂停" });
    let _ = t.toggle.set_enabled(active);
    let _ = t.stop.set_enabled(active);
    let _ = t.icon.set_tooltip(Some(tip));
    if let Ok(img) = Image::from_bytes(if rec { ICON_REC } else { ICON_IDLE }) {
        let _ = t.icon.set_icon(Some(img));
    }
}
