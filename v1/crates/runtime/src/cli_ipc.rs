//! Online CLI IPC channel (`127.0.0.1:<ephemeral>` + per-config-dir random auth token file).
//!
//! Lets `10remotehub-cli` apply live edits to the running desktop app with zero Windows named-pipe
//! or Unix-socket portability friction, and falls back to offline file mode when not running.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use uuid::Uuid;

pub const IPC_INFO_FILE: &str = ".cli-channel.json";
pub const INSTANCE_LOCK_FILE: &str = ".remotehub-instance.lock";
/// Maximum IPC request/response frame size (1 MiB, matching V0.3.2 `cli_service.py:45`).
pub const MAX_IPC_FRAME_BYTES: usize = 1024 * 1024;
const IPC_REQUEST_DEADLINE: Duration = Duration::from_secs(5);
const IPC_CLIENT_DEADLINE: Duration = Duration::from_secs(3);

/// Read a single newline-delimited UTF-8 frame while strictly enforcing BOTH a hard byte budget
/// (`max_bytes`) AND an absolute wall-clock `deadline` before every underlying socket read (R6-16).
fn read_bounded_line(
    stream: &mut TcpStream,
    max_bytes: usize,
    deadline: Instant,
) -> std::io::Result<Result<String, &'static str>> {
    let mut buf: Vec<u8> = Vec::with_capacity(512);
    let mut chunk = [0u8; 4096];
    loop {
        let Some(rem) = deadline.checked_duration_since(Instant::now()) else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "IPC deadline exceeded",
            ));
        };
        if rem.is_zero() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "IPC deadline exceeded",
            ));
        }
        stream.set_read_timeout(Some(rem))?;
        let max_read = (max_bytes + 1).saturating_sub(buf.len()).min(chunk.len());
        if max_read == 0 {
            return Ok(Err("request_too_large"));
        }
        match stream.read(&mut chunk[..max_read]) {
            Ok(0) => break,
            Ok(n) => {
                if let Some(nl_pos) = chunk[..n].iter().position(|&b| b == b'\n') {
                    let take_len = nl_pos + 1;
                    if buf.len().saturating_add(take_len) > max_bytes {
                        return Ok(Err("request_too_large"));
                    }
                    buf.extend_from_slice(&chunk[..take_len]);
                    break;
                }
                if buf.len().saturating_add(n) > max_bytes {
                    return Ok(Err("request_too_large"));
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        }
    }
    String::from_utf8(buf)
        .map(Ok)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChannelInfo {
    pub port: u16,
    pub token: String,
    pub pid: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CliIpcRequest {
    pub token: String,
    pub command: String,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CliIpcResponse {
    pub ok: bool,
    pub payload: Value,
}

pub struct CliIpcServer {
    info_path: PathBuf,
    info: ChannelInfo,
    listener: TcpListener,
    _instance_lock: File,
}

impl CliIpcServer {
    pub fn bind(config_dir: &Path) -> std::io::Result<Self> {
        fs::create_dir_all(config_dir)?;
        let lock_path = config_dir.join(INSTANCE_LOCK_FILE);
        let Some(instance_lock) = remotehub_core::model::try_lock_exclusive_file(&lock_path)? else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                "another 10RemoteHub instance already owns this config directory",
            ));
        };
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let port = listener.local_addr()?.port();
        let token = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let info = ChannelInfo {
            port,
            token,
            pid: std::process::id(),
        };
        let info_path = config_dir.join(IPC_INFO_FILE);
        let json = serde_json::to_string(&info).unwrap();
        // Create temp file with mode 0600 BEFORE writing token bytes and propagate errors (R6-15, R7-23).
        remotehub_core::model::atomic_write_with_mode(&info_path, json.as_bytes(), Some(0o600))
            .map_err(|e| std::io::Error::other(format!("无法写入本地控制通道文件：{e}")))?;
        Ok(Self {
            info_path,
            info,
            listener,
            _instance_lock: instance_lock,
        })
    }

    pub fn port(&self) -> u16 {
        self.info.port
    }

    pub fn token(&self) -> &str {
        &self.info.token
    }

    pub fn accept_one<F>(&self, handler: F) -> std::io::Result<bool>
    where
        F: FnOnce(&str, Value) -> CliIpcResponse,
    {
        let (mut stream, _) = self.listener.accept()?;
        let deadline = Instant::now() + IPC_REQUEST_DEADLINE;
        stream.set_write_timeout(Some(IPC_REQUEST_DEADLINE))?;
        // Enforce bounded 1 MiB frame size and per-chunk absolute request deadline (R6-16).
        let line = match read_bounded_line(&mut stream, MAX_IPC_FRAME_BYTES, deadline)? {
            Ok(line) => line,
            Err(code) => {
                let resp = CliIpcResponse {
                    ok: false,
                    payload: serde_json::json!({"error": code}),
                };
                let _ = writeln!(stream, "{}", serde_json::to_string(&resp).unwrap());
                return Ok(false);
            }
        };
        let req: CliIpcRequest = match serde_json::from_str(&line) {
            Ok(r) => r,
            Err(_) => return Ok(false),
        };
        if req.token != self.info.token {
            let resp = CliIpcResponse {
                ok: false,
                payload: serde_json::json!({"error": "unauthorized"}),
            };
            let _ = writeln!(stream, "{}", serde_json::to_string(&resp).unwrap());
            return Ok(false);
        }
        let resp = handler(&req.command, req.payload);
        let _ = writeln!(stream, "{}", serde_json::to_string(&resp).unwrap());
        Ok(true)
    }
}

