//! 录制状态和活跃时长。
//!
//! 活跃时长只算真的在画的时间：没输入超过 `idle_timeout_ms` 就自动暂停，
//! 而且暂停时会把这段空等的时间退回去（活跃区间在最后一次输入时结束），
//! Tallyit 拿到的就是实际作画时长，不是挂钟时间。

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ActivityConfig {
    /// 多久没输入算停笔，毫秒。
    pub idle_timeout_ms: u64,
    /// 绘画软件不在前台时暂停。
    pub pause_when_unfocused: bool,
}

impl Default for ActivityConfig {
    fn default() -> Self {
        Self { idle_timeout_ms: 120_000, pause_when_unfocused: true }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PauseReason {
    /// 用户手动暂停。
    Manual,
    /// 黑名单里的应用在前台。
    BlockedApp,
    /// 绘画软件不在前台。
    Unfocused,
    /// 一段时间没有输入。
    NoInput,
    /// 当前画布不在录制范围内（多开文档时只录选中的那几张）。
    OtherDocument,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "reason", rename_all = "snake_case")]
pub enum RecState {
    /// 没在录。
    Idle,
    /// 正在录。
    Recording,
    /// 录制中，但暂时不收帧。
    Paused(PauseReason),
}

/// 每次心跳时，平台层报上来的情况。
#[derive(Clone, Copy, Debug, Default)]
pub struct Presence {
    /// 距离最后一次键盘、鼠标、笔输入过了多久，毫秒。
    pub input_idle_ms: u64,
    /// 录制目标窗口在前台。
    pub target_foreground: bool,
    /// 黑名单里的应用在前台。
    pub blocked_foreground: bool,
}

/// 一段活跃时间，Unix 毫秒，左闭右开。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interval {
    pub start_ms: u64,
    pub end_ms: u64,
}

pub struct Activity {
    cfg: ActivityConfig,
    state: RecState,
    manual_pause: bool,
    other_document: bool,
    closed: Vec<Interval>,
    open_since: Option<u64>,
}

impl Activity {
    pub fn new(cfg: ActivityConfig) -> Self {
        Self { cfg, state: RecState::Idle, manual_pause: false, other_document: false, closed: Vec::new(), open_since: None }
    }

    pub fn state(&self) -> RecState {
        self.state
    }

    /// 现在该不该收帧。
    pub fn is_capturing(&self) -> bool {
        self.state == RecState::Recording
    }

    /// 开始一段新的录制（新会话）。
    pub fn start(&mut self, now_ms: u64) {
        self.closed.clear();
        self.manual_pause = false;
        self.other_document = false;
        self.state = RecState::Recording;
        self.open_since = Some(now_ms);
    }

    /// 在这里切开：返回到此为止的活跃区间，接着为下一次会话计时。状态（包括手动暂停）不变。
    pub fn split(&mut self, now_ms: u64) -> Vec<Interval> {
        let open = self.open_since.is_some();
        self.close_open(now_ms);
        if open {
            self.open_since = Some(now_ms);
        }
        std::mem::take(&mut self.closed)
    }

    /// 结束录制，返回这次会话的全部活跃区间。
    pub fn stop(&mut self, now_ms: u64) -> Vec<Interval> {
        self.close_open(now_ms);
        self.state = RecState::Idle;
        self.manual_pause = false;
        self.other_document = false;
        std::mem::take(&mut self.closed)
    }

    pub fn set_manual_pause(&mut self, paused: bool, now_ms: u64) -> Option<RecState> {
        if self.state == RecState::Idle {
            return None;
        }
        self.manual_pause = paused;
        self.transition(self.desired(None), now_ms, now_ms)
    }

    /// 当前画布在不在录制范围内。不在时暂停，回来后下次心跳再按实际情况判断。
    pub fn set_other_document(&mut self, other: bool, now_ms: u64) -> Option<RecState> {
        if self.state == RecState::Idle || self.other_document == other {
            return None;
        }
        self.other_document = other;
        self.transition(self.desired(None), now_ms, now_ms)
    }

