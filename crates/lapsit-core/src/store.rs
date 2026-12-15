// Frame store

use crate::activity::Interval;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("读写失败 {path}：{source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("文件格式无效 {path}：{source}")]
    Json { path: PathBuf, source: serde_json::Error },
    #[error("未找到作品 {0}")]
    NoArtwork(String),
    #[error("帧仓库 {0} 正被另一个录制服务使用")]
    Locked(PathBuf),
    #[error("{0}")]
    Invalid(String),
}

type Result<T> = std::result::Result<T, StoreError>;

fn io_err(path: &Path) -> impl FnOnce(io::Error) -> StoreError + '_ {
    move |source| StoreError::Io { path: path.to_path_buf(), source }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtworkMeta {
    pub id: String,
    pub name: String,
    pub app: String,
    pub key: String,
    pub created_ms: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merged_into: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SessionMeta {
    pub id: String,
    pub artwork_id: String,
    pub source: String,
    pub started_ms: u64,
    pub ended_ms: Option<u64>,
    pub closed: bool,
    #[serde(default)]
    pub recovered: bool,
    pub frames: u64,
    pub active_ms: u64,
    #[serde(default)]
    pub intervals: Vec<Interval>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrameEntry {
    pub seq: u64,
    pub t_ms: u64,
    pub active_ms: u64,
    pub diff: f32,
    pub view_jump: bool,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StoredFrame {
    pub session_id: String,
    pub source: String,
    pub seq: u64,
    pub path: PathBuf,
    pub thumb_path: PathBuf,
    pub t_ms: u64,
    pub active_ms: u64,
    pub diff: f32,
    pub view_jump: bool,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    pub sessions_recovered: u32,
    pub frames_dropped: u32,
}

pub struct Store {
    root: PathBuf,
    _lock: Option<File>,
}

fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    let bytes = serde_json::to_vec_pretty(value).expect("序列化不会失败");
    write_file_synced(&tmp, &bytes)?;
    fs::rename(&tmp, path).map_err(io_err(path))
}

fn write_file_synced(path: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = File::create(path).map_err(io_err(path))?;
    f.write_all(bytes).map_err(io_err(path))?;
    f.sync_data().map_err(io_err(path))
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let bytes = fs::read(path).map_err(io_err(path))?;
    serde_json::from_slice(&bytes).map_err(|source| StoreError::Json { path: path.to_path_buf(), source })
}

fn fnv1a(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub fn format_utc_compact(ms: u64) -> String {
    let secs = ms / 1000;
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}{m:02}{d:02}-{:02}{:02}{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

fn frame_name(seq: u64) -> String {
    format!("{seq:06}.jpg")
}

impl Store {
    pub fn open(root: impl Into<PathBuf>) -> Result<(Store, RecoveryReport)> {
        let root = root.into();
        let artworks = root.join("artworks");
        fs::create_dir_all(&artworks).map_err(io_err(&artworks))?;
        let lock_path = root.join(".lock");
        let lock = OpenOptions::new().create(true).truncate(false).write(true).open(&lock_path).map_err(io_err(&lock_path))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(fs::TryLockError::WouldBlock) => return Err(StoreError::Locked(root)),
            Err(fs::TryLockError::Error(e)) => return Err(io_err(&lock_path)(e)),
        }
        let store = Store { root, _lock: Some(lock) };
        let report = store.recover()?;
        Ok((store, report))
    }

    pub fn open_read_only(root: impl Into<PathBuf>) -> Result<Store> {
        let root = root.into();
        let artworks = root.join("artworks");
        if !artworks.is_dir() {
            return Err(StoreError::Io { path: artworks, source: io::ErrorKind::NotFound.into() });
        }
        Ok(Store { root, _lock: None })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    fn artwork_dir(&self, id: &str) -> PathBuf {
        self.root.join("artworks").join(id)
    }

    fn session_dir(&self, artwork_id: &str, session_id: &str) -> PathBuf {
        self.artwork_dir(artwork_id).join("sessions").join(session_id)
    }

    pub fn artworks(&self) -> Result<Vec<ArtworkMeta>> {
        let dir = self.root.join("artworks");
        let mut out = Vec::new();
        for entry in fs::read_dir(&dir).map_err(io_err(&dir))? {
            let entry = entry.map_err(io_err(&dir))?;
            let meta = entry.path().join("artwork.json");
            if meta.exists() {
                let a = read_json::<ArtworkMeta>(&meta)?;
                if a.merged_into.is_none() {
                    out.push(a);
                }
            }
        }
        out.sort_by_key(|a| a.created_ms);
        Ok(out)
    }

    pub fn artwork(&self, id: &str) -> Result<ArtworkMeta> {
        let path = self.artwork_dir(id).join("artwork.json");
        if !path.exists() {
            return Err(StoreError::NoArtwork(id.to_string()));
        }
        read_json(&path)
    }

    pub fn find_or_create_artwork(&self, app: &str, key: &str, name: &str, now_ms: u64) -> Result<ArtworkMeta> {
        let id = format!("{:016x}", fnv1a(&format!("{}\n{}", app.to_lowercase(), key)));
        let dir = self.artwork_dir(&id);
        let path = dir.join("artwork.json");
        if path.exists() {
            return self.resolve(read_json(&path)?);
        }
        fs::create_dir_all(dir.join("sessions")).map_err(io_err(&dir))?;
        let meta = ArtworkMeta { id, name: name.to_string(), app: app.to_string(), key: key.to_string(), created_ms: now_ms, merged_into: None };
        write_json_atomic(&path, &meta)?;
        Ok(meta)
    }

    fn resolve(&self, mut meta: ArtworkMeta) -> Result<ArtworkMeta> {
        for _ in 0..8 {
            let Some(next) = meta.merged_into.clone() else { return Ok(meta) };
            let path = self.artwork_dir(&next).join("artwork.json");
            if !path.exists() {
                meta.merged_into = None;
                write_json_atomic(&self.artwork_dir(&meta.id).join("artwork.json"), &meta)?;
                fs::create_dir_all(self.artwork_dir(&meta.id).join("sessions")).map_err(io_err(&path))?;
                return Ok(meta);
            }
            meta = read_json(&path)?;
        }
        Err(StoreError::Invalid(format!("作品 {} 的合并关系存在循环", meta.id)))
    }

    fn check_id(id: &str) -> Result<()> {
        if id.is_empty() || !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(StoreError::Invalid(format!("无效的 ID：{id}")));
        }
        Ok(())
    }

    pub fn rename_artwork(&self, id: &str, name: &str) -> Result<ArtworkMeta> {
        Self::check_id(id)?;
        let name = name.trim();
        if name.is_empty() || name.chars().count() > 120 {
            return Err(StoreError::Invalid("名称不能为空，最多 120 个字符".into()));
        }
        let mut meta = self.artwork(id)?;
        meta.name = name.to_string();
        write_json_atomic(&self.artwork_dir(id).join("artwork.json"), &meta)?;
        Ok(meta)
    }

    pub fn delete_artwork(&self, id: &str) -> Result<()> {
        Self::check_id(id)?;
        let dir = self.artwork_dir(id);
        if !dir.join("artwork.json").exists() {
            return Err(StoreError::NoArtwork(id.to_string()));
        }
        fs::remove_file(dir.join("artwork.json")).map_err(io_err(&dir))?;
        fs::remove_dir_all(&dir).map_err(io_err(&dir))
    }

    pub fn delete_session(&self, artwork_id: &str, session_id: &str) -> Result<()> {
        Self::check_id(artwork_id)?;
        Self::check_id(session_id)?;
        let dir = self.session_dir(artwork_id, session_id);
        let meta_path = dir.join("session.json");
        if !meta_path.exists() {
            return Err(StoreError::Invalid(format!("未找到会话 {session_id}")));
        }
        let meta: SessionMeta = read_json(&meta_path)?;
        if !meta.closed {
            return Err(StoreError::Invalid("该会话正在录制".into()));
        }
        fs::remove_file(&meta_path).map_err(io_err(&meta_path))?;
        fs::remove_dir_all(&dir).map_err(io_err(&dir))
    }

    pub fn merge_artworks(&self, src: &str, dst: &str) -> Result<usize> {
        Self::check_id(src)?;
        Self::check_id(dst)?;
        if src == dst {
            return Err(StoreError::Invalid("不能与自身合并".into()));
        }
        let mut src_meta = self.artwork(src)?;
        let dst_meta = self.artwork(dst)?;
        if src_meta.merged_into.is_some() || dst_meta.merged_into.is_some() {
            return Err(StoreError::Invalid("作品已被合并".into()));
        }
        let mut moved = 0;
        for s in self.sessions(src)? {
            if !s.closed {
                return Err(StoreError::Invalid("该作品正在录制".into()));
            }
        }
        for mut s in self.sessions(src)? {
            let from = self.session_dir(src, &s.id);
            let mut id = s.id.clone();
            let mut n = 2;
            while self.session_dir(dst, &id).exists() {
                id = format!("{}-m{n}", s.id);
                n += 1;
            }
            let to = self.session_dir(dst, &id);
            fs::rename(&from, &to).map_err(io_err(&to))?;
            s.id = id;
            s.artwork_id = dst.to_string();
            write_json_atomic(&to.join("session.json"), &s)?;
            moved += 1;
        }
        src_meta.merged_into = Some(dst.to_string());
        write_json_atomic(&self.artwork_dir(src).join("artwork.json"), &src_meta)?;
        let _ = fs::remove_dir_all(self.artwork_dir(src).join("sessions"));
        Ok(moved)
    }

    pub fn begin_session(&self, artwork_id: &str, source: &str, now_ms: u64) -> Result<SessionWriter> {
        if !self.artwork_dir(artwork_id).join("artwork.json").exists() {
            return Err(StoreError::NoArtwork(artwork_id.to_string()));
        }
        let base = format_utc_compact(now_ms);
        let mut id = base.clone();
        let mut n = 2;
        while self.session_dir(artwork_id, &id).exists() {
            id = format!("{base}-{n}");
            n += 1;
        }
        let dir = self.session_dir(artwork_id, &id);
        for sub in ["frames", "thumbs"] {
            fs::create_dir_all(dir.join(sub)).map_err(io_err(&dir))?;
        }
        let meta = SessionMeta {
            id,
            artwork_id: artwork_id.to_string(),
            source: source.to_string(),
            started_ms: now_ms,
            ended_ms: None,
            closed: false,
            recovered: false,
            frames: 0,
            active_ms: 0,
            intervals: Vec::new(),
        };
        write_json_atomic(&dir.join("session.json"), &meta)?;
        let index_path = dir.join("index.jsonl");
        let index = OpenOptions::new().create(true).append(true).open(&index_path).map_err(io_err(&index_path))?;
        Ok(SessionWriter { dir, meta, index, next_seq: 1, last_t_ms: now_ms })
    }

    pub fn sessions(&self, artwork_id: &str) -> Result<Vec<SessionMeta>> {
        let dir = self.artwork_dir(artwork_id).join("sessions");
        if !dir.exists() {
            return Err(StoreError::NoArtwork(artwork_id.to_string()));
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(&dir).map_err(io_err(&dir))? {
            let entry = entry.map_err(io_err(&dir))?;
            let meta = entry.path().join("session.json");
            if meta.exists() {
                out.push(read_json::<SessionMeta>(&meta)?);
            }
        }
        out.sort_by(|a, b| a.started_ms.cmp(&b.started_ms).then(a.id.cmp(&b.id)));
        Ok(out)
    }

    pub fn frames(&self, artwork_id: &str) -> Result<Vec<StoredFrame>> {
        let mut out = Vec::new();
        let mut base_active = 0u64;
        for s in self.sessions(artwork_id)? {
            let dir = self.session_dir(artwork_id, &s.id);
            let (entries, _) = read_index(&dir.join("index.jsonl"))?;
            let mut last_active = 0;
            for e in entries {
                last_active = e.active_ms;
                out.push(StoredFrame {
                    session_id: s.id.clone(),
                    source: s.source.clone(),
                    seq: e.seq,
                    path: dir.join("frames").join(frame_name(e.seq)),
                    thumb_path: dir.join("thumbs").join(frame_name(e.seq)),
                    t_ms: e.t_ms,
                    active_ms: base_active + e.active_ms,
                    diff: e.diff,
                    view_jump: e.view_jump,
                    width: e.width,
                    height: e.height,
                });
            }
            base_active += s.active_ms.max(last_active);
        }
        Ok(out)
    }

    pub fn frame_at(&self, artwork_id: &str, t_ms: u64) -> Result<Option<StoredFrame>> {
        let frames = self.frames(artwork_id)?;
        let idx = frames.partition_point(|f| f.t_ms <= t_ms);
        Ok(if idx == 0 { frames.into_iter().next() } else { frames.into_iter().nth(idx - 1) })
    }

    pub fn usage_bytes(&self, artwork_id: &str) -> Result<u64> {
        fn walk(p: &Path) -> io::Result<u64> {
            let mut total = 0;
            for e in fs::read_dir(p)? {
                let e = e?;
                let md = e.metadata()?;
                total += if md.is_dir() { walk(&e.path())? } else { md.len() };
            }
            Ok(total)
        }
        let dir = self.artwork_dir(artwork_id);
        walk(&dir).map_err(io_err(&dir))
    }

    fn recover(&self) -> Result<RecoveryReport> {
        let mut report = RecoveryReport::default();
        for art in self.artworks()? {
            let dir = self.artwork_dir(&art.id).join("sessions");
            let Ok(rd) = fs::read_dir(&dir) else { continue };
            for entry in rd.flatten() {
                let sdir = entry.path();
                let meta_path = sdir.join("session.json");
                if !meta_path.exists() {
                    continue;
                }
                let mut meta: SessionMeta = read_json(&meta_path)?;
                if meta.closed {
                    continue;
                }
                report.frames_dropped += repair_session_dir(&sdir)?;
                let (entries, _) = read_index(&sdir.join("index.jsonl"))?;
                meta.frames = entries.len() as u64;
                meta.active_ms = entries.last().map(|e| e.active_ms).unwrap_or(meta.active_ms);
                meta.ended_ms = Some(entries.last().map(|e| e.t_ms).unwrap_or(meta.started_ms));
                meta.closed = true;
                meta.recovered = true;
                write_json_atomic(&meta_path, &meta)?;
                report.sessions_recovered += 1;
            }
        }
        Ok(report)
    }
}

fn read_index(path: &Path) -> Result<(Vec<FrameEntry>, u64)> {
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((Vec::new(), 0)),
        Err(e) => return Err(io_err(path)(e)),
    };
    let mut reader = BufReader::new(f);
    let mut entries = Vec::new();
    let mut good_end = 0u64;
    let mut pos = 0u64;
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line).map_err(io_err(path))?;
        if n == 0 {
            break;
        }
        pos += n as u64;
        if !line.ends_with('\n') {
            break;
        }
        match serde_json::from_str::<FrameEntry>(line.trim_end()) {
            Ok(e) => {
                entries.push(e);
                good_end = pos;
            }
            Err(_) => break,
        }
    }
    Ok((entries, good_end))
}

fn repair_session_dir(dir: &Path) -> Result<u32> {
    for sub in ["frames", "thumbs"] {
        let d = dir.join(sub);
        if let Ok(rd) = fs::read_dir(&d) {
            for e in rd.flatten() {
                if e.path().extension().is_some_and(|x| x == "tmp") {
                    let _ = fs::remove_file(e.path());
                }
            }
        }
    }
    let index_path = dir.join("index.jsonl");
    let (entries, good_end) = read_index(&index_path)?;
    let file_len = fs::metadata(&index_path).map(|m| m.len()).unwrap_or(0);
    let kept: Vec<FrameEntry> =
        entries.iter().filter(|e| dir.join("frames").join(frame_name(e.seq)).exists()).cloned().collect();
    let dropped = (entries.len() - kept.len()) as u32;
    if dropped > 0 || good_end != file_len {
        rewrite_index(&index_path, &kept)?;
    }
    Ok(dropped)
}

fn rewrite_index(path: &Path, entries: &[FrameEntry]) -> Result<()> {
    let mut buf = Vec::new();
    for e in entries {
        serde_json::to_writer(&mut buf, e).expect("序列化不会失败");
        buf.push(b'\n');
    }
    let tmp = path.with_extension("jsonl.tmp");
    write_file_synced(&tmp, &buf)?;
    fs::rename(&tmp, path).map_err(io_err(path))
}

pub struct SessionWriter {
    dir: PathBuf,
    meta: SessionMeta,
    index: File,
    next_seq: u64,
    last_t_ms: u64,
}

pub struct NewFrame<'a> {
    pub jpeg: &'a [u8],
    pub thumb_jpeg: &'a [u8],
    pub t_ms: u64,
    pub active_ms: u64,
    pub diff: f32,
    pub view_jump: bool,
    pub width: u32,
    pub height: u32,
}

