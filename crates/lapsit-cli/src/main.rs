// Lapsit command line

use anyhow::{bail, Context};
use clap::{Parser, Subcommand};
use lapsit_core::ffmpeg::{self, Encoder};
use lapsit_core::plan::{plan, Aspect, ExportOptions, Fill};
use lapsit_core::protocol::{DocRef, Event, Request, Response, Status, SOCKET_NAME};
use lapsit_core::store::Store;
use lapsit_recorder::config::{default_data_dir, Config};
use lapsit_recorder::ipc::Client;
use std::io::Write;
use std::path::PathBuf;

#[derive(Parser)]
#[command(name = "lapsit", version, about = "Lapsit 延时录制")]
struct Cli {
    #[arg(long, global = true, help = "数据目录（默认 %LOCALAPPDATA%\\Artikit\\Lapsit）")]
    data_dir: Option<PathBuf>,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    #[command(about = "录制服务现在的状态")]
    Status,
    #[command(about = "开始录（不给绑定名就录第一个找得到的已绑定软件）")]
    Start {
        binding: Option<String>,
        #[arg(long, help = "录哪个窗口（`lapsit windows` 里看句柄）；同一个软件开着多个文档窗口时用")]
        window: Option<u64>,
        #[arg(long = "doc", help = "录制范围：只录这几张画布（文档名，可以给多次）；不给就只录开始时窗口里的那张")]
        docs: Vec<String>,
    },
    #[command(about = "列出已绑定软件现在开着的窗口")]
    Windows,
    #[command(about = "停止录制")]
    Stop,
    #[command(about = "暂停")]
    Pause,
    #[command(about = "继续")]
    Resume,
    #[command(about = "删掉当前会话最近几分钟的帧")]
    DropRecent { minutes: u32 },
    #[command(about = "持续打印录制服务的事件")]
    Watch,
    #[command(about = "退出录制服务")]
    Shutdown,
    #[command(about = "列出作品")]
    Artworks,
    #[command(about = "把一张作品导出成视频")]
    Export {
        #[arg(help = "作品 id（`lapsit artworks` 里看），或者作品名")]
        artwork: String,
        #[arg(short, long, help = "输出文件，.mp4 或 .gif")]
        out: PathBuf,
        #[arg(long, default_value_t = 30.0, help = "目标总时长，秒（含首尾停留）")]
        target: f64,
        #[arg(long, default_value = "original", help = "画幅：original、16:9、9:16、1:1、4:5")]
        aspect: String,
        #[arg(long, help = "输出长边像素")]
        long_edge: Option<u32>,
        #[arg(long, default_value_t = 30)]
        fps: u32,
        #[arg(long, default_value_t = 0.0, help = "开头先放几秒成图")]
        hold_start: f64,
        #[arg(long, default_value_t = 3.0, help = "结尾成图停留几秒")]
        hold_end: f64,
        #[arg(long, help = "空白处填纯色（\"#RRGGBB\"），不给就模糊垫底")]
        fill: Option<String>,
        #[arg(long, help = "跳过缩放、平移造成的跳动帧")]
        skip_view_jumps: bool,
        #[arg(long, help = "有 PS 插件读的画布帧时也带上窗口截图帧（默认只用画布帧）")]
        all_sources: bool,
        #[arg(long, default_value_t = 1.0, help = "开头保留更多帧（1 是均匀）")]
        early_density: f64,
        #[arg(long, help = "先出 480p 预览")]
        preview: bool,
        #[arg(long, help = "只用 x264（不试显卡编码）")]
        software: bool,
        #[arg(long, help = "ffmpeg 路径")]
        ffmpeg: Option<PathBuf>,
    },
}

fn main() {
    if let Err(e) = run(Cli::parse()) {
        eprintln!("出错了：{e:#}");
        std::process::exit(1);
    }
}

