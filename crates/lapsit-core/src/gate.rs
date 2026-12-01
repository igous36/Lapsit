//! 变化门：画面有变化才收帧。
//!
//! 每帧缩成 128×128 灰度图，和上一张收下的帧比。变化太小（光标闪烁一类）直接丢；
//! 有变化但离上一张不到最小间隔，先放在“待收”位上，间隔到了再收，
//! 这样一笔画完停下来时，停下那一刻的画面不会丢。

use crate::frame::{Frame, LumaThumb};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GateConfig {
    /// 比较用灰度图的边长。
    pub thumb_size: u32,
    /// 灰度差超过多少算这个格子变了（0–255）。
    pub pixel_threshold: u8,
    /// 至少变了几个格子才算画面有变化。
    pub min_changed_pixels: u32,
    /// 两张收下的帧之间至少隔多久，毫秒。
    pub min_interval_ms: u64,
    /// 变化格子超过这个比例，当成缩放、平移、旋转造成的整幅跳动。
    pub view_jump_fraction: f32,
}

impl Default for GateConfig {
    fn default() -> Self {
        Self {
            thumb_size: 128,
            pixel_threshold: 3,
            min_changed_pixels: 2,
            min_interval_ms: 2000,
            view_jump_fraction: 0.6,
        }
    }
}

/// 收下的一帧。
#[derive(Debug)]
pub struct Kept {
    pub frame: Frame,
    /// 画面被捕获的时间。
    pub t_ms: u64,
    /// 和上一张收下的帧相比，变化格子的比例（0–1）。
    pub diff: f32,
    /// 看起来是视图跳动（缩放、平移、旋转），不是画了东西。
    pub view_jump: bool,
}

struct Pending {
    frame: Frame,
    thumb: LumaThumb,
    t_ms: u64,
    changed: u32,
}

pub struct ChangeGate {
    cfg: GateConfig,
    last_thumb: Option<LumaThumb>,
    last_kept_ms: Option<u64>,
    pending: Option<Pending>,
}

/// 两张灰度图之间变了多少个格子。尺寸不同（窗口改了大小）算全变。
pub fn changed_pixels(a: &LumaThumb, b: &LumaThumb, threshold: u8) -> u32 {
    if a.width != b.width || a.height != b.height {
        return a.pixels.len() as u32;
    }
    a.pixels
        .iter()
        .zip(&b.pixels)
        .filter(|(x, y)| x.abs_diff(**y) > threshold)
        .count() as u32
}

impl ChangeGate {
    pub fn new(cfg: GateConfig) -> Self {
        Self { cfg, last_thumb: None, last_kept_ms: None, pending: None }
    }

    pub fn config(&self) -> &GateConfig {
        &self.cfg
    }

    /// 换了作品时调用：下一帧一定会被收下。
    pub fn reset(&mut self) {
        self.last_thumb = None;
        self.last_kept_ms = None;
        self.pending = None;
    }

    /// 是否有一帧等着间隔到了再收。
    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    /// 送进一帧。返回值是此刻应该存下的帧（可能没有）。
    pub fn offer(&mut self, frame: Frame, now_ms: u64) -> Option<Kept> {
        let size = self.cfg.thumb_size;
        let thumb = frame.luma_thumb(size, size);
        let changed = match &self.last_thumb {
            None => thumb.pixels.len() as u32,
            Some(last) => changed_pixels(last, &thumb, self.cfg.pixel_threshold),
        };
        if changed < self.cfg.min_changed_pixels {
            // 和上一张收下的一样（比如撤销回去了），之前待收的那张也不用收了
            self.pending = None;
            return None;
        }
        let due = match self.last_kept_ms {
            None => true,
            Some(t) => now_ms.saturating_sub(t) >= self.cfg.min_interval_ms,
        };
        let p = Pending { frame, thumb, t_ms: now_ms, changed };
        if due {
            self.pending = None;
            Some(self.accept(p, now_ms))
        } else {
            self.pending = Some(p);
            None
        }
    }

    /// 定时调用：待收的那张到了间隔就收下。
    pub fn tick(&mut self, now_ms: u64) -> Option<Kept> {
        let due = match (self.last_kept_ms, &self.pending) {
            (_, None) => false,
            (None, Some(_)) => true,
            (Some(t), Some(_)) => now_ms.saturating_sub(t) >= self.cfg.min_interval_ms,
        };
        if due {
            let p = self.pending.take()?;
            Some(self.accept(p, now_ms))
        } else {
            None
        }
    }