impl SessionWriter {
    pub fn meta(&self) -> &SessionMeta {
        &self.meta
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn append(&mut self, f: NewFrame<'_>) -> Result<FrameEntry> {
        let seq = self.next_seq;
        let name = frame_name(seq);
        for (sub, bytes) in [("frames", f.jpeg), ("thumbs", f.thumb_jpeg)] {
            let path = self.dir.join(sub).join(&name);
            let tmp = path.with_extension("jpg.tmp");
            write_file_synced(&tmp, bytes)?;
            fs::rename(&tmp, &path).map_err(io_err(&path))?;
        }
        let entry = FrameEntry {
            seq,
            t_ms: f.t_ms,
            active_ms: f.active_ms,
            diff: f.diff,
            view_jump: f.view_jump,
            width: f.width,
            height: f.height,
        };
        let mut line = serde_json::to_vec(&entry).expect("序列化不会失败");
        line.push(b'\n');
        let index_path = self.dir.join("index.jsonl");
        self.index.write_all(&line).map_err(io_err(&index_path))?;
        self.index.sync_data().map_err(io_err(&index_path))?;
        self.next_seq += 1;
        self.last_t_ms = f.t_ms;
        self.meta.frames += 1;
        self.meta.active_ms = f.active_ms;
        Ok(entry)
    }

    pub fn checkpoint(&mut self, active_ms: u64, intervals: &[Interval]) -> Result<()> {
        self.meta.active_ms = active_ms;
        self.meta.intervals = intervals.to_vec();
        write_json_atomic(&self.dir.join("session.json"), &self.meta)
    }

    pub fn drop_since(&mut self, cutoff_ms: u64) -> Result<usize> {
        let index_path = self.dir.join("index.jsonl");
        let (entries, _) = read_index(&index_path)?;
        let (keep, gone): (Vec<_>, Vec<_>) = entries.into_iter().partition(|e| e.t_ms < cutoff_ms);
        if gone.is_empty() {
            return Ok(0);
        }
        rewrite_index(&index_path, &keep)?;
        self.index = OpenOptions::new().append(true).open(&index_path).map_err(io_err(&index_path))?;
        for e in &gone {
            for sub in ["frames", "thumbs"] {
                let _ = fs::remove_file(self.dir.join(sub).join(frame_name(e.seq)));
            }
        }
        self.meta.frames = keep.len() as u64;
        self.meta.intervals.retain(|i| i.start_ms < cutoff_ms);
        for i in &mut self.meta.intervals {
            i.end_ms = i.end_ms.min(cutoff_ms);
        }
        write_json_atomic(&self.dir.join("session.json"), &self.meta)?;
        Ok(gone.len())
    }

    pub fn close(mut self, now_ms: u64, active_ms: u64, intervals: Vec<Interval>) -> Result<SessionMeta> {
        self.meta.ended_ms = Some(now_ms.max(self.last_t_ms));
        self.meta.active_ms = active_ms;
        self.meta.intervals = intervals;
        self.meta.closed = true;
        write_json_atomic(&self.dir.join("session.json"), &self.meta)?;
        Ok(self.meta)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn add(w: &mut SessionWriter, t: u64, active: u64) -> FrameEntry {
        w.append(NewFrame {
            jpeg: b"jpeg",
            thumb_jpeg: b"thumb",
            t_ms: t,
            active_ms: active,
            diff: 0.1,
            view_jump: false,
            width: 10,
            height: 10,
        })
        .unwrap()
    }

    #[test]
    fn utc_format() {
        assert_eq!(format_utc_compact(0), "19700101-000000");
        assert_eq!(format_utc_compact(1_796_101_123_000), "20261201-045843");
        assert_eq!(format_utc_compact(951_782_400_000), "20000229-000000");
    }

    #[test]
    fn same_key_same_artwork() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = Store::open(dir.path()).unwrap();
        let a = s.find_or_create_artwork("Photoshop.exe", "sky.psd", "Sky.psd", 1).unwrap();
        let b = s.find_or_create_artwork("photoshop.exe", "sky.psd", "Sky.psd", 2).unwrap();
        let c = s.find_or_create_artwork("krita.exe", "sky.psd", "Sky.psd", 3).unwrap();
        assert_eq!(a, b);
        assert_ne!(a.id, c.id);
        assert_eq!(s.artworks().unwrap().len(), 2);
    }

    #[test]
    fn sessions_chain_into_one_timeline() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = Store::open(dir.path()).unwrap();
        let art = s.find_or_create_artwork("ps", "k", "K", 0).unwrap();
        let mut w = s.begin_session(&art.id, "window", 1_000).unwrap();
        add(&mut w, 1_000, 0);
        add(&mut w, 3_000, 2_000);
        w.close(4_000, 3_000, vec![Interval { start_ms: 1_000, end_ms: 4_000 }]).unwrap();
        let mut w = s.begin_session(&art.id, "window", 90_000_000).unwrap();
        add(&mut w, 90_000_000, 0);
        add(&mut w, 90_002_000, 2_000);
        w.close(90_002_000, 2_000, vec![]).unwrap();

        let frames = s.frames(&art.id).unwrap();
        assert_eq!(frames.len(), 4);
        assert_eq!(frames.iter().map(|f| f.active_ms).collect::<Vec<_>>(), vec![0, 2_000, 3_000, 5_000]);
        assert!(frames[0].path.exists());
        assert_eq!(s.frame_at(&art.id, 50_000).unwrap().unwrap().t_ms, 3_000);
        assert_eq!(s.frame_at(&art.id, 0).unwrap().unwrap().t_ms, 1_000);
        assert!(s.usage_bytes(&art.id).unwrap() > 0);
    }