fn fmt_ms(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

fn print_status(s: &Status) {
    let art = s.artwork.as_ref().map(|a| a.name.as_str()).unwrap_or("-");
    println!(
        "{:?}  软件 {}  作品 {}  帧 {}  活跃 {}  仓库 {}",
        s.state,
        s.app.as_deref().unwrap_or("-"),
        art,
        s.frames,
        fmt_ms(s.active_ms),
        s.store_dir
    );
}

fn call(req: Request) -> anyhow::Result<()> {
    let mut c = Client::connect(SOCKET_NAME).context("连不上录制服务，它在运行吗？")?;
    match c.request(&req)? {
        Response::Status(s) => print_status(&s),
        Response::Ok => println!("好"),
        Response::Windows { windows } => {
            for w in windows {
                println!(
                    "{:<12} {:<24} {}{}  {}",
                    w.handle,
                    w.document.as_deref().unwrap_or("-"),
                    if w.foreground { "前台" } else { "    " },
                    if w.document.is_some() { "" } else { "（没有文档）" },
                    w.title
                );
            }
        }
        Response::Error { message } => bail!(message),
        other => println!("{other:?}"),
    }
    Ok(())
}

fn run(cli: Cli) -> anyhow::Result<()> {
    let data_dir = cli.data_dir.unwrap_or_else(default_data_dir);
    match cli.cmd {
        Cmd::Status => call(Request::Status),
        Cmd::Start { binding, window, docs } => {
            let documents = (!docs.is_empty()).then(|| docs.into_iter().map(DocRef::named).collect());
            call(Request::Start { binding, window, documents })
        }
        Cmd::Windows => call(Request::Windows { process: None }),
        Cmd::Stop => call(Request::Stop),
        Cmd::Pause => call(Request::Pause),
        Cmd::Resume => call(Request::Resume),
        Cmd::DropRecent { minutes } => call(Request::DropRecent { minutes }),
        Cmd::Shutdown => call(Request::Shutdown),
        Cmd::Watch => {
            let mut c = Client::connect(SOCKET_NAME).context("连不上录制服务，它在运行吗？")?;
            if let Response::Status(s) = c.request(&Request::Subscribe)? {
                print_status(&s);
            }
            loop {
                match c.read_message()? {
                    Response::Event(Event::State(s)) => print_status(&s),
                    Response::Event(Event::FrameSaved { seq, .. }) => println!("  存下第 {seq} 帧"),
                    Response::Event(Event::SessionClosed { session_id, frames, active_ms, .. }) => {
                        println!("  会话 {session_id} 结束：{frames} 帧，活跃 {}", fmt_ms(active_ms))
                    }
                    other => println!("{other:?}"),
                }
            }
        }
        Cmd::Artworks => {
            let store = open_store(&data_dir)?;
            for a in store.artworks()? {
                let sessions = store.sessions(&a.id)?;
                let frames: u64 = sessions.iter().map(|s| s.frames).sum();
                let active: u64 = sessions.iter().map(|s| s.active_ms).sum();
                let mb = store.usage_bytes(&a.id)? as f64 / 1_048_576.0;
                println!(
                    "{}  {}  {}  {} 次会话  {} 帧  活跃 {}  {:.1} MB",
                    a.id,
                    a.name,
                    a.app,
                    sessions.len(),
                    frames,
                    fmt_ms(active),
                    mb
                );
            }
            Ok(())
        }
        Cmd::Export {
            artwork,
            out,
            target,
            aspect,
            long_edge,
            fps,
            hold_start,
            hold_end,
            fill,
            skip_view_jumps,
            all_sources,
            early_density,
            preview,
            software,
            ffmpeg: ffmpeg_path,
        } => {
            let store = open_store(&data_dir)?;
            let arts = store.artworks()?;
            let by_name: Vec<_> = arts.iter().filter(|a| a.name.eq_ignore_ascii_case(&artwork)).collect();
            let art = match arts.iter().find(|a| a.id == artwork) {
                Some(a) => a,
                None => match by_name.as_slice() {
                    [a] => *a,
                    [] => bail!("没有作品 {artwork}"),
                    _ => {
                        let ids: Vec<&str> = by_name.iter().map(|a| a.id.as_str()).collect();
                        bail!("有 {} 张作品叫 {artwork}，请用 id：{}", ids.len(), ids.join("、"))
                    }
                },
            };
            let aspect = Aspect::parse(&aspect).with_context(|| format!("不认识的画幅 {aspect}"))?;
            let gif = out.extension().is_some_and(|e| e.eq_ignore_ascii_case("gif"));
            let opts = ExportOptions {
                target_secs: Some(target),
                fps: if gif { fps.min(15) } else { fps },
                hold_start_secs: hold_start,
                hold_end_secs: hold_end,
                skip_view_jumps,
                aspect,
                long_edge: if preview { Some(480) } else { long_edge },
                fill: fill.map(Fill::Color).unwrap_or(Fill::Blur),
                early_density,
                prefer_canvas: !all_sources,
                ..Default::default()
            };
            let frames = store.frames(&art.id)?;
            let p = plan(&frames, &opts)?;
            let candidates: Vec<PathBuf> = ffmpeg_path.into_iter().chain([data_dir.join("ffmpeg").join("ffmpeg.exe")]).collect();
            let ff = ffmpeg::locate(&candidates).context("找不到 ffmpeg：用 --ffmpeg 指定，或放到数据目录的 ffmpeg 文件夹")?;
            let encoders: Vec<Encoder> = if gif {
                vec![Encoder::Gif]
            } else if software {
                vec![Encoder::X264]
            } else {
                ffmpeg::VIDEO_PREFERENCE.to_vec()
            };
            println!(
                "{}：{} 帧里用 {} 帧，{}×{}，{:.1} 秒",
                art.name,
                frames.len(),
                p.frames.len(),
                p.out_width,
                p.out_height,
                p.total_secs
            );
            let used = ffmpeg::export(&ff, &p, &out, &encoders, |v| {
                print!("\r导出中 {:>3.0}%", v * 100.0);
                let _ = std::io::stdout().flush();
            })?;
            println!("\r导出完成（{}）：{}", used.ffmpeg_name(), out.display());
            Ok(())
        }
    }
}

fn open_store(data_dir: &std::path::Path) -> anyhow::Result<Store> {
    let cfg = Config::load_or_init(&data_dir.join("config.json"))?;
    Ok(Store::open_read_only(cfg.store_dir(data_dir))?)
}
