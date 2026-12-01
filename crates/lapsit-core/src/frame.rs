//! 一帧像素和对它的基本操作。
//!
//! 缩小一律用面积平均（每个输出像素取它覆盖的源像素的平均值），不会因为跳采样漏掉细线。

use serde::{Deserialize, Serialize};

/// 像素格式。Windows Graphics Capture 给 BGRA，PS 插件给 RGBA。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PixelFormat {
    Bgra8,
    Rgba8,
}

#[derive(Debug, thiserror::Error)]
pub enum FrameError {
    #[error("像素数据长度 {got} 和尺寸 {width}x{height} 对不上（应为 {want}）")]
    BadLength { width: u32, height: u32, got: usize, want: usize },
    #[error("尺寸不能为 0")]
    Empty,
    #[error("裁剪区域超出画面")]
    CropOutOfBounds,
    #[error("JPEG 编码失败：{0}")]
    Jpeg(String),
    #[error("画面太大，JPEG 最大边长 65535")]
    TooLarge,
}

/// 一帧画面，每像素 4 字节，行之间没有填充。
#[derive(Clone)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub data: Vec<u8>,
}

impl std::fmt::Debug for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Frame({}x{} {:?})", self.width, self.height, self.format)
    }
}

/// 像素坐标下的矩形。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// 相对坐标（0 到 1）下的矩形，绑定里存这个，窗口大小变了也能用。
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RelRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RelRect {
    /// 换算成某个画面尺寸下的像素矩形，至少 1×1，不会越界。
    pub fn to_pixels(&self, width: u32, height: u32) -> PixelRect {
        let clamp = |v: f32| v.clamp(0.0, 1.0);
        let x0 = (clamp(self.x) * width as f32).round() as u32;
        let y0 = (clamp(self.y) * height as f32).round() as u32;
        let x1 = (clamp(self.x + self.width) * width as f32).round() as u32;
        let y1 = (clamp(self.y + self.height) * height as f32).round() as u32;
        let x0 = x0.min(width.saturating_sub(1));
        let y0 = y0.min(height.saturating_sub(1));
        PixelRect {
            x: x0,
            y: y0,
            width: x1.max(x0 + 1).min(width) - x0,
            height: y1.max(y0 + 1).min(height) - y0,
        }
    }
}

/// 缩小后的灰度图，变化门用它比较。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LumaThumb {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// 一行（或一列）里，每个输出格子覆盖的源像素范围。
fn spans(src: u32, dst: u32) -> Vec<(u32, u32)> {
    (0..dst)
        .map(|i| {
            let a = (i as u64 * src as u64 / dst as u64) as u32;
            let b = (((i + 1) as u64 * src as u64).div_ceil(dst as u64)) as u32;
            (a, b.max(a + 1).min(src))
        })
        .collect()
}

impl Frame {
    pub fn new(width: u32, height: u32, format: PixelFormat, data: Vec<u8>) -> Result<Self, FrameError> {
        if width == 0 || height == 0 {
            return Err(FrameError::Empty);
        }
        let want = width as usize * height as usize * 4;
        if data.len() != want {
            return Err(FrameError::BadLength { width, height, got: data.len(), want });
        }
        Ok(Self { width, height, format, data })
    }

    /// 纯色画面，测试和占位用。
    pub fn solid(width: u32, height: u32, format: PixelFormat, rgba: [u8; 4]) -> Self {
        let px = match format {
            PixelFormat::Rgba8 => rgba,
            PixelFormat::Bgra8 => [rgba[2], rgba[1], rgba[0], rgba[3]],
        };
        let data = px.repeat(width as usize * height as usize);
        Self { width, height, format, data }
    }

    /// 某个像素的 RGB。
    pub fn rgb_at(&self, x: u32, y: u32) -> [u8; 3] {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        let p = &self.data[i..i + 4];
        match self.format {
            PixelFormat::Rgba8 => [p[0], p[1], p[2]],
            PixelFormat::Bgra8 => [p[2], p[1], p[0]],
        }
    }

