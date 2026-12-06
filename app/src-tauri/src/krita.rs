//! Krita 插件的安装：把 krita-plugin 里的 Python 插件复制到 Krita 的插件目录，并在 Krita 的设置里启用。
//!
//! Windows 上 Krita 的插件目录是 `%APPDATA%\krita\pykrita`，设置文件是 `%LOCALAPPDATA%\kritarc`，
//! 启用插件就是 `[python]` 一节里的 `enable_lapsit=true`。不需要管理员权限。
//! Krita 退出时会把内存里的设置写回 kritarc，所以要在 Krita 关着的时候改，否则会被覆盖。

use crate::paths;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

const PLUGIN: &str = "lapsit";
/// 插件目录里要复制的文件（相对 krita-plugin/）。
const FILES: &[&str] = &[
    "lapsit.desktop",
    "lapsit/__init__.py",
    "lapsit/core.py",
    "lapsit/extension.py",
    "lapsit/ws.py",
    "lapsit/Manual.html",
];

fn plugin_source(app: &AppHandle) -> Option<PathBuf> {
    if let Ok(dir) = app.path().resource_dir() {
        let p = dir.join("krita-plugin");
        if p.join("lapsit.desktop").is_file() {
            return Some(p);
        }
    }
    // 开发时用仓库里的
    let exe = std::env::current_exe().ok()?;
    exe.ancestors()
        .map(|a| a.join("krita-plugin"))
        .find(|p| p.join("lapsit.desktop").is_file())
}

fn pykrita_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("krita").join("pykrita"))
}

fn kritarc() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("kritarc"))
}

/// extension.py 里的 `PLUGIN_VERSION = "0.1.0"`。
fn version_in(text: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let v = l
            .trim()
            .strip_prefix("PLUGIN_VERSION")?
            .trim()
            .strip_prefix('=')?
            .trim();
        Some(v.trim_matches(|c| c == '"' || c == '\'').to_string())
    })
}

fn version_of(dir: &Path) -> Option<String> {
    version_in(&std::fs::read_to_string(dir.join(PLUGIN).join("extension.py")).ok()?)
}

/// 本机的 Krita：常见安装位置有 krita.exe，或者用过 Krita（有设置文件、资源目录）。
fn krita_found() -> bool {
    let installed = ["ProgramFiles", "ProgramW6432", "LOCALAPPDATA"]
        .iter()
        .filter_map(std::env::var_os)
        .any(|p| {
            let p = PathBuf::from(p);
            ["Krita (x64)", "Krita", "Programs\\Krita (x64)"]
                .iter()
                .any(|d| p.join(d).join("bin").join("krita.exe").is_file())
        });
    installed
        || kritarc().is_some_and(|p| p.is_file())
        || pykrita_dir()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .is_some_and(|p| p.is_dir())
}