    #[test]
    fn crash_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let art_id;
        let sdir;
        {
            let (s, _) = Store::open(dir.path()).unwrap();
            let art = s.find_or_create_artwork("ps", "k", "K", 0).unwrap();
            art_id = art.id.clone();
            let mut w = s.begin_session(&art.id, "window", 1_000).unwrap();
            add(&mut w, 1_000, 0);
            add(&mut w, 3_000, 2_000);
            add(&mut w, 5_000, 4_000);
            sdir = w.dir().to_path_buf();
            fs::remove_file(sdir.join("frames/000003.jpg")).unwrap();
            let mut idx = OpenOptions::new().append(true).open(sdir.join("index.jsonl")).unwrap();
            idx.write_all(b"{\"seq\":4,\"t_ms\":").unwrap();
            fs::write(sdir.join("frames/000004.jpg.tmp"), b"half").unwrap();
            std::mem::forget(w);
        }
        let (s, report) = Store::open(dir.path()).unwrap();
        assert_eq!(report, RecoveryReport { sessions_recovered: 1, frames_dropped: 1 });
        let sess = &s.sessions(&art_id).unwrap()[0];
        assert!(sess.closed && sess.recovered);
        assert_eq!(sess.frames, 2);
        assert_eq!(sess.ended_ms, Some(3_000));
        assert_eq!(sess.active_ms, 2_000);
        assert!(!sdir.join("frames/000004.jpg.tmp").exists());
        assert_eq!(s.frames(&art_id).unwrap().len(), 2);
        drop(s);
        let (_, again) = Store::open(dir.path()).unwrap();
        assert_eq!(again, RecoveryReport::default());
    }

    #[test]
    fn drop_recent_minutes() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = Store::open(dir.path()).unwrap();
        let art = s.find_or_create_artwork("ps", "k", "K", 0).unwrap();
        let mut w = s.begin_session(&art.id, "window", 0).unwrap();
        for i in 0..5 {
            add(&mut w, i * 60_000, i * 60_000);
        }
        assert_eq!(w.drop_since(180_000).unwrap(), 2);
        let e = add(&mut w, 400_000, 200_000);
        assert_eq!(e.seq, 6);
        w.close(400_000, 200_000, vec![]).unwrap();
        let frames = s.frames(&art.id).unwrap();
        assert_eq!(frames.iter().map(|f| f.seq).collect::<Vec<_>>(), vec![1, 2, 3, 6]);
        assert!(!dir.path().join("artworks").join(&art.id).join("sessions").join(&frames[0].session_id).join("frames/000004.jpg").exists());
    }

    #[test]
    fn single_writer_lock() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = Store::open(dir.path()).unwrap();
        let art = s.find_or_create_artwork("ps", "k", "K", 0).unwrap();
        let mut w = s.begin_session(&art.id, "window", 0).unwrap();
        add(&mut w, 0, 0);
        assert!(matches!(Store::open(dir.path()), Err(StoreError::Locked(_))));
        let ro = Store::open_read_only(dir.path()).unwrap();
        assert_eq!(ro.frames(&art.id).unwrap().len(), 1);
        assert!(!ro.sessions(&art.id).unwrap()[0].closed);
        drop(w);
        drop(s);
        assert!(Store::open(dir.path()).is_ok());
    }

    #[test]
    fn duplicate_session_start_gets_suffix() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = Store::open(dir.path()).unwrap();
        let art = s.find_or_create_artwork("ps", "k", "K", 0).unwrap();
        let a = s.begin_session(&art.id, "window", 5_000).unwrap();
        let b = s.begin_session(&art.id, "window", 5_000).unwrap();
        assert_ne!(a.meta().id, b.meta().id);
        assert!(s.begin_session("nope", "window", 0).is_err());
    }

    #[test]
    fn rename_delete_and_merge() {
        let dir = tempfile::tempdir().unwrap();
        let (s, _) = Store::open(dir.path()).unwrap();
        let untitled = s.find_or_create_artwork("ps", "untitled-1#7", "未标题-1", 0).unwrap();
        let saved = s.find_or_create_artwork("ps", "sky.psd", "sky.psd", 0).unwrap();
        let mut w = s.begin_session(&untitled.id, "ps-plugin", 1_000).unwrap();
        add(&mut w, 1_000, 0);
        add(&mut w, 2_000, 1_000);
        w.close(2_000, 1_000, vec![]).unwrap();
        let mut w = s.begin_session(&saved.id, "ps-plugin", 10_000).unwrap();
        add(&mut w, 10_000, 0);
        assert!(s.merge_artworks(&saved.id, &untitled.id).is_err());
        w.close(10_000, 500, vec![]).unwrap();

        assert_eq!(s.rename_artwork(&saved.id, "  天空  ").unwrap().name, "天空");
        assert!(s.rename_artwork(&saved.id, " ").is_err());
        assert!(s.rename_artwork("../x", "a").is_err());

        assert_eq!(s.merge_artworks(&untitled.id, &saved.id).unwrap(), 1);
        assert!(s.merge_artworks(&saved.id, &saved.id).is_err());
        let arts = s.artworks().unwrap();
        assert_eq!(arts.len(), 1);
        assert_eq!(arts[0].name, "天空");
        let frames = s.frames(&saved.id).unwrap();
        assert_eq!(frames.iter().map(|f| f.t_ms).collect::<Vec<_>>(), vec![1_000, 2_000, 10_000]);
        assert_eq!(frames.last().unwrap().active_ms, 1_000);
        assert!(frames.iter().all(|f| f.path.exists()));
        assert_eq!(s.find_or_create_artwork("ps", "untitled-1#7", "未标题-1", 99).unwrap().id, saved.id);

        let sess = s.sessions(&saved.id).unwrap();
        s.delete_session(&saved.id, &sess[0].id).unwrap();
        assert_eq!(s.frames(&saved.id).unwrap().len(), 1);
        s.delete_artwork(&saved.id).unwrap();
        assert!(s.artworks().unwrap().is_empty());
        let again = s.find_or_create_artwork("ps", "untitled-1#7", "未标题-1", 100).unwrap();
        assert_eq!(again.id, untitled.id);
        assert!(again.merged_into.is_none());
        assert!(s.begin_session(&again.id, "window", 200).is_ok());
    }
}
