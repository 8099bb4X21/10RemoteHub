//! Chat focus on macOS: one worker thread owns every accessibility call for it.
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
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// How long voice start waits for its focus attempt before proceeding with the IME hotkey.
pub const VOICE_FOCUS_WAIT: Duration = Duration::from_millis(350);

enum Cmd {
    Switch { app: String, spec: Option<UiElementSpec> },
    Voice { app: Option<String>, spec: Option<UiElementSpec>, done: Sender<()>, cancelled: Arc<AtomicBool> },
    Scroll { app: String, history: Option<UiElementSpec>, composer: Option<UiElementSpec>, up: bool },
    Forget(String),
}

type Statuses = Arc<Mutex<BTreeMap<String, ChatFocusStatusEntry>>>;

/// Handle kept by the platform backend; the worker starts on first use.
#[derive(Default)]
pub struct MacChatFocus {
    tx: Mutex<Option<Sender<Cmd>>>,
    statuses: Statuses,
}

impl MacChatFocus {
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

fn now_unix_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// `logs/chat-focus.log`, capped at 512 KiB like the other local logs.
fn log_line(line: &str) {
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let dir = std::path::Path::new(&home).join("Library/Application Support/RemoteHub/logs");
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

#[cfg(target_os = "macos")]
fn run(rx: Receiver<Cmd>, statuses: Statuses) {
    use crate::mac_ax::native::AxEl;
    use remotehub_runtime::chat_focus_engine::{ChatFocusEngine, FocusLogLine};

    let epoch = std::time::Instant::now();
    let now = || epoch.elapsed().as_millis() as u64;
    let mut engine: ChatFocusEngine<AxEl> = ChatFocusEngine::new();
    let mut backend = ax::AxBackend::default();
    log_line("started");
    loop {
        let wait = if engine.busy() { Duration::from_millis(150) } else { Duration::from_secs(5) };
        let mut log: Vec<FocusLogLine> = Vec::new();
        match rx.recv_timeout(wait) {
            Ok(Cmd::Switch { app, spec }) => {
                if !crate::mac_ax::native::ax_trusted() {
                    log.push(FocusLogLine(format!("result app={app} status=unavailable reason=no_ax_permission")));
                } else {
                    engine.begin_switch(&mut backend, &app, spec, now(), &mut log);
                    engine.step(&mut backend, now(), &mut log);
                }
            }
            Ok(Cmd::Voice { app, spec, done, cancelled }) => {
                if cancelled.load(Ordering::Acquire) {
                    engine.cancel_in_flight(now(), &mut log);
                } else {
                    let app = app.or_else(|| crate::mac_ax::native::frontmost_app().map(|(_, b)| b));
                    if let Some(app) = app.filter(|_| crate::mac_ax::native::ax_trusted()) {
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
                }
                let _ = done.send(());
            }
            Ok(Cmd::Scroll { app, history, composer, up }) => {
                let known = engine.composer(&app).cloned();
                let line = ax::scroll_history(&app, history.as_ref(), composer.as_ref(), known.as_ref(), up);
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
}

#[cfg(not(target_os = "macos"))]
fn run(rx: Receiver<Cmd>, _statuses: Statuses) {
    while rx.recv().is_ok() {}
}

#[cfg(target_os = "macos")]
mod ax {
    use crate::mac_ax::native::{self as n, AxEl};
    use remotehub_core::model::UiElementSpec;
    use remotehub_runtime::chat_focus_engine::FocusBackend;

    /// [`FocusBackend`] over the macOS accessibility API.
    #[derive(Default)]
    pub(super) struct AxBackend {
        /// Pids already asked for `AXEnhancedUserInterface`.
        prepared: Vec<i32>,
    }

    fn app_for(bundle: &str) -> Option<(i32, AxEl)> {
        let (pid, front) = n::frontmost_app()?;
        if !front.eq_ignore_ascii_case(bundle) {
            return None;
        }
        Some((pid, n::app_element(pid)?))
    }

    impl FocusBackend for AxBackend {
        type El = AxEl;

        fn frontmost(&mut self) -> Option<String> {
            n::frontmost_app().map(|(_, b)| b)
        }

        fn prepare(&mut self, app: &str) {
            if let Some((pid, el)) = app_for(app) {
                if !self.prepared.contains(&pid) {
                    self.prepared.push(pid);
                    n::prepare_app(&el);
                }
            }
        }

        fn window(&mut self, app: &str) -> Option<AxEl> {
            n::el_attr(&app_for(app)?.1, "AXFocusedWindow")
        }

        fn modal(&mut self, window: &AxEl) -> bool {
            n::el_modal(window)
        }

        fn focused(&mut self, app: &str) -> Option<AxEl> {
            n::el_attr(&app_for(app)?.1, "AXFocusedUIElement")
        }

        fn role(&mut self, el: &AxEl) -> Option<String> {
            n::el_role(el)
        }

        fn subrole(&mut self, el: &AxEl) -> String {
            n::el_subrole(el)
        }

        fn parent(&mut self, el: &AxEl) -> Option<AxEl> {
            n::el_attr(el, "AXParent")
        }

        fn usable(&mut self, el: &AxEl, window: &AxEl) -> Result<(), String> {
            n::el_usable(el, window)
        }

        fn discover(&mut self, window: &AxEl) -> Option<AxEl> {
            n::discover_composer(window)
        }

        fn resolve(&mut self, window: &AxEl, spec: &UiElementSpec) -> Result<AxEl, String> {
            n::resolve_spec(window, spec)
        }

        fn describe_inputs(&mut self, window: &AxEl) -> String {
            n::describe_inputs(window)
        }

        fn focus(&mut self, el: &AxEl) -> bool {
            n::el_focus(el)
        }

        fn is_focused(&mut self, app: &str, el: &AxEl) -> bool {
            self.focused(app).is_some_and(|f| &f == el) && n::el_has_focus(el)
        }

        fn input_stamp(&mut self) -> Vec<u64> {
            n::input_stamp()
        }
    }

    /// One page of message history in `app`, keyboard focus untouched. Where to scroll, best
    /// first: the learned history area; the largest scroll area that does not hold the composer;
    /// the space above the composer; the middle of the window. Falls back to the plain page key
    /// when the app is not in front. Returns the log line.
    pub(super) fn scroll_history(
        app: &str,
        history: Option<&UiElementSpec>,
        composer_spec: Option<&UiElementSpec>,
        known_composer: Option<&AxEl>,
        up: bool,
    ) -> String {
        let page_key = || {
            let key = if up { "pageup" } else { "pagedown" };
            let _ = crate::mac_keys::cg_tap_keys(&[key.to_string()]);
        };
        let Some((_, app_el)) = app_for(app).filter(|_| n::ax_trusted()) else {
            page_key();
            return format!("scroll app={app} method=page_key reason=not_front_or_no_permission");
        };
        let Some(window) = n::el_attr(&app_el, "AXFocusedWindow") else {
            page_key();
            return format!("scroll app={app} method=page_key reason=no_window");
        };
        let Some(win) = n::el_frame(&window) else {
            page_key();
            return format!("scroll app={app} method=page_key reason=no_window_frame");
        };
        let composer = known_composer
            .cloned()
            .or_else(|| composer_spec.and_then(|s| n::resolve_spec(&window, s).ok()))
            .or_else(|| n::discover_composer(&window));
        let mut target: Option<([f64; 4], &str)> = None;
        if let Some(spec) = history {
            match n::resolve_spec(&window, spec).ok().and_then(|el| n::el_frame(&el)) {
                Some(f) => target = Some((f, "learned")),
                None => {
                    // Fall through to automatic choices; the log says the learned area is gone.
                }
            }
        }
        if target.is_none() {
            let best = n::scroll_areas(&window)
                .into_iter()
                .filter(|(el, [_, _, w, h])| {
                    *h >= 150.0 && *w >= 150.0 && composer.as_ref().is_none_or(|c| !n::el_within(c, el))
                })
                .max_by(|a, b| (a.1[2] * a.1[3]).total_cmp(&(b.1[2] * b.1[3])));
            if let Some((_, f)) = best {
                target = Some((f, "scroll_area"));
            }
        }
        if target.is_none() {
            if let Some([cx, cy, cw, _]) = composer.as_ref().and_then(n::el_frame) {
                let top = win[1] + 60.0;
                if cy - top >= 120.0 {
                    target = Some(([cx, top, cw, cy - top], "above_composer"));
                }
            }
        }
        let ([x, y, w, h], method) = target.unwrap_or(([win[0], win[1] + 60.0, win[2], win[3] * 0.6], "window"));
        // Posted scroll events are flipped by 「自然滚动」 like a real wheel, so undo that to make
        // 向上翻页 always reveal older messages (2026-11-28: they went the wrong way).
        let toward_older = if crate::mac_keys::natural_scrolling() { -1 } else { 1 };
        let pixels = ((h * 0.8).clamp(80.0, 2000.0) as i32) * if up { toward_older } else { -toward_older };
        let learned_gone = history.is_some() && method != "learned";
        match n::scroll_at(x + w / 2.0, y + h / 2.0, pixels) {
            Ok(()) => format!(
                "scroll app={app} method={method} up={up} px={pixels} learned_missing={learned_gone}"
            ),
            Err(e) => {
                page_key();
                format!("scroll app={app} method=page_key reason=scroll_failed:{e}")
            }
        }
    }
}
