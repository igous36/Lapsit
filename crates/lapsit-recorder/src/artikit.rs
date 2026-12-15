// Writes recording status for Artikit

use lapsit_core::activity::{PauseReason, RecState};
use lapsit_core::protocol::{Event, Status};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const ID: &str = "lapsit";
const EXPIRE_MS: u64 = 10 * 60_000;
const REFRESH_MS: u64 = 60_000;

pub fn root() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("ARTIKIT_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    dirs::data_dir().map(|d| d.join("Artikit"))
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().ok_or_else(|| std::io::Error::other("路径没有上级目录"))?;
    std::fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{ID}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

pub fn pause_label(r: PauseReason) -> &'static str {
    match r {
        PauseReason::Manual => "手动暂停",
        PauseReason::BlockedApp => "隐私暂停",
        PauseReason::Unfocused => "窗口不在前台",
        PauseReason::NoInput => "无输入",
        PauseReason::OtherDocument => "画布不在录制范围",
    }
}

pub fn tile_json(s: &Status, now: u64) -> Option<serde_json::Value> {
    let name = s.artwork.as_ref().map(|a| a.name.as_str()).unwrap_or("");
    let (headline, live, caption) = match s.state {
        RecState::Idle => return None,
        RecState::Recording => ("录制中", true, name.to_string()),
        RecState::Paused(r) => ("已暂停", false, format!("{name} · {}", pause_label(r))),
    };
    let mut v = json!({
        "headline": headline,
        "live": live,
        "caption": caption,
        "updatedAt": now,
        "expiresAt": now + EXPIRE_MS,
        "action": if live { json!({ "label": "暂停", "args": ["--pause"] }) } else { json!({ "label": "继续", "args": ["--resume"] }) },
    });
    if live {
        v["elapsedFrom"] = json!(now.saturating_sub(s.active_ms));
    } else {
        let m = s.active_ms / 60_000;
        v["value"] = json!(format!("{}:{:02}", m / 60, m % 60));
    }
    Some(v)
}

struct FeedTrigger {
    current: Arc<Mutex<Option<String>>>,
    tx: crossbeam_channel::Sender<()>,
    last: Mutex<u64>,
}

impl FeedTrigger {
    fn spawn(root: &Path, data_dir: PathBuf, store_dir: PathBuf) -> Option<FeedTrigger> {
        let mut writer = crate::feed::FeedWriter::new(root, &data_dir)?;
        let current = Arc::new(Mutex::new(None::<String>));
        let (tx, rx) = crossbeam_channel::bounded::<()>(1);
        let cur = current.clone();
        std::thread::Builder::new()
            .name("lapsit-artikit-feed".into())
            .spawn(move || {
                for () in rx {
                    let current = cur.lock().expect("锁").clone();
                    let r = lapsit_core::store::Store::open_read_only(&store_dir)
                        .map_err(anyhow::Error::from)
                        .and_then(|store| writer.write(&store, current.as_deref(), lapsit_core::now_ms()));
                    if let Err(e) = r {
                        crate::log!("写 Artikit 小组件摘要失败：{e:#}");
                    }
                }
            })
            .ok()?;
        Some(FeedTrigger { current, tx, last: Mutex::new(0) })
    }

    fn fire(&self) {
        *self.last.lock().expect("锁") = lapsit_core::now_ms();
        let _ = self.tx.try_send(());
    }

    fn set_current(&self, id: Option<String>) -> bool {
        let mut c = self.current.lock().expect("锁");
        let changed = *c != id;
        *c = id;
        changed
    }
}

pub fn spawn(events: crossbeam_channel::Receiver<Event>, store_dir: PathBuf, data_dir: PathBuf) {
    let Some(root) = root().filter(|r| r.is_dir()) else { return };
    let path = root.join("status").join(format!("{ID}.json"));
    let feed = FeedTrigger::spawn(&root, data_dir, store_dir);
    if let Some(f) = &feed {
        f.fire();
    }
    let _ = std::thread::Builder::new().name("lapsit-artikit".into()).spawn(move || {
        let mut last: Option<Status> = None;
        let mut last_write = 0u64;
        let write = |s: &Status, last_write: &mut u64| {
            let now = lapsit_core::now_ms();
            *last_write = now;
            let r = match tile_json(s, now) {
                Some(v) => write_atomic(&path, &serde_json::to_vec(&v).unwrap_or_default()),
                None => match std::fs::remove_file(&path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                    _ => Ok(()),
                },
            };
            if let Err(e) = r {
                crate::log!("写 Artikit 磁贴状态失败：{e}");
            }
        };
        for e in events {
            match e {
                Event::State(s) => {
                    write(&s, &mut last_write);
                    if let Some(f) = &feed {
                        let id =
                            (s.state != RecState::Idle).then(|| s.artwork.as_ref().map(|a| a.id.clone())).flatten();
                        if f.set_current(id) {
                            f.fire();
                        }
                    }
                    last = Some(s);
                }
                Event::FrameSaved { .. } => {
                    if let Some(s) = last.as_mut() {
                        if lapsit_core::now_ms().saturating_sub(last_write) > REFRESH_MS {
                            s.active_ms += lapsit_core::now_ms().saturating_sub(last_write);
                            write(s, &mut last_write);
                        }
                    }
                    if let Some(f) = &feed {
                        if lapsit_core::now_ms().saturating_sub(*f.last.lock().expect("锁")) > REFRESH_MS {
                            f.fire();
                        }
                    }
                }
                Event::SessionClosed { .. } => {
                    if let Some(f) = &feed {
                        f.fire();
                    }
                }
            }
        }
        let _ = std::fs::remove_file(&path);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lapsit_core::protocol::ArtworkRef;

    fn status(state: RecState) -> Status {
        Status {
            state,
            app: Some("Photoshop.exe".into()),
            artwork: Some(ArtworkRef { id: "a".into(), name: "天空.psd".into() }),
            session_id: Some("s".into()),
            source: Some("ps-plugin".into()),
            session_started_ms: Some(0),
            frames: 3,
            active_ms: 125 * 60_000,
            scope: Vec::new(),
            store_dir: String::new(),
            version: String::new(),
        }
    }

    #[test]
    fn tile_states() {
        assert!(tile_json(&status(RecState::Idle), 1).is_none());
        let now = 1_000_000_000;
        let v = tile_json(&status(RecState::Recording), now).unwrap();
        assert_eq!(v["headline"], "录制中");
        assert_eq!(v["live"], true);
        assert_eq!(v["elapsedFrom"], now - 125 * 60_000);
        assert_eq!(v["action"]["args"][0], "--pause");
        let v = tile_json(&status(RecState::Paused(PauseReason::NoInput)), now).unwrap();
        assert_eq!(v["caption"], "天空.psd · 无输入");
        assert_eq!(v["value"], "2:05");
        assert_eq!(v["live"], false);
        assert!(v["expiresAt"].as_u64().unwrap() > now);
    }
}
