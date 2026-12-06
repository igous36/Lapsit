//! PaintTool SAI 来源：直接从 SAI 进程的内存里读画布。
//!
//! 和窗口捕获比：只有画布本身，不带界面，缩放、旋转、翻转视图都不影响画面，和 PS 插件一样。
//! SAI 没有插件接口，所以照 cromachina 的 art-timelapse（GPL-3.0，<https://github.com/cromachina/art-timelapse>）
//! 的做法：按 exe 的 MD5 认出 SAI 的具体版本，用这个版本已知的内存布局找到画布链表，读 SAI 自己的显示缓存
//! （SAI2 是按 256×256 分块、逐级减半的多级缓存，SAI1 是一整块）。内存布局和版本对照表都来自 art-timelapse。
//!
//! 只读内存，不写，不注入。版本不在表里、读出来的数据不对、或者找不到要录的那张画时，退回窗口捕获（见 [`WithSai`]）。
//!
//! 读的时机：在录、没暂停时，每 `poll_ms` 看一次；距上次读之后有过键盘鼠标输入，或者离上次读超过
//! [`IDLE_REREAD_MS`]，才真的读一次。停笔后的那一次轮询会读到最后一笔，空闲时几乎不花 CPU。

use crate::capture::{CaptureBackend, CaptureSession, OpenDocuments};
use crate::platform::TargetWindow;
use crate::sink::FrameSink;
use lapsit_core::artwork::same_document;
use lapsit_core::frame::{Frame, PixelFormat, RelRect};
use lapsit_core::protocol::DocRef;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// SAI 来源的设置。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaiConfig {
    pub enabled: bool,
    /// 取图的长边上限：SAI2 取不超过它的最大一级缓存（逐级减半）。
    pub max_edge: u32,
    /// 多久看一次有没有新输入，毫秒。
    pub poll_ms: u64,
}

impl Default for SaiConfig {
    fn default() -> Self {
        Self { enabled: true, max_edge: 3072, poll_ms: 1000 }
    }
}

/// 会话里记的来源名。
pub const SOURCE: &str = "sai-canvas";

/// 没有新输入时，最长隔这么久也读一次（滤镜、变换这类点一下之后才慢慢算完的操作）。
pub const IDLE_REREAD_MS: u64 = 3000;

const TILE: usize = 256;
const MAX_CANVASES: usize = 64;
/// 单边最大像素，防止读到坏数据时分配一大块内存。
const MAX_SIDE: i32 = 32768;

pub(crate) fn is_sai(process: &str) -> bool {
    let p = process.to_ascii_lowercase();
    matches!(p.as_str(), "sai2.exe" | "sai.exe" | "sai2" | "sai")
}

// ---------------------------------------------------------------- 内存布局

/// SAI2 画布结构里各字段的偏移。
#[derive(Clone, Copy, Debug)]
struct V2Canvas {
    next: u64,
    width: u64,
    height: u64,
    tile_maps: u64,
    name: u64,
    short_path: u64,
    /// 名字和路径字段的长度（UTF-16 字符数）。
    str_len: usize,
}

const V2_PREVIEW: V2Canvas =
    V2Canvas { next: 0x000, width: 0x250, height: 0x254, tile_maps: 0x028, name: 0x2ac, short_path: 0x4ac, str_len: 0x100 };
const V2_ALPHA_2026_11: V2Canvas =
    V2Canvas { next: 0x000, width: 0x028, height: 0x02c, tile_maps: 0x048, name: 0x8f8, short_path: 0xb00, str_len: 0x104 };
/// SAI2 的缓存级数：0 级是原尺寸，往后逐级减半。
const V2_MAP_COUNT: u64 = 0xb;

#[derive(Clone, Copy, Debug)]
enum Layout {
    /// SAI1（32 位）：`*(*(基址 + 偏移)) + 0x4c` 是画布链表。
    V1 { session_offset: u64 },
    /// SAI2（64 位）：`*(基址 + 偏移)` 是画布链表，第一个是哨兵，不是画布。
    V2 { session_offset: u64, canvas: V2Canvas },
}

/// 认得的 SAI 版本（exe 的 MD5）。来自 art-timelapse 的 sai.py。
#[derive(Clone, Copy, Debug)]
pub struct Known {
    pub md5: &'static str,
    pub name: &'static str,
    layout: Layout,
}

const KNOWN: &[Known] = &[
    Known {
        md5: "f4e7e00aa4c222d6253aa1f0a5f302c2",
        name: "SAI Ver.1.2.5 (32bit)",
        layout: Layout::V1 { session_offset: 0x491a8c },
    },
    Known {
        md5: "b693f2c4516c09d008e30827208be1e6",
        name: "SAI Ver.1.2.6-Beta.3 (32bit)",
        layout: Layout::V1 { session_offset: 0x494bcc },
    },
    Known {
        md5: "f8df4067657d811e6e48c37c5b0f8fc5",
        name: "SAI Ver.2 (64bit) Preview.2023.07.11",
        layout: Layout::V2 { session_offset: 0x31af20, canvas: V2_PREVIEW },
    },
    Known {
        md5: "bd60d6750ef57668f9bc44eb98d992c4",
        name: "SAI Ver.2 (64bit) Preview.2024.11.23",
        layout: Layout::V2 { session_offset: 0x322620, canvas: V2_PREVIEW },
    },
    Known {
        md5: "6f3f351303cf3896f4c2977925c994c2",
        name: "SAI Ver.2 (64bit) Preview.2026.07.02b",
        layout: Layout::V2 { session_offset: 0x32eb20, canvas: V2_PREVIEW },
    },
    Known {
        md5: "1303b0eb528889f3a64586e721fd86a4",
        name: "SAI Ver.2 (64bit) Alpha.2026.11.29b",
        layout: Layout::V2 { session_offset: 0x487380, canvas: V2_ALPHA_2026_11 },
    },
    // Lapsit 自己用 examples/sai_probe.rs 在真机上测出来的（art-timelapse 还没适配）：布局和 11.29b 一样
    Known {
        md5: "bc4ba07df704a8f6d9c52f04f5172f04",
        name: "SAI Ver.2 (64bit) Alpha.2026.12.01",
        layout: Layout::V2 { session_offset: 0x487380, canvas: V2_ALPHA_2026_11 },
    },
];

