//! 导出计划：从帧仓库选帧、算每帧显示多久，生成 ffmpeg 的 ffconcat 清单。
//!
//! 每帧的显示时长按它代表的活跃时间分配，发呆时间本来就不在活跃时长里，所以不占片长。
//! 帧太多、目标时长放不下时，按活跃时间均匀抽帧，可以让开头更密（学 Procreate 30 秒版）。

use crate::store::StoredFrame;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Aspect {
    /// 跟画面一样。
    Original,
    #[serde(rename = "16:9")]
    Landscape16x9,
    #[serde(rename = "9:16")]
    Portrait9x16,
    #[serde(rename = "1:1")]
    Square,
    #[serde(rename = "4:5")]
    Portrait4x5,
}

impl Aspect {
    pub fn parse(s: &str) -> Option<Aspect> {
        Some(match s {
            "original" | "orig" => Aspect::Original,
            "16:9" => Aspect::Landscape16x9,
            "9:16" => Aspect::Portrait9x16,
            "1:1" => Aspect::Square,
            "4:5" => Aspect::Portrait4x5,
            _ => return None,
        })
    }

    /// 宽高比，`None` 表示跟画面一样。
    fn ratio(self) -> Option<(u32, u32)> {
        match self {
            Aspect::Original => None,
            Aspect::Landscape16x9 => Some((16, 9)),
            Aspect::Portrait9x16 => Some((9, 16)),
            Aspect::Square => Some((1, 1)),
            Aspect::Portrait4x5 => Some((4, 5)),
        }
    }
}

