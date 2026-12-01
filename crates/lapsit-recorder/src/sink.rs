//! 捕获线程把画面交给服务主循环的地方：只留最新一帧。
//!
//! 主循环忙的时候来了好几帧，中间的直接被覆盖，不排队，内存不会涨。
//! 暂停时主循环把 `wanted` 关掉，捕获线程看到就连画面都不从显卡读回来。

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

/// 新建的通道默认要帧。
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
    /// 主循环现在要不要帧。不要的时候捕获线程应该直接跳过，省掉读回和拷贝。
    pub fn wanted(&self) -> bool {
        self.wanted.load(Ordering::Relaxed)
    }

    /// 放进一帧（覆盖还没被取走的那帧）。不要帧的时候直接丢掉。
    pub fn put(&self, frame: Frame, t_ms: u64) {
        if !self.wanted() {
            return;
        }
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
    /// 暂停时关掉，录制时打开。关掉时顺便丢掉残留的那帧。
    pub fn set_wanted(&self, wanted: bool) {
        if self.wanted.swap(wanted, Ordering::Relaxed) && !wanted {
            self.inner.lock().expect("锁").latest = None;
        }
    }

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