/// 按 exe 的 MD5（小写十六进制）找版本。
pub fn known_version(md5: &str) -> Option<&'static Known> {
    KNOWN.iter().find(|k| k.md5.eq_ignore_ascii_case(md5))
}

/// 认得的版本名，给日志和提示用。
pub fn known_version_names() -> Vec<&'static str> {
    KNOWN.iter().map(|k| k.name).collect()
}

// ---------------------------------------------------------------- 读内存

/// 另一个进程的内存。读失败（地址无效、进程没了）返回 false。
pub trait Memory: Send {
    fn read(&self, addr: u64, buf: &mut [u8]) -> bool;
    /// 进程还在。
    fn alive(&self) -> bool {
        true
    }
}

fn read_u64<M: Memory + ?Sized>(m: &M, addr: u64) -> Option<u64> {
    let mut b = [0u8; 8];
    m.read(addr, &mut b).then(|| u64::from_le_bytes(b))
}

fn read_u32<M: Memory + ?Sized>(m: &M, addr: u64) -> Option<u32> {
    let mut b = [0u8; 4];
    m.read(addr, &mut b).then(|| u32::from_le_bytes(b))
}

fn read_i32<M: Memory + ?Sized>(m: &M, addr: u64) -> Option<i32> {
    read_u32(m, addr).map(|v| v as i32)
}

fn read_wide<M: Memory + ?Sized>(m: &M, addr: u64, chars: usize) -> Option<String> {
    let mut b = vec![0u8; chars * 2];
    if !m.read(addr, &mut b) {
        return None;
    }
    let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|&c| u16::from_le_bytes(c)).take_while(|&u| u != 0).collect();
    Some(String::from_utf16_lossy(&units))
}

fn read_narrow<M: Memory + ?Sized>(m: &M, addr: u64, len: usize) -> Option<String> {
    let mut b = vec![0u8; len];
    if !m.read(addr, &mut b) {
        return None;
    }
    let end = b.iter().position(|&c| c == 0).unwrap_or(len);
    Some(String::from_utf8_lossy(&b[..end]).into_owned())
}

fn sane_size(w: i32, h: i32) -> bool {
    (1..=MAX_SIDE).contains(&w) && (1..=MAX_SIDE).contains(&h)
}

// ---------------------------------------------------------------- 画布

/// SAI 里打开的一张画布。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Canvas {
    /// 画布结构在 SAI 进程里的地址，同一张画打开期间不变。
    pub addr: u64,
    /// SAI 里显示的名字。
    pub name: String,
    /// 文件路径（没保存过的是空的）。
    pub path: String,
    pub width: u32,
    pub height: u32,
}

impl Canvas {
    /// 是不是这张画：窗口标题里认出的名字和画布名、文件名比，忽略大小写；只差扩展名也算。
    pub fn matches(&self, doc: &str) -> bool {
        let file = self.path.rsplit(['\\', '/']).next().unwrap_or("");
        let stem = |s: &str| -> String {
            let s = s.trim();
            match s.rsplit_once('.') {
                Some((a, ext)) if !a.is_empty() && (1..=5).contains(&ext.len()) => a.to_lowercase(),
                _ => s.to_lowercase(),
            }
        };
        let names = [self.name.as_str(), file];
        names.iter().filter(|n| !n.is_empty()).any(|n| same_document(n, doc))
            || names.iter().filter(|n| !n.is_empty()).any(|n| !stem(doc).is_empty() && stem(n) == stem(doc))
    }
}

/// 从画布列表里挑要录的那张：按文档名找；没给文档名或找不到、但只开着一张画时就是它。
pub fn pick<'a>(canvases: &'a [Canvas], doc: Option<&DocRef>) -> Option<&'a Canvas> {
    if let Some(d) = doc {
        if let Some(c) = canvases.iter().find(|c| c.matches(&d.name)) {
            return Some(c);
        }
    }
    (canvases.len() == 1).then(|| &canvases[0])
}

/// 读 SAI 进程内存的读取器：一个认得的版本加上 exe 在进程里的基址。
pub struct Reader<M: Memory> {
    mem: M,
    base: u64,
    layout: Layout,
    tile: Vec<u8>,
}

impl<M: Memory> Reader<M> {
    pub fn new(mem: M, base: u64, version: &Known) -> Self {
        Self { mem, base, layout: version.layout, tile: vec![0; TILE * TILE * 4] }
    }

