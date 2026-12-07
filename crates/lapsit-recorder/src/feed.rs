//! 给 Artikit 主页上的 Lapsit 小组件写摘要：公共目录 `shared/lapsit/feed.json`，缩略图在 `shared/lapsit/thumbs/`。
//!
//! 格式和校验在 Artikit 仓库 `src/widgets/lapsit-feed.ts`：
//! - 最近录过的 24 张作品：名字、软件、活跃时长、帧数、封面（最新一帧，长边 480）、过程帧（均匀取 8 张，用帧仓库里的 256 缩略图）
//! - 最近 400 天的绘画时长，按 UTC 小时记 `[小时序号, 软件序号, 秒]`，按本地日期分天由 Artikit 算（这里不用管时区）
//! - 正在录的作品 id（`current`）
//!
//! 录制服务在启动、换作品、会话结束、录制中每分钟时写一次（见 artikit.rs）；应用在重命名、合并、删除作品后也写一次。
//! 只读帧仓库（不拿锁）。缩略图文件名带帧号，内容不会变：已经有的不再写，没人引用的过一会儿清掉。
//! 所有写入都是先写同目录的 `.` 开头的临时文件再改名，Artikit 不会读到写了一半的文件。

use lapsit_core::activity::Interval;
use lapsit_core::frame::{Frame, PixelFormat};
use lapsit_core::store::{ArtworkMeta, SessionMeta, Store, StoredFrame};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const MAX_ARTWORKS: usize = 24;
const PROCESS_FRAMES: usize = 8;
const COVER_EDGE: u32 = 480;
const HOUR: u64 = 3_600_000;
const KEEP_DAYS: u64 = 400;
/// Artikit 那边最多读这么多行
const MAX_HOUR_ROWS: usize = 20_000;
/// 没人引用的缩略图过这么久才删（应用和录制服务可能同时在写）
const STALE: Duration = Duration::from_secs(600);

/// 软件的显示名，和应用界面上的一样（app/src/format.ts 的 appName）
pub fn app_display_name(process: &str) -> String {
    match process.to_ascii_lowercase().as_str() {
        "photoshop.exe" => "Photoshop".into(),
        "sai2.exe" => "SAI 2".into(),
        "sai.exe" => "SAI".into(),
        "clipstudiopaint.exe" => "Clip Studio Paint".into(),
        "krita.exe" => "Krita".into(),
        _ => {
            let p = process.trim();
            p.strip_suffix(".exe").or_else(|| p.strip_suffix(".EXE")).unwrap_or(p).to_string()
        }
    }
}

/// 文件名里只留字母、数字、`-`
fn safe(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c.to_ascii_lowercase() } else { '-' }).collect()
}

/// 一次会话的活跃区间；老版本没记区间的，当作从开始起连续画了 active_ms。
/// 正在录的会话：session.json 里只有已经结束的区间，正在画的这一段只算进了 active_ms，补成截至 now 的一段
fn intervals_of(s: &SessionMeta, now: u64) -> Vec<Interval> {
    let mut out = s.intervals.clone();
    let listed: u64 = out.iter().map(|i| i.end_ms.saturating_sub(i.start_ms)).sum();
    let missing = s.active_ms.saturating_sub(listed);
    if missing > 0 {
        if s.closed {
            if out.is_empty() {
                out.push(Interval { start_ms: s.started_ms, end_ms: s.started_ms + s.active_ms });
            }
        } else {
            let after = out.last().map(|i| i.end_ms).unwrap_or(s.started_ms);
            let end = now.max(after + missing);
            out.push(Interval { start_ms: end - missing, end_ms: end });
        }
    }
    out
}

/// 按小时切：(UTC 小时序号, 秒)
pub fn split_hours(iv: &Interval) -> Vec<(u64, u64)> {
    let mut out = Vec::new();
    let mut t = iv.start_ms;
    while t < iv.end_ms {
        let h = t / HOUR;
        let end = iv.end_ms.min((h + 1) * HOUR);
        let secs = (end - t) / 1000;
        if secs > 0 {
            out.push((h, secs));
        }
        t = end;
    }
    out
}

