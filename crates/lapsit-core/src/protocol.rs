//! 录制服务和客户端（启动器界面、命令行、其他模块）之间的消息。
//!
//! 传输是本地 socket（Windows 上是命名管道），一行一个 JSON。
//! 客户端发一个 [`Request`]，服务回一个 [`Response`]；发 `subscribe` 后，这个连接会持续收到 [`Event`]。

use crate::activity::{Interval, RecState};
use serde::{Deserialize, Serialize};

/// 本地 socket 的名字。
pub const SOCKET_NAME: &str = "artikit-lapsit-recorder.sock";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    Status,
    /// 开始录。`binding` 是绑定名，不给就录第一个找得到窗口的已绑定软件。
    Start { binding: Option<String> },
    Stop,
    Pause,
    Resume,
    /// 删掉当前会话最近几分钟的帧。
    DropRecent { minutes: u32 },
    /// 某个作品在某一时刻的画面（Blinkit 用）。
    FrameAt { artwork_id: String, t_ms: u64 },
    /// 之后持续推送事件。
    Subscribe,
    /// 退出录制服务（先正常结束会话）。
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ArtworkRef {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Status {
    pub state: RecState,
    /// 正在录的软件进程名。
    pub app: Option<String>,
    pub artwork: Option<ArtworkRef>,
    pub session_id: Option<String>,
    /// 画面来源：`window`（窗口捕获）、`ps-plugin`（PS 插件读的画布）。旧版录制服务没有这个字段。
    #[serde(default)]
    pub source: Option<String>,
    /// 这次会话的开始时间（Unix 毫秒）。
    #[serde(default)]
    pub session_started_ms: Option<u64>,
    /// 这次会话收下的帧数。
    pub frames: u64,
    /// 这次会话的活跃时长。
    pub active_ms: u64,
    pub store_dir: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// 状态变了（Kit 和磁贴订阅这个）。
    State(Status),
    /// 存下了一帧。
    FrameSaved { artwork_id: String, session_id: String, seq: u64, t_ms: u64 },
    /// 会话结束，带活跃区间（Tallyit 订阅这个）。
    SessionClosed { artwork_id: String, session_id: String, active_ms: u64, frames: u64, intervals: Vec<Interval> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Ok,
    Status(Status),
    Frame { path: Option<String>, thumb_path: Option<String>, t_ms: Option<u64> },
    Event(Event),
    Error { message: String },
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::activity::PauseReason;

    #[test]
    fn wire_format() {
        let r: Request = serde_json::from_str(r#"{"cmd":"start","binding":null}"#).unwrap();
        assert_eq!(r, Request::Start { binding: None });
        let r: Request = serde_json::from_str(r#"{"cmd":"drop_recent","minutes":5}"#).unwrap();
        assert_eq!(r, Request::DropRecent { minutes: 5 });

        let s = Status {
            state: RecState::Paused(PauseReason::NoInput),
            app: Some("Photoshop.exe".into()),
            artwork: None,
            session_id: None,
            source: None,
            session_started_ms: None,
            frames: 3,
            active_ms: 10,
            store_dir: "C:/x".into(),
            version: "0.1.0".into(),
        };
        let json = serde_json::to_string(&Response::Event(Event::State(s.clone()))).unwrap();
        assert!(json.contains(r#""type":"event""#) && json.contains(r#""event":"state""#));
        assert!(json.contains(r#""state":{"kind":"paused","reason":"no_input"}"#), "{json}");
        let back: Response = serde_json::from_str(&json).unwrap();
        assert_eq!(back, Response::Event(Event::State(s)));
    }
}