    pub fn alive(&self) -> bool {
        self.mem.alive()
    }

    /// 现在打开的所有画布。读不出来（进程没了、布局不对）返回空。
    pub fn canvases(&self) -> Vec<Canvas> {
        match self.layout {
            Layout::V1 { session_offset } => self.canvases_v1(session_offset),
            Layout::V2 { session_offset, canvas } => self.canvases_v2(session_offset, canvas),
        }
    }

    fn canvases_v2(&self, session_offset: u64, l: V2Canvas) -> Vec<Canvas> {
        let m = &self.mem;
        let Some(mut p) = read_u64(m, self.base + session_offset) else { return Vec::new() };
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut first = true;
        while p != 0 && seen.insert(p) && seen.len() <= MAX_CANVASES + 1 {
            let next = read_u64(m, p + l.next);
            if !first {
                let (Some(w), Some(h)) = (read_i32(m, p + l.width), read_i32(m, p + l.height)) else { break };
                if !sane_size(w, h) {
                    break;
                }
                out.push(Canvas {
                    addr: p,
                    name: read_wide(m, p + l.name, l.str_len).unwrap_or_default(),
                    path: read_wide(m, p + l.short_path, l.str_len).unwrap_or_default(),
                    width: w as u32,
                    height: h as u32,
                });
            }
            first = false;
            let Some(n) = next else { break };
            p = n;
        }
        out
    }

    fn canvases_v1(&self, session_offset: u64) -> Vec<Canvas> {
        let m = &self.mem;
        let head = read_u32(m, self.base + session_offset)
            .filter(|&p| p != 0)
            .and_then(|p| read_u32(m, p as u64))
            .filter(|&p| p != 0)
            .and_then(|p| read_u32(m, p as u64 + 0x4c));
        let Some(mut p) = head.map(|p| p as u64) else { return Vec::new() };
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        while p != 0 && seen.insert(p) && out.len() < MAX_CANVASES {
            let (Some(w), Some(h)) = (read_i32(m, p + 0x124), read_i32(m, p + 0x128)) else { break };
            if !sane_size(w, h) {
                break;
            }
            out.push(Canvas {
                addr: p,
                name: read_narrow(m, p + 0x5d8, 0x108).unwrap_or_default(),
                path: read_narrow(m, p + 0x4d0, 0x108).unwrap_or_default(),
                width: w as u32,
                height: h as u32,
            });
            let Some(n) = read_u32(m, p + 0x4) else { break };
            p = n as u64;
        }
        out
    }

    /// 读一张画布的合成图，长边尽量不超过 `max_edge`。读的过程中出错（画布刚关掉、正在改尺寸）返回 `None`。
    pub fn read_image(&mut self, canvas: &Canvas, max_edge: u32) -> Option<Frame> {
        match self.layout {
            Layout::V1 { .. } => self.read_v1(canvas).map(|f| f.downscale_fit(max_edge)),
            Layout::V2 { canvas: l, .. } => self.read_v2(canvas, l, max_edge),
        }
    }

    /// SAI2 第 `level` 级缓存的分块表：(分块表地址, 宽, 高, 横向块数, 纵向块数)。
    fn tile_map(&self, canvas: u64, l: V2Canvas, level: u64) -> Option<(u64, u32, u32, u32, u32)> {
        let m = &self.mem;
        let p = read_u64(m, canvas + l.tile_maps + 8 * level).filter(|&p| p != 0)?;
        let map = read_u64(m, p).filter(|&p| p != 0)?;
        let tree = read_u64(m, map + 0x08).filter(|&p| p != 0)?;
        let (w, h) = (read_i32(m, map + 0x10)?, read_i32(m, map + 0x14)?);
        let (cx, cy) = (read_i32(m, map + 0x18)?, read_i32(m, map + 0x1c)?);
        if !sane_size(w, h) || cx < 1 || cy < 1 || cx as i64 * TILE as i64 > w as i64 + TILE as i64 * 2
            || (cx as i64) * (TILE as i64) < w as i64
            || cy as i64 * TILE as i64 > h as i64 + TILE as i64 * 2
            || (cy as i64) * (TILE as i64) < h as i64
        {
            return None;
        }
        Some((tree, w as u32, h as u32, cx as u32, cy as u32))
    }

    fn read_v2(&mut self, canvas: &Canvas, l: V2Canvas, max_edge: u32) -> Option<Frame> {
        // 取长边不超过 max_edge 的最大一级；都超过就用最小的一级
        let mut chosen = None;
        for level in 0..V2_MAP_COUNT {
            let Some(map) = self.tile_map(canvas.addr, l, level) else { break };
            chosen = Some(map);
            if map.1.max(map.2) <= max_edge.max(1) {
                break;
            }
        }
        let (tree, w, h, cx, cy) = chosen?;
        let (wu, hu) = (w as usize, h as usize);
        let mut data = vec![255u8; wu * hu * 4];
        for ty in 0..cy as u64 {
            let row = read_u64(&self.mem, tree + 8 * ty)?;
            for tx in 0..cx as u64 {
                let x0 = tx as usize * TILE;
                let y0 = ty as usize * TILE;
                if x0 >= wu || y0 >= hu {
                    continue;
                }
                // 空白的块没有分配内存，保持白色
                let tile = if row == 0 { 0 } else { read_u64(&self.mem, row + 8 * tx)? };
                if tile == 0 {
                    continue;
                }
                if !self.mem.read(tile, &mut self.tile) {
                    return None;
                }
                let cw = TILE.min(wu - x0);
                let ch = TILE.min(hu - y0);
                for y in 0..ch {
                    let src = &self.tile[y * TILE * 4..(y * TILE + cw) * 4];
                    let dst = ((y0 + y) * wu + x0) * 4;
                    data[dst..dst + cw * 4].copy_from_slice(src);
                }
            }
        }
        opaque(&mut data);
        Frame::new(w, h, PixelFormat::Bgra8, data).ok()
    }