/// 画幅比画面宽或窄时，空白处怎么填。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    /// 用画面本身放大模糊后垫底。
    Blur,
    /// 纯色，"#RRGGBB"。
    Color(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportOptions {
    /// 目标总时长（含首尾停留），秒。不给就按 `speed` 倍速。
    pub target_secs: Option<f64>,
    /// 没给目标时长时，活跃时间压缩的倍数。
    pub speed: f64,
    pub fps: u32,
    /// 开头先放几秒成图（Krita 的“结果预览”）。
    pub hold_start_secs: f64,
    /// 结尾成图停留几秒。
    pub hold_end_secs: f64,
    /// 跳过缩放、平移造成的整幅跳动帧。
    pub skip_view_jumps: bool,
    pub aspect: Aspect,
    /// 输出长边。不给就跟画面一样（最大 3840）。
    pub long_edge: Option<u32>,
    pub fill: Fill,
    /// 抽帧时开头的密度，1 是均匀，越大开头保留得越多。
    pub early_density: f64,
    /// 只导出这段时间（Unix 毫秒，含两端）。
    pub range: Option<(u64, u64)>,
    /// 作品里有插件直接读的画布帧时，只用这些帧（窗口截图带界面、尺寸也不同，混在一起会闪）。
    pub prefer_canvas: bool,
}

impl Default for ExportOptions {
    fn default() -> Self {
        Self {
            target_secs: Some(30.0),
            speed: 60.0,
            fps: 30,
            hold_start_secs: 0.0,
            hold_end_secs: 3.0,
            skip_view_jumps: false,
            aspect: Aspect::Original,
            long_edge: None,
            fill: Fill::Blur,
            early_density: 1.0,
            range: None,
            prefer_canvas: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PlannedFrame {
    pub path: PathBuf,
    pub duration_secs: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderPlan {
    pub frames: Vec<PlannedFrame>,
    pub out_width: u32,
    pub out_height: u32,
    pub fps: u32,
    pub fill: Fill,
    pub total_secs: f64,
}

#[derive(Debug, thiserror::Error, PartialEq)]
pub enum PlanError {
    #[error("没有可导出的帧")]
    NoFrames,
    #[error("目标时长太短，放不下首尾停留")]
    TooShort,
}

/// 偶数，至少 2（yuv420p 要求宽高是偶数）。
fn even(v: f64) -> u32 {
    let v = v.round().max(2.0) as u32;
    v - v % 2
}

/// 输出尺寸。
pub fn output_size(src_w: u32, src_h: u32, aspect: Aspect, long_edge: Option<u32>) -> (u32, u32) {
    let (rw, rh) = aspect.ratio().unwrap_or((src_w.max(1), src_h.max(1)));
    let default_long = match aspect {
        Aspect::Original => src_w.max(src_h).min(3840),
        _ => 1920,
    };
    let long = long_edge.unwrap_or(default_long).max(2) as f64;
    if rw >= rh {
        (even(long), even(long * rh as f64 / rw as f64))
    } else {
        (even(long * rw as f64 / rh as f64), even(long))
    }
}

/// 在 `n` 帧里挑 `k` 帧：按活跃时间均匀取点，`density > 1` 时开头更密。首尾一定保留。
fn select(frames: &[&StoredFrame], k: usize, density: f64) -> Vec<usize> {
    let n = frames.len();
    if k >= n {
        return (0..n).collect();
    }
    if k <= 1 {
        return vec![n - 1];
    }
    let a0 = frames[0].active_ms as f64;
    let span = (frames[n - 1].active_ms as f64 - a0).max(1.0);
    let mut out = Vec::with_capacity(k);
    let mut next_min = 0usize;
    for i in 0..k {
        let u = i as f64 / (k - 1) as f64;
        let target = a0 + span * u.powf(density.max(0.1));
        // 第一个活跃时间 >= target 的帧，且保证下标递增、后面还留得下位置
        let mut idx = frames.partition_point(|f| (f.active_ms as f64) < target);
        let max_idx = n - (k - i);
        idx = idx.clamp(next_min, max_idx);
        out.push(idx);
        next_min = idx + 1;
    }
    out
}

/// PS 插件直接读画布的会话来源名。
pub const CANVAS_SOURCE: &str = "ps-plugin";

/// 直接读画布（不是窗口截图）的来源：PS 插件、Krita 插件、SAI 内存读取。
pub fn is_canvas_source(source: &str) -> bool {
    matches!(source, "ps-plugin" | "krita-plugin" | "sai-canvas")
}

pub fn plan(all: &[StoredFrame], opts: &ExportOptions) -> Result<RenderPlan, PlanError> {
    let fps = opts.fps.max(1);
    let canvas_only = opts.prefer_canvas && all.iter().any(|f| is_canvas_source(&f.source));
    let mut frames: Vec<&StoredFrame> = all
        .iter()
        .filter(|f| opts.range.is_none_or(|(a, b)| f.t_ms >= a && f.t_ms <= b))
        .filter(|f| !canvas_only || is_canvas_source(&f.source))
        .collect();
    if frames.is_empty() {
        return Err(PlanError::NoFrames);
    }
    if opts.skip_view_jumps {
        let last = frames.len() - 1;
        frames = frames.into_iter().enumerate().filter(|(i, f)| *i == last || !f.view_jump).map(|(_, f)| f).collect();
    }
    let last = *frames.last().expect("非空");
    let frame_secs = 1.0 / fps as f64;

    let hold_start = opts.hold_start_secs.max(0.0);
    let hold_end = opts.hold_end_secs.max(0.0);
    let span_ms = (last.active_ms - frames[0].active_ms) as f64;
    let body = match opts.target_secs {
        Some(t) => {
            let b = t - hold_start - hold_end;
            if b < frame_secs {
                return Err(PlanError::TooShort);
            }
            b
        }
        None => (span_ms / 1000.0 / opts.speed.max(0.01)).max(frame_secs * frames.len().min(2) as f64),
    };

    // 放不下就抽帧
    let max_frames = ((body / frame_secs).floor() as usize).max(1);
    let picked: Vec<&StoredFrame> = select(&frames, max_frames, opts.early_density).into_iter().map(|i| frames[i]).collect();

    // 每帧的权重 = 到下一帧之间的活跃时间；太长的（比如反复缩放看图）封顶到中位数的 4 倍
    let mut weights: Vec<f64> = picked
        .windows(2)
        .map(|w| (w[1].active_ms.saturating_sub(w[0].active_ms)) as f64)
        .collect();
    let mut sorted = weights.clone();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.0);
    let cap = if median > 0.0 { median * 4.0 } else { f64::INFINITY };
    for w in &mut weights {
        *w = w.min(cap);
    }
    // 最后一帧没有“下一帧”，给它平均权重
    let avg = if weights.is_empty() { 1.0 } else { weights.iter().sum::<f64>() / weights.len() as f64 };
    weights.push(avg);
    let total_w: f64 = weights.iter().sum();
    let spare = (body - frame_secs * picked.len() as f64).max(0.0);

    let mut out = Vec::with_capacity(picked.len() + 1);
    if hold_start > 0.0 {
        out.push(PlannedFrame { path: last.path.clone(), duration_secs: hold_start });
    }
    for (f, w) in picked.iter().zip(&weights) {
        let share = if total_w > 0.0 { w / total_w } else { 1.0 / picked.len() as f64 };
        out.push(PlannedFrame { path: f.path.clone(), duration_secs: frame_secs + spare * share });
    }
    if let Some(l) = out.last_mut() {
        l.duration_secs += hold_end;
    }
    let total_secs = out.iter().map(|f| f.duration_secs).sum();
    let (out_width, out_height) = output_size(last.width, last.height, opts.aspect, opts.long_edge);
    Ok(RenderPlan { frames: out, out_width, out_height, fps, fill: opts.fill.clone(), total_secs })
}

/// ffmpeg concat 清单里的路径：单引号括起来，路径里的单引号写成 '\''。
fn quote(path: &std::path::Path) -> String {
    let s = path.to_string_lossy();
    // Windows 路径统一成正斜杠，ffmpeg 认，也避开反斜杠转义
    let s = if cfg!(windows) { s.replace('\\', "/") } else { s.into_owned() };
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// 生成 ffconcat 清单。最后一帧要再写一次，不然它的时长会被忽略（concat 分离器的规矩）。
pub fn ffconcat(plan: &RenderPlan) -> String {
    let mut s = String::from("ffconcat version 1.0\n");
    for f in &plan.frames {
        s.push_str(&format!("file {}\nduration {:.6}\n", quote(&f.path), f.duration_secs));
    }
    if let Some(l) = plan.frames.last() {
        s.push_str(&format!("file {}\n", quote(&l.path)));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames(n: u64, step_active: u64) -> Vec<StoredFrame> {
        (0..n)
            .map(|i| StoredFrame {
                session_id: "s".into(),
                seq: i + 1,
                path: PathBuf::from(format!("/f/{:06}.jpg", i + 1)),
                thumb_path: PathBuf::new(),
                t_ms: i * 10_000,
                active_ms: i * step_active,
                diff: 0.1,
                view_jump: false,
                width: 4000,
                height: 3000,
                source: "window".into(),
            })
            .collect()
    }

    #[test]
    fn hits_target_duration() {
        let fs = frames(500, 2_000);
        let opts = ExportOptions { target_secs: Some(10.0), hold_end_secs: 2.0, hold_start_secs: 1.0, ..Default::default() };
        let p = plan(&fs, &opts).unwrap();
        assert!((p.total_secs - 10.0).abs() < 1e-6, "{}", p.total_secs);
        // 放不下 500 帧：最多 7 秒 × 30 帧
        assert!(p.frames.len() <= 7 * 30 + 1);
        // 第一帧是成图预览，最后一帧也是成图，并带结尾停留
        assert_eq!(p.frames[0].path, fs[499].path);
        assert_eq!(p.frames.last().unwrap().path, fs[499].path);
        assert!(p.frames.last().unwrap().duration_secs >= 2.0);
        assert!(p.frames.iter().all(|f| f.duration_secs >= 1.0 / 30.0 - 1e-9));
    }

    #[test]
    fn keeps_first_and_last_when_sampling() {
        let fs = frames(100, 1_000);
        let p = plan(&fs, &ExportOptions { target_secs: Some(1.0), hold_end_secs: 0.0, ..Default::default() }).unwrap();
        assert_eq!(p.frames.len(), 30);
        assert_eq!(p.frames[0].path, fs[0].path);
        assert_eq!(p.frames.last().unwrap().path, fs[99].path);
        // 下标严格递增，没有重复帧
        let mut paths: Vec<_> = p.frames.iter().map(|f| f.path.clone()).collect();
        paths.dedup();
        assert_eq!(paths.len(), 30);
    }

    #[test]
    fn early_density_front_loads() {
        let fs = frames(1000, 1_000);
        let opts = |d| ExportOptions { target_secs: Some(1.0), hold_end_secs: 0.0, early_density: d, ..Default::default() };
        let uniform = plan(&fs, &opts(1.0)).unwrap();
        let early = plan(&fs, &opts(2.0)).unwrap();
        let mid = |p: &RenderPlan| p.frames.iter().filter(|f| f.path.as_path() < std::path::Path::new("/f/000500.jpg")).count();
        assert!(mid(&early) > mid(&uniform));
    }

    #[test]
    fn long_gap_is_capped() {
        let mut fs = frames(10, 1_000);
        for f in fs.iter_mut().skip(5) {
            f.active_ms += 3_600_000; // 中间一帧代表一小时
        }
        let p = plan(&fs, &ExportOptions { target_secs: Some(10.0), hold_end_secs: 0.0, ..Default::default() }).unwrap();
        let longest = p.frames.iter().map(|f| f.duration_secs).fold(0.0, f64::max);
        assert!(longest < 4.0, "{longest}");
    }

    #[test]
    fn speed_mode_and_errors() {
        let fs = frames(11, 6_000); // 60 秒活跃
        let p = plan(&fs, &ExportOptions { target_secs: None, speed: 30.0, hold_end_secs: 0.0, ..Default::default() }).unwrap();
        assert!((p.total_secs - 2.0).abs() < 1e-6);
        assert_eq!(plan(&[], &ExportOptions::default()), Err(PlanError::NoFrames));
        let short = ExportOptions { target_secs: Some(2.0), hold_end_secs: 3.0, ..Default::default() };
        assert_eq!(plan(&fs, &short), Err(PlanError::TooShort));
    }

    #[test]
    fn skip_view_jumps_and_range() {
        let mut fs = frames(10, 1_000);
        fs[3].view_jump = true;
        fs[9].view_jump = true; // 最后一帧总是保留
        let opts = ExportOptions { skip_view_jumps: true, target_secs: Some(100.0), hold_end_secs: 0.0, ..Default::default() };
        let p = plan(&fs, &opts).unwrap();
        assert_eq!(p.frames.len(), 9);
        let opts = ExportOptions { range: Some((20_000, 50_000)), target_secs: Some(100.0), ..Default::default() };
        assert_eq!(plan(&fs, &opts).unwrap().frames.len(), 4);
    }

    #[test]
    fn sizes() {
        assert_eq!(output_size(4000, 3000, Aspect::Original, None), (3840, 2880));
        assert_eq!(output_size(1001, 801, Aspect::Original, None), (1000, 800));
        assert_eq!(output_size(4000, 3000, Aspect::Portrait9x16, None), (1080, 1920));
        assert_eq!(output_size(4000, 3000, Aspect::Landscape16x9, Some(1280)), (1280, 720));
        assert_eq!(output_size(4000, 3000, Aspect::Portrait4x5, Some(1350)), (1080, 1350));
        assert_eq!(output_size(500, 500, Aspect::Square, Some(480)), (480, 480));
    }

    #[test]
    fn canvas_frames_are_preferred() {
        let mut fs = frames(10, 1_000);
        for f in &mut fs[4..] {
            f.source = CANVAS_SOURCE.into();
            f.width = 2560;
            f.height = 1707;
        }
        let opts = ExportOptions { target_secs: None, speed: 1.0, hold_end_secs: 0.0, ..Default::default() };
        let p = plan(&fs, &opts).unwrap();
        assert!(p.frames.iter().all(|f| fs[4..].iter().any(|c| c.path == f.path)));
        assert_eq!(p.out_width, 2560);

        let all = plan(&fs, &ExportOptions { prefer_canvas: false, ..opts.clone() }).unwrap();
        assert!(all.frames.iter().any(|f| f.path == fs[0].path));

        // 没有画布帧就照常用窗口帧
        let win = frames(10, 1_000);
        assert!(plan(&win, &opts).is_ok());
    }

    #[test]
    fn ffconcat_format() {
        let p = RenderPlan {
            frames: vec![
                PlannedFrame { path: PathBuf::from("/a/it's.jpg"), duration_secs: 0.5 },
                PlannedFrame { path: PathBuf::from("/b.jpg"), duration_secs: 1.0 },
            ],
            out_width: 2,
            out_height: 2,
            fps: 30,
            fill: Fill::Blur,
            total_secs: 1.5,
        };
        let s = ffconcat(&p);
        assert_eq!(
            s,
            "ffconcat version 1.0\nfile '/a/it'\\''s.jpg'\nduration 0.500000\nfile '/b.jpg'\nduration 1.000000\nfile '/b.jpg'\n"
        );
    }
}
