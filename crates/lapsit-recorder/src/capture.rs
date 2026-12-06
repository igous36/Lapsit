//! 窗口捕获。
//!
//! Windows 上用 Windows Graphics Capture：只在窗口内容变化时回调，不录光标和黄框，
//! 被别的窗口挡住也录的是绘画软件自己的画面。系统支持时让系统把更新间隔压到
//! `capture_interval_ms`（Win11 24H2 起），不支持就自己限流。

use crate::platform::TargetWindow;
use crate::sink::FrameSink;
use lapsit_core::frame::RelRect;
use lapsit_core::protocol::DocRef;

pub trait CaptureBackend: Send {
    fn start(&self, target: &TargetWindow, crop: Option<RelRect>, interval_ms: u64, sink: FrameSink)
        -> anyhow::Result<Box<dyn CaptureSession>>;
    /// 告诉捕获层现在录的是哪个文档。PS 插件据此只取这张画，切到别的画布时不再发帧。
    fn set_document(&self, _document: Option<&DocRef>) {}
    /// 这个软件里现在打开的文档（PS、Krita 插件连着时由插件上报）；不知道时返回 `None`。
    fn documents(&self, _process: &str) -> Option<OpenDocuments> {
        None
    }
}

/// 软件里打开的文档，插件上报的。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenDocuments {
    /// 当前激活的文档 ID。
    pub active: Option<u64>,
    /// 每个文档的名字和 ID。
    pub docs: Vec<DocRef>,
}

impl OpenDocuments {
    /// 当前激活的文档。
    pub fn active_doc(&self) -> Option<&DocRef> {
        let id = self.active?;
        self.docs.iter().find(|d| d.id == Some(id))
    }
}

pub trait CaptureSession: Send {
    fn stop(self: Box<Self>);
    /// 捕获线程还在跑。系统休眠醒来、显卡驱动重置等情况下它可能自己停掉。
    fn is_alive(&self) -> bool {
        true
    }
    /// 有更好的来源可用了（比如 PS 插件连上了），服务会换掉这个捕获，会话不断。
    fn superseded(&self) -> bool {
        false
    }
    /// 记在会话里的来源名。
    fn kind(&self) -> &'static str {
        "window"
    }
}

#[cfg(windows)]
pub use self::win::WgcBackend;

#[cfg(windows)]
mod win {
    use super::*;
    use lapsit_core::frame::{Frame, PixelFormat};
    use std::time::{Duration, Instant};
    use windows_capture::capture::{CaptureControl, Context, GraphicsCaptureApiHandler};
    use windows_capture::frame::Frame as WgcFrame;
    use windows_capture::graphics_capture_api::{GraphicsCaptureApi, InternalCaptureControl};
    use windows_capture::settings::{
        ColorFormat, CursorCaptureSettings, DirtyRegionSettings, DrawBorderSettings, MinimumUpdateIntervalSettings,
        SecondaryWindowSettings, Settings,
    };
    use windows_capture::window::Window;

    type BoxError = Box<dyn std::error::Error + Send + Sync>;

    pub struct Flags {
        sink: FrameSink,
        crop: Option<RelRect>,
        interval: Duration,
        /// 系统不支持最小更新间隔，自己限流。
        self_throttle: bool,
    }

    struct Handler {
        flags: Flags,
        last_read: Option<Instant>,
        buf: Vec<u8>,
    }

    impl GraphicsCaptureApiHandler for Handler {
        type Flags = Flags;
        type Error = BoxError;

        fn new(ctx: Context<Self::Flags>) -> Result<Self, Self::Error> {
            Ok(Self { flags: ctx.flags, last_read: None, buf: Vec::new() })
        }

        fn on_frame_arrived(&mut self, frame: &mut WgcFrame, _c: InternalCaptureControl) -> Result<(), Self::Error> {
            // 暂停中：不从显卡读回，几乎不花 CPU
            if !self.flags.sink.wanted() {
                return Ok(());
            }
            if self.flags.self_throttle && self.last_read.is_some_and(|t| t.elapsed() < self.flags.interval) {
                return Ok(());
            }
            self.last_read = Some(Instant::now());
            let (w, h) = (frame.width(), frame.height());
            let buffer = match self.flags.crop {
                Some(r) => {
                    let p = r.to_pixels(w, h);
                    frame.buffer_crop(p.x, p.y, p.x + p.width, p.y + p.height)?
                }
                None => frame.buffer()?,
            };
            let (fw, fh) = (buffer.width(), buffer.height());
            let data = buffer.as_nopadding_buffer(&mut self.buf).to_vec();
            let f = Frame::new(fw, fh, PixelFormat::Bgra8, data)?;
            self.flags.sink.put(f, lapsit_core::now_ms());
            Ok(())
        }

        fn on_closed(&mut self) -> Result<(), Self::Error> {
            self.flags.sink.close();
            Ok(())
        }
    }

    struct Session(CaptureControl<Handler, BoxError>);

    impl CaptureSession for Session {
        fn stop(self: Box<Self>) {
            let _ = self.0.stop();
        }

        fn is_alive(&self) -> bool {
            !self.0.is_finished()
        }
    }

    pub struct WgcBackend;

    impl CaptureBackend for WgcBackend {
        fn start(
            &self,
            target: &TargetWindow,
            crop: Option<RelRect>,
            interval_ms: u64,
            sink: FrameSink,
        ) -> anyhow::Result<Box<dyn CaptureSession>> {
            let supported = |r: Result<bool, _>| r.unwrap_or(false);
            if !supported(GraphicsCaptureApi::is_supported()) {
                anyhow::bail!("这台电脑的系统不支持 Windows Graphics Capture（需要 Windows 10 1903 以上）");
            }
            let cursor = if supported(GraphicsCaptureApi::is_cursor_settings_supported()) {
                CursorCaptureSettings::WithoutCursor
            } else {
                CursorCaptureSettings::Default
            };
            let border = if supported(GraphicsCaptureApi::is_border_settings_supported()) {
                DrawBorderSettings::WithoutBorder
            } else {
                DrawBorderSettings::Default
            };
            let interval = Duration::from_millis(interval_ms);
            let os_throttle = supported(GraphicsCaptureApi::is_minimum_update_interval_supported());
            let min_update = if os_throttle {
                MinimumUpdateIntervalSettings::Custom(interval)
            } else {
                MinimumUpdateIntervalSettings::Default
            };
            let window = Window::from_raw_hwnd(target.handle as isize as *mut core::ffi::c_void);
            let flags = Flags { sink, crop, interval, self_throttle: !os_throttle };
            let settings = Settings::new(
                window,
                cursor,
                border,
                SecondaryWindowSettings::Default,
                min_update,
                DirtyRegionSettings::Default,
                ColorFormat::Bgra8,
                flags,
            );
            let control = Handler::start_free_threaded(settings).map_err(|e| anyhow::anyhow!("开始捕获失败：{e:?}"))?;
            Ok(Box::new(Session(control)))
        }
    }
}

/// 非 Windows 系统：还不支持捕获。
#[cfg(not(windows))]
pub struct UnsupportedCapture;

#[cfg(not(windows))]
impl CaptureBackend for UnsupportedCapture {
    fn start(&self, _t: &TargetWindow, _c: Option<RelRect>, _i: u64, _s: FrameSink) -> anyhow::Result<Box<dyn CaptureSession>> {
        anyhow::bail!("窗口捕获目前只支持 Windows")
    }
}
