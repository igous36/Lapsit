//! 设置页：录制服务的 config.json、帧仓库搬家、开机启动录制服务、Photoshop 插件安装、打开文件夹。

use crate::{assets, library, paths, recorder};
use lapsit_recorder::config::Config;
use serde::Serialize;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_opener::OpenerExt;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConfigView {
    config: Config,
    data_dir: String,
    store_dir: String,
    default_store_dir: String,
    log_path: String,
}

#[tauri::command]
pub fn config_get(app: AppHandle) -> Result<ConfigView, String> {
    let config = paths::load_config()?;
    let store = paths::store_dir(&config);
    assets::allow_store(&app, &store);
    Ok(ConfigView {
        store_dir: store.to_string_lossy().into_owned(),
        default_store_dir: paths::data_dir().join("store").to_string_lossy().into_owned(),
        data_dir: paths::data_dir().to_string_lossy().into_owned(),
        log_path: paths::data_dir().join("recorder.log").to_string_lossy().into_owned(),
        config,
    })
}

fn validate(cfg: &Config) -> Result<(), String> {
    for (i, b) in cfg.bindings.iter().enumerate() {
        if b.name.trim().is_empty() || b.process.trim().is_empty() {
            return Err("绑定的软件要有名称和进程名".into());
        }
        if cfg.bindings[..i].iter().any(|o| o.process.eq_ignore_ascii_case(&b.process)) {
            return Err(format!("{} 绑定了两次", b.process));
        }
        if let Some(c) = b.crop {
            let ok = |v: f32| (0.0..=1.0).contains(&v);
            if !(ok(c.x) && ok(c.y) && c.width > 0.01 && c.height > 0.01 && c.x + c.width <= 1.001 && c.y + c.height <= 1.001) {
                return Err(format!("{} 的画布区域超出了窗口", b.name));
            }
        }
    }
    if !(50..=100).contains(&cfg.jpeg_quality) {
        return Err("画质要在 50–100 之间".into());
    }
    if cfg.gate.min_interval_ms < 250 {
        return Err("存帧间隔至少 0.25 秒".into());
    }
    Ok(())
}

/// 保存设置。帧仓库位置不在这里改（要搬数据，见 store_move）。返回录制服务是否在运行（在运行就要重启才生效）
#[tauri::command]
pub fn config_set(config: Config) -> Result<bool, String> {
    validate(&config)?;
    let old = paths::load_config()?;
    let mut cfg = config;
    cfg.store_dir = old.store_dir;
    let bytes = serde_json::to_vec_pretty(&cfg).map_err(|e| e.to_string())?;
    paths::write_atomic(&paths::config_path(), &bytes).map_err(|e| format!("保存设置失败：{e}"))?;
    Ok(recorder::is_running())
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct MoveProgress {
    done: u64,
    total: u64,
}

fn copy_tree(from: &Path, to: &Path, done: &mut u64, tick: &mut dyn FnMut(u64)) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for e in std::fs::read_dir(from)? {
        let e = e?;
        let target = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_tree(&e.path(), &target, done, tick)?;
        } else {
            *done += std::fs::copy(e.path(), &target)?;
            tick(*done);
        }
    }
    Ok(())
}

fn is_empty_dir(p: &Path) -> bool {
    std::fs::read_dir(p).map(|mut r| r.next().is_none()).unwrap_or(true)
}