/// 某张作品最后一次在画的时刻（不读帧索引）
fn last_ms(a: &ArtworkMeta, sessions: &[SessionMeta]) -> u64 {
    sessions
        .iter()
        .map(|s| s.ended_ms.unwrap_or(s.started_ms).max(s.intervals.last().map(|i| i.end_ms).unwrap_or(0)))
        .max()
        .unwrap_or(a.created_ms)
}

/// 从全部帧里均匀取 n 张（第一张和最后一张一定在）
pub fn spread<T: Clone>(list: &[T], n: usize) -> Vec<T> {
    if list.len() <= n {
        return list.to_vec();
    }
    (0..n).map(|i| list[(i * (list.len() - 1) + (n - 1) / 2) / (n - 1)].clone()).collect()
}

fn frame_key(artwork: &str, f: &StoredFrame) -> String {
    format!("{}-{}-{}", safe(artwork), safe(&f.session_id), f.seq)
}

/// 一张作品的图：封面和过程帧的文件名、画布尺寸。按会话数和帧数缓存，没变就不再读帧索引
#[derive(Clone, Default)]
struct Pictures {
    sig: (usize, u64, u64),
    cover: Option<String>,
    process: Vec<String>,
    width: u32,
    height: u32,
    frames: usize,
    last_t: u64,
}

pub struct FeedWriter {
    /// shared/lapsit
    dir: PathBuf,
    /// Lapsit 的数据目录（软件图标缓存 app-icons/ 在这里，应用写的）
    data_dir: PathBuf,
    cache: HashMap<String, Pictures>,
}

impl FeedWriter {
    /// Artikit 公共目录不存在（没装 Artikit 也没装 Lapsit 应用）时返回 None
    pub fn new(artikit_root: &Path, data_dir: &Path) -> Option<Self> {
        artikit_root.is_dir().then(|| FeedWriter {
            dir: artikit_root.join("shared").join("lapsit"),
            data_dir: data_dir.to_path_buf(),
            cache: HashMap::new(),
        })
    }

    pub fn thumbs_dir(&self) -> PathBuf {
        self.dir.join("thumbs")
    }