    fn read_v1(&mut self, canvas: &Canvas) -> Option<Frame> {
        let m = &self.mem;
        let p = canvas.addr;
        let pad_x = read_i32(m, p + 0x114)?;
        let pad_y = read_i32(m, p + 0x118)?;
        let (w, h) = (read_i32(m, p + 0x124)?, read_i32(m, p + 0x128)?);
        let (pw, ph) = (read_i32(m, p + 0x12c)?, read_i32(m, p + 0x130)?);
        if !sane_size(w, h) || !sane_size(pw, ph) || pad_x < 0 || pad_y < 0 || pad_x + w > pw || pad_y + h > ph {
            return None;
        }
        let heap = read_u32(m, p + 0x30).filter(|&v| v != 0)? as u64;
        let data_ptr = read_u32(m, heap + 0xc).filter(|&v| v != 0)? as u64;
        let (pw, ph, w, h, pad_x, pad_y) = (pw as usize, ph as usize, w as usize, h as usize, pad_x as usize, pad_y as usize);
        let mut padded = vec![0u8; pw * ph * 4];
        if !m.read(data_ptr, &mut padded) {
            return None;
        }
        let mut data = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            let s = ((pad_y + y) * pw + pad_x) * 4;
            data.extend_from_slice(&padded[s..s + w * 4]);
        }
        opaque(&mut data);
        Frame::new(w as u32, h as u32, PixelFormat::Bgra8, data).ok()
    }
}

/// SAI 的显示缓存是已经合成好的画面（art-timelapse 也直接丢掉 alpha），alpha 一律当不透明。
fn opaque(bgra: &mut [u8]) {
    for px in bgra.as_chunks_mut::<4>().0 {
        px[3] = 255;
    }
}

// ---------------------------------------------------------------- 来源

/// 打开 SAI 进程的结果。
pub enum Open<M: Memory> {
    Ready(Reader<M>, &'static Known),
    /// 这个版本不在表里（exe 的 MD5）。
    UnknownVersion(String),
}

/// 打开一个窗口所属的 SAI 进程（Windows 上是 `OpenProcess` + `ReadProcessMemory`）。
pub trait Opener: Send + Sync {
    type Mem: Memory + 'static;
    fn open(&self, target: &TargetWindow) -> anyhow::Result<Open<Self::Mem>>;
    /// 距上次键盘鼠标输入的计数（每次有输入就变），用来判断要不要读。
    fn input_tick(&self) -> u64 {
        0
    }
}

/// 录 SAI 时先试着直接读画布，读不了就用窗口捕获。
pub struct WithSai<O: Opener, C> {
    pub opener: Arc<O>,
    pub cfg: SaiConfig,
    pub inner: C,
    document: Arc<Mutex<Option<DocRef>>>,
    /// 上一次退回窗口捕获的原因，同样的原因只记一次日志。
    last_note: Mutex<Option<String>>,
}

impl<O: Opener + 'static, C> WithSai<O, C> {
    pub fn new(opener: O, cfg: SaiConfig, inner: C) -> Self {
        Self { opener: Arc::new(opener), cfg, inner, document: Arc::default(), last_note: Mutex::new(None) }
    }

    fn note(&self, msg: String) {
        let mut last = self.last_note.lock().expect("锁");
        if last.as_deref() != Some(msg.as_str()) {
            crate::log!("{msg}");
            *last = Some(msg);
        }
    }

    /// 能直接读画布就开一个读画布的会话；不行返回 `None`，原因写进日志。
    fn try_start(&self, target: &TargetWindow, sink: &FrameSink) -> Option<Box<dyn CaptureSession>> {
        let (mut reader, version) = match self.opener.open(target) {
            Ok(Open::Ready(r, v)) => (r, v),
            Ok(Open::UnknownVersion(md5)) => {
                self.note(format!(
                    "SAI 版本未适配（exe MD5 {md5}），使用窗口录制。已适配的版本：{}",
                    known_version_names().join("、")
                ));
                return None;
            }
            Err(e) => {
                self.note(format!("无法读取 SAI 画布（{e:#}），使用窗口录制"));
                return None;
            }
        };
        let canvases = reader.canvases();
        let doc = self.document.lock().expect("锁").clone();
        let names = || canvases.iter().map(|c| format!("{}（{}×{}）", c.name, c.width, c.height)).collect::<Vec<_>>().join("、");
        let Some(canvas) = pick(&canvases, doc.as_ref()).cloned() else {
            self.note(format!(
                "{}：在画布列表里找不到“{}”，使用窗口录制。读到的画布：{}",
                version.name,
                doc.as_ref().map_or("", |d| d.name.as_str()),
                if canvases.is_empty() { "无".into() } else { names() }
            ));
            return None;
        };
        // 先读一张，确认布局对得上（读出来的尺寸和画布记的比例一致）
        if !reader.read_image(&canvas, self.cfg.max_edge).is_some_and(|f| proportional(&f, &canvas)) {
            self.note(format!("{}：画布“{}”读取结果异常，使用窗口录制", version.name, canvas.name));
            return None;
        }
        *self.last_note.lock().expect("锁") = None;
        crate::log!("{}：直接读取画布“{}”（{}×{}）。打开的画布：{}", version.name, canvas.name, canvas.width, canvas.height, names());
        Some(Box::new(SaiSession::spawn(reader, self.opener.clone(), self.document.clone(), self.cfg.clone(), sink.clone())))
    }
}

