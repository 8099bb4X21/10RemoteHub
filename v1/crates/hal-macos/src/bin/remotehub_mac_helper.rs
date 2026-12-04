//! Privileged macOS USB `0416:0602` LaunchDaemon (`remotehub-mac-helper`).
//!
//! Security & lifecycle (matching 0.3.2 `Daemon.m`):
//! - Runs as root via `/Library/LaunchDaemons/org.remotehub.mac-helper.plist` (installed inside the
//!   single `.pkg` password prompt; no Apple paid Developer Team ID required).
//! - Authenticates every Unix-socket peer via `getpeereid` + `SCDynamicStoreCopyConsoleUser`,
//!   allowing ONLY the active logged-in desktop console user (never root or remote/other users).
//! - Verifies fixed root-owned `0755` `device-capture` and `libusb-1.0.dylib` before spawning.
//! - Enforces a strict 6-second heartbeat lease and 3-second graceful shutdown so macOS kernel
//!   HID drivers are cleanly restored whenever the GUI exits or disconnects.

use remotehub_hal_macos::{
    HELPER_INSTALL_DIR, HELPER_PROTOCOL_VERSION, HELPER_SOCKET_PATH, HelperEvent, HelperRequest,
};
use serde_json::{Value, json};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--smoke") {
        println!(
            "{}",
            json!({
                "ok": true,
                "helper": "remotehub-mac-helper",
                "protocol_version": HELPER_PROTOCOL_VERSION,
                "socket": HELPER_SOCKET_PATH,
                "install_dir": HELPER_INSTALL_DIR,
            })
        );
        return ExitCode::SUCCESS;
    }

    #[cfg(target_os = "macos")]
    {
        daemon::run()
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (
            HELPER_INSTALL_DIR,
            HELPER_PROTOCOL_VERSION,
            HELPER_SOCKET_PATH,
            HelperEvent::VoiceStart,
            HelperRequest::Ping,
            Value::Null,
        );
        println!("remotehub-mac-helper only runs on macOS.");
        ExitCode::SUCCESS
    }
}

#[cfg(target_os = "macos")]
mod daemon {
    use super::*;
    use std::ffi::c_void;
    use std::fs;
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    use std::os::unix::io::AsRawFd;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::Path;
    use std::process::{Child, Command, Stdio};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    #[link(name = "SystemConfiguration", kind = "framework")]
    unsafe extern "C" {
        fn SCDynamicStoreCopyConsoleUser(
            store: *const c_void,
            uid: *mut u32,
            gid: *mut u32,
        ) -> *const c_void;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFRelease(cf: *const c_void);
    }
    unsafe extern "C" {
        fn getpeereid(fd: i32, euid: *mut u32, egid: *mut u32) -> i32;
    }

    fn is_console_user_peer(stream: &UnixStream) -> bool {
        let mut peer_uid: u32 = 0;
        let mut peer_gid: u32 = 0;
        let rc = unsafe { getpeereid(stream.as_raw_fd(), &mut peer_uid, &mut peer_gid) };
        if rc != 0 || peer_uid == 0 {
            return false;
        }
        let mut console_uid: u32 = 0;
        let mut console_gid: u32 = 0;
        let name = unsafe {
            SCDynamicStoreCopyConsoleUser(std::ptr::null(), &mut console_uid, &mut console_gid)
        };
        if !name.is_null() {
            unsafe { CFRelease(name) };
            peer_uid == console_uid
        } else {
            false
        }
    }