/// 帧仓库换位置。`move_existing`：把已有作品一起搬过去（同一个盘直接改名，跨盘先复制再删）。
/// 搬的时候录制服务要停着，搬完再按原样启动。
#[tauri::command]
pub async fn store_move(app: AppHandle, new_dir: String, move_existing: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let new_dir = PathBuf::from(new_dir.trim());
        if !new_dir.is_absolute() {
            return Err("请选一个完整的文件夹路径".to_string());
        }
        let mut cfg = paths::load_config()?;
        let old_dir = paths::store_dir(&cfg);
        if new_dir == old_dir {
            return Ok(());
        }
        if new_dir.starts_with(&old_dir) || old_dir.starts_with(&new_dir) && move_existing {
            return Err("新位置不能在原来的帧仓库里面，也不能是它的上级".into());
        }
        if let Some(s) = recorder::status() {
            if s.state != lapsit_core::activity::RecState::Idle {
                return Err("正在录制，请先停止录制再搬帧仓库".into());
            }
        }
        let was_running = recorder::is_running();
        recorder::shutdown_and_wait()?;
        let result = (|| -> Result<(), String> {
            if move_existing && old_dir.join("artworks").is_dir() {
                if new_dir.join("artworks").exists() && !is_empty_dir(&new_dir.join("artworks")) {
                    return Err("新位置里已经有作品了，请选一个空文件夹".into());
                }
                if new_dir.exists() && is_empty_dir(&new_dir) {
                    let _ = std::fs::remove_dir(&new_dir);
                }
                if let Some(parent) = new_dir.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                }
                // 同一个盘：直接改名，瞬间完成
                if std::fs::rename(&old_dir, &new_dir).is_err() {
                    let total = library::dir_size(&old_dir);
                    let mut done = 0;
                    let mut last = 0;
                    let mut tick = |d: u64| {
                        if d - last > 8 * 1024 * 1024 {
                            last = d;
                            let _ = app.emit("store-move-progress", MoveProgress { done: d, total });
                        }
                    };
                    copy_tree(&old_dir, &new_dir, &mut done, &mut tick).map_err(|e| {
                        format!("复制失败（原来的帧仓库没动）：{e}")
                    })?;
                    let _ = app.emit("store-move-progress", MoveProgress { done: total, total });
                    if let Err(e) = std::fs::remove_dir_all(&old_dir) {
                        eprintln!("[lapsit] 删旧帧仓库失败：{e}");
                    }
                }
            } else {
                std::fs::create_dir_all(&new_dir).map_err(|e| format!("建不了 {}：{e}", new_dir.display()))?;
            }
            let default = paths::data_dir().join("store");
            cfg.store_dir = if new_dir == default { None } else { Some(new_dir.clone()) };
            let bytes = serde_json::to_vec_pretty(&cfg).map_err(|e| e.to_string())?;
            paths::write_atomic(&paths::config_path(), &bytes).map_err(|e| format!("保存设置失败：{e}"))?;
            assets::allow_store(&app, &new_dir);
            Ok(())
        })();
        if was_running {
            let _ = recorder::launch();
        }
        result
    })
    .await
    .map_err(|e| e.to_string())?
}

// ───────────── 开机启动录制服务 ─────────────
// 录 SAI、CSP 这些没有插件的软件时，没人去拉起录制服务，所以要开机启动并常驻。
// 写在 HKCU\...\Run（当前用户，不用管理员），值名 LapsitRecorder。

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "LapsitRecorder";

fn reg(args: &[&str]) -> std::io::Result<std::process::Output> {
    let mut c = std::process::Command::new("reg");
    c.args(args).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c.output()
}

#[tauri::command]
pub fn autostart_get() -> bool {
    cfg!(windows) && reg(&["query", RUN_KEY, "/v", RUN_VALUE]).is_ok_and(|o| o.status.success())
}

/// 打开时录制服务改成常驻（`exit_after_idle_secs = 0`），关掉时恢复成软件都关掉 2 分钟后退出
#[tauri::command]
pub fn autostart_set(on: bool) -> Result<(), String> {
    if !cfg!(windows) {
        return Err("只支持 Windows".into());
    }
    if on {
        let exe = paths::recorder_exe().ok_or("找不到 lapsit-recorder.exe")?;
        let value = format!("\"{}\"", exe.display());
        let o = reg(&["add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &value, "/f"]).map_err(|e| e.to_string())?;
        if !o.status.success() {
            return Err(format!("写注册表失败：{}", String::from_utf8_lossy(&o.stderr).trim()));
        }
    } else {
        let _ = reg(&["delete", RUN_KEY, "/v", RUN_VALUE, "/f"]);
    }
    let mut cfg = paths::load_config()?;
    cfg.exit_after_idle_secs = if on { 0 } else { 120 };
    let bytes = serde_json::to_vec_pretty(&cfg).map_err(|e| e.to_string())?;
    paths::write_atomic(&paths::config_path(), &bytes).map_err(|e| e.to_string())
}

// ───────────── Photoshop 插件 ─────────────

fn plugin_source(app: &AppHandle) -> Option<PathBuf> {
    if let Ok(dir) = app.path().resource_dir() {
        let p = dir.join("ps-plugin");
        if p.join("manifest.json").is_file() {
            return Some(p);
        }
    }
    // 开发时用仓库里的
    let exe = std::env::current_exe().ok()?;
    exe.ancestors().map(|a| a.join("ps-plugin")).find(|p| p.join("manifest.json").is_file() && p.join("install-sideload.ps1").is_file())
}

fn manifest(dir: &Path) -> Option<(String, String)> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).ok()?).ok()?;
    Some((v["id"].as_str()?.to_string(), v["version"].as_str()?.to_string()))
}