impl Drop for CliIpcServer {
    fn drop(&mut self) {
        // Only unlink discovery file if it still belongs to THIS server instance!
        if let Ok(raw) = fs::read_to_string(&self.info_path) {
            if let Ok(cur) = serde_json::from_str::<ChannelInfo>(&raw) {
                if cur.token == self.info.token && cur.port == self.info.port {
                    let _ = fs::remove_file(&self.info_path);
                }
            }
        }
    }
}

/// Attempt to send a live request to the running desktop app, distinguishing offline (`Ok(None)`)
/// from an active server connection that failed mid-exchange (`Err(msg)`).
pub fn send_live_request_checked(
    config_dir: &Path,
    command: &str,
    payload: Value,
) -> Result<Option<CliIpcResponse>, String> {
    let text = match fs::read_to_string(config_dir.join(IPC_INFO_FILE)) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("读取本地桌面端通信信息失败：{e}")),
    };
    let info: ChannelInfo =
        serde_json::from_str(&text).map_err(|e| format!("解析本地桌面端通信信息失败：{e}"))?;
    let mut stream = match TcpStream::connect(("127.0.0.1", info.port)) {
        Ok(s) => s,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::NotFound
                    | std::io::ErrorKind::AddrNotAvailable
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(format!("连接本地桌面端失败：{e}")),
    };
    let deadline = Instant::now() + IPC_CLIENT_DEADLINE;
    stream
        .set_write_timeout(Some(IPC_CLIENT_DEADLINE))
        .map_err(|e| format!("设置通信超时失败：{e}"))?;
    let req = CliIpcRequest {
        token: info.token,
        command: command.to_string(),
        payload,
    };
    let encoded =
        serde_json::to_string(&req).map_err(|e| format!("序列化本地通信请求失败：{e}"))?;
    writeln!(stream, "{encoded}").map_err(|e| format!("发送请求到在线桌面端失败：{e}"))?;
    let line = match read_bounded_line(&mut stream, MAX_IPC_FRAME_BYTES, deadline)
        .map_err(|e| format!("读取在线桌面端响应失败：{e}"))?
    {
        Ok(line) => line,
        Err(_) => return Err("在线桌面端返回的响应体积超出安全限制".to_string()),
    };
    if line.trim().is_empty() {
        return Err("在线桌面端已关闭连接，未返回重载确认".to_string());
    }
    let resp: CliIpcResponse = serde_json::from_str(&line)
        .map_err(|e| format!("在线桌面端返回了无法解析的响应：{e}"))?;
    Ok(Some(resp))
}

/// Attempt to send a live request to the running desktop app. Returns `None` if app is offline or unreachable.
pub fn send_live_request(
    config_dir: &Path,
    command: &str,
    payload: Value,
) -> Option<CliIpcResponse> {
    send_live_request_checked(config_dir, command, payload)
        .ok()
        .flatten()
}
