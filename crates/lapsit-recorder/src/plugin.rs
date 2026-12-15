// Painting app plugin source over WebSocket

use crate::capture::{CaptureBackend, CaptureSession, OpenDocuments};
use crate::platform::TargetWindow;
use crate::sink::FrameSink;
use lapsit_core::frame::{Frame, PixelFormat, RelRect};
use lapsit_core::protocol::DocRef;
use serde::{Deserialize, Serialize};
use std::io;
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Error as WsError, Message};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PluginConfig {
    pub enabled: bool,
    pub port: u16,
    pub krita_port: u16,
    pub max_edge: u32,
    pub krita_pace: KritaPace,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum KritaPace {
    Smooth,
    #[default]
    Balanced,
    Frames,
}

impl KritaPace {
    fn wire(self) -> &'static str {
        match self {
            KritaPace::Smooth => "smooth",
            KritaPace::Balanced => "balanced",
            KritaPace::Frames => "frames",
        }
    }
}

impl Default for PluginConfig {
    fn default() -> Self {
        Self { enabled: true, port: 47810, krita_port: 47811, max_edge: 3072, krita_pace: KritaPace::Balanced }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginApp {
    #[default]
    Photoshop,
    Krita,
}

impl PluginApp {
    pub fn matches(self, process: &str) -> bool {
        match self {
            PluginApp::Photoshop => is_photoshop(process),
            PluginApp::Krita => is_krita(process),
        }
    }

    pub fn source(self) -> &'static str {
        match self {
            PluginApp::Photoshop => "ps-plugin",
            PluginApp::Krita => "krita-plugin",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PluginApp::Photoshop => "PS 插件",
            PluginApp::Krita => "Krita 插件",
        }
    }

    pub fn of(process: &str) -> Option<PluginApp> {
        [PluginApp::Photoshop, PluginApp::Krita].into_iter().find(|a| a.matches(process))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Wire {
    pub min_interval_ms: u64,
    pub max_edge: u32,
    pub pace: Option<KritaPace>,
}

const MAX_PIXELS: u64 = 16384 * 16384;

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum FromPlugin {
    Hello {
        #[serde(default, alias = "app_version")]
        ps_version: String,
        #[serde(default)]
        plugin_version: String,
    },
    Frame(FrameHeader),
    Documents {
        #[serde(default)]
        active: Option<u64>,
        #[serde(default)]
        docs: Vec<PluginDoc>,
    },
}

#[derive(Debug, Deserialize)]
struct PluginDoc {
    id: u64,
    #[serde(default)]
    title: String,
}

#[derive(Debug, Deserialize)]
struct FrameHeader {
    width: u32,
    height: u32,
    components: u32,
    #[serde(default)]
    doc_title: Option<String>,
    #[serde(default)]
    doc_id: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum ToPlugin {
    Config {
        min_interval_ms: u64,
        max_edge: u32,
        #[serde(skip_serializing_if = "Option::is_none")]
        pace: Option<&'static str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        recorder_path: Option<String>,
    },
    State {
        capturing: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        doc_title: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none")]
        doc_id: Option<u64>,
    },
}

#[derive(Default)]
struct HubState {
    client: Option<u64>,
    next_id: u64,
    sink: Option<FrameSink>,
    document: Option<DocRef>,
    docs: Option<OpenDocuments>,
}

#[derive(Clone, Default)]
pub struct PluginHub {
    inner: Arc<Mutex<HubState>>,
    app: PluginApp,
}

impl PluginHub {
    pub fn new(app: PluginApp) -> Self {
        Self { inner: Arc::default(), app }
    }

    pub fn app(&self) -> PluginApp {
        self.app
    }

    pub fn connected(&self) -> bool {
        self.inner.lock().expect("锁").client.is_some()
    }

    fn attach(&self, sink: FrameSink) {
        self.inner.lock().expect("锁").sink = Some(sink);
    }

    fn detach(&self) {
        self.inner.lock().expect("锁").sink = None;
    }

    fn capturing(&self) -> bool {
        self.inner.lock().expect("锁").sink.as_ref().is_some_and(|s| s.wanted())
    }

    fn document(&self) -> Option<DocRef> {
        self.inner.lock().expect("锁").document.clone()
    }

    pub fn set_document(&self, document: Option<&DocRef>) {
        self.inner.lock().expect("锁").document = document.cloned();
    }

    pub fn documents(&self) -> Option<OpenDocuments> {
        let s = self.inner.lock().expect("锁");
        s.client?;
        s.docs.clone()
    }

    fn set_documents(&self, docs: Option<OpenDocuments>) {
        self.inner.lock().expect("锁").docs = docs;
    }

    fn accepts(&self, title: Option<&str>, id: Option<u64>) -> bool {
        let s = self.inner.lock().expect("锁");
        let Some(want) = s.document.as_ref() else { return true };
        if title.is_none() && id.is_none() {
            return true;
        }
        if self.app == PluginApp::Krita && want.id.is_none() && !lapsit_core::artwork::looks_like_file(&want.name) {
            return true;
        }
        want.same(&DocRef { name: title.unwrap_or_default().to_string(), id })
    }

    fn deliver(&self, frame: Frame) {
        let sink = self.inner.lock().expect("锁").sink.clone();
        if let Some(s) = sink {
            s.put(frame, lapsit_core::now_ms());
        }
    }

    fn register(&self) -> u64 {
        let mut s = self.inner.lock().expect("锁");
        s.next_id += 1;
        s.client = Some(s.next_id);
        s.docs = None;
        s.next_id
    }

    fn unregister(&self, id: u64) {
        let mut s = self.inner.lock().expect("锁");
        if s.client == Some(id) {
            s.client = None;
            s.docs = None;
        }
    }

    fn is_current(&self, id: u64) -> bool {
        self.inner.lock().expect("锁").client == Some(id)
    }

    pub fn serve(&self, port: u16, wire: Wire) -> io::Result<JoinHandle<()>> {
        self.serve_on(TcpListener::bind(("127.0.0.1", port))?, wire)
    }

    pub fn serve_on(&self, listener: TcpListener, wire: Wire) -> io::Result<JoinHandle<()>> {
        let hub = self.clone();
        std::thread::Builder::new().name("lapsit-plugin".into()).spawn(move || {
            for conn in listener.incoming() {
                match conn {
                    Ok(stream) => {
                        let hub = hub.clone();
                        let _ = std::thread::Builder::new().name("lapsit-plugin-conn".into()).spawn(move || {
                            if let Err(e) = handle(stream, &hub, wire) {
                                crate::log!("{}连接出错：{e}", hub.app.label());
                            }
                        });
                    }
                    Err(e) => crate::log!("{}连接失败：{e}", hub.app.label()),
                }
            }
        })
    }
}

#[allow(clippy::result_large_err)]
fn check_origin(req: &Request, resp: Response) -> Result<Response, ErrorResponse> {
    let origin = req.headers().get("origin").and_then(|o| o.to_str().ok()).unwrap_or("");
    let o = origin.to_ascii_lowercase();
    if o.starts_with("http://") || o.starts_with("https://") {
        let mut e = ErrorResponse::new(Some("forbidden".into()));
        *e.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
        return Err(e);
    }
    Ok(resp)
}

fn send(ws: &mut tungstenite::WebSocket<TcpStream>, msg: &ToPlugin) -> anyhow::Result<()> {
    Ok(ws.send(Message::text(serde_json::to_string(msg).expect("能序列化")))?)
}

fn handle(stream: TcpStream, hub: &PluginHub, wire: Wire) -> anyhow::Result<()> {
    stream.set_nodelay(true)?;
    let cfg = WebSocketConfig::default().max_message_size(Some(1 << 30)).max_frame_size(Some(1 << 30));
    let mut ws = tungstenite::accept_hdr_with_config(stream, check_origin, Some(cfg)).map_err(|e| anyhow::anyhow!("握手失败：{e}"))?;
    ws.get_ref().set_read_timeout(Some(Duration::from_millis(200)))?;
    let id = hub.register();
    crate::log!("{}连上了", hub.app.label());
    let result = serve_conn(&mut ws, hub, id, wire);
    hub.unregister(id);
    crate::log!("{}断开了", hub.app.label());
    result
}

fn serve_conn(ws: &mut tungstenite::WebSocket<TcpStream>, hub: &PluginHub, id: u64, wire: Wire) -> anyhow::Result<()> {
    let recorder_path = std::env::current_exe().ok().map(|p| p.to_string_lossy().into_owned());
    send(ws, &ToPlugin::Config { min_interval_ms: wire.min_interval_ms, max_edge: wire.max_edge, pace: wire.pace.map(KritaPace::wire), recorder_path })?;
    let mut told: Option<(bool, Option<DocRef>)> = None;
    let mut header: Option<FrameHeader> = None;
    let mut rejected: Option<String> = None;
    loop {
        if !hub.is_current(id) {
            let _ = ws.close(None);
            return Ok(());
        }
        let capturing = hub.capturing();
        let document = hub.document();
        if told.as_ref() != Some(&(capturing, document.clone())) {
            let (doc_title, doc_id) = document.as_ref().map_or((None, None), |d| (Some(d.name.clone()), d.id));
            send(ws, &ToPlugin::State { capturing, doc_title, doc_id })?;
            told = Some((capturing, document));
        }
        match ws.read() {
            Ok(Message::Text(t)) => match serde_json::from_str::<FromPlugin>(t.as_str()) {
                Ok(FromPlugin::Hello { ps_version, plugin_version }) => {
                    let app = match hub.app {
                        PluginApp::Photoshop => "Photoshop",
                        PluginApp::Krita => "Krita",
                    };
                    crate::log!("{} {plugin_version}，{app} {ps_version}", hub.app.label());
                }
                Ok(FromPlugin::Frame(h)) => header = Some(h),
                Ok(FromPlugin::Documents { active, docs }) => {
                    let docs = docs.into_iter().map(|d| DocRef { name: d.title, id: Some(d.id) }).collect();
                    hub.set_documents(Some(OpenDocuments { active, docs }));
                }
                Err(e) => crate::log!("看不懂插件的消息：{e}"),
            },
            Ok(Message::Binary(data)) => {
                let Some(h) = header.take() else { continue };
                if !hub.accepts(h.doc_title.as_deref(), h.doc_id) {
                    let got = h.doc_title.clone().unwrap_or_default();
                    if rejected.as_deref() != Some(got.as_str()) {
                        crate::log!("插件发来了别的画布（{got}）的画面，丢弃");
                        rejected = Some(got);
                    }
                    continue;
                }
                rejected = None;
                match to_frame(&h, &data) {
                    Ok(f) => hub.deliver(f),
                    Err(e) => crate::log!("插件发来的画面不对：{e}"),
                }
            }
            Ok(Message::Close(_)) => return Ok(()),
            Ok(_) => {}
            Err(WsError::Io(e)) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(WsError::ConnectionClosed | WsError::AlreadyClosed) => return Ok(()),
            Err(e) => return Err(e.into()),
        }
    }
}

fn to_frame(h: &FrameHeader, data: &[u8]) -> anyhow::Result<Frame> {
    let (w, hgt, c) = (h.width, h.height, h.components);
    anyhow::ensure!(w > 0 && hgt > 0 && (w as u64) * (hgt as u64) <= MAX_PIXELS, "尺寸 {w}×{hgt}");
    anyhow::ensure!(c == 3 || c == 4, "{c} 个通道");
    let n = w as usize * hgt as usize;
    anyhow::ensure!(data.len() == n * c as usize, "数据 {} 字节，应为 {}", data.len(), n * c as usize);
    let mut rgba = Vec::with_capacity(n * 4);
    if c == 3 {
        for p in data.as_chunks::<3>().0 {
            rgba.extend_from_slice(&[p[0], p[1], p[2], 255]);
        }
    } else {
        for p in data.as_chunks::<4>().0 {
            let a = p[3] as u32;
            let over_white = |v: u8| ((v as u32 * a + 255 * (255 - a) + 127) / 255) as u8;
            rgba.extend_from_slice(&[over_white(p[0]), over_white(p[1]), over_white(p[2]), 255]);
        }
    }
    Ok(Frame::new(w, hgt, PixelFormat::Rgba8, rgba)?)
}

pub(crate) fn is_photoshop(process: &str) -> bool {
    process.eq_ignore_ascii_case("Photoshop.exe") || process.eq_ignore_ascii_case("Photoshop")
}

pub(crate) fn is_krita(process: &str) -> bool {
    process.eq_ignore_ascii_case("krita.exe") || process.eq_ignore_ascii_case("krita")
}

pub struct WithPlugin<C> {
    pub hubs: Vec<PluginHub>,
    pub fallback: C,
}

impl<C> WithPlugin<C> {
    fn hub_for(&self, process: &str) -> Option<&PluginHub> {
        self.hubs.iter().find(|h| h.app.matches(process))
    }
}

struct PluginSession(PluginHub);

impl CaptureSession for PluginSession {
    fn stop(self: Box<Self>) {
        self.0.detach();
    }
    fn is_alive(&self) -> bool {
        self.0.connected()
    }
    fn kind(&self) -> &'static str {
        self.0.app.source()
    }
}

struct WindowWhilePluginAway {
    inner: Box<dyn CaptureSession>,
    hub: PluginHub,
}

impl CaptureSession for WindowWhilePluginAway {
    fn stop(self: Box<Self>) {
        self.inner.stop();
    }
    fn is_alive(&self) -> bool {
        self.inner.is_alive()
    }
    fn superseded(&self) -> bool {
        self.hub.connected()
    }
    fn kind(&self) -> &'static str {
        self.inner.kind()
    }
}

impl<C: CaptureBackend> CaptureBackend for WithPlugin<C> {
    fn start(
        &self,
        target: &TargetWindow,
        crop: Option<RelRect>,
        interval_ms: u64,
        sink: FrameSink,
    ) -> anyhow::Result<Box<dyn CaptureSession>> {
        let Some(hub) = self.hub_for(&target.process) else {
            return self.fallback.start(target, crop, interval_ms, sink);
        };
        if hub.connected() {
            hub.attach(sink);
            return Ok(Box::new(PluginSession(hub.clone())));
        }
        let inner = self.fallback.start(target, crop, interval_ms, sink)?;
        Ok(Box::new(WindowWhilePluginAway { inner, hub: hub.clone() }))
    }

    fn set_document(&self, document: Option<&DocRef>) {
        for h in &self.hubs {
            h.set_document(document);
        }
    }

    fn documents(&self, process: &str) -> Option<OpenDocuments> {
        self.hub_for(process)?.documents()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rgb_and_rgba_become_frames() {
        let f = to_frame(&FrameHeader { width: 2, height: 1, components: 3, doc_title: None, doc_id: None }, &[1, 2, 3, 4, 5, 6]).unwrap();
        assert_eq!((f.width, f.height, f.format), (2, 1, PixelFormat::Rgba8));
        assert_eq!(f.rgb_at(1, 0), [4, 5, 6]);
        let f = to_frame(&FrameHeader { width: 3, height: 1, components: 4, doc_title: None, doc_id: None }, &[9, 9, 9, 0, 0, 0, 0, 128, 10, 20, 30, 255]).unwrap();
        assert_eq!(f.rgb_at(0, 0), [255, 255, 255]);
        assert_eq!(f.rgb_at(1, 0), [127, 127, 127]);
        assert_eq!(f.rgb_at(2, 0), [10, 20, 30]);
    }

    #[test]
    fn bad_frames_are_rejected() {
        assert!(to_frame(&FrameHeader { width: 2, height: 2, components: 3, doc_title: None, doc_id: None }, &[0; 11]).is_err());
        assert!(to_frame(&FrameHeader { width: 0, height: 2, components: 3, doc_title: None, doc_id: None }, &[]).is_err());
        assert!(to_frame(&FrameHeader { width: 1, height: 1, components: 2, doc_title: None, doc_id: None }, &[0, 0]).is_err());
        assert!(to_frame(&FrameHeader { width: 20000, height: 20000, components: 3, doc_title: None, doc_id: None }, &[]).is_err());
    }
}
