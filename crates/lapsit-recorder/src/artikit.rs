//! 接入 Artikit：录制状态写到 Artikit 公共目录的 `status/lapsit.json`，Artikit 主页上的 Lapsit 磁贴据此显示“录制中”；
//! 作品、时长和缩略图写成小组件摘要 `shared/lapsit/feed.json`（见 feed.rs），在另一个线程里写，不耽误状态。
//!
//! 公共目录和 Artikit 仓库 crates/artikit-link 一致：Windows `%APPDATA%\Artikit`，环境变量 `ARTIKIT_HOME` 可以改。
//! 格式很小，这里直接写 JSON，不依赖那个仓库。公共目录不存在（没装 Artikit 也没装 Lapsit 应用）时什么都不写。
//! 写入是“先写临时文件再改名”，Artikit 不会读到写了一半的文件。

use lapsit_core::activity::{PauseReason, RecState};
use lapsit_core::protocol::{Event, Status};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const ID: &str = "lapsit";
/// 状态多久没刷新就算过期（录制服务崩了、没来得及清时，Artikit 不会一直显示“录制中”）
const EXPIRE_MS: u64 = 10 * 60_000;
/// 录制中每隔多久刷新一次过期时间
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

/// 磁贴状态的 JSON；没在录时返回 None（清掉文件，磁贴回到安静状态）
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
        // 磁贴上的计时从“现在减去已活跃时长”开始走，显示的就是本次会话的活跃时长
        v["elapsedFrom"] = json!(now.saturating_sub(s.active_ms));
    } else {
        let m = s.active_ms / 60_000;
        v["value"] = json!(format!("{}:{:02}", m / 60, m % 60));
    }
    Some(v)
}

/// 小组件摘要的写入线程：要写时发一个信号（攒着的只写一次），正在录的作品放在 current 里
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

/// 订阅录制服务的事件，持续更新磁贴状态和小组件摘要。退出（订阅断开）时清掉状态。
/// store_dir 是帧仓库，data_dir 是 Lapsit 的数据目录（软件图标缓存在这里）
pub fn spawn(events: crossbeam_channel::Receiver<Event>, store_dir: PathBuf, data_dir: PathBuf) {
    let Some(root) = root().filter(|r| r.is_dir()) else { return };
    let path = root.join("status").join(format!("{ID}.json"));
    let feed = FeedTrigger::spawn(&root, data_dir, store_dir);
    // 启动时先写一次：装了新版、或者 Artikit 是后装的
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
                    // 换了作品、开始或停止录制：摘要里的“正在录的作品”跟着变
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
                    // 录制中每分钟换一次封面、更新今天的时长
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
