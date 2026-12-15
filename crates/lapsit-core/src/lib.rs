// Lapsit core library

pub mod activity;
pub mod artwork;
pub mod ffmpeg;
pub mod frame;
pub mod gate;
pub mod plan;
pub mod protocol;
pub mod store;

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}
