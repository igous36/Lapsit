//! “绘画软件”页每一行的软件图标：从用户电脑上装着的那个 exe 里读出来（Windows API），
//! 不在安装包里放各家的商标图。这样换版本、装在别的盘、用户自己添加的软件都对得上。
//!
//! 找 exe 的顺序：正在运行的同名进程 → 上次找到的位置 → 注册表 App Paths → 卸载信息（DisplayIcon、InstallLocation
//! 及其 bin 子目录，Krita 就装在 bin 里）→ 运行过的程序记录（MuiCache、兼容性助手，免安装的 SAI2 靠这个）。
//! 读到后存一份 PNG 到数据目录 `app-icons/<进程名>.png`，软件没开、也找不到 exe 时就用这份；
//! exe 的位置记在 `app-icons/<进程名>.path`，软件挪走前都能直接用。

use crate::paths::data_dir;
use std::path::{Path, PathBuf};

/// 读出来的图标边长（px）。行里显示 34px，150% / 200% 缩放下也够清楚
const ICON_PX: u32 = 64;

fn cache_path(process: &str) -> Option<PathBuf> {
    let name = process.trim().to_ascii_lowercase();
    // 进程名只用来当文件名：不许带路径
    if name.is_empty() || name.contains(['/', '\\', ':']) || name.starts_with('.') {
        return None;
    }
    Some(data_dir().join("app-icons").join(format!("{name}.png")))
}

/// 软件图标，PNG 的 data URL；读不到返回 None（界面上显示首字母）
#[tauri::command]
pub async fn app_icon(process: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        icon_png(&process).map(|png| format!("data:image/png;base64,{}", base64(&png)))
    })
    .await
    .ok()
    .flatten()
}

/// 每个进程名在本机能不能找到 exe（“绘画软件”页只列装了的内置软件）
#[tauri::command]
pub async fn apps_installed(processes: Vec<String>) -> Vec<bool> {
    tauri::async_runtime::spawn_blocking(move || {
        processes.iter().map(|p| locate(p).is_some()).collect()
    })
    .await
    .unwrap_or_default()
}

/// 找软件的 exe；找到就记下位置，下次软件没开、也查不到注册表时直接用
fn locate(process: &str) -> Option<PathBuf> {
    let cache = cache_path(process)?;
    let remembered = cache.with_extension("path");
    let exe = win::running(process)
        .or_else(|| {
            std::fs::read_to_string(&remembered)
                .ok()
                .map(|s| PathBuf::from(s.trim()))
                .filter(|p| file_name_is(p, process) && p.is_file())
        })
        .or_else(|| win::find_exe(process))?;
    if let Some(dir) = cache.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = crate::paths::write_atomic(&remembered, exe.to_string_lossy().as_bytes());
    Some(exe)
}

fn icon_png(process: &str) -> Option<Vec<u8>> {
    let cache = cache_path(process)?;
    if let Some(exe) = locate(process) {
        let fresh = match (mtime(&exe), mtime(&cache)) {
            (Some(e), Some(c)) => c >= e,
            _ => false,
        };
        if !fresh {
            if let Some(png) = win::extract_png(&exe, ICON_PX) {
                let _ = crate::paths::write_atomic(&cache, &png);
                return Some(png);
            }
        }
    }
    if let Ok(png) = std::fs::read(&cache) {
        return Some(png);
    }
    // exe 里没有图标资源（SAI2 运行起来才给窗口挂图标）：软件开着时从它的窗口上取，存一份
    let png = win::window_icon_png(process)?;
    if let Some(dir) = cache.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = crate::paths::write_atomic(&cache, &png);
    Some(png)
}

fn mtime(p: &Path) -> Option<std::time::SystemTime> {
    std::fs::metadata(p).and_then(|m| m.modified()).ok()
}

/// RGBA → PNG
#[allow(dead_code)]
fn encode_png(rgba: &[u8], w: u32, h: u32) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    {
        let mut enc = png::Encoder::new(&mut out, w, h);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut writer = enc.write_header().ok()?;
        writer.write_image_data(rgba).ok()?;
    }
    Some(out)
}

fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        s.push(if c.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    s
}

