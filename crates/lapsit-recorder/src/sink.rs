// Latest-frame handoff from capture

use crossbeam_channel::{bounded, Receiver, Sender};
use lapsit_core::frame::Frame;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct FrameSink {
    inner: Arc<Mutex<Slot>>,
    wanted: Arc<AtomicBool>,
    notify: Sender<()>,
}

#[derive(Default)]
struct Slot {
    latest: Option<(Frame, u64)>,
    closed: bool,
}

pub struct FrameSource {
    inner: Arc<Mutex<Slot>>,
    wanted: Arc<AtomicBool>,
    pub notify: Receiver<()>,
}

pub fn frame_channel() -> (FrameSink, FrameSource) {
    let inner = Arc::new(Mutex::new(Slot::default()));
    let wanted = Arc::new(AtomicBool::new(true));
    let (tx, rx) = bounded(1);
    (
        FrameSink { inner: inner.clone(), wanted: wanted.clone(), notify: tx },
        FrameSource { inner, wanted, notify: rx },
    )
}

impl FrameSink {
    pub fn wanted(&self) -> bool {
        self.wanted.load(Ordering::Relaxed)
    }

    pub fn put(&self, frame: Frame, t_ms: u64) {
        if !self.wanted() {
            return;
        }
        self.inner.lock().expect("锁").latest = Some((frame, t_ms));
        let _ = self.notify.try_send(());
    }

    pub fn close(&self) {
        self.inner.lock().expect("锁").closed = true;
        let _ = self.notify.try_send(());
    }
}

impl FrameSource {
    pub fn set_wanted(&self, wanted: bool) {
        if self.wanted.swap(wanted, Ordering::Relaxed) && !wanted {
            self.inner.lock().expect("锁").latest = None;
        }
    }

    pub fn take(&self) -> (Option<(Frame, u64)>, bool) {
        let mut s = self.inner.lock().expect("锁");
        (s.latest.take(), std::mem::take(&mut s.closed))
    }

    pub fn clear(&self) {
        let mut s = self.inner.lock().expect("锁");
        s.latest = None;
        s.closed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lapsit_core::frame::PixelFormat;

    #[test]
    fn keeps_only_latest() {
        let (sink, src) = frame_channel();
        sink.put(Frame::solid(1, 1, PixelFormat::Rgba8, [1, 0, 0, 255]), 1);
        sink.put(Frame::solid(1, 1, PixelFormat::Rgba8, [2, 0, 0, 255]), 2);
        assert!(src.notify.try_recv().is_ok());
        let (f, closed) = src.take();
        assert_eq!(f.unwrap().1, 2);
        assert!(!closed);
        assert!(src.take().0.is_none());
        sink.close();
        assert!(src.take().1);
    }

    #[test]
    fn unwanted_frames_are_dropped() {
        let (sink, src) = frame_channel();
        sink.put(Frame::solid(1, 1, PixelFormat::Rgba8, [1, 0, 0, 255]), 1);
        src.set_wanted(false);
        assert!(!sink.wanted());
        assert!(src.take().0.is_none(), "关掉时残留的帧也丢掉");
        sink.put(Frame::solid(1, 1, PixelFormat::Rgba8, [2, 0, 0, 255]), 2);
        assert!(src.take().0.is_none());
        src.set_wanted(true);
        sink.put(Frame::solid(1, 1, PixelFormat::Rgba8, [3, 0, 0, 255]), 3);
        assert_eq!(src.take().0.unwrap().1, 3);
    }
}
