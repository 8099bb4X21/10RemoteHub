//! Opt-in debug trace for field diagnosis.
//!
//! The regular diagnostics ring ([`crate::diagnostics`]) is privacy-safe by design, so it can only
//! describe *state* ("keys ready", "no device"). That is not enough for bugs whose cause is a
//! single dropped key, a hook decision, or an injection the OS silently ignored: those need a
//! timeline of the whole pipeline.
//!
//! This module is that timeline, and it is **off unless explicitly enabled**:
//!
//! - environment variable `REMOTEHUB_TRACE=debug|info|warn|error|off`
//! - marker file `<logs>/trace.level` containing one of the same words
//! - [`set_level`] at runtime (the desktop app exposes a Tauri command for this)
//!
//! Privacy rules (must stay true, the trace is included in exported log bundles):
//!
//! - never write typed text, clipboard content, audio, or full user paths;
//! - text fields are reduced to a shape such as `len=12 lines=1`;
//! - process names are logged as a bare executable name, never a full path;
//! - device identity is vendor/product plus transport, never a device instance path.
//!
//! The writer never blocks the caller: it uses `try_lock`, so a busy trace file drops a line
//! instead of stalling the key, audio, or UI thread.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

/// Rotate `trace.log` once it grows past this size; one previous file is kept.
pub const MAX_TRACE_BYTES: u64 = 4 * 1024 * 1024;

/// Environment variable that selects the trace level.
pub const ENV_LEVEL: &str = "REMOTEHUB_TRACE";

/// Marker file (inside the log directory) that persists the level across restarts.
pub const MARKER_FILE: &str = "trace.level";

/// Longest field value kept; longer values are truncated (paths, binary blobs, runaway dumps).
const MAX_FIELD_CHARS: usize = 160;

/// Trace verbosity. `Off` is the default; higher variants include all lower ones.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[repr(u8)]
pub enum TraceLevel {
    /// Not initialized or explicitly disabled.
    Off = 0,
    /// Something failed and the user will notice.
    Error = 1,
    /// Injected input was refused, a fallback happened, state was dropped.
    Warn = 2,
    /// One line per key, action, and injection: enough to reconstruct a session.
    Info = 3,
    /// Per-event detail: hook correlation, raw input bookkeeping, tick decisions.
    Debug = 4,
}

impl TraceLevel {
    /// Short upper-case label used in the log line.
    pub fn label(self) -> &'static str {
        match self {
            TraceLevel::Off => "OFF",
            TraceLevel::Error => "ERROR",
            TraceLevel::Warn => "WARN",
            TraceLevel::Info => "INFO",
            TraceLevel::Debug => "DEBUG",
        }
    }

    /// Parse the values accepted by the environment variable and the marker file.
    pub fn parse(text: &str) -> Option<TraceLevel> {
        match text.trim().to_ascii_lowercase().as_str() {
            "off" | "0" | "false" | "no" => Some(TraceLevel::Off),
            "error" | "1" => Some(TraceLevel::Error),
            "warn" | "warning" | "2" => Some(TraceLevel::Warn),
            "info" | "3" | "true" | "yes" | "on" => Some(TraceLevel::Info),
            "debug" | "4" | "verbose" => Some(TraceLevel::Debug),
            _ => None,
        }
    }
}

/// One initialized trace destination.
struct Sink {
    path: PathBuf,
    level: AtomicU8,
    bytes: AtomicU64,
    file: Mutex<Option<File>>,
}

static SINK: OnceLock<Sink> = OnceLock::new();

/// Initialize the trace file inside `log_dir` (usually `<config>/logs`).
///
/// The level comes from [`ENV_LEVEL`], then [`MARKER_FILE`], then `fallback`. Calling this twice
/// only re-reads the level; the file handle is kept from the first call.
///
/// Returns the level that is active after initialization.
pub fn init(log_dir: &Path, fallback: TraceLevel) -> TraceLevel {
    let level = requested_level(log_dir).unwrap_or(fallback);
    let path = log_dir.join("trace.log");
    let sink = SINK.get_or_init(|| {
        let _ = std::fs::create_dir_all(log_dir);
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        let bytes = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        Sink {
            path,
            level: AtomicU8::new(level as u8),
            bytes: AtomicU64::new(bytes),
            file: Mutex::new(file),
        }
    });
    sink.level.store(level as u8, Ordering::Relaxed);
    level
}

/// Current level; `Off` when [`init`] has not run.
pub fn level() -> TraceLevel {
    let Some(sink) = SINK.get() else {
        return TraceLevel::Off;
    };
    match sink.level.load(Ordering::Relaxed) {
        1 => TraceLevel::Error,
        2 => TraceLevel::Warn,
        3 => TraceLevel::Info,
        4 => TraceLevel::Debug,
        _ => TraceLevel::Off,
    }
}