/// 卸载信息里的 DisplayIcon 形如 `"C:\x\a.exe",0` 或 `C:\x\a.exe`：取出路径
#[allow(dead_code)]
fn icon_path_of(display_icon: &str) -> PathBuf {
    let s = display_icon.trim();
    let s = match s.rsplit_once(',') {
        Some((p, idx)) if idx.trim().parse::<i32>().is_ok() => p,
        _ => s,
    };
    PathBuf::from(s.trim().trim_matches('"'))
}

/// 一个安装目录里可能放 exe 的位置：根目录和 bin（Krita 是 `<安装目录>\bin\krita.exe`）
#[allow(dead_code)]
fn exe_candidates(dir: &Path, process: &str) -> [PathBuf; 2] {
    [dir.join(process), dir.join("bin").join(process)]
}

/// 运行过的程序记录里的值名取出 exe 路径：MuiCache 是 `D:\x\sai2.exe.FriendlyAppName`，兼容性助手直接是路径
#[allow(dead_code)]
fn exe_of_value_name(name: &str) -> Option<PathBuf> {
    let lower = name.to_ascii_lowercase();
    let end = lower.rfind(".exe")? + 4;
    let rest = &lower[end..];
    if !(rest.is_empty() || rest.starts_with('.')) {
        return None;
    }
    let path = &name[..end];
    // 只要本地盘上的绝对路径（排除 \\?\、网络路径等）
    let b = path.as_bytes();
    (b.len() > 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/'))
        .then(|| PathBuf::from(path))
}

#[allow(dead_code)]
fn file_name_is(p: &Path, process: &str) -> bool {
    p.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case(process))
}

