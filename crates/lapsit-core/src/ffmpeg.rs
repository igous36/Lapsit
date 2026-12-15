// ffmpeg arguments, encoder probing and progress

use crate::plan::{ffconcat, Fill, RenderPlan};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoder {
    X264,
    Nvenc,
    Qsv,
    Amf,
    Gif,
}

impl Encoder {
    pub fn ffmpeg_name(self) -> &'static str {
        match self {
            Encoder::X264 => "libx264",
            Encoder::Nvenc => "h264_nvenc",
            Encoder::Qsv => "h264_qsv",
            Encoder::Amf => "h264_amf",
            Encoder::Gif => "gif",
        }
    }

    fn args(self) -> Vec<&'static str> {
        let mp4 = [
            "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv", "-movflags",
            "+faststart",
        ];
        let mut a: Vec<&'static str> = match self {
            Encoder::X264 => vec![
                "-c:v", "libx264", "-preset", "medium", "-crf", "18", "-threads", "4", "-rc-lookahead", "10", "-pix_fmt",
                "yuv420p",
            ],
            Encoder::Nvenc => {
                vec!["-c:v", "h264_nvenc", "-preset", "p5", "-rc", "vbr", "-cq", "19", "-b:v", "0", "-pix_fmt", "yuv420p"]
            }
            Encoder::Qsv => vec!["-c:v", "h264_qsv", "-global_quality", "20", "-pix_fmt", "nv12"],
            Encoder::Amf => {
                vec!["-c:v", "h264_amf", "-quality", "quality", "-rc", "cqp", "-qp_i", "20", "-qp_p", "22", "-pix_fmt", "yuv420p"]
            }
            Encoder::Gif => return vec!["-loop", "0"],
        };
        a.extend(mp4);
        a
    }
}

pub const VIDEO_PREFERENCE: [Encoder; 4] = [Encoder::Nvenc, Encoder::Qsv, Encoder::Amf, Encoder::X264];

#[derive(Debug, thiserror::Error)]
pub enum FfmpegError {
    #[error("未找到 ffmpeg")]
    NotFound,
    #[error("启动 ffmpeg 失败：{0}")]
    Spawn(std::io::Error),
    #[error("写入帧清单失败：{0}")]
    Io(std::io::Error),
    #[error("ffmpeg 出错（{encoder}）：{message}")]
    Failed { encoder: &'static str, message: String },
    #[error("当前 ffmpeg 不包含可用的编码器")]
    NoEncoder,
    #[error("已取消")]
    Cancelled,
}

pub fn parse_encoders(text: &str) -> Vec<Encoder> {
    let names: Vec<&str> = text
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let flags = it.next()?;
            let name = it.next()?;
            (flags.len() == 6 && flags.starts_with('V')).then_some(name)
        })
        .collect();
    [Encoder::Nvenc, Encoder::Qsv, Encoder::Amf, Encoder::X264, Encoder::Gif]
        .into_iter()
        .filter(|e| names.contains(&e.ffmpeg_name()))
        .collect()
}

fn command(ffmpeg: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(ffmpeg);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

pub fn probe_encoders(ffmpeg: &Path) -> Result<Vec<Encoder>, FfmpegError> {
    let out = command(ffmpeg).args(["-hide_banner", "-encoders"]).stdin(Stdio::null()).output().map_err(FfmpegError::Spawn)?;
    Ok(parse_encoders(&String::from_utf8_lossy(&out.stdout)))
}

pub fn locate(candidates: &[PathBuf]) -> Option<PathBuf> {
    let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    let env = std::env::var_os("LAPSIT_FFMPEG").map(PathBuf::from);
    let path_dirs = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).map(|d| d.join(exe)).collect::<Vec<_>>());
    candidates.iter().cloned().chain(env).chain(path_dirs.into_iter().flatten()).find(|p| p.is_file())
}