    /// 当前画布不在录制范围内。
    pub fn other_document(&self) -> bool {
        self.other_document
    }

    /// 心跳。状态变了就返回新状态。
    pub fn update(&mut self, now_ms: u64, p: Presence) -> Option<RecState> {
        if self.state == RecState::Idle {
            return None;
        }
        let want = self.desired(Some(p));
        // 因为没输入而暂停时，活跃区间结束在最后一次输入那一刻
        let end = if want == RecState::Paused(PauseReason::NoInput) {
            now_ms.saturating_sub(p.input_idle_ms)
        } else {
            now_ms
        };
        self.transition(want, now_ms, end)
    }

    fn desired(&self, p: Option<Presence>) -> RecState {
        if self.manual_pause {
            return RecState::Paused(PauseReason::Manual);
        }
        if self.other_document {
            return RecState::Paused(PauseReason::OtherDocument);
        }
        let Some(p) = p else {
            // 只有手动暂停的变化：解除后先回到录制，下次心跳再按实际情况判断
            return RecState::Recording;
        };
        if p.blocked_foreground {
            RecState::Paused(PauseReason::BlockedApp)
        } else if self.cfg.pause_when_unfocused && !p.target_foreground {
            RecState::Paused(PauseReason::Unfocused)
        } else if p.input_idle_ms >= self.cfg.idle_timeout_ms {
            RecState::Paused(PauseReason::NoInput)
        } else {
            RecState::Recording
        }
    }

    fn transition(&mut self, want: RecState, now_ms: u64, end_ms: u64) -> Option<RecState> {
        if want == self.state {
            return None;
        }
        match want {
            RecState::Recording => self.open_since = Some(now_ms),
            _ => self.close_open(end_ms),
        }
        self.state = want;
        Some(want)
    }

    fn close_open(&mut self, end_ms: u64) {
        if let Some(start) = self.open_since.take() {
            let end = end_ms.max(start);
            if end > start {
                self.closed.push(Interval { start_ms: start, end_ms: end });
            }
        }
    }

    /// 截至 `now_ms`，这次会话的活跃时长。
    pub fn active_ms(&self, now_ms: u64) -> u64 {
        let closed: u64 = self.closed.iter().map(|i| i.end_ms - i.start_ms).sum();
        closed + self.open_since.map(|s| now_ms.saturating_sub(s)).unwrap_or(0)
    }

    /// 到 `t_ms` 那一刻为止的活跃时长，只算 `t_ms` 之前的部分。给帧记活跃时间用：
    /// 帧在抓到之后才写下，用抓帧时间算才和帧上的时间对得上。
    pub fn active_ms_at(&self, t_ms: u64) -> u64 {
        let closed: u64 = self.closed.iter().map(|i| i.end_ms.min(t_ms).saturating_sub(i.start_ms)).sum();
        closed + self.open_since.map(|s| t_ms.saturating_sub(s)).unwrap_or(0)
    }