#[cfg(windows)]
mod win {
    use super::{encode_png, exe_candidates, exe_of_value_name, file_name_is, icon_path_of};
    use ::windows::core::BOOL;
    use ::windows::core::{HSTRING, PCWSTR, PWSTR};
    use ::windows::Win32::Foundation::{CloseHandle, ERROR_MORE_DATA, ERROR_SUCCESS};
    use ::windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use ::windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO,
        BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
    };
    use ::windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use ::windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegGetValueW, RegOpenKeyExW, HKEY,
        HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    };
    use ::windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use ::windows::Win32::UI::Shell::SHDefExtractIconW;
    use ::windows::Win32::UI::WindowsAndMessaging::{
        DestroyIcon, EnumWindows, GetClassLongPtrW, GetIconInfo, GetWindow,
        GetWindowThreadProcessId, IsWindowVisible, SendMessageTimeoutW, GCLP_HICON, GCLP_HICONSM,
        GW_OWNER, HICON, ICONINFO, ICON_BIG, ICON_SMALL, ICON_SMALL2, SMTO_ABORTIFHUNG, WM_GETICON,
    };
    use std::path::{Path, PathBuf};

    pub fn find_exe(process: &str) -> Option<PathBuf> {
        app_paths(process)
            .or_else(|| uninstall(process))
            .or_else(|| ran_before(process))
    }

    /// 正在运行的同名进程的完整路径
    pub fn running(process: &str) -> Option<PathBuf> {
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
            let mut e = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut found = None;
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                let len = e
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(e.szExeFile.len());
                let name = String::from_utf16_lossy(&e.szExeFile[..len]);
                if name.eq_ignore_ascii_case(process) {
                    if let Ok(h) =
                        OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID)
                    {
                        let mut buf = [0u16; 1024];
                        let mut n = buf.len() as u32;
                        if QueryFullProcessImageNameW(
                            h,
                            PROCESS_NAME_WIN32,
                            PWSTR(buf.as_mut_ptr()),
                            &mut n,
                        )
                        .is_ok()
                        {
                            found =
                                Some(PathBuf::from(String::from_utf16_lossy(&buf[..n as usize])));
                        }
                        let _ = CloseHandle(h);
                    }
                    if found.is_some() {
                        break;
                    }
                }
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
            found
        }
    }

    fn reg_string(root: HKEY, sub: &str, value: Option<&str>) -> Option<String> {
        let sub = HSTRING::from(sub);
        let value = value.map(HSTRING::from);
        let vptr = value
            .as_ref()
            .map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
        unsafe {
            let mut size = 0u32;
            if RegGetValueW(root, &sub, vptr, flags, None, None, Some(&mut size)) != ERROR_SUCCESS
                || size < 2
            {
                return None;
            }
            let mut buf = vec![0u16; (size as usize).div_ceil(2)];
            if RegGetValueW(
                root,
                &sub,
                vptr,
                flags,
                None,
                Some(buf.as_mut_ptr().cast()),
                Some(&mut size),
            ) != ERROR_SUCCESS
            {
                return None;
            }
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(String::from_utf16_lossy(&buf[..len]))
        }
    }

    /// 注册表 App Paths（很多软件装好会登记在这里）
    fn app_paths(process: &str) -> Option<PathBuf> {
        let sub = format!(r"SOFTWARE\Microsoft\Windows\CurrentVersion\App Paths\{process}");
        [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .into_iter()
            .filter_map(|root| reg_string(root, &sub, None))
            .map(|s| PathBuf::from(s.trim().trim_matches('"')))
            .find(|p| p.is_file())
    }

    /// 卸载信息（控制面板“程序和功能”那份）：DisplayIcon 指向同名 exe，或 InstallLocation 下有它
    fn uninstall(process: &str) -> Option<PathBuf> {
        const KEYS: [(HKEY, &str); 3] = [
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
            (
                HKEY_CURRENT_USER,
                r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
        ];
        for (root, base) in KEYS {
            for name in subkeys(root, base) {
                let sub = format!(r"{base}\{name}");
                if let Some(icon) = reg_string(root, &sub, Some("DisplayIcon")) {
                    let p = icon_path_of(&icon);
                    if file_name_is(&p, process) && p.is_file() {
                        return Some(p);
                    }
                    // DisplayIcon 指向 .ico 或卸载程序时：看它旁边
                    if let Some(found) = p
                        .parent()
                        .filter(|d| !d.as_os_str().is_empty())
                        .and_then(|d| exe_candidates(d, process).into_iter().find(|c| c.is_file()))
                    {
                        return Some(found);
                    }
                }
                if let Some(dir) = reg_string(root, &sub, Some("InstallLocation")) {
                    let dir = dir.trim().trim_matches('"');
                    if !dir.is_empty() {
                        if let Some(found) = exe_candidates(Path::new(dir), process)
                            .into_iter()
                            .find(|c| c.is_file())
                        {
                            return Some(found);
                        }
                    }
                }
            }
        }
        None
    }

    /// 用户运行过的程序（免安装软件没有卸载信息）：资源管理器的 MuiCache、程序兼容性助手的记录，值名里带完整路径
    fn ran_before(process: &str) -> Option<PathBuf> {
        const KEYS: [&str; 2] = [
            r"Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache",
            r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Compatibility Assistant\Store",
        ];
        KEYS.iter()
            .flat_map(|k| value_names(HKEY_CURRENT_USER, k))
            .filter_map(|n| exe_of_value_name(&n))
            .find(|p| file_name_is(p, process) && p.is_file())
    }

    fn value_names(root: HKEY, path: &str) -> Vec<String> {
        let mut out = Vec::new();
        unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key) != ERROR_SUCCESS
            {
                return out;
            }
            for i in 0.. {
                let mut buf = [0u16; 1024];
                let mut n = buf.len() as u32;
                let r = RegEnumValueW(
                    key,
                    i,
                    Some(PWSTR(buf.as_mut_ptr())),
                    &mut n,
                    None,
                    None,
                    None,
                    None,
                );
                if r == ERROR_MORE_DATA {
                    continue;
                }
                if r != ERROR_SUCCESS {
                    break;
                }
                out.push(String::from_utf16_lossy(&buf[..n as usize]));
            }
            let _ = RegCloseKey(key);
        }
        out
    }

    fn subkeys(root: HKEY, path: &str) -> Vec<String> {
        let mut out = Vec::new();
        unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key) != ERROR_SUCCESS
            {
                return out;
            }
            for i in 0.. {
                let mut buf = [0u16; 256];
                let mut n = buf.len() as u32;
                if RegEnumKeyExW(
                    key,
                    i,
                    Some(PWSTR(buf.as_mut_ptr())),
                    &mut n,
                    None,
                    None,
                    None,
                    None,
                ) != ERROR_SUCCESS
                {
                    break;
                }
                out.push(String::from_utf16_lossy(&buf[..n as usize]));
            }
            let _ = RegCloseKey(key);
        }
        out
    }

    /// exe 里的第一个图标，按 px 大小取出，转成 PNG
    pub fn extract_png(exe: &Path, px: u32) -> Option<Vec<u8>> {
        unsafe {
            let path = HSTRING::from(exe.as_os_str());
            let mut icon = HICON::default();
            if SHDefExtractIconW(&path, 0, 0, Some(&mut icon), None, px).is_err()
                || icon.is_invalid()
            {
                return None;
            }
            let out = icon_rgba(icon).and_then(|(rgba, w, h)| encode_png(&rgba, w, h));
            let _ = DestroyIcon(icon);
            out
        }
    }

    /// 正在运行的同名进程的进程号
    fn pids(process: &str) -> Vec<u32> {
        let mut out = Vec::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return out;
            };
            let mut e = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                let len = e
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(e.szExeFile.len());
                if String::from_utf16_lossy(&e.szExeFile[..len]).eq_ignore_ascii_case(process) {
                    out.push(e.th32ProcessID);
                }
                ok = Process32NextW(snap, &mut e).is_ok();
            }
            let _ = CloseHandle(snap);
        }
        out
    }

    /// 软件开着时，从它的主窗口（可见、没有所有者的顶层窗口）上取图标：exe 里没有图标资源的软件只能这样拿
    pub fn window_icon_png(process: &str) -> Option<Vec<u8>> {
        let pids = pids(process);
        if pids.is_empty() {
            return None;
        }
        struct Search {
            pids: Vec<u32>,
            found: Vec<HWND>,
        }
        unsafe extern "system" fn each(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let s = unsafe { &mut *(lparam.0 as *mut Search) };
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
            let owned = unsafe { GetWindow(hwnd, GW_OWNER) }.is_ok_and(|o| !o.is_invalid());
            if s.pids.contains(&pid) && unsafe { IsWindowVisible(hwnd) }.as_bool() && !owned {
                s.found.push(hwnd);
            }
            true.into()
        }
        let mut search = Search {
            pids,
            found: Vec::new(),
        };
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut search as *mut Search as isize));
            for hwnd in search.found {
                let icon = window_icon(hwnd);
                if let Some(icon) = icon {
                    // 窗口的图标归对方进程，不 DestroyIcon
                    if let Some(png) =
                        icon_rgba(icon).and_then(|(rgba, w, h)| encode_png(&rgba, w, h))
                    {
                        return Some(png);
                    }
                }
            }
        }
        None
    }

    unsafe fn window_icon(hwnd: HWND) -> Option<HICON> {
        for kind in [ICON_BIG, ICON_SMALL2, ICON_SMALL] {
            let mut r = 0usize;
            let ok = unsafe {
                SendMessageTimeoutW(
                    hwnd,
                    WM_GETICON,
                    WPARAM(kind as usize),
                    LPARAM(0),
                    SMTO_ABORTIFHUNG,
                    200,
                    Some(&mut r),
                )
            };
            if ok.0 != 0 && r != 0 {
                return Some(HICON(r as *mut _));
            }
        }
        for idx in [GCLP_HICON, GCLP_HICONSM] {
            let h = unsafe { GetClassLongPtrW(hwnd, idx) };
            if h != 0 {
                return Some(HICON(h as *mut _));
            }
        }
        None
    }

    unsafe fn icon_rgba(icon: HICON) -> Option<(Vec<u8>, u32, u32)> {
        let mut info = ICONINFO::default();
        GetIconInfo(icon, &mut info).ok()?;
        let hdc = GetDC(None);
        let out = (|| {
            if info.hbmColor.is_invalid() {
                return None;
            }
            let (w, h) = bitmap_size(info.hbmColor)?;
            let mut px = dib_bits(hdc, info.hbmColor, w, h)?;
            // BGRA → RGBA
            for p in px.chunks_exact_mut(4) {
                p.swap(0, 2);
            }
            // 老式图标没有透明通道：用遮罩（黑 = 不透明）
            if px.chunks_exact(4).all(|p| p[3] == 0) {
                let mask = dib_bits(hdc, info.hbmMask, w, h)?;
                for (p, m) in px.chunks_exact_mut(4).zip(mask.chunks_exact(4)) {
                    p[3] = if m[0] == 0 { 255 } else { 0 };
                }
            }
            Some((px, w, h))
        })();
        ReleaseDC(None, hdc);
        if !info.hbmColor.is_invalid() {
            let _ = DeleteObject(info.hbmColor.into());
        }
        if !info.hbmMask.is_invalid() {
            let _ = DeleteObject(info.hbmMask.into());
        }
        out
    }

    unsafe fn bitmap_size(bm: HBITMAP) -> Option<(u32, u32)> {
        let mut b = BITMAP::default();
        if GetObjectW(
            bm.into(),
            size_of::<BITMAP>() as i32,
            Some((&mut b as *mut BITMAP).cast()),
        ) == 0
        {
            return None;
        }
        (b.bmWidth > 0 && b.bmHeight > 0).then_some((b.bmWidth as u32, b.bmHeight as u32))
    }

    /// 32 位、自上而下的像素（BGRA）
    unsafe fn dib_bits(hdc: HDC, bm: HBITMAP, w: u32, h: u32) -> Option<Vec<u8>> {
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        let lines = GetDIBits(
            hdc,
            bm,
            0,
            h,
            Some(buf.as_mut_ptr().cast()),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        (lines == h as i32).then_some(buf)
    }
}