/// 读出来的画面和画布的宽高比对得上（缩略级的尺寸是逐级减半取整的，允许差一点）。
fn proportional(f: &Frame, c: &Canvas) -> bool {
    let a = f.width as f64 / f.height as f64;
    let b = c.width as f64 / c.height as f64;
    (a / b - 1.0).abs() < 0.05
}

impl<O: Opener + 'static, C: CaptureBackend> CaptureBackend for WithSai<O, C> {
    fn start(
        &self,
        target: &TargetWindow,
        crop: Option<RelRect>,
        interval_ms: u64,
        sink: FrameSink,
    ) -> anyhow::Result<Box<dyn CaptureSession>> {
        if self.cfg.enabled && is_sai(&target.process) {
            if let Some(s) = self.try_start(target, &sink) {
                return Ok(s);
            }
        }
        self.inner.start(target, crop, interval_ms, sink)
    }

    fn set_document(&self, document: Option<&DocRef>) {
        *self.document.lock().expect("锁") = document.cloned();
        self.inner.set_document(document);
    }

    fn documents(&self, process: &str) -> Option<OpenDocuments> {
        self.inner.documents(process)
    }
}

struct SaiSession {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl SaiSession {
    fn spawn<O: Opener + 'static>(
        mut reader: Reader<O::Mem>,
        opener: Arc<O>,
        document: Arc<Mutex<Option<DocRef>>>,
        cfg: SaiConfig,
        sink: FrameSink,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("lapsit-sai".into())
            .spawn(move || {
                crate::platform::lower_current_thread_priority();
                let poll = Duration::from_millis(cfg.poll_ms.max(50));
                let mut last_read: Option<(Instant, u64)> = None;
                let mut missing: Option<String> = None;
                let mut failures = 0u32;
                while !flag.load(Ordering::Relaxed) {
                    if !reader.alive() {
                        crate::log!("SAI 已退出");
                        sink.close();
                        return;
                    }
                    if sink.wanted() {
                        let tick = opener.input_tick();
                        let due = match last_read {
                            None => true,
                            Some((t, seen)) => seen != tick || t.elapsed() >= Duration::from_millis(IDLE_REREAD_MS),
                        };
                        if due {
                            let doc = document.lock().expect("锁").clone();
                            let canvases = reader.canvases();
                            match pick(&canvases, doc.as_ref()) {
                                Some(c) => {
                                    missing = None;
                                    let c = c.clone();
                                    match reader.read_image(&c, cfg.max_edge) {
                                        Some(f) => {
                                            failures = 0;
                                            last_read = Some((Instant::now(), tick));
                                            sink.put(f, lapsit_core::now_ms());
                                        }
                                        None => failures += 1,
                                    }
                                }
                                None => {
                                    // 标题换了、画布刚关掉：等服务换作品；同一个名字只记一次
                                    let want = doc.map(|d| d.name).unwrap_or_default();
                                    if missing.as_deref() != Some(want.as_str()) {
                                        crate::log!("SAI 里没有找到画布“{want}”，暂不取图");
                                        missing = Some(want);
                                    }
                                    last_read = Some((Instant::now(), tick));
                                }
                            }
                            // 一直读不出来：多半是 SAI 改了内存（比如热更新），停掉让服务重开（会退回窗口录制）
                            if failures >= 10 {
                                crate::log!("SAI 画布连续读取失败，停止直接读取");
                                return;
                            }
                        }
                    }
                    std::thread::sleep(poll);
                }
            })
            .ok();
        Self { stop, thread }
    }
}

impl CaptureSession for SaiSession {
    fn stop(mut self: Box<Self>) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }

    fn is_alive(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    fn kind(&self) -> &'static str {
        SOURCE
    }
}

// ---------------------------------------------------------------- Windows

#[cfg(windows)]
pub use self::win::WinOpener;