    /// 重写摘要。current 是正在录（或暂停中）的作品
    pub fn write(&mut self, store: &Store, current: Option<&str>, now: u64) -> anyhow::Result<()> {
        let thumbs = self.thumbs_dir();
        std::fs::create_dir_all(&thumbs)?;
        let mut referenced: HashSet<String> = HashSet::new();

        // 所有作品的会话（只读 session.json，便宜）
        let mut all: Vec<(ArtworkMeta, Vec<SessionMeta>, u64)> = Vec::new();
        for a in store.artworks()? {
            match store.sessions(&a.id) {
                Ok(s) => {
                    let last = last_ms(&a, &s);
                    all.push((a, s, last));
                }
                Err(e) => crate::log!("Artikit 摘要：读作品 {} 的会话失败：{e}", a.id),
            }
        }
        all.sort_by_key(|(_, _, last)| std::cmp::Reverse(*last));

        // 绘画时长：按 (小时, 软件) 累计
        let from = now.saturating_sub(KEEP_DAYS * 24 * HOUR);
        let mut by_app: HashMap<String, u64> = HashMap::new();
        let mut buckets: BTreeMap<(u64, String), u64> = BTreeMap::new();
        for (a, sessions, _) in &all {
            for s in sessions {
                for iv in intervals_of(s, now) {
                    if iv.end_ms <= from {
                        continue;
                    }
                    let iv = Interval { start_ms: iv.start_ms.max(from), end_ms: iv.end_ms.min(now.max(iv.start_ms)) };
                    for (h, secs) in split_hours(&iv) {
                        *buckets.entry((h, a.app.to_ascii_lowercase())).or_default() += secs;
                        *by_app.entry(a.app.to_ascii_lowercase()).or_default() += secs;
                    }
                }
            }
        }
        // 软件按画得多到少排；只出现在作品里、没有时长的排在后面
        let mut apps: Vec<(String, String)> = Vec::new(); // (小写进程名, 原进程名)
        let mut order: Vec<(&String, &u64)> = by_app.iter().collect();
        order.sort_by(|x, y| y.1.cmp(x.1).then(x.0.cmp(y.0)));
        for (p, _) in order {
            let orig = all
                .iter()
                .find(|(a, _, _)| a.app.eq_ignore_ascii_case(p))
                .map(|(a, _, _)| a.app.clone())
                .unwrap_or_else(|| p.clone());
            apps.push((p.clone(), orig));
        }
        for (a, _, _) in all.iter().take(MAX_ARTWORKS) {
            if !apps.iter().any(|(p, _)| p.eq_ignore_ascii_case(&a.app)) {
                apps.push((a.app.to_ascii_lowercase(), a.app.clone()));
            }
        }
        apps.truncate(32);
        let app_index = |process: &str| {
            apps.iter().position(|(p, _)| p.eq_ignore_ascii_case(process)).map(|i| i as i64).unwrap_or(-1)
        };

        let mut hours: Vec<serde_json::Value> = buckets
            .iter()
            .filter_map(|((h, app), secs)| {
                let i = app_index(app);
                (i >= 0).then(|| json!([h, i, (*secs).min(3600)]))
            })
            .collect();
        if hours.len() > MAX_HOUR_ROWS {
            hours.drain(..hours.len() - MAX_HOUR_ROWS);
        }

        // 软件图标：应用缓存的 app-icons/<进程名>.png，复制成 thumbs/app-<进程名>.png
        let mut app_rows = Vec::new();
        for (lower, orig) in &apps {
            let src = self.data_dir.join("app-icons").join(format!("{lower}.png"));
            let name = format!("app-{}.png", safe(lower));
            let icon = if src.is_file() && copy_if_newer(&src, &thumbs.join(&name)).is_ok() {
                referenced.insert(name.clone());
                Some(name)
            } else {
                None
            };
            app_rows.push(json!({ "name": app_display_name(orig), "icon": icon }));
        }

        // 最近的作品：封面和过程帧
        let mut artworks = Vec::new();
        let live: HashSet<&str> = all.iter().take(MAX_ARTWORKS).map(|(a, _, _)| a.id.as_str()).collect();
        self.cache.retain(|id, _| live.contains(id.as_str()));
        for (a, sessions, last) in all.iter().take(MAX_ARTWORKS) {
            let sig = (sessions.len(), sessions.iter().map(|s| s.frames).sum::<u64>(), *last);
            let is_current = current == Some(a.id.as_str());
            let pics = match self.cache.get(&a.id) {
                Some(p) if p.sig == sig && !is_current => p.clone(),
                _ => {
                    let p = self.pictures(store, &a.id, sig).unwrap_or_else(|e| {
                        crate::log!("Artikit 摘要：作品 {} 的缩略图没写成：{e:#}", a.id);
                        Pictures { sig, ..Default::default() }
                    });
                    self.cache.insert(a.id.clone(), p.clone());
                    p
                }
            };
            referenced.extend(pics.cover.iter().cloned());
            referenced.extend(pics.process.iter().cloned());
            let active: u64 = sessions.iter().map(|s| s.active_ms).sum();
            artworks.push(json!({
                "id": a.id,
                "name": a.name,
                "app": app_index(&a.app),
                "createdMs": a.created_ms,
                "lastMs": (*last).max(pics.last_t),
                "activeMs": active,
                "frames": pics.frames.max(sig.1 as usize),
                "sessions": sessions.len(),
                "cover": pics.cover,
                "process": pics.process,
                "width": pics.width,
                "height": pics.height,
            }));
        }

        let current = current.filter(|c| all.iter().any(|(a, _, _)| a.id == *c));
        let feed = json!({
            "version": 1,
            "updatedAt": now,
            "total": all.len(),
            "artworks": artworks,
            "apps": app_rows,
            "hours": hours,
            "current": current,
        });
        write_atomic(&self.dir.join("feed.json"), &serde_json::to_vec(&feed)?)?;
        sweep(&thumbs, &referenced);
        Ok(())
    }

