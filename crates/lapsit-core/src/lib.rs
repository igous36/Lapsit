//! Lapsit 核心库：平台无关的部分，录制服务、命令行和以后的界面共用。
//!
//! - [`frame`]：一帧像素，缩小、裁剪、编码 JPEG
//! - [`gate`]：变化门，画面有变化才收帧
//! - [`activity`]：录制状态和活跃时长（无输入、失焦时自动暂停）
//! - [`store`]：以作品为单位的帧仓库，追加写，崩溃后修复
//! - [`plan`]：导出计划，选帧、时间曲线、ffconcat 清单
//! - [`ffmpeg`]：ffmpeg 参数、编码器探测、进度解析
//! - [`protocol`]：录制服务和客户端之间的本地 IPC 消息
//! - [`artwork`]：从窗口标题认出是哪张画

pub mod activity;
pub mod artwork;
pub mod ffmpeg;
pub mod frame;
pub mod gate;
pub mod plan;
pub mod protocol;
pub mod store;

/// 当前 Unix 时间，毫秒。
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
