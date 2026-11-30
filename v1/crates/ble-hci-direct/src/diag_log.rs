//! Local BLE direct-link diagnostic log (`<config>/logs/ble-direct.log`) for adapting new remotes:
//! dongle bring-up, the GATT layout at connect, and a rate-limited trace of every ATT notification
//! (handle, length and the first bytes only). Stays on this machine; capped at 2 MiB, rotated once
//! to `ble-direct.log.1`.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
/// Verbatim lines per handle per window; the rest of the window is only counted.
const LINES_PER_WINDOW: u32 = 20;
const WINDOW: Duration = Duration::from_secs(1);
const HEX_PREFIX: usize = 24;

#[derive(Debug, Clone)]
pub struct DiagLog {
    path: PathBuf,
}

impl DiagLog {
    pub fn new(config_dir: &Path) -> Self {
        Self {
            path: config_dir.join("logs").join("ble-direct.log"),
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Append one timestamped line; logging failures never affect the link.
    pub fn line(&self, msg: &str) {
        let _ = self.try_line(msg);
    }

    fn try_line(&self, msg: &str) -> std::io::Result<()> {
        if let Some(dir) = self.path.parent() {
            fs::create_dir_all(dir)?;
        }
        if fs::metadata(&self.path).is_ok_and(|m| m.len() >= MAX_BYTES) {
            let _ = fs::rename(&self.path, self.path.with_extension("log.1"));
        }
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let mut f = OpenOptions::new().create(true).append(true).open(&self.path)?;
        writeln!(f, "{ts:.3} {msg}")
    }
}

/// Lower-case hex of at most `max` bytes, with `…` when truncated.
pub fn hex_prefix(data: &[u8], max: usize) -> String {
    let mut out: String = data.iter().take(max).map(|b| format!("{b:02x}")).collect();
    if data.len() > max {
        out.push('…');
    }
    out
}

#[derive(Default)]
struct HandleWindow {
    started: Option<Instant>,
    logged: u32,
    suppressed: u32,
    suppressed_bytes: usize,
}

/// Per-connection notification trace: up to [`LINES_PER_WINDOW`] verbatim lines per handle per
/// second, then counts, so a voice stream shows up as a burst without flooding the log.
pub struct NotifyTrace {
    log: DiagLog,
    windows: HashMap<u16, HandleWindow>,
    /// Full `t handle hex` dump of every notification when `REMOTEHUB_BLE_SNIFF_RAW=<file>` is set
    /// (diagnostic tool only; the app never sets it).
    raw: Option<std::fs::File>,
}

impl NotifyTrace {
    pub fn new(log: DiagLog) -> Self {
        let raw = std::env::var_os("REMOTEHUB_BLE_SNIFF_RAW")
            .and_then(|p| OpenOptions::new().create(true).append(true).open(p).ok());
        Self {
            log,
            windows: HashMap::new(),
            raw,
        }
    }

    pub fn record(&mut self, handle: u16, report_id: Option<u8>, payload: &[u8], now: Instant) {
        if let Some(f) = self.raw.as_mut() {
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            let _ = writeln!(f, "{ts:.4} {handle:04x} {}", hex_prefix(payload, payload.len()));
        }
        let w = self.windows.entry(handle).or_default();
        if w.started.is_none_or(|t| now.duration_since(t) >= WINDOW) {
            Self::flush_window(&self.log, handle, w);
            w.started = Some(now);
            w.logged = 0;
        }
        if w.logged < LINES_PER_WINDOW {
            w.logged += 1;
            let rid = report_id.map_or_else(|| "-".to_string(), |r| r.to_string());
            self.log.line(&format!(
                "ntf h=0x{handle:04X} rid={rid} len={} {}",
                payload.len(),
                hex_prefix(payload, HEX_PREFIX)
            ));
        } else {
            w.suppressed += 1;
            w.suppressed_bytes += payload.len();
        }
    }

    /// Emit pending counts for windows that ended (call from the idle loop).
    pub fn flush_stale(&mut self, now: Instant) {
        for (&handle, w) in &mut self.windows {
            if w.started.is_some_and(|t| now.duration_since(t) >= WINDOW) {
                Self::flush_window(&self.log, handle, w);
            }
        }
    }

    fn flush_window(log: &DiagLog, handle: u16, w: &mut HandleWindow) {
        if w.suppressed > 0 {
            log.line(&format!(
                "ntf h=0x{handle:04X} +{} more ({} bytes) in the same second",
                w.suppressed, w.suppressed_bytes
            ));
            w.suppressed = 0;
            w.suppressed_bytes = 0;
        }
    }
}

impl Drop for NotifyTrace {
    fn drop(&mut self) {
        for (&handle, w) in &mut self.windows {
            Self::flush_window(&self.log, handle, w);
        }
    }
}