    /// 读一张作品的帧索引，写封面和过程帧（已经有的不再写）
    fn pictures(&self, store: &Store, id: &str, sig: (usize, u64, u64)) -> anyhow::Result<Pictures> {
        let frames = store.frames(id)?;
        // 有画布帧（插件读的）时只用画布帧，和应用里的封面一致
        let canvas = frames.iter().any(|f| f.source != "window");
        let frames: Vec<StoredFrame> = frames.into_iter().filter(|f| !canvas || f.source != "window").collect();
        let Some(last) = frames.last() else {
            return Ok(Pictures { sig, ..Default::default() });
        };
        let thumbs = self.thumbs_dir();
        let cover_name = format!("c-{}.jpg", frame_key(id, last));
        let cover_path = thumbs.join(&cover_name);
        let cover = if cover_path.is_file() || write_cover(&last.path, &cover_path).is_ok() {
            Some(cover_name)
        } else if last.thumb_path.is_file() && copy_if_newer(&last.thumb_path, &cover_path).is_ok() {
            // 原图读不了（还在写、坏了）：先用小缩略图
            Some(cover_name)
        } else {
            None
        };
        let mut process = Vec::new();
        for f in spread(&frames, PROCESS_FRAMES) {
            let name = format!("p-{}.jpg", frame_key(id, &f));
            let dst = thumbs.join(&name);
            if dst.is_file() || copy_if_newer(&f.thumb_path, &dst).is_ok() {
                process.push(name);
            }
        }
        Ok(Pictures {
            sig,
            cover,
            process,
            width: last.width,
            height: last.height,
            frames: frames.len(),
            last_t: last.t_ms,
        })
    }
}

/// 原图缩到长边 480 再存 JPEG（DCT 域先缩到接近的大小，大画布也很快）
fn write_cover(src: &Path, dst: &Path) -> anyhow::Result<()> {
    let bytes = std::fs::read(src)?;
    let mut dec = jpeg_decoder::Decoder::new(&bytes[..]);
    dec.read_info()?;
    let info = dec.info().ok_or_else(|| anyhow::anyhow!("读不到 JPEG 信息"))?;
    let long = info.width.max(info.height).max(1);
    let k = (long / COVER_EDGE as u16).max(1);
    dec.scale(info.width / k, info.height / k)?;
    let px = dec.decode()?;
    let info = dec.info().ok_or_else(|| anyhow::anyhow!("读不到 JPEG 信息"))?;
    let (w, h) = (info.width as u32, info.height as u32);
    let rgba: Vec<u8> = match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            px.as_chunks::<3>().0.iter().flat_map(|&[r, g, b]| [r, g, b, 255]).collect()
        }
        jpeg_decoder::PixelFormat::L8 => px.iter().flat_map(|&l| [l, l, l, 255]).collect(),
        other => anyhow::bail!("不支持的 JPEG 像素格式 {other:?}"),
    };
    let frame = Frame::new(w, h, PixelFormat::Rgba8, rgba)?;
    let jpeg = frame.downscale_fit(COVER_EDGE).encode_jpeg(82)?;
    Ok(write_atomic(dst, &jpeg)?)
}

fn copy_if_newer(src: &Path, dst: &Path) -> std::io::Result<()> {
    let newer =
        match (std::fs::metadata(src).and_then(|m| m.modified()), std::fs::metadata(dst).and_then(|m| m.modified())) {
            (Ok(a), Ok(b)) => a > b,
            _ => true,
        };
    if newer {
        write_atomic(dst, &std::fs::read(src)?)?;
    }
    Ok(())
}