fn krita_running() -> bool {
    if !cfg!(windows) {
        return false;
    }
    let mut c = std::process::Command::new("tasklist");
    c.args(["/FI", "IMAGENAME eq krita.exe", "/NH", "/FO", "CSV"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c.output().is_ok_and(|o| {
        String::from_utf8_lossy(&o.stdout)
            .to_ascii_lowercase()
            .contains("\"krita.exe\"")
    })
}

/// kritarc 里这个插件是不是启用了。
fn enabled_in(rc: &str) -> bool {
    ini_get(rc, "python", &format!("enable_{PLUGIN}"))
        .is_some_and(|v| v.eq_ignore_ascii_case("true"))
}

fn ini_get(text: &str, section: &str, key: &str) -> Option<String> {
    let mut inside = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            inside = t[1..t.len() - 1].eq_ignore_ascii_case(section);
        } else if inside {
            if let Some((k, v)) = t.split_once('=') {
                if k.trim() == key {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

/// 在 INI 文本里把 `[section]` 下的 `key` 设成 `value`：有就改，没有就加，没有这一节就在末尾加一节。
/// 其余内容原样保留（Krita 的 kritarc 有几百行）。
fn ini_set(text: &str, section: &str, key: &str, value: &str) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out: Vec<String> = Vec::new();
    let mut inside = false;
    let mut found_section = false;
    let mut done = false;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            if inside && !done {
                // 上一节就是要找的那节，没有这个键：插在这一节最后一个非空行后面
                let at = out
                    .iter()
                    .rposition(|l| !l.trim().is_empty())
                    .map_or(out.len(), |i| i + 1);
                out.insert(at, format!("{key}={value}"));
                done = true;
            }
            inside = t[1..t.len() - 1].eq_ignore_ascii_case(section);
            found_section |= inside;
        } else if inside && !done {
            if let Some((k, _)) = t.split_once('=') {
                if k.trim() == key {
                    out.push(format!("{key}={value}"));
                    done = true;
                    continue;
                }
            }
        }
        out.push(line.to_string());
    }
    if !done {
        if found_section {
            let at = out
                .iter()
                .rposition(|l| !l.trim().is_empty())
                .map_or(out.len(), |i| i + 1);
            out.insert(at, format!("{key}={value}"));
        } else {
            if out.last().is_some_and(|l| !l.trim().is_empty()) {
                out.push(String::new());
            }
            out.push(format!("[{section}]"));
            out.push(format!("{key}={value}"));
        }
    }
    let mut s = out.join(nl);
    s.push_str(nl);
    s
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct KritaPluginStatus {
    available: bool,
    /// none / current / outdated
    installed: &'static str,
    version: Option<String>,
    installed_version: Option<String>,
    /// 已在 Krita 的设置里启用
    enabled: bool,
    /// 本机装了（或用过）Krita
    krita: bool,
    running: bool,
}

#[tauri::command]
pub fn krita_plugin_status(app: AppHandle) -> KritaPluginStatus {
    let version = plugin_source(&app).and_then(|d| version_of(&d));
    let installed_version = pykrita_dir()
        .filter(|d| d.join(format!("{PLUGIN}.desktop")).is_file())
        .and_then(|d| version_of(&d));
    let installed = match (&installed_version, &version) {
        (None, _) => "none",
        (Some(a), Some(b)) if a == b => "current",
        (Some(_), None) => "current",
        _ => "outdated",
    };
    KritaPluginStatus {
        available: version.is_some() && cfg!(windows),
        installed,
        version,
        installed_version,
        enabled: kritarc()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .is_some_and(|t| enabled_in(&t)),
        krita: krita_found(),
        running: krita_running(),
    }
}

/// 复制插件、写录制服务位置、在 kritarc 里启用。Krita 开着时不装（退出时会覆盖 kritarc，正在运行的插件也不会换）。
#[tauri::command]
pub async fn krita_plugin_install(app: AppHandle) -> Result<(), String> {
    let src = plugin_source(&app).ok_or("安装包未包含 Krita 插件")?;
    let dest = pykrita_dir().ok_or("未找到 %APPDATA%")?;
    let rc = kritarc().ok_or("未找到 %LOCALAPPDATA%")?;
    tauri::async_runtime::spawn_blocking(move || {
        if krita_running() {
            return Err("Krita 正在运行，请先关闭 Krita 再安装".to_string());
        }
        install(&src, &dest, &rc, paths::recorder_exe().as_deref())
    })
    .await
    .map_err(|e| e.to_string())?
}

fn install(src: &Path, dest: &Path, rc: &Path, recorder: Option<&Path>) -> Result<(), String> {
    for f in FILES {
        let to = dest.join(f);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("无法创建 {}：{e}", parent.display()))?;
        }
        std::fs::copy(src.join(f), &to).map_err(|e| format!("无法复制 {f}：{e}"))?;
    }
    // 插件第一次在 Krita 里连不上录制服务时，用这个位置把它拉起来；之后录制服务每次连上都会告诉插件
    if let Some(exe) = recorder {
        let json = serde_json::json!({ "path": exe.to_string_lossy() });
        paths::write_atomic(
            &dest.join(PLUGIN).join("recorder.json"),
            json.to_string().as_bytes(),
        )
        .map_err(|e| format!("无法写入录制服务位置：{e}"))?;
    }
    let text = std::fs::read_to_string(rc).unwrap_or_default();
    if !enabled_in(&text) {
        if let Some(parent) = rc.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if rc.is_file() {
            let _ = std::fs::copy(rc, rc.with_extension("lapsit.bak"));
        }
        let new = ini_set(&text, "python", &format!("enable_{PLUGIN}"), "true");
        paths::write_atomic(rc, new.as_bytes())
            .map_err(|e| format!("无法在 Krita 设置中启用插件：{e}"))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_from_extension_py() {
        assert_eq!(
            version_in("import os\nPLUGIN_VERSION = \"0.1.0\"\nPORT = 47811\n").as_deref(),
            Some("0.1.0")
        );
        assert_eq!(version_in("x = 1\n"), None);
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../krita-plugin");
        assert!(version_of(&repo).is_some(), "仓库里的插件要有版本号");
    }

    #[test]
    fn ini_set_keeps_everything_else() {
        let rc = "[General]\nfoo=1\n\n[python]\nenable_other=true\n\n[Theme]\nTheme=Krita dark\n";
        let out = ini_set(rc, "python", "enable_lapsit", "true");
        assert_eq!(out, "[General]\nfoo=1\n\n[python]\nenable_other=true\nenable_lapsit=true\n\n[Theme]\nTheme=Krita dark\n");
        assert!(enabled_in(&out));
        // 已有这个键（被关掉了）：改成 true，不重复
        let out = ini_set(
            "[python]\r\nenable_lapsit=false\r\n",
            "python",
            "enable_lapsit",
            "true",
        );
        assert_eq!(out, "[python]\r\nenable_lapsit=true\r\n");
        // 没有这一节 / 空文件
        assert_eq!(
            ini_set("[General]\na=1\n", "python", "enable_lapsit", "true"),
            "[General]\na=1\n\n[python]\nenable_lapsit=true\n"
        );
        assert_eq!(
            ini_set("", "python", "enable_lapsit", "true"),
            "[python]\nenable_lapsit=true\n"
        );
        // 这一节在最后
        assert_eq!(
            ini_set("[python]\nenable_x=true", "python", "enable_lapsit", "true"),
            "[python]\nenable_x=true\nenable_lapsit=true\n"
        );
        assert!(!enabled_in("[python]\nenable_lapsit=false\n"));
        assert!(!enabled_in("[other]\nenable_lapsit=true\n"));
    }

    #[test]
    fn install_copies_plugin_and_enables_it() {
        let tmp = tempfile::tempdir().unwrap();
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../krita-plugin");
        let dest = tmp.path().join("pykrita");
        let rc = tmp.path().join("kritarc");
        std::fs::write(&rc, "[General]\na=1\n").unwrap();
        let exe = tmp.path().join("lapsit-recorder.exe");
        install(&src, &dest, &rc, Some(&exe)).unwrap();
        for f in FILES {
            assert!(dest.join(f).is_file(), "{f}");
        }
        assert!(std::fs::read_to_string(dest.join("lapsit/recorder.json"))
            .unwrap()
            .contains("lapsit-recorder.exe"));
        assert!(enabled_in(&std::fs::read_to_string(&rc).unwrap()));
        assert!(tmp.path().join("kritarc.lapsit.bak").is_file());
        // 再装一次（更新）不重复写启用
        install(&src, &dest, &rc, None).unwrap();
        assert_eq!(
            std::fs::read_to_string(&rc)
                .unwrap()
                .matches("enable_lapsit")
                .count(),
            1
        );
    }
}