/// True when a line at `wanted` would be written. Call this before building expensive fields.
pub fn enabled_for(wanted: TraceLevel) -> bool {
    let current = level();
    current != TraceLevel::Off && wanted <= current
}

/// Change the level at runtime and persist it next to the log file (empty `Off` marker = off).
pub fn set_level(level: TraceLevel) {
    let Some(sink) = SINK.get() else {
        return;
    };
    sink.level.store(level as u8, Ordering::Relaxed);
    let marker = sink
        .path
        .parent()
        .map(|dir| dir.join(MARKER_FILE))
        .unwrap_or_else(|| PathBuf::from(MARKER_FILE));
    if level == TraceLevel::Off {
        let _ = std::fs::write(&marker, b"off\n");
    } else {
        let _ = std::fs::write(&marker, format!("{}\n", level.label().to_ascii_lowercase()));
    }
}

/// Path of the active `trace.log`, if the trace was initialized.
pub fn trace_path() -> Option<PathBuf> {
    SINK.get().map(|sink| sink.path.clone())
}

/// Reduce an arbitrary value to one log-safe token.
///
/// Whitespace and control characters become `_` so a field can never break the `key=value`
/// layout, and the result is truncated to [`MAX_FIELD_CHARS`].
pub fn sanitize(value: &str) -> String {
    let mut out = String::with_capacity(value.len().min(MAX_FIELD_CHARS));
    let mut kept = 0usize;
    for ch in value.chars() {
        if kept >= MAX_FIELD_CHARS {
            out.push('~');
            break;
        }
        if ch.is_control() || ch.is_whitespace() {
            out.push('_');
        } else {
            out.push(ch);
        }
        kept += 1;
    }
    if out.is_empty() {
        out.push('-');
    }
    out
}

/// Shape of a text payload, with the payload itself deliberately absent.
pub fn text_shape(text: &str) -> String {
    let chars = text.chars().count();
    let lines = if text.contains(['\n', '\r']) {
        text.lines().count().max(2)
    } else {
        1
    };
    format!("len={chars} lines={lines}")
}

/// Write one already-formatted line. `fields` is a ` k=v k=v` string built by [`trace_log!`].
///
/// Never blocks: if another thread holds the file handle the line is dropped. Errors are ignored
/// because tracing must not change program behaviour.
pub fn write_line(level: TraceLevel, event: &str, fields: &str) {
    if !enabled_for(level) {
        return;
    }
    let Some(sink) = SINK.get() else {
        return;
    };
    let Ok(mut guard) = sink.file.try_lock() else {
        return;
    };
    let Some(file) = guard.as_mut() else {
        return;
    };
    let (epoch_ms, clock) = now_stamps();
    let thread = sanitize(std::thread::current().name().unwrap_or("-"));
    let bytes = sink.bytes.load(Ordering::Relaxed);
    if bytes >= MAX_TRACE_BYTES {
        drop(guard);
        rotate(sink);
        let Ok(mut guard) = sink.file.try_lock() else {
            return;
        };
        let Some(file) = guard.as_mut() else {
            return;
        };
        let line = format!(
            "ts={epoch_ms:.3} utc={clock} thread={thread} level={} event={event}{fields}\n",
            level.label()
        );
        if file.write_all(line.as_bytes()).is_ok() {
            sink.bytes.store(line.len() as u64, Ordering::Relaxed);
        }
        return;
    }
    let line = format!(
        "ts={epoch_ms:.3} utc={clock} thread={thread} level={} event={event}{fields}\n",
        level.label()
    );
    if file.write_all(line.as_bytes()).is_ok() {
        sink.bytes.fetch_add(line.len() as u64, Ordering::Relaxed);
    }
}

/// Close the current file and start a fresh one; the previous file becomes `trace.log.1`.
fn rotate(sink: &Sink) {
    let Ok(mut guard) = sink.file.try_lock() else {
        return;
    };
    *guard = None;
    let rotated = sink.path.with_extension("log.1");
    let _ = std::fs::rename(&sink.path, &rotated);
    *guard = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&sink.path)
        .ok();
    sink.bytes.store(0, Ordering::Relaxed);
}