#[cfg(windows)]
mod win {
    use super::*;
    use md5::{Digest, Md5};
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE, HMODULE, HWND, WAIT_TIMEOUT};
    use windows::Win32::System::Diagnostics::Debug::ReadProcessMemory;
    use windows::Win32::System::ProcessStatus::{EnumProcessModulesEx, LIST_MODULES_DEFAULT};
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, PROCESS_NAME_WIN32, PROCESS_QUERY_INFORMATION,
        PROCESS_SYNCHRONIZE, PROCESS_VM_READ,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

    /// 打开着的 SAI 进程句柄。
    pub struct ProcMem(HANDLE);

    // 进程句柄可以跨线程用
    unsafe impl Send for ProcMem {}

    impl Drop for ProcMem {
        fn drop(&mut self) {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }

    impl Memory for ProcMem {
        fn read(&self, addr: u64, buf: &mut [u8]) -> bool {
            if addr == 0 {
                return false;
            }
            let mut got = 0usize;
            let ok = unsafe {
                ReadProcessMemory(self.0, addr as usize as *const _, buf.as_mut_ptr().cast(), buf.len(), Some(&mut got))
            };
            ok.is_ok() && got == buf.len()
        }

        fn alive(&self) -> bool {
            unsafe { WaitForSingleObject(self.0, 0) == WAIT_TIMEOUT }
        }
    }

    pub struct WinOpener;

    fn exe_path(h: HANDLE) -> anyhow::Result<std::path::PathBuf> {
        let mut buf = vec![0u16; 32768];
        let mut len = buf.len() as u32;
        unsafe { QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len) }?;
        Ok(String::from_utf16_lossy(&buf[..len as usize]).into())
    }

    fn file_md5(path: &std::path::Path) -> anyhow::Result<String> {
        let bytes = std::fs::read(path)?;
        Ok(Md5::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect())
    }

    /// exe 在进程里的基址：模块列表里第一个就是 exe。
    fn base_address(h: HANDLE) -> anyhow::Result<u64> {
        let mut modules = [HMODULE::default(); 1];
        let mut needed = 0u32;
        unsafe {
            EnumProcessModulesEx(
                h,
                modules.as_mut_ptr(),
                std::mem::size_of_val(&modules) as u32,
                &mut needed,
                LIST_MODULES_DEFAULT,
            )
        }?;
        let base = modules[0].0 as usize as u64;
        anyhow::ensure!(base != 0, "拿不到 exe 基址");
        Ok(base)
    }

    impl Opener for WinOpener {
        type Mem = ProcMem;

        fn open(&self, target: &TargetWindow) -> anyhow::Result<Open<ProcMem>> {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(HWND(target.handle as isize as *mut core::ffi::c_void), Some(&mut pid)) };
            anyhow::ensure!(pid != 0, "找不到窗口所属的进程");
            let h = unsafe {
                OpenProcess(PROCESS_VM_READ | PROCESS_QUERY_INFORMATION | PROCESS_SYNCHRONIZE, false, pid)
            }
            .map_err(|e| anyhow::anyhow!("打开进程失败：{e}"))?;
            let mem = ProcMem(h);
            let md5 = file_md5(&exe_path(mem.0)?)?;
            let Some(version) = known_version(&md5) else { return Ok(Open::UnknownVersion(md5)) };
            let base = base_address(mem.0)?;
            Ok(Open::Ready(Reader::new(mem, base, version), version))
        }

        fn input_tick(&self) -> u64 {
            unsafe {
                let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
                if GetLastInputInfo(&mut info).as_bool() {
                    info.dwTime as u64
                } else {
                    GetTickCount() as u64
                }
            }
        }
    }
}

/// 非 Windows 系统：读不了，录 SAI 时一律用窗口捕获。
#[cfg(not(windows))]
pub struct UnsupportedOpener;

#[cfg(not(windows))]
pub struct NoMemory;

#[cfg(not(windows))]
impl Memory for NoMemory {
    fn read(&self, _addr: u64, _buf: &mut [u8]) -> bool {
        false
    }
}

#[cfg(not(windows))]
impl Opener for UnsupportedOpener {
    type Mem = NoMemory;
    fn open(&self, _t: &TargetWindow) -> anyhow::Result<Open<NoMemory>> {
        anyhow::bail!("只支持 Windows")
    }
}

// ---------------------------------------------------------------- 测试

#[cfg(test)]
pub(crate) mod fake {
    use super::*;
    use std::collections::BTreeMap;

    /// 假的进程内存：若干段，按起始地址存。
    #[derive(Clone, Default)]
    pub struct FakeMem {
        pub regions: Arc<Mutex<BTreeMap<u64, Vec<u8>>>>,
        pub dead: Arc<AtomicBool>,
    }

    impl FakeMem {
        pub fn put(&self, addr: u64, bytes: &[u8]) {
            let mut r = self.regions.lock().unwrap();
            // 写进已有的段里，没有就新建一段
            if let Some((&start, seg)) = r.range_mut(..=addr).next_back() {
                let off = (addr - start) as usize;
                if off + bytes.len() <= seg.len() {
                    seg[off..off + bytes.len()].copy_from_slice(bytes);
                    return;
                }
            }
            r.insert(addr, bytes.to_vec());
        }
        pub fn alloc(&self, addr: u64, len: usize) {
            self.regions.lock().unwrap().insert(addr, vec![0; len]);
        }
        pub fn u64(&self, addr: u64, v: u64) {
            self.put(addr, &v.to_le_bytes());
        }
        pub fn i32(&self, addr: u64, v: i32) {
            self.put(addr, &v.to_le_bytes());
        }
        pub fn wide(&self, addr: u64, s: &str) {
            let b: Vec<u8> = s.encode_utf16().chain([0]).flat_map(|u| u.to_le_bytes()).collect();
            self.put(addr, &b);
        }
    }

