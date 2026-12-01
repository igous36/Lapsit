//! 捕获线程把画面交给服务主循环的地方：只留最新一帧。
//!
//! 主循环忙的时候来了好几帧，中间的直接被覆盖，不排队，内存不会涨。

use crossbeam_channel::{bounded, Receiver, Sender};
use lapsit_core::frame::Frame;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct FrameSink {
    inner: Arc<Mutex<Slot>>,
    notify: Sender<()>,
}

#[derive(Default)]
struct Slot {
    latest: Option<(Frame, u64)>,
    closed: bool,
}

pub struct FrameSource {
    inner: Arc<Mutex<Slot>>,
    pub notify: Receiver<()>,
}

pub fn frame_channel() -> (FrameSink, FrameSource) {
    let inner = Arc::new(Mutex::new(Slot::default()));
    let (tx, rx) = bounded(1);
    (FrameSink { inner: inner.clone(), notify: tx }, FrameSource { inner, notify: rx })
}

impl FrameSink {
    /// 放进一帧（覆盖还没被取走的那帧）。
    pub fn put(&self, frame: Frame, t_ms: u64) {
        self.inner.lock().expect("锁").latest = Some((frame, t_ms));
        let _ = self.notify.try_send(());
    }

    /// 被录的窗口关掉了。
    pub fn close(&self) {
        self.inner.lock().expect("锁").closed = true;
        let _ = self.notify.try_send(());
    }
}

impl FrameSource {
    /// 取走最新一帧，以及窗口是否已关闭（取一次后清掉关闭标记）。
    pub fn take(&self) -> (Option<(Frame, u64)>, bool) {
        let mut s = self.inner.lock().expect("锁");
        (s.latest.take(), std::mem::take(&mut s.closed))
    }

    /// 换窗口时丢掉残留。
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
}