    fn is_protected_root_path(path: &Path, expect_dir: bool) -> bool {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return false;
        };
        let kind_ok = if expect_dir {
            meta.is_dir()
        } else {
            meta.is_file()
        };
        kind_ok && meta.uid() == 0 && (meta.mode() & 0o022) == 0
    }

    const CAPTURE_LOG_DIR: &str = "/Library/Logs/10RemoteHub";
    const CAPTURE_LOG_PATH: &str = "/Library/Logs/10RemoteHub/capture.log";
    const CAPTURE_LOG_MAX_BYTES: u64 = 1024 * 1024;
    /// Minimum spacing between two `device-capture` sessions. Each session detaches and later
    /// re-attaches the receiver's kernel HID driver; rapid cycling panicked IOHIDFamily.
    const MIN_SESSION_SPACING: Duration = Duration::from_secs(5);

    /// Append one line to the root-owned capture log and push it to disk immediately, so the
    /// last steps before a hang or kernel panic survive the reboot. Key and audio payloads are
    /// never logged.
    pub(super) fn capture_log(line: &str) {
        let _ = fs::create_dir_all(CAPTURE_LOG_DIR);
        if fs::metadata(CAPTURE_LOG_PATH).is_ok_and(|m| m.len() > CAPTURE_LOG_MAX_BYTES) {
            let _ = fs::rename(CAPTURE_LOG_PATH, format!("{CAPTURE_LOG_PATH}.1"));
        }
        let Ok(mut f) = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(CAPTURE_LOG_PATH)
        else {
            return;
        };
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| format!("{}.{:03}", d.as_secs(), d.subsec_millis()))
            .unwrap_or_default();
        let _ = writeln!(f, "{stamp} {line}");
        let _ = f.sync_data();
    }

    /// Per-interface key report counts for the capture log (payloads stay unlogged). Twice on
    /// 2026-11-27 a session went silent after the receiver sent `01 86 01 0c`: it still answered
    /// voice syncs but no key worked, and the log could not tell whether reports still arrived.
    #[derive(Default)]
    struct ReportTally {
        counts: [u64; 8],
        last_summary: Option<Instant>,
    }

    impl ReportTally {
        fn note(&mut self, interface: u8, now: Instant) -> Option<String> {
            let slot = self.counts.get_mut(usize::from(interface))?;
            *slot += 1;
            if *slot == 1 {
                return Some(format!("first key report on interface {interface}"));
            }
            if self
                .last_summary
                .is_some_and(|t| now.duration_since(t) < Duration::from_secs(5))
            {
                return None;
            }
            self.last_summary = Some(now);
            let counts: Vec<String> = self
                .counts
                .iter()
                .enumerate()
                .filter(|(_, n)| **n > 0)
                .map(|(i, n)| format!("if{i}={n}"))
                .collect();
            Some(format!("key reports {}", counts.join(" ")))
        }
    }

    fn should_log_capture_line(line: &str) -> bool {
        !(line.starts_with("{\"type\":\"report\"")
            || line.starts_with("{\"type\":\"audio\"")
            || line.starts_with("{\"type\":\"descriptor\""))
    }

    fn translate_capture_line(line: &str) -> Option<HelperEvent> {
        let v: Value = serde_json::from_str(line).ok()?;
        let kind = v.get("type")?.as_str()?;
        match kind {
            "ready" => Some(HelperEvent::Ready {
                interfaces: v.get("interfaces").and_then(Value::as_u64).unwrap_or(4) as u8,
                audio: v.get("audio").and_then(Value::as_bool).unwrap_or(false),
            }),
            "descriptor" => Some(HelperEvent::Descriptor {
                interface: v.get("interface")?.as_u64()? as u8,
                hex: v.get("hex")?.as_str()?.to_string(),
            }),
            "report" => Some(HelperEvent::Report {
                interface: v.get("interface")?.as_u64()? as u8,
                hex: v.get("hex")?.as_str()?.to_string(),
            }),
            "audio" => Some(HelperEvent::Audio {
                hex: v.get("hex")?.as_str()?.to_string(),
            }),
            "start" => Some(HelperEvent::VoiceStart),
            "end" => Some(HelperEvent::VoiceEnd),
            "error" | "warning" => Some(HelperEvent::Error {
                stage: kind.to_string(),
                detail: v
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string(),
            }),
            _ => None,
        }
    }

    fn stop_child(mut child: Child) {
        // device-capture cancels its reads (up to 2 s), releases five interfaces and re-attaches
        // the kernel HID driver on 'X'; give that time before a kill leaves USB work in flight.
        let deadline = Instant::now() + Duration::from_secs(8);
        while Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let _ = child.kill();
        let _ = child.wait();
    }

    fn handle_client(stream: UnixStream, last_session: &mut Option<Instant>) {
        if !is_console_user_peer(&stream) {
            return;
        }
        let install_dir = Path::new(HELPER_INSTALL_DIR);
        let worker_path = install_dir.join("device-capture");
        let libusb_path = install_dir.join("libusb-1.0.dylib");
        if !is_protected_root_path(install_dir, true)
            || !is_protected_root_path(&worker_path, false)
            || !is_protected_root_path(&libusb_path, false)
        {
            if let Ok(mut w) = stream.try_clone() {
                let err = HelperEvent::Error {
                    stage: "verify".to_string(),
                    detail: "采集组件校验失败，请重新安装 10RemoteHub 安装包".to_string(),
                };
                let _ = writeln!(w, "{}", serde_json::to_string(&err).unwrap_or_default());
            }
            return;
        }

        let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
        let Ok(writer_for_worker) = stream.try_clone() else {
            return;
        };
        let Ok(mut writer_for_pong) = stream.try_clone() else {
            return;
        };
        let mut reader = BufReader::new(stream);

        if let Some(prev) = *last_session {
            let since = prev.elapsed();
            if since < MIN_SESSION_SPACING {
                capture_log(&format!(
                    "session throttled: waiting {} ms before next capture",
                    (MIN_SESSION_SPACING - since).as_millis()
                ));
                thread::sleep(MIN_SESSION_SPACING - since);
            }
        }
        *last_session = Some(Instant::now());
        capture_log("session start");

        let Ok(mut child) = Command::new(&worker_path)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("LANG", "en_US.UTF-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };

        let mut child_stdin = child.stdin.take();
        let child_stdout = child.stdout.take();
        let session_alive = Arc::new(AtomicBool::new(true));
        let keys_ready = Arc::new(AtomicBool::new(false));
        let voice_ready = Arc::new(AtomicBool::new(false));

        let alive_bg = Arc::clone(&session_alive);
        let kr_bg = Arc::clone(&keys_ready);
        let vr_bg = Arc::clone(&voice_ready);
        let forwarder = thread::spawn(move || {
            let Some(out) = child_stdout else {
                alive_bg.store(false, Ordering::SeqCst);
                return;
            };
            let mut w = writer_for_worker;
            let mut br = BufReader::new(out);
            let mut buf = String::new();
            let mut tally = ReportTally::default();
            let mut voice_audio_frames: u64 = 0;
            while alive_bg.load(Ordering::Relaxed) {
                buf.clear();
                match br.read_line(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if should_log_capture_line(buf.trim()) {
                            capture_log(buf.trim());
                        }
                        if let Some(ev) = translate_capture_line(buf.trim()) {
                            match &ev {
                                HelperEvent::Ready { audio, .. } => {
                                    kr_bg.store(true, Ordering::SeqCst);
                                    vr_bg.store(*audio, Ordering::SeqCst);
                                }
                                HelperEvent::Report { interface, .. } => {
                                    if let Some(msg) = tally.note(*interface, Instant::now()) {
                                        capture_log(&msg);
                                    }
                                }
                                HelperEvent::VoiceStart => {
                                    voice_audio_frames = 0;
                                }
                                HelperEvent::Audio { .. } => {
                                    voice_audio_frames += 1;
                                }
                                HelperEvent::VoiceEnd => {
                                    capture_log(&format!(
                                        "voice take audio_frames={voice_audio_frames}"
                                    ));
                                    voice_audio_frames = 0;
                                }
                                _ => {}
                            }
                            let line = serde_json::to_string(&ev).unwrap_or_default();
                            if writeln!(w, "{line}").is_err() || w.flush().is_err() {
                                break;
                            }
                        }
                    }
                }
            }
            alive_bg.store(false, Ordering::SeqCst);
        });

        let mut last_heartbeat = Instant::now();
        let mut req_line = String::new();
        while session_alive.load(Ordering::Relaxed) {
            if last_heartbeat.elapsed() > Duration::from_secs(6) {
                break;
            }
            req_line.clear();
            match reader.read_line(&mut req_line) {
                Ok(0) => break,
                Ok(_) => {
                    let trimmed = req_line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let Ok(req) = serde_json::from_str::<HelperRequest>(trimmed) else {
                        continue;
                    };
                    match req {
                        HelperRequest::Ping => {
                            last_heartbeat = Instant::now();
                            let pong = HelperEvent::Pong {
                                version: HELPER_PROTOCOL_VERSION,
                                keys_ready: keys_ready.load(Ordering::Relaxed),
                                voice_ready: voice_ready.load(Ordering::Relaxed),
                            };
                            let text = serde_json::to_string(&pong).unwrap_or_default();
                            if writeln!(writer_for_pong, "{text}").is_err()
                                || writer_for_pong.flush().is_err()
                            {
                                break;
                            }
                        }
                        HelperRequest::SetVoice { active } => {
                            last_heartbeat = Instant::now();
                            if let Some(stdin) = child_stdin.as_mut() {
                                let byte = if active { b"S" } else { b"T" };
                                if stdin.write_all(byte).is_err() || stdin.flush().is_err() {
                                    break;
                                }
                            }
                        }
                        HelperRequest::Shutdown => break,
                    }
                }
                Err(e)
                    if e.kind() == std::io::ErrorKind::WouldBlock
                        || e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(_) => break,
            }
        }

        session_alive.store(false, Ordering::SeqCst);
        if let Some(mut stdin) = child_stdin.take() {
            let _ = stdin.write_all(b"X");
            let _ = stdin.flush();
        }
        stop_child(child);
        let _ = forwarder.join();
        capture_log("session end");
    }

    pub fn run() -> ExitCode {
        let sock_path = Path::new(HELPER_SOCKET_PATH);
        let _ = fs::remove_file(sock_path);
        let Ok(listener) = UnixListener::bind(sock_path) else {
            eprintln!("failed to bind {HELPER_SOCKET_PATH}");
            return ExitCode::FAILURE;
        };
        let _ = fs::set_permissions(sock_path, fs::Permissions::from_mode(0o666));

        capture_log("helper started");
        let mut last_session: Option<Instant> = None;
        for stream in listener.incoming().flatten() {
            handle_client(stream, &mut last_session);
        }
        let _ = fs::remove_file(sock_path);
        ExitCode::SUCCESS
    }
}