    impl Memory for FakeMem {
        fn read(&self, addr: u64, buf: &mut [u8]) -> bool {
            let r = self.regions.lock().unwrap();
            let Some((&start, seg)) = r.range(..=addr).next_back() else { return false };
            let off = (addr - start) as usize;
            if off + buf.len() > seg.len() {
                return false;
            }
            buf.copy_from_slice(&seg[off..off + buf.len()]);
            true
        }
        fn alive(&self) -> bool {
            !self.dead.load(Ordering::Relaxed)
        }
    }

    /// 在假内存里搭一个 SAI2（Preview 布局）进程：基址 0x1000_0000，画布列表 = 哨兵 + 给的画布。
    /// 每张画布的像素是 (x, y) → BGRA (x%256, y%256, 画布序号, 0)。返回各画布地址。
    pub fn sai2(mem: &FakeMem, canvases: &[(&str, &str, u32, u32)]) -> Vec<u64> {
        let l = V2_PREVIEW;
        let base = 0x1000_0000u64;
        let session = 0x32eb20u64;
        let sentinel = 0x2000_0000u64;
        mem.alloc(base, session as usize + 8);
        mem.u64(base + session, sentinel);
        mem.alloc(sentinel, 0x800);
        let mut prev = sentinel;
        let mut addrs = Vec::new();
        for (i, &(name, path, w, h)) in canvases.iter().enumerate() {
            let c = 0x3000_0000u64 + i as u64 * 0x100_0000;
            mem.alloc(c, 0x800);
            mem.u64(prev + l.next, c);
            mem.i32(c + l.width, w as i32);
            mem.i32(c + l.height, h as i32);
            mem.wide(c + l.name, name);
            mem.wide(c + l.short_path, path);
            // 每一级缓存：逐级减半
            let mut next_alloc = c + 0x10_0000;
            let (mut lw, mut lh) = (w, h);
            for level in 0..V2_MAP_COUNT {
                if lw == 0 || lh == 0 {
                    break;
                }
                let (cx, cy) = (lw.div_ceil(256), lh.div_ceil(256));
                let pp = next_alloc;
                let map = pp + 0x10;
                let tree = map + 0x40;
                let rows = tree + 8 * cy as u64;
                mem.alloc(pp, 0x100 + 8 * cy as usize + 8 * (cx * cy) as usize);
                mem.u64(c + l.tile_maps + 8 * level, pp);
                mem.u64(pp, map);
                mem.u64(map + 0x08, tree);
                mem.i32(map + 0x10, lw as i32);
                mem.i32(map + 0x14, lh as i32);
                mem.i32(map + 0x18, cx as i32);
                mem.i32(map + 0x1c, cy as i32);
                let mut tiles = next_alloc + 0x1_0000;
                for ty in 0..cy {
                    let row = rows + 8 * cx as u64 * ty as u64;
                    mem.u64(tree + 8 * ty as u64, row);
                    for tx in 0..cx {
                        let mut px = vec![0u8; TILE * TILE * 4];
                        for y in 0..TILE {
                            for x in 0..TILE {
                                let o = (y * TILE + x) * 4;
                                px[o] = ((tx as usize * TILE + x) % 256) as u8;
                                px[o + 1] = ((ty as usize * TILE + y) % 256) as u8;
                                px[o + 2] = i as u8 * 10 + level as u8;
                            }
                        }
                        mem.put(tiles, &px);
                        mem.u64(row + 8 * tx as u64, tiles);
                        tiles += (TILE * TILE * 4) as u64;
                    }
                }
                next_alloc = tiles + 0x1_0000;
                lw /= 2;
                lh /= 2;
            }
            prev = c;
        }
        addrs.extend((0..canvases.len()).map(|i| 0x3000_0000u64 + i as u64 * 0x100_0000));
        addrs
    }

    pub const BASE: u64 = 0x1000_0000;

    pub fn version() -> &'static Known {
        known_version("6f3f351303cf3896f4c2977925c994c2").unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::fake::*;
    use super::*;

    #[test]
    fn lists_canvases_after_the_sentinel() {
        let mem = FakeMem::default();
        sai2(&mem, &[("sky.sai2", r"D:\art\sky.sai2", 600, 300), ("新規キャンバス1", "", 300, 300)]);
        let r = Reader::new(mem, BASE, version());
        let cs = r.canvases();
        assert_eq!(cs.len(), 2);
        assert_eq!((cs[0].name.as_str(), cs[0].path.as_str(), cs[0].width, cs[0].height), ("sky.sai2", r"D:\art\sky.sai2", 600, 300));
        assert_eq!(cs[1].name, "新規キャンバス1");
    }

    #[test]
    fn reads_tiles_into_one_image_at_the_right_level() {
        let mem = FakeMem::default();
        sai2(&mem, &[("a.sai2", "", 600, 300)]);
        let mut r = Reader::new(mem, BASE, version());
        let c = r.canvases().remove(0);
        // 原尺寸：跨 3×2 个块，右下角那块只用了一部分
        let f = r.read_image(&c, 4096).unwrap();
        assert_eq!((f.width, f.height, f.format), (600, 300, PixelFormat::Bgra8));
        assert_eq!(f.data[((299 * 600 + 599) * 4)..((299 * 600 + 599) * 4 + 4)], [(599 % 256) as u8, (299 % 256) as u8, 0, 255]);
        assert_eq!(f.data[((10 * 600 + 260) * 4)..((10 * 600 + 260) * 4 + 4)], [4, 10, 0, 255]);
        // 长边上限 400：取第 1 级（300×150）
        let f = r.read_image(&c, 400).unwrap();
        assert_eq!((f.width, f.height), (300, 150));
        assert_eq!(f.data[2], 1, "第 1 级的像素");
        // 上限比最小一级还小：用最小的一级
        let f = r.read_image(&c, 1).unwrap();
        assert!(f.width <= 2);
    }