/// 非 Windows（开发时在 Linux 上跑）：没有可读的 exe 图标
#[cfg(not(windows))]
mod win {
    use std::path::{Path, PathBuf};
    pub fn running(_process: &str) -> Option<PathBuf> {
        None
    }
    pub fn find_exe(_process: &str) -> Option<PathBuf> {
        None
    }
    pub fn extract_png(_exe: &Path, _px: u32) -> Option<Vec<u8>> {
        None
    }
    pub fn window_icon_png(_process: &str) -> Option<Vec<u8>> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_icon_paths() {
        assert_eq!(
            icon_path_of(r#""C:\Krita\bin\krita.exe",0"#),
            PathBuf::from(r"C:\Krita\bin\krita.exe")
        );
        assert_eq!(
            icon_path_of(r"C:\SAI2\sai2.exe"),
            PathBuf::from(r"C:\SAI2\sai2.exe")
        );
        assert_eq!(
            icon_path_of(r"C:\a,b\x.exe,-101"),
            PathBuf::from(r"C:\a,b\x.exe")
        );
    }

    #[test]
    fn exe_paths_from_run_history() {
        assert_eq!(
            exe_of_value_name(r"D:\sai2-Alpha-20261201-64bit-ja\sai2.exe.FriendlyAppName"),
            Some(PathBuf::from(r"D:\sai2-Alpha-20261201-64bit-ja\sai2.exe"))
        );
        assert_eq!(
            exe_of_value_name(r"C:\Tools\sai2.EXE"),
            Some(PathBuf::from(r"C:\Tools\sai2.EXE"))
        );
        assert_eq!(exe_of_value_name(r"C:\x\notes.exercise.txt"), None);
        assert_eq!(exe_of_value_name(r"\\server\share\sai2.exe"), None);
        assert_eq!(exe_of_value_name("@shell32.dll,-1"), None);
    }

    #[test]
    fn install_dir_candidates_include_bin() {
        let c = exe_candidates(Path::new(r"D:\Krita (x64)"), "krita.exe");
        assert!(c[1].ends_with(Path::new("bin").join("krita.exe")));
    }

    #[test]
    fn base64_matches_reference() {
        assert_eq!(base64(b""), "");
        assert_eq!(base64(b"f"), "Zg==");
        assert_eq!(base64(b"fo"), "Zm8=");
        assert_eq!(base64(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn cache_name_rejects_paths() {
        assert!(cache_path(r"..\x.exe").is_none());
        assert!(cache_path("a/b.exe").is_none());
        assert!(cache_path("Photoshop.exe")
            .unwrap()
            .ends_with("photoshop.exe.png"));
    }

    #[test]
    fn png_roundtrip() {
        let png = encode_png(&[255, 0, 0, 255, 0, 255, 0, 128], 2, 1).unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }
}
