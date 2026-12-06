//! “绘画软件”页每一行的软件图标：从用户电脑上装着的那个 exe 里读出来（Windows API），
//! 不在安装包里放各家的商标图。这样换版本、装在别的盘、用户自己添加的软件都对得上。
//!
//! 找 exe 的顺序：正在运行的同名进程 → 注册表 App Paths → 卸载信息里的 DisplayIcon / InstallLocation。
//! 读到后存一份 PNG 到数据目录 `app-icons/<进程名>.png`，软件没开、也找不到 exe 时就用这份。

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
    tauri::async_runtime::spawn_blocking(move || icon_png(&process).map(|png| format!("data:image/png;base64,{}", base64(&png))))
        .await
        .ok()
        .flatten()
}

fn icon_png(process: &str) -> Option<Vec<u8>> {
    let cache = cache_path(process)?;
    if let Some(exe) = win::find_exe(process) {
        let fresh = match (mtime(&exe), mtime(&cache)) {
            (Some(e), Some(c)) => c >= e,
            _ => false,
        };
        if !fresh {
            if let Some(png) = win::extract_png(&exe, ICON_PX) {
                if let Some(dir) = cache.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let _ = crate::paths::write_atomic(&cache, &png);
                return Some(png);
            }
        }
    }
    std::fs::read(&cache).ok()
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
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        s.push(T[(n >> 18) as usize & 63] as char);
        s.push(T[(n >> 12) as usize & 63] as char);
        s.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        s.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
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

#[allow(dead_code)]
fn file_name_is(p: &Path, process: &str) -> bool {
    p.file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n.eq_ignore_ascii_case(process))
}

#[cfg(windows)]
mod win {
    use super::{encode_png, file_name_is, icon_path_of};
    use ::windows::core::{HSTRING, PCWSTR, PWSTR};
    use ::windows::Win32::Foundation::{CloseHandle, ERROR_SUCCESS};
    use ::windows::Win32::Graphics::Gdi::{
        DeleteObject, GetDC, GetDIBits, GetObjectW, ReleaseDC, BITMAP, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP, HDC,
    };
    use ::windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use ::windows::Win32::System::Registry::{
        RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ,
        RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
    };
    use ::windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    use ::windows::Win32::UI::Shell::SHDefExtractIconW;
    use ::windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO};
    use std::path::{Path, PathBuf};

    pub fn find_exe(process: &str) -> Option<PathBuf> {
        running(process).or_else(|| app_paths(process)).or_else(|| uninstall(process))
    }

    /// 正在运行的同名进程的完整路径
    fn running(process: &str) -> Option<PathBuf> {
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
            let mut e = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut found = None;
            let mut ok = Process32FirstW(snap, &mut e).is_ok();
            while ok {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                let name = String::from_utf16_lossy(&e.szExeFile[..len]);
                if name.eq_ignore_ascii_case(process) {
                    if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, e.th32ProcessID) {
                        let mut buf = [0u16; 1024];
                        let mut n = buf.len() as u32;
                        if QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut n).is_ok() {
                            found = Some(PathBuf::from(String::from_utf16_lossy(&buf[..n as usize])));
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
        let vptr = value.as_ref().map_or(PCWSTR::null(), |v| PCWSTR(v.as_ptr()));
        let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
        unsafe {
            let mut size = 0u32;
            if RegGetValueW(root, &sub, vptr, flags, None, None, Some(&mut size)) != ERROR_SUCCESS || size < 2 {
                return None;
            }
            let mut buf = vec![0u16; (size as usize).div_ceil(2)];
            if RegGetValueW(root, &sub, vptr, flags, None, Some(buf.as_mut_ptr().cast()), Some(&mut size)) != ERROR_SUCCESS {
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
            (HKEY_LOCAL_MACHINE, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
            (
                HKEY_LOCAL_MACHINE,
                r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
            ),
            (HKEY_CURRENT_USER, r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall"),
        ];
        for (root, base) in KEYS {
            for name in subkeys(root, base) {
                let sub = format!(r"{base}\{name}");
                if let Some(icon) = reg_string(root, &sub, Some("DisplayIcon")) {
                    let p = icon_path_of(&icon);
                    if file_name_is(&p, process) && p.is_file() {
                        return Some(p);
                    }
                }
                if let Some(dir) = reg_string(root, &sub, Some("InstallLocation")) {
                    let p = Path::new(dir.trim().trim_matches('"')).join(process);
                    if !dir.trim().is_empty() && p.is_file() {
                        return Some(p);
                    }
                }
            }
        }
        None
    }

    fn subkeys(root: HKEY, path: &str) -> Vec<String> {
        let mut out = Vec::new();
        unsafe {
            let mut key = HKEY::default();
            if RegOpenKeyExW(root, &HSTRING::from(path), None, KEY_READ, &mut key) != ERROR_SUCCESS {
                return out;
            }
            for i in 0.. {
                let mut buf = [0u16; 256];
                let mut n = buf.len() as u32;
                if RegEnumKeyExW(key, i, Some(PWSTR(buf.as_mut_ptr())), &mut n, None, None, None, None) != ERROR_SUCCESS {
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
            if SHDefExtractIconW(&path, 0, 0, Some(&mut icon), None, px).is_err() || icon.is_invalid() {
                return None;
            }
            let out = icon_rgba(icon).and_then(|(rgba, w, h)| encode_png(&rgba, w, h));
            let _ = DestroyIcon(icon);
            out
        }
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
        if GetObjectW(bm.into(), size_of::<BITMAP>() as i32, Some((&mut b as *mut BITMAP).cast())) == 0 {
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
        let lines = GetDIBits(hdc, bm, 0, h, Some(buf.as_mut_ptr().cast()), &mut bmi, DIB_RGB_COLORS);
        (lines == h as i32).then_some(buf)
    }
}

/// 非 Windows（开发时在 Linux 上跑）：没有可读的 exe 图标
#[cfg(not(windows))]
mod win {
    use std::path::{Path, PathBuf};
    pub fn find_exe(_process: &str) -> Option<PathBuf> {
        None
    }
    pub fn extract_png(_exe: &Path, _px: u32) -> Option<Vec<u8>> {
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
        assert_eq!(icon_path_of(r"C:\SAI2\sai2.exe"), PathBuf::from(r"C:\SAI2\sai2.exe"));
        assert_eq!(icon_path_of(r"C:\a,b\x.exe,-101"), PathBuf::from(r"C:\a,b\x.exe"));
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
        assert!(cache_path("Photoshop.exe").unwrap().ends_with("photoshop.exe.png"));
    }

    #[test]
    fn png_roundtrip() {
        let png = encode_png(&[255, 0, 0, 255, 0, 255, 0, 128], 2, 1).unwrap();
        assert_eq!(&png[1..4], b"PNG");
    }
}