pub fn filter_graph(plan: &RenderPlan, encoder: Encoder) -> String {
    let (w, h, fps) = (plan.out_width, plan.out_height, plan.fps);
    let fit = format!("scale={w}:{h}:force_original_aspect_ratio=decrease:flags=lanczos");
    let body = match &plan.fill {
        Fill::Blur => {
            let r = (w.min(h) / 40).max(2);
            format!(
                "[0:v]split=2[bg][fg];\
                 [bg]scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},boxblur={r}:2,eq=brightness=-0.06[bgb];\
                 [fg]{fit}[fgs];\
                 [bgb][fgs]overlay=(W-w)/2:(H-h)/2,setsar=1,fps={fps}"
            )
        }
        Fill::Color(c) => {
            let hex: String = c.trim_start_matches('#').chars().filter(|c| c.is_ascii_hexdigit()).take(6).collect();
            let hex = if hex.len() == 6 { hex } else { "000000".into() };
            format!("[0:v]{fit},pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=0x{hex},setsar=1,fps={fps}")
        }
    };
    match encoder {
        Encoder::Gif => format!("{body},split[ga][gb];[ga]palettegen=stats_mode=diff[gp];[gb][gp]paletteuse=dither=bayer:bayer_scale=4[v]"),
        _ => format!("{body},scale=out_color_matrix=bt709:out_range=tv,format=yuv420p[v]"),
    }
}

pub fn build_args(plan: &RenderPlan, concat_path: &Path, out_path: &Path, encoder: Encoder) -> Vec<String> {
    let mut a: Vec<String> = [
        "-hide_banner", "-nostdin", "-y", "-loglevel", "error", "-progress", "pipe:1", "-nostats", "-f", "concat", "-safe",
        "0", "-i",
    ]
    .into_iter()
    .map(String::from)
    .collect();
    a.push(concat_path.to_string_lossy().into_owned());
    a.extend(["-filter_complex_threads", "4"].map(String::from));
    a.push("-filter_complex".into());
    a.push(filter_graph(plan, encoder));
    a.extend(["-map", "[v]", "-an"].map(String::from));
    a.extend(encoder.args().into_iter().map(String::from));
    a.push("-t".into());
    a.push(format!("{:.3}", plan.total_secs));
    a.push(out_path.to_string_lossy().into_owned());
    a
}

pub struct ProgressParser {
    total_us: f64,
}

impl ProgressParser {
    pub fn new(total_secs: f64) -> Self {
        Self { total_us: (total_secs * 1e6).max(1.0) }
    }

    pub fn feed(&self, line: &str) -> Option<f32> {
        let (k, v) = line.trim().split_once('=')?;
        match k {
            "out_time_us" | "out_time_ms" => {
                let us: f64 = v.trim().parse().ok()?;
                Some((us / self.total_us).clamp(0.0, 1.0) as f32)
            }
            "progress" if v.trim() == "end" => Some(1.0),
            _ => None,
        }
    }
}

pub fn run(ffmpeg: &Path, args: &[String], total_secs: f64, encoder: Encoder, on_progress: impl FnMut(f32)) -> Result<(), FfmpegError> {
    run_cancellable(ffmpeg, args, total_secs, encoder, &AtomicBool::new(false), on_progress)
}

pub fn run_cancellable(
    ffmpeg: &Path,
    args: &[String],
    total_secs: f64,
    encoder: Encoder,
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(f32),
) -> Result<(), FfmpegError> {
    let mut child = command(ffmpeg)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(FfmpegError::Spawn)?;
    let mut stderr = child.stderr.take().expect("已设成 piped");
    let err_thread = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = stderr.read_to_string(&mut s);
        s
    });
    let parser = ProgressParser::new(total_secs);
    let stdout = child.stdout.take().expect("已设成 piped");
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let out_thread = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if tx.send(line).is_err() {
                break;
            }
        }
    });
    loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = out_thread.join();
            let _ = err_thread.join();
            return Err(FfmpegError::Cancelled);
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                if let Some(p) = parser.feed(&line) {
                    on_progress(p);
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    let _ = out_thread.join();
    let status = child.wait().map_err(FfmpegError::Spawn)?;
    let err = err_thread.join().unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        let tail: Vec<&str> = err.lines().rev().take(6).collect();
        let message = tail.into_iter().rev().collect::<Vec<_>>().join(" / ");
        Err(FfmpegError::Failed { encoder: encoder.ffmpeg_name(), message: if message.is_empty() { status.to_string() } else { message } })
    }
}

pub fn export(
    ffmpeg: &Path,
    plan: &RenderPlan,
    out_path: &Path,
    encoders: &[Encoder],
    on_progress: impl FnMut(f32),
) -> Result<Encoder, FfmpegError> {
    export_cancellable(ffmpeg, plan, out_path, encoders, &AtomicBool::new(false), on_progress)
}