    /// 设某个像素的颜色（测试里画笔画用）。
    pub fn set_rgb(&mut self, x: u32, y: u32, rgb: [u8; 3]) {
        let i = (y as usize * self.width as usize + x as usize) * 4;
        let p = &mut self.data[i..i + 4];
        match self.format {
            PixelFormat::Rgba8 => p[..3].copy_from_slice(&rgb),
            PixelFormat::Bgra8 => {
                p[0] = rgb[2];
                p[1] = rgb[1];
                p[2] = rgb[0];
            }
        }
    }

    fn rgb_index(&self) -> (usize, usize, usize) {
        match self.format {
            PixelFormat::Rgba8 => (0, 1, 2),
            PixelFormat::Bgra8 => (2, 1, 0),
        }
    }

    /// 缩成 `width × height` 的灰度图（不保持比例，只用来比较）。
    pub fn luma_thumb(&self, width: u32, height: u32) -> LumaThumb {
        let (ri, gi, bi) = self.rgb_index();
        let xs = spans(self.width, width.min(self.width));
        let ys = spans(self.height, height.min(self.height));
        let stride = self.width as usize * 4;
        let mut pixels = Vec::with_capacity(xs.len() * ys.len());
        for &(y0, y1) in &ys {
            for &(x0, x1) in &xs {
                let mut sum: u64 = 0;
                for y in y0..y1 {
                    let row = &self.data[y as usize * stride..];
                    for x in x0..x1 {
                        let p = &row[x as usize * 4..x as usize * 4 + 4];
                        sum += (p[ri] as u64 * 77 + p[gi] as u64 * 150 + p[bi] as u64 * 29) >> 8;
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u64;
                pixels.push((sum / n) as u8);
            }
        }
        LumaThumb { width: xs.len() as u32, height: ys.len() as u32, pixels }
    }

    /// 缩小到长边不超过 `max_edge`，保持比例；本来就够小时原样返回。
    pub fn downscale_fit(&self, max_edge: u32) -> Frame {
        let long = self.width.max(self.height);
        if long <= max_edge || max_edge == 0 {
            return self.clone();
        }
        let w = ((self.width as u64 * max_edge as u64) / long as u64).max(1) as u32;
        let h = ((self.height as u64 * max_edge as u64) / long as u64).max(1) as u32;
        self.resize_area(w, h)
    }

    /// 面积平均缩小到指定尺寸（只用于缩小）。
    pub fn resize_area(&self, width: u32, height: u32) -> Frame {
        let xs = spans(self.width, width.min(self.width));
        let ys = spans(self.height, height.min(self.height));
        let stride = self.width as usize * 4;
        let mut data = Vec::with_capacity(xs.len() * ys.len() * 4);
        for &(y0, y1) in &ys {
            for &(x0, x1) in &xs {
                let mut acc = [0u64; 4];
                for y in y0..y1 {
                    let row = &self.data[y as usize * stride..];
                    for x in x0..x1 {
                        let p = &row[x as usize * 4..x as usize * 4 + 4];
                        for c in 0..4 {
                            acc[c] += p[c] as u64;
                        }
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)) as u64;
                for a in acc {
                    data.push((a / n) as u8);
                }
            }
        }
        Frame { width: xs.len() as u32, height: ys.len() as u32, format: self.format, data }
    }

    /// 裁出一块。
    pub fn crop(&self, rect: PixelRect) -> Result<Frame, FrameError> {
        if rect.width == 0 || rect.height == 0 {
            return Err(FrameError::Empty);
        }
        if rect.x + rect.width > self.width || rect.y + rect.height > self.height {
            return Err(FrameError::CropOutOfBounds);
        }
        let stride = self.width as usize * 4;
        let mut data = Vec::with_capacity(rect.width as usize * rect.height as usize * 4);
        for y in rect.y..rect.y + rect.height {
            let start = y as usize * stride + rect.x as usize * 4;
            data.extend_from_slice(&self.data[start..start + rect.width as usize * 4]);
        }
        Ok(Frame { width: rect.width, height: rect.height, format: self.format, data })
    }

    /// 编码成 JPEG。
    pub fn encode_jpeg(&self, quality: u8) -> Result<Vec<u8>, FrameError> {
        if self.width > u16::MAX as u32 || self.height > u16::MAX as u32 {
            return Err(FrameError::TooLarge);
        }
        let color = match self.format {
            PixelFormat::Rgba8 => jpeg_encoder::ColorType::Rgba,
            PixelFormat::Bgra8 => jpeg_encoder::ColorType::Bgra,
        };
        let mut out = Vec::with_capacity(self.data.len() / 8);
        jpeg_encoder::Encoder::new(&mut out, quality.clamp(1, 100))
            .encode(&self.data, self.width as u16, self.height as u16, color)
            .map_err(|e| FrameError::Jpeg(e.to_string()))?;
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_bad_length() {
        assert!(Frame::new(2, 2, PixelFormat::Rgba8, vec![0; 15]).is_err());
        assert!(Frame::new(0, 2, PixelFormat::Rgba8, vec![]).is_err());
        assert!(Frame::new(2, 2, PixelFormat::Rgba8, vec![0; 16]).is_ok());
    }

    #[test]
    fn bgra_and_rgba_agree() {
        let a = Frame::solid(4, 4, PixelFormat::Rgba8, [200, 100, 50, 255]);
        let b = Frame::solid(4, 4, PixelFormat::Bgra8, [200, 100, 50, 255]);
        assert_eq!(a.rgb_at(1, 1), b.rgb_at(1, 1));
        assert_eq!(a.luma_thumb(2, 2), b.luma_thumb(2, 2));
    }

    #[test]
    fn thin_line_survives_downscale() {
        // 1000×1000 白底上一条 3 像素宽的黑线，缩到 128 后仍能看出来
        let mut f = Frame::solid(1000, 1000, PixelFormat::Bgra8, [255, 255, 255, 255]);
        for y in 0..1000 {
            for x in 500..503 {
                f.set_rgb(x, y, [0, 0, 0]);
            }
        }
        let t = f.luma_thumb(128, 128);
        assert_eq!(t.width, 128);
        assert!(t.pixels.iter().any(|&p| p < 230), "线条被平均掉了");
    }

    #[test]
    fn downscale_keeps_aspect() {
        let f = Frame::solid(4000, 3000, PixelFormat::Rgba8, [10, 20, 30, 255]);
        let s = f.downscale_fit(400);
        assert_eq!((s.width, s.height), (400, 300));
        assert_eq!(s.rgb_at(10, 10), [10, 20, 30]);
        let same = f.downscale_fit(5000);
        assert_eq!((same.width, same.height), (4000, 3000));
    }

    #[test]
    fn crop_and_rel_rect() {
        let mut f = Frame::solid(10, 10, PixelFormat::Rgba8, [0, 0, 0, 255]);
        f.set_rgb(5, 5, [255, 0, 0]);
        let r = RelRect { x: 0.5, y: 0.5, width: 0.5, height: 0.5 }.to_pixels(10, 10);
        assert_eq!(r, PixelRect { x: 5, y: 5, width: 5, height: 5 });
        let c = f.crop(r).unwrap();
        assert_eq!(c.rgb_at(0, 0), [255, 0, 0]);
        assert!(f.crop(PixelRect { x: 8, y: 8, width: 5, height: 5 }).is_err());
        // 越界的相对矩形会被夹住
        let r = RelRect { x: 0.9, y: 0.9, width: 0.5, height: 0.5 }.to_pixels(10, 10);
        assert_eq!(r, PixelRect { x: 9, y: 9, width: 1, height: 1 });
    }

    #[test]
    fn jpeg_roundtrip_header() {
        let f = Frame::solid(64, 32, PixelFormat::Bgra8, [255, 0, 0, 255]);
        let j = f.encode_jpeg(90).unwrap();
        assert_eq!(&j[..2], &[0xFF, 0xD8]);
    }
}
