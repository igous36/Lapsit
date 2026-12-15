// Recorder client protocol

use crate::activity::{Interval, RecState};
use serde::{Deserialize, Serialize};

pub const SOCKET_NAME: &str = "artikit-lapsit-recorder.sock";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum Request {
    Status,
    Start {
        binding: Option<String>,
        #[serde(default)]
        window: Option<u64>,
        #[serde(default)]
        documents: Option<Vec<DocRef>>,
    },
    Windows {
        #[serde(default)]
        process: Option<String>,
    },
    Stop,
    Pause,
    Resume,
    DropRecent { minutes: u32 },
    FrameAt { artwork_id: String, t_ms: u64 },
    Subscribe,
    Shutdown,
}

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

    pub fn same(&self, other: &DocRef) -> bool {
        match (self.id, other.id) {
            (Some(a), Some(b)) => a == b,
            _ => crate::artwork::same_document(&self.name, &other.name),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WindowInfo {
    pub handle: u64,
    pub process: String,
    pub title: String,
    #[serde(default)]
    pub document: Option<String>,
    #[serde(default)]
    pub foreground: bool,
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
    pub app: Option<String>,
    pub artwork: Option<ArtworkRef>,
    pub session_id: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub session_started_ms: Option<u64>,
    pub frames: u64,
    pub active_ms: u64,
    #[serde(default)]
    pub scope: Vec<DocRef>,
    pub store_dir: String,
    pub version: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    State(Status),
    FrameSaved { artwork_id: String, session_id: String, seq: u64, t_ms: u64 },
    SessionClosed { artwork_id: String, session_id: String, active_ms: u64, frames: u64, intervals: Vec<Interval> },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Response {
    Ok,
    Status(Status),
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
        let r: Request = serde_json::from_str(r#"{"cmd":"start","binding":"Photoshop","window":12345}"#).unwrap();
        assert_eq!(r, Request::Start { binding: Some("Photoshop".into()), window: Some(12345), documents: None });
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

        let w = WindowInfo { handle: 42, process: "Photoshop.exe".into(), title: "sea.psd @ 50% (RGB/8)".into(), document: Some("sea.psd".into()), foreground: true, doc_id: Some(3) };
        let json = serde_json::to_string(&Response::Windows { windows: vec![w.clone()] }).unwrap();
        assert!(json.contains(r#""type":"windows""#), "{json}");
        assert_eq!(serde_json::from_str::<Response>(&json).unwrap(), Response::Windows { windows: vec![w] });
    }
}
