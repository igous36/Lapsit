// Change gate: keep frames only when the canvas changes

use crate::frame::{Frame, LumaThumb};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct GateConfig {
    pub thumb_size: u32,
    pub pixel_threshold: u8,
    pub min_changed_pixels: u32,
    pub min_interval_ms: u64,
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

#[derive(Debug)]
pub struct Kept {
    pub frame: Frame,
    pub t_ms: u64,
    pub diff: f32,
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

    pub fn reset(&mut self) {
        self.last_thumb = None;
        self.last_kept_ms = None;
        self.pending = None;
    }

    pub fn has_pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn offer(&mut self, frame: Frame, now_ms: u64) -> Option<Kept> {
        let size = self.cfg.thumb_size;
        let thumb = frame.luma_thumb(size, size);
        let changed = match &self.last_thumb {
            None => thumb.pixels.len() as u32,
            Some(last) => changed_pixels(last, &thumb, self.cfg.pixel_threshold),
        };
        if changed < self.cfg.min_changed_pixels {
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