pub fn export_cancellable(
    ffmpeg: &Path,
    plan: &RenderPlan,
    out_path: &Path,
    encoders: &[Encoder],
    cancel: &AtomicBool,
    mut on_progress: impl FnMut(f32),
) -> Result<Encoder, FfmpegError> {
    let available = probe_encoders(ffmpeg)?;
    let to_try: Vec<Encoder> = encoders.iter().copied().filter(|e| available.contains(e)).collect();
    if to_try.is_empty() {
        return Err(FfmpegError::NoEncoder);
    }
    let concat_path = out_path.with_extension("lapsit-concat.txt");
    std::fs::write(&concat_path, ffconcat(plan)).map_err(FfmpegError::Io)?;
    let mut last_err = FfmpegError::NoEncoder;
    for enc in to_try {
        let args = build_args(plan, &concat_path, out_path, enc);
        match run_cancellable(ffmpeg, &args, plan.total_secs, enc, cancel, &mut on_progress) {
            Ok(()) => {
                let _ = std::fs::remove_file(&concat_path);
                return Ok(enc);
            }
            Err(FfmpegError::Cancelled) => {
                last_err = FfmpegError::Cancelled;
                break;
            }
            Err(e) => last_err = e,
        }
    }
    let _ = std::fs::remove_file(&concat_path);
    let _ = std::fs::remove_file(out_path);
    Err(last_err)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::PlannedFrame;

    fn plan(fill: Fill) -> RenderPlan {
        RenderPlan {
            frames: vec![PlannedFrame { path: "/a.jpg".into(), duration_secs: 1.0 }],
            out_width: 1080,
            out_height: 1920,
            fps: 30,
            fill,
            total_secs: 1.0,
        }
    }

    #[test]
    fn encoders_from_listing() {
        let text = " V....D libx264              libx264 H.264 / AVC\n V....D h264_nvenc           NVIDIA NVENC\n A....D aac                  AAC\n V....D gif                  GIF\n ------\n";
        assert_eq!(parse_encoders(text), vec![Encoder::Nvenc, Encoder::X264, Encoder::Gif]);
    }

    #[test]
    fn graph_shapes() {
        let g = filter_graph(&plan(Fill::Blur), Encoder::X264);
        assert!(g.contains("boxblur=27:2"));
        assert!(g.ends_with("fps=30,scale=out_color_matrix=bt709:out_range=tv,format=yuv420p[v]"));
        let g = filter_graph(&plan(Fill::Color("#1a2B3c".into())), Encoder::X264);
        assert!(g.contains("color=0x1a2B3c"));
        let g = filter_graph(&plan(Fill::Color("oops".into())), Encoder::Gif);
        assert!(g.contains("color=0x000000"));
        assert!(g.ends_with("paletteuse=dither=bayer:bayer_scale=4[v]"));
    }

    #[test]
    fn args_order() {
        let a = build_args(&plan(Fill::Blur), Path::new("list.txt"), Path::new("out.mp4"), Encoder::X264);
        assert_eq!(a.last().unwrap(), "out.mp4");
        let i = a.iter().position(|x| x == "-i").unwrap();
        assert_eq!(a[i + 1], "list.txt");
        assert!(a.contains(&"libx264".to_string()));
        let th = a.iter().position(|x| x == "-threads").unwrap();
        assert_eq!(a[th + 1], "4", "x264 要限制线程数，开着 PS 时内存不够");
        let ft = a.iter().position(|x| x == "-filter_complex_threads").unwrap();
        assert!(ft < a.iter().position(|x| x == "-filter_complex").unwrap());
        let t = a.iter().position(|x| x == "-t").unwrap();
        assert_eq!(a[t + 1], "1.000");
        assert_eq!(t + 3, a.len(), "-t 要放在输出文件前面");
    }

    #[test]
    fn progress() {
        let p = ProgressParser::new(10.0);
        assert_eq!(p.feed("out_time_us=5000000"), Some(0.5));
        assert_eq!(p.feed("out_time_us=N/A"), None);
        assert_eq!(p.feed("frame=12"), None);
        assert_eq!(p.feed("progress=end"), Some(1.0));
        assert_eq!(p.feed("out_time_us=99000000"), Some(1.0));
    }
}
