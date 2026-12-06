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
        default_store_dir: paths::data_dir()
            .join("store")
            .to_string_lossy()
            .into_owned(),
        data_dir: paths::data_dir().to_string_lossy().into_owned(),
        log_path: paths::data_dir()
            .join("recorder.log")
            .to_string_lossy()
            .into_owned(),
        config,
    })
}

fn validate(cfg: &Config) -> Result<(), String> {
    for (i, b) in cfg.bindings.iter().enumerate() {
        if b.name.trim().is_empty() || b.process.trim().is_empty() {
            return Err("请填写软件名称和进程名".into());
        }
        if cfg.bindings[..i]
            .iter()
            .any(|o| o.process.eq_ignore_ascii_case(&b.process))
        {
            return Err(format!("{} 已重复绑定", b.process));
        }
        if let Some(c) = b.crop {
            let ok = |v: f32| (0.0..=1.0).contains(&v);
            if !(ok(c.x)
                && ok(c.y)
                && c.width > 0.01
                && c.height > 0.01
                && c.x + c.width <= 1.001
                && c.y + c.height <= 1.001)
            {
                return Err(format!("{} 的画布区域超出窗口范围", b.name));
            }
        }
    }
    if !(50..=100).contains(&cfg.jpeg_quality) {
        return Err("画质须在 50–100 之间".into());
    }
    if cfg.gate.min_interval_ms < 250 {
        return Err("存帧间隔不得小于 0.25 秒".into());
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

fn copy_tree(
    from: &Path,
    to: &Path,
    done: &mut u64,
    tick: &mut dyn FnMut(u64),
) -> std::io::Result<()> {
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
    std::fs::read_dir(p)
        .map(|mut r| r.next().is_none())
        .unwrap_or(true)
}

/// 帧仓库换位置。`move_existing`：把已有作品一起搬过去（同一个盘直接改名，跨盘先复制再删）。
/// 搬的时候录制服务要停着，搬完再按原样启动。
#[tauri::command]
pub async fn store_move(
    app: AppHandle,
    new_dir: String,
    move_existing: bool,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let new_dir = PathBuf::from(new_dir.trim());
        if !new_dir.is_absolute() {
            return Err("请选择完整的文件夹路径".to_string());
        }
        let mut cfg = paths::load_config()?;
        let old_dir = paths::store_dir(&cfg);
        if new_dir == old_dir {
            return Ok(());
        }
        if new_dir.starts_with(&old_dir) || old_dir.starts_with(&new_dir) && move_existing {
            return Err("新位置不能位于原帧仓库内，也不能是其上级目录".into());
        }
        if let Some(s) = recorder::status() {
            if s.state != lapsit_core::activity::RecState::Idle {
                return Err("正在录制，请停止录制后再迁移帧仓库".into());
            }
        }
        let was_running = recorder::is_running();
        recorder::shutdown_and_wait()?;
        let result = (|| -> Result<(), String> {
            if move_existing && old_dir.join("artworks").is_dir() {
                if new_dir.join("artworks").exists() && !is_empty_dir(&new_dir.join("artworks")) {
                    return Err("目标位置已包含作品，请选择空文件夹".into());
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
                            let _ =
                                app.emit("store-move-progress", MoveProgress { done: d, total });
                        }
                    };
                    copy_tree(&old_dir, &new_dir, &mut done, &mut tick)
                        .map_err(|e| format!("复制失败（原帧仓库未改动）：{e}"))?;
                    let _ = app.emit("store-move-progress", MoveProgress { done: total, total });
                    if let Err(e) = std::fs::remove_dir_all(&old_dir) {
                        eprintln!("[lapsit] 删旧帧仓库失败：{e}");
                    }
                }
            } else {
                std::fs::create_dir_all(&new_dir)
                    .map_err(|e| format!("无法创建 {}：{e}", new_dir.display()))?;
            }
            let default = paths::data_dir().join("store");
            cfg.store_dir = if new_dir == default {
                None
            } else {
                Some(new_dir.clone())
            };
            let bytes = serde_json::to_vec_pretty(&cfg).map_err(|e| e.to_string())?;
            paths::write_atomic(&paths::config_path(), &bytes)
                .map_err(|e| format!("保存设置失败：{e}"))?;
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
        return Err("仅支持 Windows".into());
    }
    if on {
        let exe = paths::recorder_exe().ok_or("未找到 lapsit-recorder.exe")?;
        let value = format!("\"{}\"", exe.display());
        let o = reg(&[
            "add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &value, "/f",
        ])
        .map_err(|e| e.to_string())?;
        if !o.status.success() {
            return Err(format!(
                "写注册表失败：{}",
                String::from_utf8_lossy(&o.stderr).trim()
            ));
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
    exe.ancestors()
        .map(|a| a.join("ps-plugin"))
        .find(|p| p.join("manifest.json").is_file() && p.join("install-sideload.ps1").is_file())
}

fn manifest(dir: &Path) -> Option<(String, String)> {
    let v: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("manifest.json")).ok()?).ok()?;
    Some((
        v["id"].as_str()?.to_string(),
        v["version"].as_str()?.to_string(),
    ))
}

fn external_dir() -> Option<PathBuf> {
    std::env::var_os("CommonProgramFiles").map(|p| {
        PathBuf::from(p)
            .join("Adobe")
            .join("UXP")
            .join("Plugins")
            .join("External")
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginStatus {
    available: bool,
    /// none / current / outdated
    installed: &'static str,
    version: Option<String>,
    installed_version: Option<String>,
    /// 本机装的、插件支持的 Photoshop（如“Adobe Photoshop 2025”），新的在前。启动时据此提示安装插件
    photoshop: Vec<String>,
}

/// 插件要求 Photoshop 24.2（2023）及以上
const MIN_PS_YEAR: u32 = 2023;

/// 从安装目录名里挑出插件支持的 Photoshop：“Adobe Photoshop 2025” 这种按年份判断，
/// 测试版（“Adobe Photoshop (Beta)”）总是新的。去重，年份新的在前
fn supported_photoshop(dirs: impl IntoIterator<Item = PathBuf>) -> Vec<String> {
    let mut found: Vec<(u32, String)> = Vec::new();
    for d in dirs {
        let Some(name) = d
            .file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.trim().to_string())
        else {
            continue;
        };
        let Some(rest) = name.strip_prefix("Adobe Photoshop") else {
            continue;
        };
        let rest = rest.trim();
        let year = if rest.to_ascii_lowercase().contains("beta") {
            u32::MAX
        } else {
            match rest
                .split_whitespace()
                .next()
                .and_then(|y| y.parse::<u32>().ok())
            {
                Some(y) if y >= MIN_PS_YEAR => y,
                _ => continue,
            }
        };
        if !found.iter().any(|(_, n)| n.eq_ignore_ascii_case(&name)) {
            found.push((year, name));
        }
    }
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    found.into_iter().map(|(_, n)| n).collect()
}

/// 本机装的 Photoshop：注册表里各版本的 ApplicationPath，加上 Program Files\Adobe 下的安装目录（都要有 Photoshop.exe）
fn photoshop_installs() -> Vec<String> {
    if !cfg!(windows) {
        return Vec::new();
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Ok(o) = reg(&[
        "query",
        r"HKLM\SOFTWARE\Adobe\Photoshop",
        "/s",
        "/v",
        "ApplicationPath",
    ]) {
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            if let Some((_, v)) = line.split_once("REG_SZ") {
                dirs.push(PathBuf::from(v.trim().trim_end_matches(['\\', '/'])));
            }
        }
    }
    for var in ["ProgramFiles", "ProgramW6432"] {
        if let Some(pf) = std::env::var_os(var) {
            if let Ok(rd) = std::fs::read_dir(PathBuf::from(pf).join("Adobe")) {
                dirs.extend(rd.flatten().map(|e| e.path()));
            }
        }
    }
    supported_photoshop(
        dirs.into_iter()
            .filter(|d| d.join("Photoshop.exe").is_file()),
    )
}

#[tauri::command]
pub fn ps_plugin_status(app: AppHandle) -> PluginStatus {
    let src = plugin_source(&app).and_then(|d| manifest(&d));
    let mut st = PluginStatus {
        available: src.is_some() && cfg!(windows),
        installed: "none",
        version: src.as_ref().map(|s| s.1.clone()),
        installed_version: None,
        photoshop: photoshop_installs(),
    };
    let (Some((id, ver)), Some(ext)) = (src, external_dir()) else {
        return st;
    };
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

/// 以管理员身份运行插件目录里的 install-sideload.ps1（会弹 UAC），装完重启 PS 生效。
/// 失败时安装脚本把出错的步骤和原因写进 `<数据目录>/ps-plugin-install.log`，这里把它原样报给界面。
#[tauri::command]
pub async fn ps_plugin_install(app: AppHandle) -> Result<(), String> {
    let dir = plugin_source(&app).ok_or("安装包未包含 Photoshop 插件")?;
    let recorder = paths::recorder_exe().ok_or("未找到 lapsit-recorder.exe")?;
    let log = paths::data_dir().join("ps-plugin-install.log");
    tauri::async_runtime::spawn_blocking(move || {
        let _ = std::fs::create_dir_all(paths::data_dir());
        let _ = std::fs::remove_file(&log);
        let inner = elevated_command(&dir.join("install-sideload.ps1"), &dir, &recorder, &log);
        let outer = launcher_command(&encode_command(&inner), &log);
        let mut c = std::process::Command::new("powershell");
        c.args(["-NoProfile", "-NonInteractive", "-Command", &outer])
            .stdin(std::process::Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            c.creation_flags(0x0800_0000);
        }
        let out = c
            .output()
            .map_err(|e| format!("启动 PowerShell 失败：{e}"))?;
        let text = std::fs::read_to_string(&log).ok();
        install_outcome(out.status.code(), text.as_deref(), &log)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// PowerShell 单引号字符串：里面的单引号写两遍。
/// `\\?\` 开头的长路径（canonicalize 的结果）PowerShell 的 Join-Path、Test-Path 认不了，换回普通写法
fn ps_quote(p: &Path) -> String {
    let s = p.to_string_lossy();
    let s = match s.strip_prefix(r"\\?\UNC\") {
        Some(rest) => format!(r"\\{rest}"),
        None => s.strip_prefix(r"\\?\").unwrap_or(&s).to_string(),
    };
    format!("'{}'", s.replace('\'', "''"))
}

/// 提权后运行的命令。脚本当文本读进来、作为脚本块运行，不受“禁止运行脚本”的执行策略（包括组策略设的）限制；
/// 路径直接写进命令里，因为提权后的进程拿不到这边设的环境变量
fn elevated_command(script: &Path, source: &Path, recorder: &Path, log: &Path) -> String {
    let log = ps_quote(log);
    format!(
        "try {{ $sb = [ScriptBlock]::Create([IO.File]::ReadAllText({script}, [Text.Encoding]::UTF8)); \
         & $sb -Source {source} -Recorder {recorder} -Log {log}; exit $LASTEXITCODE }} \
         catch {{ [IO.File]::AppendAllText({log}, 'ERROR: 启动安装脚本时出错：' + $_.Exception.Message + [Environment]::NewLine); exit 1 }}",
        script = ps_quote(script),
        source = ps_quote(source),
        recorder = ps_quote(recorder),
    )
}

/// 不提权的外层命令：弹 UAC 运行 elevated_command，等它结束，带回退出码。
/// 用户在 UAC 里点“否”时退出码是 1223；提权进程根本起不来（比如被安全软件拦下）时把原因写进日志、退出码 2
fn launcher_command(encoded: &str, log: &Path) -> String {
    format!(
        "try {{ $p = Start-Process powershell -Verb RunAs -Wait -PassThru -WindowStyle Hidden \
         -ArgumentList '-NoProfile -NonInteractive -ExecutionPolicy Bypass -EncodedCommand {encoded}'; exit $p.ExitCode }} \
         catch {{ $e = $_.Exception; while ($e) {{ if ($e.NativeErrorCode -eq 1223) {{ exit 1223 }}; $e = $e.InnerException }}; \
         [IO.File]::AppendAllText({log}, 'ERROR: 无法以管理员身份启动安装脚本：' + $_.Exception.Message + [Environment]::NewLine); exit 2 }}",
        log = ps_quote(log),
    )
}

/// -EncodedCommand 的格式：UTF-16LE 再 base64
fn encode_command(cmd: &str) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes: Vec<u8> = cmd.encode_utf16().flat_map(|u| u.to_le_bytes()).collect();
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |n, (i, b)| n | (u32::from(*b) << (16 - 8 * i)));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// 安装结果：日志里有“ERROR: …”就报它（脚本会写清是哪一步、什么原因）
fn install_outcome(code: Option<i32>, log_text: Option<&str>, log: &Path) -> Result<(), String> {
    let err = log_text.and_then(|t| {
        t.lines()
            .rev()
            .find_map(|l| l.trim().strip_prefix("ERROR: ").map(str::to_string))
    });
    match (code, err) {
        (Some(1223), _) => Err("已取消：需要管理员权限".to_string()),
        (_, Some(e)) => Err(format!("插件安装失败：{e}")),
        (Some(0), None) => Ok(()),
        (code, None) => Err(format!(
            "插件安装失败：安装脚本异常退出（退出码 {}），可能已被安全软件拦截。日志：{}",
            code.map_or_else(|| "无".to_string(), |c| c.to_string()),
            log.display()
        )),
    }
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
        // 手动安装 PS 插件时用：安装目录里的 ps-plugin（有 install-sideload.ps1），和上次安装的日志
        "plugin" => plugin_source(&app).ok_or("安装包未包含 Photoshop 插件")?,
        "plugin-log" => paths::data_dir().join("ps-plugin-install.log"),
        "export" => {
            let d = crate::export::export_dir(&app);
            std::fs::create_dir_all(&d).map_err(|e| format!("无法创建 {}：{e}", d.display()))?;
            d
        }
        _ => return Err("未知位置".into()),
    };
    if !p.exists() {
        return Err(format!("{} 不存在", p.display()));
    }
    app.opener()
        .open_path(p.to_string_lossy(), None::<&str>)
        .map_err(|e| e.to_string())
}

/// 在资源管理器里选中
#[tauri::command]
pub fn reveal(app: AppHandle, path: String) -> Result<(), String> {
    app.opener()
        .reveal_item_in_dir(&path)
        .map_err(|e| e.to_string())
}

/// 用默认播放器打开导出的视频（只允许视频和 GIF）
#[tauri::command]
pub fn open_media(app: AppHandle, path: String) -> Result<(), String> {
    let ok = Path::new(&path)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| ["mp4", "gif"].contains(&e.to_ascii_lowercase().as_str()));
    if !ok {
        return Err("仅支持打开导出的视频".into());
    }
    app.opener()
        .open_path(path, None::<&str>)
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoded_command_is_utf16le_base64() {
        assert_eq!(encode_command("dir"), "ZABpAHIA");
        assert_eq!(encode_command("安装 a"), "iVvFiCAAYQA=");
    }

    #[test]
    fn paths_are_single_quoted() {
        assert_eq!(
            ps_quote(Path::new(r"C:\Users\O'Neil\Lapsit")),
            r"'C:\Users\O''Neil\Lapsit'"
        );
        assert_eq!(
            ps_quote(Path::new(r"\\?\D:\a\ps-plugin")),
            r"'D:\a\ps-plugin'"
        );
        assert_eq!(
            ps_quote(Path::new(r"\\?\UNC\nas\share\x")),
            r"'\\nas\share\x'"
        );
        let cmd = elevated_command(
            Path::new(r"C:\L\ps-plugin\install-sideload.ps1"),
            Path::new(r"C:\L\ps-plugin"),
            Path::new(r"C:\L\lapsit-recorder.exe"),
            Path::new(r"C:\D\log.txt"),
        );
        assert!(cmd.contains(
            r"-Source 'C:\L\ps-plugin' -Recorder 'C:\L\lapsit-recorder.exe' -Log 'C:\D\log.txt'"
        ));
        assert!(
            launcher_command("QUJD", Path::new(r"C:\D\log.txt")).contains("-EncodedCommand QUJD'")
        );
    }

    /// 在 Windows 上真的跑一遍应用的安装命令（提权、脚本当文本运行、写日志、带回退出码）。
    /// 会改本机的 UXP 插件目录和 PS.json，所以只在设了 LAPSIT_TEST_PLUGIN_INSTALL 时跑（CI 设了）
    #[cfg(windows)]
    #[test]
    fn install_command_end_to_end() {
        if std::env::var_os("LAPSIT_TEST_PLUGIN_INSTALL").is_none() {
            return;
        }
        let plugin = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../ps-plugin")
            .canonicalize()
            .unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let recorder = tmp.path().join("lapsit-recorder.exe");
        std::fs::write(&recorder, b"x").unwrap();
        let run = |source: &Path, log: &Path| {
            let inner =
                elevated_command(&plugin.join("install-sideload.ps1"), source, &recorder, log);
            let out = std::process::Command::new("powershell")
                .args([
                    "-NoProfile",
                    "-NonInteractive",
                    "-Command",
                    &launcher_command(&encode_command(&inner), log),
                ])
                .output()
                .unwrap();
            (
                out.status.code(),
                std::fs::read_to_string(log).unwrap_or_default(),
            )
        };

        let log = tmp.path().join("ok.log");
        let (code, text) = run(&plugin, &log);
        assert_eq!(install_outcome(code, Some(&text), &log), Ok(()), "{text}");
        assert!(text.contains("已登记到"), "{text}");
        let ps_json = std::fs::read_to_string(
            Path::new(&std::env::var("ProgramData").unwrap())
                .join(r"Adobe\UXP\PluginsInfo\v1\PS.json"),
        )
        .unwrap();
        assert!(ps_json.contains("com.artikit.lapsit"), "{ps_json}");

        // 插件文件不在：报出是哪一步
        let empty = tmp.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        let log = tmp.path().join("fail.log");
        let (code, text) = run(&empty, &log);
        let err = install_outcome(code, Some(&text), &log).unwrap_err();
        assert!(
            err.starts_with("插件安装失败：读取插件文件时出错："),
            "{err}\n{text}"
        );
    }

    #[test]
    fn picks_supported_photoshop_versions() {
        // 正斜杠：两个平台都认作分隔符
        let dirs = [
            "C:/Program Files/Adobe/Adobe Photoshop 2022",
            "C:/Program Files/Adobe/Adobe Photoshop 2025",
            "D:/Apps/Adobe Photoshop 2023",
            "C:/Program Files/Adobe/Adobe Photoshop (Beta)",
            "C:/Program Files/Adobe/Adobe Illustrator 2025",
            "C:/Program Files/Adobe/Adobe Photoshop 2025",
        ];
        let got = supported_photoshop(dirs.iter().map(PathBuf::from));
        assert_eq!(
            got,
            [
                "Adobe Photoshop (Beta)",
                "Adobe Photoshop 2025",
                "Adobe Photoshop 2023"
            ]
        );
        assert!(
            supported_photoshop([PathBuf::from("C:/Adobe/Adobe Photoshop CC 2019")]).is_empty()
        );
    }

    #[test]
    fn outcome_reports_the_script_error() {
        let log = Path::new(r"C:\D\ps-plugin-install.log");
        assert_eq!(
            install_outcome(Some(0), Some("已复制到 X\r\n已登记到 Y\r\n"), log),
            Ok(())
        );
        assert_eq!(
            install_outcome(Some(1223), None, log),
            Err("已取消：需要管理员权限".into())
        );
        let text = "已复制到 X\r\nERROR: 登记到 C:\\ProgramData\\PS.json 时出错：拒绝访问。（第 60 行）\r\n";
        assert_eq!(
            install_outcome(Some(1), Some(text), log),
            Err(
                "插件安装失败：登记到 C:\\ProgramData\\PS.json 时出错：拒绝访问。（第 60 行）"
                    .into()
            )
        );
        let e = install_outcome(Some(-1), None, log).unwrap_err();
        assert!(
            e.contains("退出码 -1") && e.contains("ps-plugin-install.log"),
            "{e}"
        );
        assert!(install_outcome(None, None, log)
            .unwrap_err()
            .contains("退出码 无"));
    }
}