    /// 已经结束的活跃区间（不含正在进行的那段）。
    pub fn intervals(&self) -> &[Interval] {
        &self.closed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn active() -> Presence {
        Presence { input_idle_ms: 0, target_foreground: true, blocked_foreground: false }
    }

    #[test]
    fn idle_pause_refunds_waiting_time() {
        let mut a = Activity::new(ActivityConfig::default());
        a.start(0);
        assert_eq!(a.update(60_000, active()), None);
        // 最后一次输入在 60s，190s 时超过 2 分钟没输入
        let p = Presence { input_idle_ms: 130_000, ..active() };
        assert_eq!(a.update(190_000, p), Some(RecState::Paused(PauseReason::NoInput)));
        assert_eq!(a.active_ms(190_000), 60_000);
        // 重新落笔
        assert_eq!(a.update(200_000, active()), Some(RecState::Recording));
        assert_eq!(a.active_ms(210_000), 70_000);
        let iv = a.stop(210_000);
        assert_eq!(iv, vec![Interval { start_ms: 0, end_ms: 60_000 }, Interval { start_ms: 200_000, end_ms: 210_000 }]);
        assert_eq!(a.state(), RecState::Idle);
    }

    #[test]
    fn focus_and_blocklist() {
        let mut a = Activity::new(ActivityConfig::default());
        a.start(0);
        let unfocused = Presence { target_foreground: false, ..active() };
        assert_eq!(a.update(1000, unfocused), Some(RecState::Paused(PauseReason::Unfocused)));
        let blocked = Presence { blocked_foreground: true, ..active() };
        assert_eq!(a.update(2000, blocked), Some(RecState::Paused(PauseReason::BlockedApp)));
        assert_eq!(a.update(3000, active()), Some(RecState::Recording));
        assert_eq!(a.active_ms(4000), 2000);
    }

    #[test]
    fn active_at_capture_time() {
        let mut a = Activity::new(ActivityConfig::default());
        a.start(0);
        let unfocused = Presence { target_foreground: false, ..active() };
        a.update(10_000, unfocused);
        a.update(30_000, active());
        // 第一段里抓的帧只算到它自己那一刻
        assert_eq!(a.active_ms_at(4_000), 4_000);
        // 暂停那段里的时间点不再增长
        assert_eq!(a.active_ms_at(20_000), 10_000);
        // 第二段里
        assert_eq!(a.active_ms_at(35_000), 15_000);
        assert_eq!(a.active_ms_at(35_000), a.active_ms(35_000));
    }

    #[test]
    fn unfocused_allowed_when_configured() {
        let mut a = Activity::new(ActivityConfig { pause_when_unfocused: false, ..Default::default() });
        a.start(0);
        let unfocused = Presence { target_foreground: false, ..active() };
        assert_eq!(a.update(1000, unfocused), None);
        assert!(a.is_capturing());
    }

    #[test]
    fn manual_pause_wins() {
        let mut a = Activity::new(ActivityConfig::default());
        a.start(0);
        assert_eq!(a.set_manual_pause(true, 1000), Some(RecState::Paused(PauseReason::Manual)));
        assert_eq!(a.update(2000, active()), None);
        assert_eq!(a.set_manual_pause(false, 3000), Some(RecState::Recording));
        assert_eq!(a.active_ms(4000), 2000);
    }

    #[test]
    fn split_keeps_state() {
        let mut a = Activity::new(ActivityConfig::default());
        a.start(0);
        assert_eq!(a.split(5000), vec![Interval { start_ms: 0, end_ms: 5000 }]);
        assert!(a.is_capturing());
        assert_eq!(a.active_ms(6000), 1000);

        a.set_manual_pause(true, 7000);
        assert_eq!(a.split(9000), vec![Interval { start_ms: 5000, end_ms: 7000 }]);
        assert_eq!(a.state(), RecState::Paused(PauseReason::Manual));
        a.set_manual_pause(false, 10_000);
        assert_eq!(a.active_ms(11_000), 1000);
    }

    #[test]
    fn idle_does_nothing() {
        let mut a = Activity::new(ActivityConfig::default());
        assert_eq!(a.update(1000, active()), None);
        assert_eq!(a.set_manual_pause(true, 1000), None);
        assert_eq!(a.active_ms(5000), 0);
    }

    #[test]
    fn other_document_pauses_until_back() {
        let mut a = Activity::new(ActivityConfig::default());
        a.start(0);
        assert_eq!(a.set_other_document(true, 1000), Some(RecState::Paused(PauseReason::OtherDocument)));
        // 心跳照常来，也还是暂停
        assert_eq!(a.update(1500, active()), None);
        assert_eq!(a.set_other_document(true, 1600), None);
        assert_eq!(a.set_other_document(false, 2000), Some(RecState::Recording));
        assert_eq!(a.active_ms(3000), 2000);
        // 手动暂停优先
        a.set_manual_pause(true, 3000);
        a.set_other_document(true, 3100);
        assert_eq!(a.state(), RecState::Paused(PauseReason::Manual));
        a.set_manual_pause(false, 3200);
        assert_eq!(a.state(), RecState::Paused(PauseReason::OtherDocument));
    }
}