/// 删掉没人引用、而且放了一阵的缩略图
fn sweep(dir: &Path, keep: &HashSet<String>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    let now = SystemTime::now();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if keep.contains(&name) {
            continue;
        }
        let old =
            e.metadata().and_then(|m| m.modified()).is_ok_and(|t| now.duration_since(t).unwrap_or_default() > STALE);
        if old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let dir = path.parent().ok_or_else(|| std::io::Error::other("路径没有上级目录"))?;
    std::fs::create_dir_all(dir)?;
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// 应用里改了作品库（重命名、合并、删除）后重写一次。正在录的作品沿用上一份摘要里的
pub fn refresh(artikit_root: &Path, data_dir: &Path, store_dir: &Path) -> anyhow::Result<()> {
    let Some(mut w) = FeedWriter::new(artikit_root, data_dir) else { return Ok(()) };
    let store = Store::open_read_only(store_dir)?;
    let current = std::fs::read(w.dir.join("feed.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
        .and_then(|v| v["current"].as_str().map(str::to_string));
    w.write(&store, current.as_deref(), lapsit_core::now_ms())
}

#[cfg(test)]
mod tests {
    use super::*;
    use lapsit_core::store::NewFrame;

    #[test]
    fn hours_split_at_boundaries() {
        let iv = Interval { start_ms: 10 * HOUR - 30 * 60_000, end_ms: 11 * HOUR + 15 * 60_000 };
        assert_eq!(split_hours(&iv), vec![(9, 1800), (10, 3600), (11, 900)]);
        assert!(split_hours(&Interval { start_ms: 5, end_ms: 5 }).is_empty());
    }

    #[test]
    fn open_session_counts_the_current_stretch() {
        let mut s = SessionMeta {
            id: "s".into(),
            artwork_id: "a".into(),
            source: "window".into(),
            started_ms: 0,
            ended_ms: None,
            closed: false,
            recovered: false,
            frames: 0,
            active_ms: 50 * 60_000,
            intervals: vec![Interval { start_ms: 0, end_ms: 20 * 60_000 }],
        };
        let now = 2 * HOUR;
        let ivs = intervals_of(&s, now);
        assert_eq!(ivs.len(), 2);
        assert_eq!(ivs[1], Interval { start_ms: now - 30 * 60_000, end_ms: now });
        // 结束了的会话以记下的区间为准；老版本没有区间时当作从开始连续画
        s.closed = true;
        assert_eq!(intervals_of(&s, now).len(), 1);
        s.intervals.clear();
        assert_eq!(intervals_of(&s, now), vec![Interval { start_ms: 0, end_ms: 50 * 60_000 }]);
    }

    #[test]
    fn spread_keeps_ends() {
        assert_eq!(spread(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9], 4), vec![0, 3, 6, 9]);
        assert_eq!(spread(&[1, 2], 8), vec![1, 2]);
    }

    #[test]
    fn display_names() {
        assert_eq!(app_display_name("Photoshop.exe"), "Photoshop");
        assert_eq!(app_display_name("FireAlpaca.exe"), "FireAlpaca");
    }

    fn jpeg(w: u32, h: u32, shade: u8) -> Vec<u8> {
        let data = (0..w * h).flat_map(|i| [shade, (i % 251) as u8, 90, 255]).collect();
        Frame::new(w, h, PixelFormat::Rgba8, data).unwrap().encode_jpeg(80).unwrap()
    }

    #[test]
    fn writes_feed_and_thumbs() {
        let tmp = tempfile::tempdir().unwrap();
        let store_dir = tmp.path().join("store");
        let artikit = tmp.path().join("Artikit");
        let data = tmp.path().join("data");
        std::fs::create_dir_all(&artikit).unwrap();
        std::fs::create_dir_all(data.join("app-icons")).unwrap();
        std::fs::write(data.join("app-icons").join("photoshop.exe.png"), b"png").unwrap();

        let (store, _) = Store::open(&store_dir).unwrap();
        let t0 = 1_800_000_000_000u64;
        let a = store.find_or_create_artwork("Photoshop.exe", "sky.psd", "sky.psd", t0).unwrap();
        let mut s = store.begin_session(&a.id, "ps-plugin", t0).unwrap();
        for i in 0..12u64 {
            let full = jpeg(1200, 800, (i * 20) as u8);
            let thumb = jpeg(240, 160, (i * 20) as u8);
            s.append(NewFrame {
                jpeg: &full,
                thumb_jpeg: &thumb,
                t_ms: t0 + i * 60_000,
                active_ms: i * 60_000,
                diff: 0.1,
                view_jump: false,
                width: 1200,
                height: 800,
            })
            .unwrap();
        }
        s.close(t0 + 12 * 60_000, 11 * 60_000, vec![Interval { start_ms: t0, end_ms: t0 + 11 * 60_000 }]).unwrap();
        let b = store.find_or_create_artwork("krita.exe", "cat.kra", "cat.kra", t0).unwrap();
        let s = store.begin_session(&b.id, "window", t0 + 3 * HOUR).unwrap();
        s.close(
            t0 + 4 * HOUR,
            30 * 60_000,
            vec![Interval { start_ms: t0 + 3 * HOUR, end_ms: t0 + 3 * HOUR + 30 * 60_000 }],
        )
        .unwrap();

        let mut w = FeedWriter::new(&artikit, &data).unwrap();
        w.write(&store, Some(&a.id), t0 + 5 * HOUR).unwrap();
        let feed: serde_json::Value =
            serde_json::from_slice(&std::fs::read(artikit.join("shared/lapsit/feed.json")).unwrap()).unwrap();
        assert_eq!(feed["version"], 1);
        assert_eq!(feed["total"], 2);
        assert_eq!(feed["current"], a.id.as_str());
        // 最近画的在前：cat.kra 后画
        assert_eq!(feed["artworks"][0]["name"], "cat.kra");
        let sky = &feed["artworks"][1];
        assert_eq!(sky["frames"], 12);
        assert_eq!(sky["activeMs"], 11 * 60_000);
        assert_eq!(sky["width"], 1200);
        assert_eq!(sky["process"].as_array().unwrap().len(), PROCESS_FRAMES);
        let cover = sky["cover"].as_str().unwrap();
        let cover_bytes = std::fs::read(artikit.join("shared/lapsit/thumbs").join(cover)).unwrap();
        let mut dec = jpeg_decoder::Decoder::new(&cover_bytes[..]);
        dec.read_info().unwrap();
        assert_eq!(dec.info().unwrap().width, 480, "封面长边 480");
        // 软件按画得多到少：Krita 30 分钟在前；Photoshop 有缓存的图标
        assert_eq!(feed["apps"][0]["name"], "Krita");
        assert_eq!(feed["apps"][0]["icon"], serde_json::Value::Null);
        assert_eq!(feed["apps"][1]["name"], "Photoshop");
        assert_eq!(feed["apps"][1]["icon"], "app-photoshop-exe.png");
        assert_eq!(sky["app"], 1);
        let total: u64 = feed["hours"].as_array().unwrap().iter().map(|r| r[2].as_u64().unwrap()).sum();
        assert_eq!(total, 11 * 60 + 30 * 60);
        // 文件名只用 Artikit 认的字符
        for f in std::fs::read_dir(artikit.join("shared/lapsit/thumbs")).unwrap() {
            let n = f.unwrap().file_name().to_string_lossy().into_owned();
            assert!(n.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)), "{n}");
        }
        // 再写一次：没变的作品走缓存，结果一样
        w.write(&store, None, t0 + 5 * HOUR).unwrap();
        let again: serde_json::Value =
            serde_json::from_slice(&std::fs::read(artikit.join("shared/lapsit/feed.json")).unwrap()).unwrap();
        assert_eq!(again["artworks"], feed["artworks"]);
        assert_eq!(again["current"], serde_json::Value::Null);
    }

    #[test]
    fn no_artikit_no_feed() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(FeedWriter::new(&tmp.path().join("nope"), tmp.path()).is_none());
    }
}
