// Window capture

use crate::platform::TargetWindow;
use crate::sink::FrameSink;
use lapsit_core::frame::RelRect;
use lapsit_core::protocol::DocRef;

pub trait CaptureBackend: Send {
    fn start(&self, target: &TargetWindow, crop: Option<RelRect>, interval_ms: u64, sink: FrameSink)
        -> anyhow::Result<Box<dyn CaptureSession>>;
    fn set_document(&self, _document: Option<&DocRef>) {}
    fn documents(&self, _process: &str) -> Option<OpenDocuments> {
        None
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct OpenDocuments {
    pub active: Option<u64>,
    pub docs: Vec<DocRef>,
}

impl OpenDocuments {
    pub fn active_doc(&self) -> Option<&DocRef> {
        let id = self.active?;
        self.docs.iter().find(|d| d.id == Some(id))
    }
}

pub trait CaptureSession: Send {
    fn stop(self: Box<Self>);
    fn is_alive(&self) -> bool {
        true
    }
    fn superseded(&self) -> bool {
        false
    }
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

#[cfg(not(windows))]
pub struct UnsupportedCapture;

#[cfg(not(windows))]
impl CaptureBackend for UnsupportedCapture {
    fn start(&self, _t: &TargetWindow, _c: Option<RelRect>, _i: u64, _s: FrameSink) -> anyhow::Result<Box<dyn CaptureSession>> {
        anyhow::bail!("窗口捕获目前只支持 Windows")
    }
}
