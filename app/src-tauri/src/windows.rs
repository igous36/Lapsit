//! 窗口：主窗口是窄条（状态和作品列表，见 tauri.conf.json）；作品详情、设置、画布区域框选各开一个窗口，
//! 像 QQ 点开聊天一样。已经开着就拿到前面来。
//!
//! 前端按窗口的 label 决定显示哪个界面（src/windows.ts）：
//! `settings`、`art-<作品 id>`、`crop-<进程名的十六进制>`（label 只能用字母数字和 -/:_，进程名里有点号）。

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

/// 打开（或拿到前面）一个窗口。`section`：已经开着的设置窗口要滚到的分区（新开的窗口自己从 localStorage 读，见 src/windows.ts）
// async：Windows 上在同步命令里建窗口会卡死（WebView2 要在另一个线程建）
#[tauri::command]
pub async fn open_window(
    app: AppHandle,
    kind: String,
    arg: Option<String>,
    section: Option<String>,
) -> Result<(), String> {
    let s = spec(&kind, arg.as_deref().unwrap_or(""))?;
    // 查有没有和新建要一起做：建一个 WebView2 窗口要近一秒，这期间再点一次会两边都看到“还没有”，各建一个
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

/// 主窗口置顶（窄条窗口边画边看录制状态）。记在 app.json，下次启动照旧
#[tauri::command]
pub fn set_always_on_top(app: AppHandle, on: bool) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("main") {
        w.set_always_on_top(on).map_err(|e| e.to_string())?;
    }
    let mut p = crate::prefs::load();
    p.always_on_top = on;
    crate::prefs::save(&p)
}

/// 记下当前是深色还是浅色：新窗口和下次启动的主窗口用对应的底色，避免先闪一下浅灰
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

/// 启动时：按上次的设置置顶、换底色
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
