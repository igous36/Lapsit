//! 本地 IPC：一行一个 JSON。Windows 上是命名管道，其他系统是本地 socket。

use crate::service::ServiceHandle;
use interprocess::local_socket::{prelude::*, GenericNamespaced, ListenerOptions, Stream};
use lapsit_core::protocol::{Request, Response};
use std::io::{self, BufRead, BufReader, Write};
use std::thread::JoinHandle;

/// 开始监听。名字被占用（已经有一个录制服务在跑）时返回 `AddrInUse`。
pub fn serve(name: &str, handle: ServiceHandle) -> io::Result<JoinHandle<()>> {
    let ns = name.to_ns_name::<GenericNamespaced>()?;
    let listener = ListenerOptions::new().name(ns).create_sync()?;
    std::thread::Builder::new().name("lapsit-ipc".into()).spawn(move || {
        for conn in listener.incoming() {
            match conn {
                Ok(c) => {
                    let h = handle.clone();
                    let _ = std::thread::Builder::new().name("lapsit-conn".into()).spawn(move || {
                        let _ = handle_conn(c, h);
                    });
                }
                Err(e) => crate::log!("IPC 连接失败：{e}"),
            }
        }
    })
}

fn write_line(mut w: impl Write, resp: &Response) -> io::Result<()> {
    let mut line = serde_json::to_vec(resp).map_err(io::Error::other)?;
    line.push(b'\n');
    w.write_all(&line)?;
    w.flush()
}

fn handle_conn(conn: Stream, handle: ServiceHandle) -> io::Result<()> {
    let mut reader = BufReader::new(&conn);
    let mut line = String::new();
    loop {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let req: Request = match serde_json::from_str(line.trim()) {
            Ok(r) => r,
            Err(e) => {
                write_line(&conn, &Response::Error { message: format!("看不懂的请求：{e}") })?;
                continue;
            }
        };
        if req == Request::Subscribe {
            let events = handle.events.subscribe();
            write_line(&conn, &handle.call(Request::Status))?;
            for e in events {
                write_line(&conn, &Response::Event(e))?;
            }
            return Ok(());
        }
        write_line(&conn, &handle.call(req))?;
    }
}

/// 客户端。
pub struct Client {
    reader: BufReader<Stream>,
}

impl Client {
    pub fn connect(name: &str) -> io::Result<Client> {
        let ns = name.to_ns_name::<GenericNamespaced>()?;
        Ok(Client { reader: BufReader::new(Stream::connect(ns)?) })
    }

    pub fn request(&mut self, req: &Request) -> io::Result<Response> {
        let mut line = serde_json::to_vec(req).map_err(io::Error::other)?;
        line.push(b'\n');
        self.reader.get_mut().write_all(&line)?;
        self.read_message()
    }

    /// 读下一条回复或事件。
    pub fn read_message(&mut self) -> io::Result<Response> {
        let mut s = String::new();
        if self.reader.read_line(&mut s)? == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "录制服务断开了"));
        }
        serde_json::from_str(s.trim()).map_err(io::Error::other)
    }
}
