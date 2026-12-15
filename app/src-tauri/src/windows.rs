// Window management

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};

static OPENING: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Spec {
    label: String,
    title: String,
    size: (f64, f64),
    min: (f64, f64),
}

fn spec(kind: &str, arg: &str) -> Result<Spec, String> {
    let ok_id = !arg.is_empty()
        && arg.len() <= 64
        && arg.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-');
    match kind {
        "settings" => Ok(Spec {
            label: "settings".into(),
            title: "Lapsit 设置".into(),
            size: (760.0, 820.0),
            min: (600.0, 520.0),
        }),
        "artwork" if ok_id => Ok(Spec {
            label: format!("art-{arg}"),
            title: "Lapsit".into(),
            size: (1080.0, 740.0),
            min: (760.0, 540.0),
        }),
        "crop" if !arg.is_empty() && arg.len() <= 260 => {
            let hex: String = arg.bytes().map(|b| format!("{b:02x}")).collect();
            Ok(Spec {
                label: format!("crop-{hex}"),
                title: "画布区域".into(),
                size: (900.0, 700.0),
                min: (600.0, 480.0),
            })
        }
        _ => Err("未知窗口".into()),
    }
}

#[tauri::command]
pub async fn open_window(
    app: AppHandle,
    kind: String,
    arg: Option<String>,
    section: Option<String>,
) -> Result<(), String> {
    let s = spec(&kind, arg.as_deref().unwrap_or(""))?;
    let _guard = OPENING.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(w) = app.get_webview_window(&s.label) {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        if let Some(sec) = section {
            let _ = w.emit("settings-section", sec);
        }
        return Ok(());
    }
    let dark = crate::prefs::load().dark_hint;
    WebviewWindowBuilder::new(&app, &s.label, WebviewUrl::App("index.html".into()))
        .title(&s.title)
        .inner_size(s.size.0, s.size.1)
        .min_inner_size(s.min.0, s.min.1)
        .decorations(false)
        .shadow(true)
        .center()
        .background_color(if dark {
            tauri::window::Color(0x1c, 0x1c, 0x1d, 0xff)
        } else {
            tauri::window::Color(0xd5, 0xd5, 0xd3, 0xff)
        })
        .build()
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn set_always_on_top(app: AppHandle, on: bool) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("main") {
        w.set_always_on_top(on).map_err(|e| e.to_string())?;
    }
    let mut p = crate::prefs::load();
    p.always_on_top = on;
    crate::prefs::save(&p)
}

#[tauri::command]
pub fn set_dark_hint(app: AppHandle, dark: bool) -> Result<(), String> {
    let color = if dark {
        tauri::window::Color(0x1c, 0x1c, 0x1d, 0xff)
    } else {
        tauri::window::Color(0xd5, 0xd5, 0xd3, 0xff)
    };
    for w in app.webview_windows().values() {
        let _ = w.set_background_color(Some(color));
    }
    let mut p = crate::prefs::load();
    if p.dark_hint == dark {
        return Ok(());
    }
    p.dark_hint = dark;
    crate::prefs::save(&p)
}

pub fn on_startup(app: &AppHandle) {
    let p = crate::prefs::load();
    if let Some(w) = app.get_webview_window("main") {
        if p.always_on_top {
            let _ = w.set_always_on_top(true);
        }
        if p.dark_hint {
            let _ = w.set_background_color(Some(tauri::window::Color(0x1c, 0x1c, 0x1d, 0xff)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_valid() {
        assert_eq!(spec("artwork", "a1b2-c3").unwrap().label, "art-a1b2-c3");
        assert!(spec("artwork", "../x").is_err());
        assert_eq!(
            spec("crop", "sai2.exe").unwrap().label,
            "crop-736169322e657865"
        );
        assert_eq!(spec("settings", "").unwrap().label, "settings");
        assert!(spec("other", "").is_err());
    }
}
