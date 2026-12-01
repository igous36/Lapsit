//! 写入线程：JPEG 编码和写盘都在这里，后台优先级，不和绘画软件抢 CPU 和磁盘。
//!
//! 帧消息排不进队列（磁盘太慢）就丢掉这一帧，绝不阻塞主循环；
//! 开始、结束会话这类控制消息一定送到。

use crate::broadcast::Broadcaster;
use crossbeam_channel::{bounded, Receiver, Sender, TrySendError};
use lapsit_core::activity::Interval;
use lapsit_core::gate::Kept;
use lapsit_core::protocol::Event;
use lapsit_core::store::{NewFrame, SessionMeta, SessionWriter, Store, StoreError};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

pub struct EncodeSettings {
    pub jpeg_quality: u8,
    pub max_edge: u32,
}

enum Msg {
    Begin { artwork_id: String, source: String, now_ms: u64, reply: Sender<Result<SessionMeta, StoreError>> },
    Frame { kept: Kept, active_ms: u64 },
    Checkpoint { active_ms: u64, intervals: Vec<Interval> },
    DropSince { cutoff_ms: u64, reply: Sender<Result<usize, StoreError>> },
    Close { now_ms: u64, active_ms: u64, intervals: Vec<Interval>, reply: Sender<Option<SessionMeta>> },
    Quit,
}

pub struct Writer {
    tx: Sender<Msg>,
    handle: Option<JoinHandle<()>>,
    /// 因为队列满被丢掉的帧数。
    pub dropped: Arc<AtomicU64>,
}

const THUMB_EDGE: u32 = 256;

impl Writer {
    pub fn spawn(store: Arc<Store>, settings: EncodeSettings, events: Broadcaster) -> Writer {
        let (tx, rx) = bounded::<Msg>(8);
        let handle = std::thread::Builder::new()
            .name("lapsit-writer".into())
            .spawn(move || {
                crate::platform::lower_current_thread_priority();
                run(rx, &store, &settings, &events);
            })
            .expect("开写入线程");
        Writer { tx, handle: Some(handle), dropped: Arc::new(AtomicU64::new(0)) }
    }

    pub fn begin(&self, artwork_id: &str, source: &str, now_ms: u64) -> Result<SessionMeta, StoreError> {
        let (reply, rx) = bounded(1);
        let _ = self.tx.send(Msg::Begin { artwork_id: artwork_id.into(), source: source.into(), now_ms, reply });
        rx.recv().expect("写入线程还在")
    }

    /// 送一帧去编码写盘；队列满了返回 false。
    pub fn frame(&self, kept: Kept, active_ms: u64) -> bool {
        match self.tx.try_send(Msg::Frame { kept, active_ms }) {
            Ok(()) => true,
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                self.dropped.fetch_add(1, Ordering::Relaxed);
                false
            }
        }
    }

    pub fn checkpoint(&self, active_ms: u64, intervals: Vec<Interval>) {
        let _ = self.tx.send(Msg::Checkpoint { active_ms, intervals });
    }

    pub fn drop_since(&self, cutoff_ms: u64) -> Result<usize, StoreError> {
        let (reply, rx) = bounded(1);
        let _ = self.tx.send(Msg::DropSince { cutoff_ms, reply });
        rx.recv().expect("写入线程还在")
    }

    /// 结束会话，等前面排队的帧都写完。
    pub fn close(&self, now_ms: u64, active_ms: u64, intervals: Vec<Interval>) -> Option<SessionMeta> {
        let (reply, rx) = bounded(1);
        let _ = self.tx.send(Msg::Close { now_ms, active_ms, intervals, reply });
        rx.recv().ok().flatten()
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        let _ = self.tx.send(Msg::Quit);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run(rx: Receiver<Msg>, store: &Store, settings: &EncodeSettings, events: &Broadcaster) {
    let mut session: Option<SessionWriter> = None;
    for msg in rx {
        match msg {
            Msg::Begin { artwork_id, source, now_ms, reply } => {
                let r = store.begin_session(&artwork_id, &source, now_ms);
                let _ = reply.send(r.map(|w| {
                    let meta = w.meta().clone();
                    session = Some(w);
                    meta
                }));
            }
            Msg::Frame { kept, active_ms } => {
                let Some(w) = session.as_mut() else { continue };
                let full = kept.frame.downscale_fit(settings.max_edge);
                let (Ok(jpeg), Ok(thumb)) =
                    (full.encode_jpeg(settings.jpeg_quality), full.downscale_fit(THUMB_EDGE).encode_jpeg(80))
                else {
                    continue;
                };
                let appended = w.append(NewFrame {
                    jpeg: &jpeg,
                    thumb_jpeg: &thumb,
                    t_ms: kept.t_ms,
                    active_ms,
                    diff: kept.diff,
                    view_jump: kept.view_jump,
                    width: full.width,
                    height: full.height,
                });
                match appended {
                    Ok(e) => events.send(Event::FrameSaved {
                        artwork_id: w.meta().artwork_id.clone(),
                        session_id: w.meta().id.clone(),
                        seq: e.seq,
                        t_ms: e.t_ms,
                    }),
                    Err(e) => crate::log!("写帧失败：{e}"),
                }
            }
            Msg::Checkpoint { active_ms, intervals } => {
                if let Some(w) = session.as_mut() {
                    if let Err(e) = w.checkpoint(active_ms, &intervals) {
                        crate::log!("写会话信息失败：{e}");
                    }
                }
            }
            Msg::DropSince { cutoff_ms, reply } => {
                let r = match session.as_mut() {
                    Some(w) => w.drop_since(cutoff_ms),
                    None => Ok(0),
                };
                let _ = reply.send(r);
            }
            Msg::Close { now_ms, active_ms, intervals, reply } => {
                let meta = session.take().and_then(|w| match w.close(now_ms, active_ms, intervals) {
                    Ok(m) => Some(m),
                    Err(e) => {
                        crate::log!("结束会话失败：{e}");
                        None
                    }
                });
                if let Some(m) = &meta {
                    events.send(Event::SessionClosed {
                        artwork_id: m.artwork_id.clone(),
                        session_id: m.id.clone(),
                        active_ms: m.active_ms,
                        frames: m.frames,
                        intervals: m.intervals.clone(),
                    });
                }
                let _ = reply.send(meta);
            }
            Msg::Quit => break,
        }
    }
}
