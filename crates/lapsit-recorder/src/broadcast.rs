//! 把事件推给所有订阅的连接。断开的订阅者自动去掉。

use crossbeam_channel::{unbounded, Receiver, Sender};
use lapsit_core::protocol::Event;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub struct Broadcaster {
    subs: Arc<Mutex<Vec<Sender<Event>>>>,
}

impl Broadcaster {
    pub fn subscribe(&self) -> Receiver<Event> {
        let (tx, rx) = unbounded();
        self.subs.lock().expect("锁").push(tx);
        rx
    }

    /// 服务退出时调用：所有订阅的连接随之结束。
    pub fn close_all(&self) {
        self.subs.lock().expect("锁").clear();
    }

    pub fn send(&self, e: Event) {
        self.subs.lock().expect("锁").retain(|s| s.send(e.clone()).is_ok());
    }
}
