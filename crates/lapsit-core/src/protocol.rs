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
    /// 开始录。`binding` 是绑定名，不给就录第一个找得到窗口的已绑定软件；
    /// `window` 指定窗口句柄（同一个软件开着多个文档窗口时，用 [`Request::Windows`] 里选的那个）。
    ///
    /// `documents` 是录制范围：只录这些画布，切到范围外的画布时暂停。不给就不限，每张画各录进自己的作品。
    /// 已经在录同一个软件时再发，只改录制范围，不打断会话。
    Start {
        binding: Option<String>,
        #[serde(default)]
        window: Option<u64>,
        #[serde(default)]
        documents: Option<Vec<DocRef>>,
    },
    /// 列出已绑定软件现在开着的窗口，供用户选择录哪一个。
    Windows {
        /// 只看这个进程的窗口；不给就列出所有已绑定软件的窗口。
        #[serde(default)]
        process: Option<String>,
    },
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

/// 一张画布：文档名，加上 PS 插件给的文档 ID（能区分不同文件夹里同名的文件，另存为后也不变）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocRef {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
}

impl DocRef {
    pub fn named(name: impl Into<String>) -> Self {
        Self { name: name.into(), id: None }
    }

    /// 是不是同一张画：两边都有文档 ID 时按 ID，否则按名字。
    pub fn same(&self, other: &DocRef) -> bool {
        match (self.id, other.id) {
            (Some(a), Some(b)) => a == b,
            _ => crate::artwork::same_document(&self.name, &other.name),
        }
    }
}

/// 已绑定软件现在开着的一张画布（或一个窗口），用户从里面选录哪些。
/// PS 插件连着时，每个打开的文档一条（选项卡模式下它们同在一个窗口里）。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    /// 窗口句柄（HWND 的数值），选好以后放进 [`Request::Start`] 的 `window`。
    pub handle: u64,
    pub process: String,
    /// 窗口现在的标题。
    pub title: String,
    /// 从标题认出的文档名；认不出（软件主页、面板、对话框）是 `None`。
    #[serde(default)]
    pub document: Option<String>,
    /// 现在是不是前台窗口。同一个软件开着多个文档窗口时，这个就是用户正在画的那个。
    /// PS 插件连着时，表示它是 PS 里当前激活的文档。
    #[serde(default)]
    pub foreground: bool,
    /// PS 插件给的文档 ID；窗口捕获列出来的窗口没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub doc_id: Option<u64>,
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
    /// 画面来源：`window`（窗口捕获）、`ps-plugin`（PS 插件读的画布）、`krita-plugin`（Krita 插件读的画布）、
    /// `sai-canvas`（SAI 内存读取）。旧版录制服务没有这个字段。
    #[serde(default)]
    pub source: Option<String>,
    /// 这次会话的开始时间（Unix 毫秒）。
    #[serde(default)]
    pub session_started_ms: Option<u64>,
    /// 这次会话收下的帧数。
    pub frames: u64,
    /// 这次会话的活跃时长。
    pub active_ms: u64,
    /// 录制范围：只录这些画布，切到别的画布时暂停（`paused` / `other_document`）。空的表示不限。
    #[serde(default)]
    pub scope: Vec<DocRef>,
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
    /// [`Request::Windows`] 的结果，认得出文档的窗口在前，前台窗口排最前。
    Windows { windows: Vec<WindowInfo> },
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
        assert_eq!(r, Request::Start { binding: None, window: None, documents: None });
        // 选了窗口：带上句柄
        let r: Request = serde_json::from_str(r#"{"cmd":"start","binding":"Photoshop","window":12345}"#).unwrap();
        assert_eq!(r, Request::Start { binding: Some("Photoshop".into()), window: Some(12345), documents: None });
        // 选了几张画布
        let r: Request = serde_json::from_str(r#"{"cmd":"start","binding":null,"window":7,"documents":[{"name":"sea.psd","id":3},{"name":"sky.psd"}]}"#).unwrap();
        assert_eq!(
            r,
            Request::Start { binding: None, window: Some(7), documents: Some(vec![DocRef { name: "sea.psd".into(), id: Some(3) }, DocRef::named("sky.psd")]) }
        );
        let r: Request = serde_json::from_str(r#"{"cmd":"windows","process":"Photoshop.exe"}"#).unwrap();
        assert_eq!(r, Request::Windows { process: Some("Photoshop.exe".into()) });
        let r: Request = serde_json::from_str(r#"{"cmd":"windows"}"#).unwrap();
        assert_eq!(r, Request::Windows { process: None });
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
            scope: vec![DocRef { name: "sea.psd".into(), id: Some(3) }],
            store_dir: "C:/x".into(),
            version: "0.1.0".into(),
        };
        let json = serde_json::to_string(&Response::Event(Event::State(s.clone()))).unwrap();
        assert!(json.contains(r#""type":"event""#) && json.contains(r#""event":"state""#));
        assert!(json.contains(r#""state":{"kind":"paused","reason":"no_input"}"#), "{json}");
        let back: Response = serde_json::from_str(&json).unwrap();
        assert_eq!(back, Response::Event(Event::State(s)));

        // 窗口列表
        let w = WindowInfo { handle: 42, process: "Photoshop.exe".into(), title: "sea.psd @ 50% (RGB/8)".into(), document: Some("sea.psd".into()), foreground: true, doc_id: Some(3) };
        let json = serde_json::to_string(&Response::Windows { windows: vec![w.clone()] }).unwrap();
        assert!(json.contains(r#""type":"windows""#), "{json}");
        assert_eq!(serde_json::from_str::<Response>(&json).unwrap(), Response::Windows { windows: vec![w] });
    }
}
