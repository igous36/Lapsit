//! Lapsit 录制服务：独立的后台进程，启动器关掉、更新或崩溃都不影响录制。
//!
//! 线程：
//! - 主循环（[`service`]）：收画面、过变化门、判断暂停、处理请求
//! - 写入线程（[`writer`]）：JPEG 编码、写盘，后台优先级
//! - 捕获线程（[`capture`]）：Windows Graphics Capture 回调，只拷画面
//! - SAI 读画布线程（[`sai`]）：录 SAI 时直接读 SAI 进程内存里的画布
//! - IPC 线程（[`ipc`]）：每个连接一个线程

pub mod artikit;
pub mod broadcast;
pub mod capture;
pub mod config;
pub mod feed;
pub mod ipc;
pub mod log;
pub mod platform;
pub mod plugin;
pub mod sai;
pub mod service;
pub mod sink;
pub mod writer;