    #[test]
    fn picks_canvas_by_title_name() {
        let c = |name: &str, path: &str| Canvas { addr: 1, name: name.into(), path: path.into(), width: 1, height: 1 };
        let cs = vec![c("sky.sai2", r"D:\art\sky.sai2"), c("sea", r"D:\art\sea.sai2")];
        assert_eq!(pick(&cs, Some(&DocRef::named("SKY.sai2"))).unwrap().name, "sky.sai2");
        assert_eq!(pick(&cs, Some(&DocRef::named("sea.sai2"))).unwrap().name, "sea", "按文件名");
        assert_eq!(pick(&cs, Some(&DocRef::named("sea"))).unwrap().name, "sea");
        assert!(pick(&cs, Some(&DocRef::named("moon.sai2"))).is_none());
        assert!(pick(&cs, None).is_none(), "多张画又不知道录哪张时不取");
        assert_eq!(pick(&cs[..1], Some(&DocRef::named("别的"))).unwrap().name, "sky.sai2", "只有一张画时就是它");
    }

    #[test]
    fn garbage_memory_gives_nothing() {
        let mem = FakeMem::default();
        mem.alloc(BASE, 0x32eb20 + 8);
        mem.u64(BASE + 0x32eb20, 0xdead_0000);
        let r = Reader::new(mem.clone(), BASE, version());
        assert!(r.canvases().is_empty());
        // 链表成环也能停下
        let l = V2_PREVIEW;
        mem.alloc(0x5000, 0x800);
        mem.alloc(0x6000, 0x800);
        mem.u64(BASE + 0x32eb20, 0x5000);
        mem.u64(0x5000, 0x6000);
        mem.u64(0x6000, 0x5000);
        mem.i32(0x6000 + l.width, 10);
        mem.i32(0x6000 + l.height, 10);
        assert_eq!(r.canvases().len(), 1);
    }

    struct Opened(FakeMem, bool);
    impl Opener for Opened {
        type Mem = FakeMem;
        fn open(&self, _t: &TargetWindow) -> anyhow::Result<Open<FakeMem>> {
            Ok(if self.1 { Open::Ready(Reader::new(self.0.clone(), BASE, version()), version()) } else { Open::UnknownVersion("x".into()) })
        }
    }

    struct WindowOnly;
    struct WindowSession;
    impl CaptureSession for WindowSession {
        fn stop(self: Box<Self>) {}
    }
    impl CaptureBackend for WindowOnly {
        fn start(&self, _t: &TargetWindow, _c: Option<RelRect>, _i: u64, _s: FrameSink) -> anyhow::Result<Box<dyn CaptureSession>> {
            Ok(Box::new(WindowSession))
        }
    }

    fn sai_window() -> TargetWindow {
        TargetWindow { handle: 1, process: "sai2.exe".into(), title: r"PaintTool SAI Ver.2 - [D:\art\sky.sai2]".into() }
    }

    #[test]
    fn records_the_titled_canvas_and_falls_back_otherwise() {
        let mem = FakeMem::default();
        sai2(&mem, &[("sea.sai2", "", 300, 200), ("sky.sai2", "", 600, 300)]);
        let cfg = SaiConfig { poll_ms: 20, ..Default::default() };
        let backend = WithSai::new(Opened(mem.clone(), true), cfg.clone(), WindowOnly);
        let (sink, src) = crate::sink::frame_channel();
        backend.set_document(Some(&DocRef::named("sky.sai2")));
        let s = backend.start(&sai_window(), None, 250, sink.clone()).unwrap();
        assert_eq!(s.kind(), SOURCE);
        src.notify.recv_timeout(Duration::from_secs(2)).unwrap();
        let (f, _) = src.take();
        let (f, _) = f.unwrap();
        assert_eq!((f.width, f.height), (600, 300));
        assert_eq!(f.data[2], 10, "第二张画布");
        // SAI 退出：会话结束，录制服务会收到窗口关闭
        mem.dead.store(true, Ordering::Relaxed);
        let deadline = Instant::now() + Duration::from_secs(2);
        while s.is_alive() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!s.is_alive());
        s.stop();

        // 找不到标题里的画布、或者版本不认得：窗口录制
        mem.dead.store(false, Ordering::Relaxed);
        backend.set_document(Some(&DocRef::named("moon.sai2")));
        assert_eq!(backend.start(&sai_window(), None, 250, sink.clone()).unwrap().kind(), "window");
        let backend = WithSai::new(Opened(mem.clone(), false), cfg, WindowOnly);
        backend.set_document(Some(&DocRef::named("sky.sai2")));
        assert_eq!(backend.start(&sai_window(), None, 250, sink).unwrap().kind(), "window");
    }

    #[test]
    fn known_versions() {
        assert!(known_version("1303B0EB528889F3A64586E721FD86A4").is_some());
        assert!(known_version("00000000000000000000000000000000").is_none());
        assert!(is_sai("SAI2.exe") && is_sai("sai.exe") && !is_sai("Photoshop.exe"));
    }
}
