//! 端到端：造一组帧存进仓库，按计划用真的 ffmpeg 导出，检查片长。
//! 机器上没有 ffmpeg 时跳过。

use lapsit_core::ffmpeg::{self, Encoder};
use lapsit_core::frame::{Frame, PixelFormat};
use lapsit_core::gate::{ChangeGate, GateConfig};
use lapsit_core::plan::{plan, Aspect, ExportOptions, Fill};
use lapsit_core::store::{NewFrame, Store};
use std::path::Path;
use std::process::Command;

fn probe_duration(path: &Path) -> f64 {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1"])
        .arg(path)
        .output()
        .expect("ffprobe");
    String::from_utf8_lossy(&out.stdout).trim().parse().expect("时长")
}

/// 视频流的像素格式、色彩范围和色彩矩阵。
fn probe_color(path: &Path) -> String {
    let out = Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=pix_fmt,color_range,color_space", "-of", "csv=p=0"])
        .arg(path)
        .output()
        .expect("ffprobe");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

#[test]
fn record_then_export() {
    let Some(ff) = ffmpeg::locate(&[]) else {
        eprintln!("没有 ffmpeg，跳过");
        return;
    };
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = Store::open(dir.path().join("store")).unwrap();
    let art = store.find_or_create_artwork("Photoshop.exe", "test.psd", "test.psd", 0).unwrap();
    let mut w = store.begin_session(&art.id, "window", 0).unwrap();

    // 模拟作画：每 500ms 来一帧，每 4 帧多画一笔；中间有很多重复帧，变化门会丢掉
    let mut gate = ChangeGate::new(GateConfig { min_interval_ms: 1000, ..Default::default() });
    let mut canvas = Frame::solid(640, 480, PixelFormat::Bgra8, [250, 248, 240, 255]);
    let mut kept = 0;
    for i in 0..200u64 {
        let now = i * 500;
        if i % 4 == 0 {
            let x0 = (i * 3) as u32 % 600;
            for x in x0..x0 + 30 {
                for y in 100 + (i as u32 % 300)..106 + (i as u32 % 300) {
                    canvas.set_rgb(x, y, [30, 60, 120]);
                }
            }
        }
        let got = gate.offer(canvas.clone(), now).or_else(|| gate.tick(now));
        if let Some(k) = got {
            let jpeg = k.frame.encode_jpeg(90).unwrap();
            let thumb = k.frame.downscale_fit(256).encode_jpeg(80).unwrap();
            w.append(NewFrame {
                jpeg: &jpeg,
                thumb_jpeg: &thumb,
                t_ms: k.t_ms,
                active_ms: k.t_ms,
                diff: k.diff,
                view_jump: k.view_jump,
                width: k.frame.width,
                height: k.frame.height,
            })
            .unwrap();
            kept += 1;
        }
    }
    assert!(kept > 20 && kept < 120, "收下 {kept} 帧");
    w.close(100_000, 100_000, vec![]).unwrap();

    let frames = store.frames(&art.id).unwrap();
    let opts = ExportOptions {
        target_secs: Some(4.0),
        hold_start_secs: 0.5,
        hold_end_secs: 1.0,
        aspect: Aspect::Portrait9x16,
        long_edge: Some(480),
        fill: Fill::Blur,
        ..Default::default()
    };
    let p = plan(&frames, &opts).unwrap();
    assert_eq!((p.out_width, p.out_height), (270, 480));

    let out = dir.path().join("out.mp4");
    let mut last = 0.0;
    let used = ffmpeg::export(&ff, &p, &out, &[Encoder::X264], |v| last = v).unwrap();
    assert_eq!(used, Encoder::X264);
    assert_eq!(last, 1.0);
    let d = probe_duration(&out);
    assert!((d - 4.0).abs() < 0.2, "片长 {d}");
    // 播放器和网站普遍按 BT.709、有限范围解读 H.264，标错了颜色会发灰或偏色
    assert_eq!(probe_color(&out), "yuv420p,tv,bt709");
    assert!(!out.with_extension("lapsit-concat.txt").exists());

    let gif = dir.path().join("out.gif");
    let p = plan(&frames, &ExportOptions { target_secs: Some(2.0), long_edge: Some(240), fps: 15, fill: Fill::Color("#ffffff".into()), ..opts }).unwrap();
    ffmpeg::export(&ff, &p, &gif, &[Encoder::Gif], |_| {}).unwrap();
    assert!(std::fs::metadata(&gif).unwrap().len() > 0);
}

#[test]
fn bad_encoder_falls_back() {
    let Some(ff) = ffmpeg::locate(&[]) else { return };
    let dir = tempfile::tempdir().unwrap();
    let img = dir.path().join("a.jpg");
    std::fs::write(&img, Frame::solid(64, 64, PixelFormat::Rgba8, [9, 9, 9, 255]).encode_jpeg(90).unwrap()).unwrap();
    let p = lapsit_core::plan::RenderPlan {
        frames: vec![lapsit_core::plan::PlannedFrame { path: img, duration_secs: 1.0 }],
        out_width: 64,
        out_height: 64,
        fps: 10,
        fill: Fill::Blur,
        total_secs: 1.0,
    };
    // 这台机器没有 NVIDIA 显卡时 nvenc 会失败（编进了也一样），应该退回 x264
    let out = dir.path().join("o.mp4");
    let used = ffmpeg::export(&ff, &p, &out, &ffmpeg::VIDEO_PREFERENCE, |_| {}).unwrap();
    assert!(out.exists());
    eprintln!("用了 {used:?}");
}

#[test]
fn cancel_stops_and_cleans_up() {
    let Some(ff) = ffmpeg::locate(&[]) else { return };
    let dir = tempfile::tempdir().unwrap();
    let img = dir.path().join("a.jpg");
    std::fs::write(&img, Frame::solid(640, 480, PixelFormat::Rgba8, [9, 90, 9, 255]).encode_jpeg(90).unwrap()).unwrap();
    // 很长的片子，取消前一定还没导完
    let p = lapsit_core::plan::RenderPlan {
        frames: vec![lapsit_core::plan::PlannedFrame { path: img, duration_secs: 600.0 }],
        out_width: 640,
        out_height: 480,
        fps: 30,
        fill: Fill::Blur,
        total_secs: 600.0,
    };
    let out = dir.path().join("o.mp4");
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let started = std::time::Instant::now();
    let r = ffmpeg::export_cancellable(&ff, &p, &out, &[Encoder::X264], &cancel, |v| {
        if v > 0.0 {
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    });
    assert!(matches!(r, Err(ffmpeg::FfmpegError::Cancelled)), "{r:?}");
    assert!(started.elapsed().as_secs() < 30);
    assert!(!out.exists(), "取消后不留半个文件");
    assert!(!out.with_extension("lapsit-concat.txt").exists());
}