    /// 暂停或停止前调用：不管间隔，把待收的那张收下。
    pub fn flush(&mut self, now_ms: u64) -> Option<Kept> {
        let p = self.pending.take()?;
        Some(self.accept(p, now_ms))
    }

    fn accept(&mut self, p: Pending, now_ms: u64) -> Kept {
        let total = p.thumb.pixels.len().max(1) as f32;
        let diff = p.changed as f32 / total;
        let view_jump = self.last_thumb.is_some() && diff >= self.cfg.view_jump_fraction;
        self.last_thumb = Some(p.thumb);
        self.last_kept_ms = Some(now_ms);
        Kept { frame: p.frame, t_ms: p.t_ms, diff, view_jump }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::PixelFormat;

    fn white() -> Frame {
        Frame::solid(512, 512, PixelFormat::Bgra8, [255, 255, 255, 255])
    }

    fn stroke(mut f: Frame, x0: u32, len: u32) -> Frame {
        for x in x0..x0 + len {
            for y in 200..206 {
                f.set_rgb(x, y, [0, 0, 0]);
            }
        }
        f
    }

    #[test]
    fn first_frame_is_kept() {
        let mut g = ChangeGate::new(GateConfig::default());
        let k = g.offer(white(), 0).unwrap();
        assert!(!k.view_jump);
        assert_eq!(k.diff, 1.0);
    }

    #[test]
    fn identical_frames_are_dropped() {
        let mut g = ChangeGate::new(GateConfig::default());
        g.offer(white(), 0).unwrap();
        assert!(g.offer(white(), 5000).is_none());
        assert!(!g.has_pending());
    }

    #[test]
    fn small_stroke_is_detected() {
        let mut g = ChangeGate::new(GateConfig::default());
        g.offer(white(), 0).unwrap();
        let k = g.offer(stroke(white(), 100, 20), 3000).expect("一小笔应该算变化");
        assert!(k.diff > 0.0 && k.diff < 0.05);
        assert!(!k.view_jump);
    }

    #[test]
    fn last_stroke_before_pause_is_not_lost() {
        let mut g = ChangeGate::new(GateConfig::default());
        g.offer(white(), 0).unwrap();
        // 间隔内画了两笔，然后停下：不会立刻收，但待收位上是最新的那张
        assert!(g.offer(stroke(white(), 100, 20), 500).is_none());
        let latest = stroke(stroke(white(), 100, 20), 300, 40);
        assert!(g.offer(latest, 900).is_none());
        assert!(g.tick(1500).is_none());
        let k = g.tick(2000).expect("间隔到了要收下最后一张");
        assert_eq!(k.t_ms, 900);
        assert_eq!(k.frame.rgb_at(320, 202), [0, 0, 0]);
    }

    #[test]
    fn undo_back_to_kept_cancels_pending() {
        let mut g = ChangeGate::new(GateConfig::default());
        g.offer(white(), 0).unwrap();
        assert!(g.offer(stroke(white(), 100, 20), 500).is_none());
        assert!(g.offer(white(), 800).is_none());
        assert!(g.tick(5000).is_none());
    }

    #[test]
    fn flush_ignores_interval() {
        let mut g = ChangeGate::new(GateConfig::default());
        g.offer(white(), 0).unwrap();
        g.offer(stroke(white(), 100, 20), 100);
        assert!(g.flush(200).is_some());
        assert!(g.flush(300).is_none());
    }

    #[test]
    fn whole_view_change_is_flagged() {
        let mut g = ChangeGate::new(GateConfig::default());
        g.offer(white(), 0).unwrap();
        let k = g.offer(Frame::solid(512, 512, PixelFormat::Bgra8, [40, 40, 40, 255]), 3000).unwrap();
        assert!(k.view_jump);
    }

    #[test]
    fn reset_forces_next_keep() {
        let mut g = ChangeGate::new(GateConfig::default());
        g.offer(white(), 0).unwrap();
        g.reset();
        assert!(g.offer(white(), 10).is_some());
    }
}