fn external_dir() -> Option<PathBuf> {
    std::env::var_os("CommonProgramFiles").map(|p| PathBuf::from(p).join("Adobe").join("UXP").join("Plugins").join("External"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginStatus {
    available: bool,
    /// none / current / outdated
    installed: &'static str,
    version: Option<String>,
    installed_version: Option<String>,
}

#[tauri::command]
pub fn ps_plugin_status(app: AppHandle) -> PluginStatus {
    let src = plugin_source(&app).and_then(|d| manifest(&d));
    let mut st = PluginStatus { available: src.is_some() && cfg!(windows), installed: "none", version: src.as_ref().map(|s| s.1.clone()), installed_version: None };
    let (Some((id, ver)), Some(ext)) = (src, external_dir()) else { return st };
    if let Ok(rd) = std::fs::read_dir(&ext) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if let Some(v) = name.strip_prefix(&format!("{id}_")) {
                if e.path().join("manifest.json").is_file() {
                    if st.installed != "current" {
                        st.installed = if v == ver { "current" } else { "outdated" };
                    }
                    st.installed_version = Some(v.to_string());
                }
            }
        }
    }
    st
}

/// 以管理员身份运行插件目录里的 install-sideload.ps1（会弹 UAC），装完重启 PS 生效
#[tauri::command]
pub async fn ps_plugin_install(app: AppHandle) -> Result<(), String> {
    let dir = plugin_source(&app).ok_or("安装包里没有 PS 插件")?;
    let recorder = paths::recorder_exe().ok_or("找不到 lapsit-recorder.exe")?;
    tauri::async_runtime::spawn_blocking(move || {
        // 路径经环境变量传进去，不用处理引号转义（Windows 路径里不会有双引号）
        let script = "$a = '-NoProfile -ExecutionPolicy Bypass -File \"' + $env:LAPSIT_PS_SCRIPT + '\" -Recorder \"' + $env:LAPSIT_PS_RECORDER + '\"'; \
                      try { $p = Start-Process powershell -Verb RunAs -Wait -PassThru -WindowStyle Hidden -ArgumentList $a; exit $p.ExitCode } catch { exit 1223 }";
        let mut c = std::process::Command::new("powershell");
        c.args(["-NoProfile", "-NonInteractive", "-Command", script])
            .env("LAPSIT_PS_SCRIPT", dir.join("install-sideload.ps1"))
            .env("LAPSIT_PS_RECORDER", &recorder)
            .stdin(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        let out = c.output().map_err(|e| format!("启动 PowerShell 失败：{e}"))?;
        match out.status.code() {
            Some(0) => Ok(()),
            Some(1223) => Err("已取消（需要管理员权限）".to_string()),
            code => Err(format!("安装没有完成（退出码 {code:?}）")),
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

// ───────────── 打开文件、文件夹 ─────────────

/// 打开数据目录、日志、帧仓库
#[tauri::command]
pub fn open_location(app: AppHandle, what: String) -> Result<(), String> {
    let cfg = paths::load_config()?;
    let p = match what.as_str() {
        "data" => paths::data_dir(),
        "store" => paths::store_dir(&cfg),
        "log" => paths::data_dir().join("recorder.log"),
        "ffmpeg" => paths::ffmpeg_dir(),
        _ => return Err("未知位置".into()),
    };
    if !p.exists() {
        return Err(format!("{} 还不存在", p.display()));
    }
    app.opener().open_path(p.to_string_lossy(), None::<&str>).map_err(|e| e.to_string())
}

/// 在资源管理器里选中
#[tauri::command]
pub fn reveal(app: AppHandle, path: String) -> Result<(), String> {
    app.opener().reveal_item_in_dir(&path).map_err(|e| e.to_string())
}

/// 用默认播放器打开导出的视频（只允许视频和 GIF）
#[tauri::command]
pub fn open_media(app: AppHandle, path: String) -> Result<(), String> {
    let ok = Path::new(&path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["mp4", "gif"].contains(&e.to_ascii_lowercase().as_str()));
    if !ok {
        return Err("只能打开导出的视频".into());
    }
    app.opener().open_path(path, None::<&str>).map_err(|e| e.to_string())
}
