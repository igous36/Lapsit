//! 和操作系统打交道的部分：找绘画软件的窗口、读窗口标题、看有没有输入、谁在前台。
//!
//! 主循环只认 [`Platform`] 这个接口，测试里换成假的实现。

use lapsit_core::activity::Presence;

/// 一个要录的窗口。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TargetWindow {
    /// 窗口句柄（HWND 的数值）。
    pub handle: u64,
    pub process: String,
    pub title: String,
}

pub trait Platform: Send {
    /// 找某个进程最大的那个可见主窗口。
    fn find_window(&self, process: &str) -> Option<TargetWindow>;
    /// 某个进程现在开着的所有可见顶层窗口，大的在前。
    /// 同一个软件开着多个文档窗口时，用户从里面选录哪一个（见 `Request::Windows`）。
    fn windows(&self, process: &str) -> Vec<TargetWindow> {
        self.find_window(process).into_iter().collect()
    }
    /// 前台窗口的句柄；拿不到返回 `None`。
    fn foreground_window(&self) -> Option<u64> {
        None
    }
    /// 窗口的当前标题；窗口已经没了返回 `None`。
    fn window_title(&self, handle: u64) -> Option<String>;
    /// 输入和前台情况。
    fn presence(&self, target: &TargetWindow, blocked_apps: &[String]) -> Presence;
}

/// 把当前线程设成后台优先级（CPU 和磁盘 IO 都让着绘画软件）。
pub fn lower_current_thread_priority() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};
        let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
    }
}

#[cfg(windows)]
pub use self::win::WindowsPlatform;

#[cfg(windows)]
mod win {
    use super::*;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, IsWindow};
    use windows_capture::window::Window;

    pub struct WindowsPlatform;

    fn hwnd(handle: u64) -> HWND {
        HWND(handle as isize as *mut core::ffi::c_void)
    }

    fn process_of(handle: u64) -> Option<String> {
        Window::from_raw_hwnd(handle as isize as *mut core::ffi::c_void).process_name().ok()
    }

    /// 某个进程的所有可见顶层窗口，大的在前。面板、工具窗口会被 `is_valid` 过滤掉。
    fn windows_of(process: &str) -> Vec<TargetWindow> {
        let Ok(windows) = Window::enumerate() else { return Vec::new() };
        let mut found: Vec<(i64, TargetWindow)> = windows
            .into_iter()
            .filter(|w| w.is_valid())
            .filter(|w| w.process_name().is_ok_and(|p| p.eq_ignore_ascii_case(process)))
            .filter_map(|w| {
                let area = w.width().ok()? as i64 * w.height().ok()? as i64;
                Some((
                    area,
                    TargetWindow {
                        handle: w.as_raw_hwnd() as isize as u64,
                        process: w.process_name().unwrap_or_else(|_| process.to_string()),
                        title: w.title().unwrap_or_default(),
                    },
                ))
            })
            .collect();
        found.sort_by_key(|(area, _)| std::cmp::Reverse(*area));
        found.into_iter().map(|(_, w)| w).collect()
    }

    impl Platform for WindowsPlatform {
        fn find_window(&self, process: &str) -> Option<TargetWindow> {
            windows_of(process).into_iter().next()
        }

        fn windows(&self, process: &str) -> Vec<TargetWindow> {
            windows_of(process)
        }

        fn foreground_window(&self) -> Option<u64> {
            Window::foreground().ok().map(|w| w.as_raw_hwnd() as isize as u64)
        }

        fn window_title(&self, handle: u64) -> Option<String> {
            if !unsafe { IsWindow(Some(hwnd(handle))).as_bool() } {
                return None;
            }
            Window::from_raw_hwnd(handle as isize as *mut core::ffi::c_void).title().ok()
        }

        fn presence(&self, target: &TargetWindow, blocked_apps: &[String]) -> Presence {
            let input_idle_ms = unsafe {
                let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
                if GetLastInputInfo(&mut info).as_bool() {
                    GetTickCount().wrapping_sub(info.dwTime) as u64
                } else {
                    0
                }
            };
            let fg = unsafe { GetForegroundWindow() };
            let fg_process = if fg.0.is_null() { None } else { process_of(fg.0 as isize as u64) };
            // PS 的面板、对话框是单独的顶层窗口，所以按进程判断，不按窗口句柄
            let target_foreground = fg_process.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(&target.process));
            let blocked_foreground =
                fg_process.as_deref().is_some_and(|p| blocked_apps.iter().any(|b| b.eq_ignore_ascii_case(p)));
            Presence { input_idle_ms, target_foreground, blocked_foreground }
        }
    }
}

/// 非 Windows 系统：找不到任何窗口。录制服务能跑起来（方便开发和测试 IPC），但不会录。
#[cfg(not(windows))]
pub struct UnsupportedPlatform;

#[cfg(not(windows))]
impl Platform for UnsupportedPlatform {
    fn find_window(&self, _process: &str) -> Option<TargetWindow> {
        None
    }
    fn window_title(&self, _handle: u64) -> Option<String> {
        None
    }
    fn presence(&self, _target: &TargetWindow, _blocked_apps: &[String]) -> Presence {
        Presence::default()
    }
}
