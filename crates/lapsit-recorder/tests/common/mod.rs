//! 测试共用的假窗口和假捕获。

#![allow(dead_code)]

use lapsit_core::activity::Presence;
use lapsit_core::frame::{Frame, RelRect};
use lapsit_core::protocol::{Request, Response, Status};
use lapsit_recorder::capture::{CaptureBackend, CaptureSession};
use lapsit_recorder::ipc::Client;
use lapsit_recorder::platform::{Platform, TargetWindow};
use lapsit_recorder::sink::FrameSink;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct World {
    pub window: Option<TargetWindow>,
    /// 同一个软件额外开着的窗口（多开文档窗口）。
    pub others: Vec<TargetWindow>,
    /// 前台窗口的句柄。
    pub foreground: Option<u64>,
    pub presence: Presence,
    pub sink: Option<FrameSink>,
    pub captures_started: u32,
    /// 接下来这么多次开始捕获会失败。
    pub fail_starts: u32,
    /// 设成 true 模拟捕获线程自己停了。
    pub capture_died: bool,
}

#[derive(Clone, Default)]
pub struct Fake(pub Arc<Mutex<World>>);

impl Platform for Fake {
    fn find_window(&self, process: &str) -> Option<TargetWindow> {
        self.0.lock().unwrap().window.clone().filter(|w| w.process.eq_ignore_ascii_case(process))
    }
    fn windows(&self, process: &str) -> Vec<TargetWindow> {
        let w = self.0.lock().unwrap();
        w.window.iter().chain(w.others.iter()).filter(|w| w.process.eq_ignore_ascii_case(process)).cloned().collect()
    }
    fn foreground_window(&self) -> Option<u64> {
        self.0.lock().unwrap().foreground
    }
    fn window_title(&self, handle: u64) -> Option<String> {
        let w = self.0.lock().unwrap();
        w.window.iter().chain(w.others.iter()).find(|w| w.handle == handle).map(|w| w.title.clone())
    }
    fn presence(&self, _t: &TargetWindow, _b: &[String]) -> Presence {
        self.0.lock().unwrap().presence
    }
}

pub struct FakeSession(Fake);
impl CaptureSession for FakeSession {
    fn stop(self: Box<Self>) {
        self.0 .0.lock().unwrap().sink = None;
    }
    fn is_alive(&self) -> bool {
        !self.0 .0.lock().unwrap().capture_died
    }
}

impl CaptureBackend for Fake {
    fn start(&self, _t: &TargetWindow, _c: Option<RelRect>, _i: u64, sink: FrameSink) -> anyhow::Result<Box<dyn CaptureSession>> {
        let mut w = self.0.lock().unwrap();
        if w.fail_starts > 0 {
            w.fail_starts -= 1;
            anyhow::bail!("开不了捕获");
        }
        w.sink = Some(sink);
        w.captures_started += 1;
        w.capture_died = false;
        Ok(Box::new(FakeSession(self.clone())))
    }
}

pub fn wait_for(client: &mut Client, what: &str, f: impl Fn(&Status) -> bool) -> Status {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Response::Status(s) = client.request(&Request::Status).unwrap() {
            if f(&s) {
                return s;
            }
            assert!(Instant::now() < deadline, "等不到：{what}，现在是 {s:?}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn draw(world: &Fake, canvas: &mut Frame, step: u32) {
    for x in (step * 7) % 200..(step * 7) % 200 + 20 {
        for y in 50..56 {
            canvas.set_rgb(x, y + step % 100, [10, 20, 200]);
        }
    }
    if let Some(s) = &world.0.lock().unwrap().sink {
        s.put(canvas.clone(), lapsit_core::now_ms());
    }
}