/// Epoch milliseconds plus a `HH:MM:SS.mmm` UTC clock, without pulling in a date library.
fn now_stamps() -> (f64, String) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let epoch_ms = now.as_secs_f64() * 1000.0;
    let total_ms = now.as_millis() as u64;
    let secs_of_day = (total_ms / 1000) % 86_400;
    let hours = secs_of_day / 3600;
    let minutes = (secs_of_day % 3600) / 60;
    let seconds = secs_of_day % 60;
    let millis = total_ms % 1000;
    (
        epoch_ms,
        format!("{hours:02}:{minutes:02}:{seconds:02}.{millis:03}"),
    )
}

/// Level requested by the environment variable or the marker file.
fn requested_level(log_dir: &Path) -> Option<TraceLevel> {
    if let Some(raw) = std::env::var_os(ENV_LEVEL) {
        let text = raw.to_string_lossy().to_string();
        if let Some(level) = TraceLevel::parse(&text) {
            return Some(level);
        }
    }
    let marker = log_dir.join(MARKER_FILE);
    let text = std::fs::read_to_string(marker).ok()?;
    TraceLevel::parse(&text)
}

/// True when [`MAX_TRACE_BYTES`] has been reached; kept separate so the rule is testable.
pub fn should_rotate(current_bytes: u64, max_bytes: u64) -> bool {
    max_bytes > 0 && current_bytes >= max_bytes
}

/// Write one trace line when `level` is enabled.
///
/// ```ignore
/// trace_log!(TraceLevel::Info, "key_rx", "trigger" => trigger, "down" => down);
/// ```
#[macro_export]
macro_rules! trace_log {
    ($level:expr, $event:literal $(, $key:literal => $value:expr)* $(,)?) => {{
        if $crate::trace::enabled_for($level) {
            let mut __fields = ::std::string::String::new();
            $(
                __fields.push(' ');
                __fields.push_str($key);
                __fields.push('=');
                __fields.push_str(&$crate::trace::sanitize(&::std::format!("{}", $value)));
            )*
            $crate::trace::write_line($level, $event, &__fields);
        }
    }};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_are_ordered_from_quiet_to_loud() {
        assert!(TraceLevel::Off < TraceLevel::Error);
        assert!(TraceLevel::Error < TraceLevel::Warn);
        assert!(TraceLevel::Warn < TraceLevel::Info);
        assert!(TraceLevel::Info < TraceLevel::Debug);
    }

    #[test]
    fn level_parsing_accepts_names_and_numbers() {
        assert_eq!(TraceLevel::parse("debug"), Some(TraceLevel::Debug));
        assert_eq!(TraceLevel::parse(" INFO "), Some(TraceLevel::Info));
        assert_eq!(TraceLevel::parse("0"), Some(TraceLevel::Off));
        assert_eq!(TraceLevel::parse("off"), Some(TraceLevel::Off));
        assert_eq!(TraceLevel::parse("loud"), None);
    }

    #[test]
    fn sanitize_keeps_one_token_per_field() {
        assert_eq!(sanitize("C:\\Users\\me\\AppData"), "C:\\Users\\me\\AppData");
        assert_eq!(sanitize("a b\tc\n"), "a_b_c_");
        assert_eq!(sanitize(""), "-");
    }

    #[test]
    fn sanitize_truncates_runaway_values() {
        let long = "x".repeat(MAX_FIELD_CHARS + 20);
        let out = sanitize(&long);
        assert!(out.chars().count() <= MAX_FIELD_CHARS + 1);
        assert!(out.ends_with('~'));
    }

    #[test]
    fn text_shape_never_contains_the_text() {
        let shape = text_shape("秘密口令\n第二行");
        assert!(!shape.contains('秘'));
        assert!(shape.contains("len=8"));
        assert!(shape.contains("lines=2"));
        assert_eq!(text_shape("abc"), "len=3 lines=1");
    }

    #[test]
    fn rotation_threshold_is_inclusive() {
        assert!(!should_rotate(MAX_TRACE_BYTES - 1, MAX_TRACE_BYTES));
        assert!(should_rotate(MAX_TRACE_BYTES, MAX_TRACE_BYTES));
        assert!(!should_rotate(1, 0));
    }

    /// Only this test touches the global sink, so it owns the process-wide initialization.
    #[test]
    fn writes_one_line_and_keeps_text_out_of_it() {
        let dir = std::env::temp_dir().join(format!("remotehub-trace-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        init(&dir, TraceLevel::Info);
        set_level(TraceLevel::Info);
        trace_log!(
            TraceLevel::Info, "unit_test",
            "shape" => text_shape("秘密"),
            "n" => 3
        );
        let path = dir.join("trace.log");
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        assert!(text.contains("event=unit_test"), "missing event: {text}");
        assert!(text.contains("shape=len=2"));
        assert!(text.contains(" n=3"));
        assert!(text.contains("level=INFO"));
        assert!(!text.contains('秘'));
    }
}
