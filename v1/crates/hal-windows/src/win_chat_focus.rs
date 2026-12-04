//! Chat focus on Windows: one worker thread (MTA) owns every UI Automation call for it, like
//! `hal-macos/src/mac_chat_focus.rs`.
//!
//! - App switch: [`remotehub_runtime::chat_focus_engine`] attempt (wait for the window, yield to
//!   the user, confirm), stepped every 150 ms off the runtime's lock.
//! - Voice: one immediate attempt; the caller waits for it (bounded) before pressing the
//!   recognition shortcut.
//! - 「翻页键滚动聊天记录」: scroll the message history one page, keyboard focus untouched.
//!
//! `logs/chat-focus.log` records app ids, statuses and methods only, never text.

use remotehub_core::model::UiElementSpec;
use remotehub_runtime::ChatFocusStatusEntry;
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long voice start waits for its focus attempt before proceeding with the IME hotkey.
/// Kept tight so a slow Electron/UIA scan never stalls voice start or holds the engine lock long.
pub const VOICE_FOCUS_WAIT: Duration = Duration::from_millis(350);

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
enum Cmd {
    Switch { app: String, spec: Option<UiElementSpec> },
    Voice { app: Option<String>, spec: Option<UiElementSpec>, done: Sender<()>, cancelled: Arc<AtomicBool> },
    Scroll { app: String, history: Option<UiElementSpec>, composer: Option<UiElementSpec>, up: bool },
    Forget(String),
}

type Statuses = Arc<Mutex<BTreeMap<String, ChatFocusStatusEntry>>>;

/// Handle kept by the platform backend; the worker starts on first use.
#[derive(Default)]
pub struct WinChatFocus {
    tx: Mutex<Option<Sender<Cmd>>>,
    statuses: Statuses,
}

impl WinChatFocus {
    pub fn new() -> Self {
        Self::default()
    }

    fn send(&self, cmd: Cmd) {
        let mut guard = self.tx.lock().unwrap();
        if guard.is_none() {
            let (tx, rx) = channel();
            let statuses = Arc::clone(&self.statuses);
            if std::thread::Builder::new()
                .name("chat-focus".into())
                .spawn(move || run(rx, statuses))
                .is_err()
            {
                return;
            }
            *guard = Some(tx);
        }
        if let Some(tx) = guard.as_ref() {
            if tx.send(cmd).is_err() {
                *guard = None;
            }
        }
    }

    pub fn on_switch(&self, app: &str, spec: Option<&UiElementSpec>) {
        self.send(Cmd::Switch {
            app: app.to_string(),
            spec: spec.cloned(),
        });
    }

    /// Focus the composer before voice; returns once done or after [`VOICE_FOCUS_WAIT`].
    /// Marks the request cancelled on return so a slow background scan can never write focus
    /// after the IME voice hotkey has already been injected.
    pub fn for_voice(&self, app: Option<&str>, spec: Option<&UiElementSpec>) {
        let (done, wait) = channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        self.send(Cmd::Voice {
            app: app.map(str::to_string),
            spec: spec.cloned(),
            done,
            cancelled: Arc::clone(&cancelled),
        });
        let _ = wait.recv_timeout(VOICE_FOCUS_WAIT);
        cancelled.store(true, Ordering::Release);
    }

    pub fn scroll(&self, app: &str, history: Option<&UiElementSpec>, composer: Option<&UiElementSpec>, up: bool) {
        self.send(Cmd::Scroll {
            app: app.to_string(),
            history: history.cloned(),
            composer: composer.cloned(),
            up,
        });
    }

    pub fn forget(&self, app: &str) {
        self.send(Cmd::Forget(app.to_string()));
    }

    pub fn statuses(&self) -> Vec<ChatFocusStatusEntry> {
        self.statuses.lock().unwrap().values().cloned().collect()
    }
}

#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// `%LOCALAPPDATA%\RemoteHub\logs\chat-focus.log`, capped at 512 KiB like the other local logs.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn log_line(line: &str) {
    let Some(base) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let dir = std::path::Path::new(&base).join("RemoteHub").join("logs");
    let path = dir.join("chat-focus.log");
    let _ = std::fs::create_dir_all(&dir);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() >= 512 * 1024) {
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write;
        let ts = now_unix_ms() as f64 / 1000.0;
        let _ = f.write_all(format!("{ts:.3} {line}\n").as_bytes());
    }
}

#[cfg(target_os = "windows")]
fn run(rx: Receiver<Cmd>, statuses: Statuses) {
    use crate::win_uia::native::chat::{UiaBackend, UiaEl, scroll_history};
    use remotehub_runtime::chat_focus_engine::{ChatFocusEngine, FocusBackend, FocusLogLine};
    use std::sync::mpsc::RecvTimeoutError;
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

    // SAFETY: MTA for this worker's whole life, balanced on exit.
    let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    let epoch = std::time::Instant::now();
    let now = || epoch.elapsed().as_millis() as u64;
    let mut backend = match UiaBackend::create() {
        Ok(b) => b,
        Err(e) => {
            log_line(&format!("unavailable reason={e}"));
            while rx.recv().is_ok() {}
            return;
        }
    };
    let mut engine: ChatFocusEngine<UiaEl> = ChatFocusEngine::new();
    log_line("started");
    loop {
        let wait = if engine.busy() { Duration::from_millis(150) } else { Duration::from_secs(5) };
        let mut log: Vec<FocusLogLine> = Vec::new();
        match rx.recv_timeout(wait) {
            Ok(Cmd::Switch { app, spec }) => {
                engine.begin_switch(&mut backend, &app, spec, now(), &mut log);
                engine.step(&mut backend, now(), &mut log);
            }
            Ok(Cmd::Voice { app, spec, done, cancelled }) => {
                if cancelled.load(Ordering::Acquire) {
                    engine.cancel_in_flight(now(), &mut log);
                } else if let Some(app) = app.or_else(|| backend.frontmost()) {
                    engine.focus_for_voice_cancellable(
                        &mut backend,
                        &app,
                        spec.as_ref(),
                        || cancelled.load(Ordering::Acquire),
                        &mut log,
                    );
                } else {
                    engine.cancel_in_flight(now(), &mut log);
                }
                let _ = done.send(());
            }
            Ok(Cmd::Scroll { app, history, composer, up }) => {
                let known = engine.composer(&app).cloned();
                let line = scroll_history(&mut backend, &app, history.as_ref(), composer.as_ref(), known.as_ref(), up);
                log.push(FocusLogLine(line));
            }
            Ok(Cmd::Forget(app)) => engine.forget(&app),
            Err(RecvTimeoutError::Timeout) => engine.step(&mut backend, now(), &mut log),
            Err(RecvTimeoutError::Disconnected) => break,
        }
        for FocusLogLine(line) in &log {
            log_line(line);
        }
        if !log.is_empty() {
            let mut map = statuses.lock().unwrap();
            for (app, status) in engine.statuses() {
                let fresh = map.get(app).is_none_or(|e| e.code != status.code());
                if fresh {
                    map.insert(
                        app.clone(),
                        ChatFocusStatusEntry {
                            app: app.clone(),
                            code: status.code().to_string(),
                            message: status.message().to_string(),
                            at_ms: now_unix_ms(),
                        },
                    );
                }
            }
        }
    }
    drop(backend);
    if com.is_ok() {
        unsafe { CoUninitialize() };
    }
}

#[cfg(not(target_os = "windows"))]
fn run(rx: Receiver<Cmd>, _statuses: Statuses) {
    while rx.recv().is_ok() {}
}
