//! Chat-input focus policy shared by every platform, ported from v0.3.1 `chat_focus.py`.
//!
//! A platform supplies a [`FocusBackend`] (accessibility reads and one focus write); this module
//! decides when to focus, and when to leave the user alone:
//!
//! - after an app switch, wait up to [`SWITCH_WINDOW_MS`] for the window and the composer to
//!   appear (apps build their tree late), at most [`SWITCH_SCANS`] searches;
//! - yield as soon as the user clicks, types or scrolls after the switch (input counters moved);
//! - never steal focus from another edit field, a menu or a dialog;
//! - never guess: auto mode accepts only one composer recognised by its id or placeholder;
//! - read focus back and report success only once it is confirmed;
//! - remember the composer per app while its window stays the same.

use remotehub_core::model::UiElementSpec;
use remotehub_core::protocols::sha256_hex;
use std::collections::BTreeMap;

/// Prefix shared by learned composer structural signatures on macOS and Windows.
pub const COMPOSER_SIG_PREFIX: &str = "struct:";

/// Candidate edit field extracted during a window scan for learned composer resolution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerCandidate {
    /// Full ancestor-chain SHA-256 hex (64 chars), compatible with legacy `struct:<64hex>`.
    pub full_hash: String,
    /// Local 3-level tail hash prefix (16 hex chars of `[self, parent, grandparent]`).
    pub near_hash: String,
    /// Self-only descriptor hash prefix (16 hex chars of role/class/id/aria).
    pub self_hash: String,
    /// Optional semantic identifier (`AutomationId` / `AXIdentifier`) hash prefix (16 hex chars).
    pub id_hash: Option<String>,
    /// Engine role (`AXTextArea` / `AXTextField` / etc.).
    pub role: String,
    /// True if enabled, keyboard-focusable, non-password, and visible on screen.
    pub usable_visible: bool,
    /// True if metadata matches known chat composer ids or placeholder hints.
    pub known_chat: bool,
}

fn hash16(input: &str) -> String {
    sha256_hex(input.as_bytes())[..16].to_string()
}

/// Build a [`ComposerCandidate`] from an element's ancestor chain (`[self, parent, ...]`),
/// self-only descriptor, and optional semantic id (`AutomationId` / `AXIdentifier`).
pub fn composer_candidate_from_chain(
    chain: &[String],
    self_desc: &str,
    semantic_id: &str,
    role: String,
    usable_visible: bool,
    known_chat: bool,
) -> ComposerCandidate {
    let full_hash = sha256_hex(chain.join(">").as_bytes());
    let near_chain: Vec<&str> = chain.iter().take(3).map(String::as_str).collect();
    let near_hash = hash16(&near_chain.join(">"));
    let self_hash = hash16(self_desc);
    let trimmed_id = semantic_id.trim();
    let id_hash = (!trimmed_id.is_empty()).then(|| hash16(&trimmed_id.to_ascii_lowercase()));
    ComposerCandidate {
        full_hash,
        near_hash,
        self_hash,
        id_hash,
        role,
        usable_visible,
        known_chat,
    }
}

/// Build a compact (<= 77 bytes, well under the 128-byte config limit), privacy-safe multi-tier
/// composer signature: `struct:<full16>:<near16>:<self16>[:id=<id16>]`.
pub fn build_composer_signature(chain: &[String], self_desc: &str, semantic_id: &str) -> String {
    let cand = composer_candidate_from_chain(chain, self_desc, semantic_id, String::new(), true, false);
    let full16 = &cand.full_hash[..16];
    match cand.id_hash {
        Some(id16) => format!(
            "{COMPOSER_SIG_PREFIX}{full16}:{}:{}:id={id16}",
            cand.near_hash, cand.self_hash
        ),
        None => format!(
            "{COMPOSER_SIG_PREFIX}{full16}:{}:{}",
            cand.near_hash, cand.self_hash
        ),
    }
}

enum ParsedComposerSig<'a> {
    Legacy { full_hash: &'a str },
    Multi { full16: &'a str, near16: &'a str, self16: &'a str, id16: Option<&'a str> },
}

fn parse_composer_sig(sig: &str) -> Option<ParsedComposerSig<'_>> {
    let body = sig.strip_prefix(COMPOSER_SIG_PREFIX)?;
    if body.is_empty() {
        return None;
    }
    let parts: Vec<&str> = body.split(':').collect();
    if parts.len() == 1 {
        return Some(ParsedComposerSig::Legacy { full_hash: parts[0] });
    }
    if parts.len() >= 3 {
        let id16 = parts.get(3).and_then(|p| p.strip_prefix("id=")).filter(|s| !s.is_empty());
        return Some(ParsedComposerSig::Multi {
            full16: parts[0],
            near16: parts[1],
            self16: parts[2],
            id16,
        });
    }
    None
}

fn pick_unique_candidate(
    indices: Vec<usize>,
    candidates: &[ComposerCandidate],
) -> Option<Result<usize, usize>> {
    match indices.len() {
        0 => None,
        1 => Some(Ok(indices[0])),
        n => {
            let visible: Vec<usize> = indices
                .into_iter()
                .filter(|&i| candidates[i].usable_visible)
                .collect();
            if visible.len() == 1 {
                Some(Ok(visible[0]))
            } else {
                Some(Err(n))
            }
        }
    }
}

/// Resolve a learned `struct:` composer against the scanned edit fields of a window using an
/// ordered cascade (exact full chain -> semantic id -> local 3-level tail -> self descriptor ->
/// unambiguous known chat / unique visible composer), never guessing among multiple inputs.
pub fn select_composer(
    spec_sig: &str,
    spec_role: &str,
    candidates: &[ComposerCandidate],
) -> Result<usize, String> {
    let Some(parsed) = parse_composer_sig(spec_sig) else {
        return Err("invalid learned composer signature".into());
    };
    let role_ok = |c: &ComposerCandidate| spec_role.is_empty() || c.role == spec_role;

    // Tier 1: exact full ancestor-chain hash (supports both legacy 64-hex and multi-tier 16-hex).
    let tier1: Vec<usize> = candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| match parsed {
            ParsedComposerSig::Legacy { full_hash } => c.full_hash == full_hash,
            ParsedComposerSig::Multi { full16, .. } => c.full_hash.starts_with(full16),
        })
        .map(|(i, _)| i)
        .collect();
    if let Some(res) = pick_unique_candidate(tier1, candidates) {
        return res.map_err(|n| format!("{n} edit fields share the learned structure"));
    }

    if let ParsedComposerSig::Multi { near16, self16, id16, .. } = parsed {
        // Tier 2: semantic AutomationId / AXIdentifier match (survives arbitrary DOM wrapper changes).
        if let Some(id16) = id16 {
            let tier2: Vec<usize> = candidates
                .iter()
                .enumerate()
                .filter(|(_, c)| c.id_hash.as_deref() == Some(id16))
                .map(|(i, _)| i)
                .collect();
            if let Some(Ok(idx)) = pick_unique_candidate(tier2, candidates) {
                return Ok(idx);
            }
        }

        // Tier 3: local 3-level structural tail (survives outer sidebar/banner/Document shifts).
        let tier3: Vec<usize> = candidates
            .iter()
            .enumerate()
            .filter(|(_, c)| c.near_hash == near16 && c.usable_visible)
            .map(|(i, _)| i)
            .collect();
        if tier3.len() == 1 {
            return Ok(tier3[0]);
        }

        // Tier 4: self-only descriptor (role + class/subrole + id + aria_role).
        let tier4: Vec<usize> = candidates
            .iter()
            .enumerate()
            .filter(|(_, c)| c.self_hash == self16 && c.usable_visible)
            .map(|(i, _)| i)
            .collect();
        if tier4.len() == 1 {
            return Ok(tier4[0]);
        }
    }

    // Tier 5: safe unambiguous fallback (also rescues legacy `struct:<64hex>` when Electron DOM drifted).
    let chat_visible: Vec<usize> = candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| c.usable_visible && c.known_chat)
        .map(|(i, _)| i)
        .collect();
    if chat_visible.len() == 1 {
        return Ok(chat_visible[0]);
    }

    let all_visible: Vec<usize> = candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| c.usable_visible)
        .map(|(i, _)| i)
        .collect();
    if all_visible.len() == 1 {
        return Ok(all_visible[0]);
    }
    if !spec_role.is_empty() {
        let role_visible: Vec<usize> = all_visible
            .iter()
            .copied()
            .filter(|&i| role_ok(&candidates[i]))
            .collect();
        if role_visible.len() == 1 {
            return Ok(role_visible[0]);
        }
    }

    Err("no edit field with the learned structure".into())
}

/// How long one app switch keeps trying (Electron/Chromium builds its AX tree lazily after wake).
pub const SWITCH_WINDOW_MS: u64 = 6_000;
/// Composer searches per app switch, spaced by [`SCAN_BACKOFF_MS`] so lazy trees have time to settle.
pub const SWITCH_SCANS: u32 = 5;
/// Minimum delay before the N-th retry scan after a miss (index = completed scans).
const SCAN_BACKOFF_MS: &[u64] = &[0, 450, 750, 1_100, 1_500];
/// How long a focus request may take to show up in the focused element.
pub const CONFIRM_WINDOW_MS: u64 = 1_600;

/// Outcome of a focus attempt, kept per app for the settings page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatFocusStatus {
    Loading,
    Restored,
    Already,
    Editing,
    Blocked,
    Changed,
    ManualNeeded,
    Rebind,
    Unconfirmed,
    Unavailable,
}

impl ChatFocusStatus {
    pub fn code(self) -> &'static str {
        match self {
            Self::Loading => "loading",
            Self::Restored => "restored",
            Self::Already => "already",
            Self::Editing => "editing",
            Self::Blocked => "blocked",
            Self::Changed => "changed",
            Self::ManualNeeded => "manual_needed",
            Self::Rebind => "rebind",
            Self::Unconfirmed => "unconfirmed",
            Self::Unavailable => "unavailable",
        }
    }

    pub fn message(self) -> &'static str {
        match self {
            Self::Loading => "等待应用窗口就绪",
            Self::Restored => "已聚焦聊天输入框",
            Self::Already => "聊天输入框已有焦点",
            Self::Editing => "正在其他位置编辑，保持现状",
            Self::Blocked => "当前有菜单或对话框，本次未聚焦",
            Self::Changed => "切回后你先有了点击/按键/滚动，本次让位未聚焦",
            Self::ManualNeeded => "无法明确识别，请点「学习输入框」指定",
            Self::Rebind => "找不到已学习的输入框，请重新学习",
            Self::Unconfirmed => "已请求聚焦，暂未收到确认",
            Self::Unavailable => "暂时无法读取应用，请检查辅助功能权限",
        }
    }

    /// The attempt is over (as opposed to still waiting for the window).
    pub fn is_final(self) -> bool {
        !matches!(self, Self::Loading)
    }
}

/// Accessibility access for one platform. `El` is an element handle comparable for identity.
pub trait FocusBackend {
    type El: Clone + PartialEq;

    /// App id (bundle id / `exe:<name>`) of the frontmost app.
    fn frontmost(&mut self) -> Option<String>;
    /// Ask a web-based app to expose its full tree (once per process).
    fn prepare(&mut self, _app: &str) {}
    fn window(&mut self, app: &str) -> Option<Self::El>;
    /// A sheet, dialog or modal window is up.
    fn modal(&mut self, window: &Self::El) -> bool;
    fn focused(&mut self, app: &str) -> Option<Self::El>;
    fn role(&mut self, el: &Self::El) -> Option<String>;
    fn subrole(&mut self, el: &Self::El) -> String;
    fn parent(&mut self, el: &Self::El) -> Option<Self::El>;
    /// Still a focusable, enabled edit target inside `window`, or why not.
    fn usable(&mut self, el: &Self::El, window: &Self::El) -> Result<(), String>;
    /// The one chat composer of `window`, recognised by id or placeholder; `None` if none or several.
    fn discover(&mut self, window: &Self::El) -> Option<Self::El>;
    /// The control the user learned, or why it cannot be found (missing, several).
    fn resolve(&mut self, window: &Self::El, spec: &UiElementSpec) -> Result<Self::El, String>;
    /// Structure of the edit fields in `window` for the log when no composer is found (roles,
    /// ids, flags; never text).
    fn describe_inputs(&mut self, _window: &Self::El) -> String {
        String::new()
    }
    /// Request focus; true if the request was accepted.
    fn focus(&mut self, el: &Self::El) -> bool;
    /// Focus has landed on `el`.
    fn is_focused(&mut self, app: &str, el: &Self::El) -> bool;
    /// Counters of key presses, clicks and scrolls; any change means the user acted.
    fn input_stamp(&mut self) -> Vec<u64>;
}

const EDIT_ROLES: &[&str] = &["AXTextArea", "AXTextField", "AXComboBox", "AXSearchField"];
const BLOCKED_ROLES: &[&str] = &["AXSheet", "AXDialog", "AXMenu", "AXMenuItem", "AXMenuBar"];
const BLOCKED_SUBROLES: &[&str] = &["AXDialog", "AXSystemDialog", "AXSecureTextField"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Context {
    Clear,
    Already,
    Editing,
    Blocked,
    Unavailable,
}

/// Where keyboard focus is now, relative to the window and an optional known composer.
fn context_opt<B: FocusBackend>(
    b: &mut B,
    focused: B::El,
    window: &B::El,
    target: Option<&B::El>,
) -> Context {
    let mut el = focused;
    for _ in 0..128 {
        let Some(role) = b.role(&el) else {
            return Context::Unavailable;
        };
        if BLOCKED_ROLES.contains(&role.as_str()) || BLOCKED_SUBROLES.contains(&b.subrole(&el).as_str()) {
            return Context::Blocked;
        }
        if target.is_some_and(|t| &el == t) {
            return Context::Already;
        }
        if EDIT_ROLES.contains(&role.as_str()) {
            return Context::Editing;
        }
        if &el == window {
            return Context::Clear;
        }
        match b.parent(&el) {
            Some(p) => el = p,
            None => return Context::Unavailable,
        }
    }
    Context::Unavailable
}

/// Where keyboard focus is now, relative to the window and the composer.
fn context<B: FocusBackend>(b: &mut B, focused: B::El, window: &B::El, target: &B::El) -> Context {
    context_opt(b, focused, window, Some(target))
}

/// One line for `logs/chat-focus.log` (ids and statuses only, never text).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FocusLogLine(pub String);

struct Pending {
    app: String,
    spec: Option<UiElementSpec>,
    stamp: Vec<u64>,
    started_ms: u64,
    next_scan_ms: u64,
    scans: u32,
}

struct Confirming<El> {
    app: String,
    target: El,
    stamp: Vec<u64>,
    started_ms: u64,
}

pub struct ChatFocusEngine<El> {
    /// Composer found per app, valid while it stays inside that window.
    bindings: BTreeMap<String, (El, El)>,
    statuses: BTreeMap<String, ChatFocusStatus>,
    pending: Option<Pending>,
    confirming: Option<Confirming<El>>,
}

impl<El: Clone + PartialEq> Default for ChatFocusEngine<El> {
    fn default() -> Self {
        Self::new()
    }
}

impl<El: Clone + PartialEq> ChatFocusEngine<El> {
    pub fn new() -> Self {
        Self {
            bindings: BTreeMap::new(),
            statuses: BTreeMap::new(),
            pending: None,
            confirming: None,
        }
    }

    pub fn statuses(&self) -> &BTreeMap<String, ChatFocusStatus> {
        &self.statuses
    }

    /// An attempt or a confirmation is still running: call [`Self::step`] again soon.
    pub fn busy(&self) -> bool {
        self.pending.is_some() || self.confirming.is_some()
    }

    /// A learned control changed: forget what was found for that app.
    pub fn forget(&mut self, app: &str) {
        self.bindings.remove(app);
    }

    /// Cancel any in-flight app-switch focus attempt (for example when a voice take begins,
    /// so a delayed switch scan can never write focus while an IME is recording).
    pub fn cancel_in_flight(&mut self, now_ms: u64, log: &mut Vec<FocusLogLine>) {
        if let Some(p) = self.pending.take() {
            self.finish(&p.app, ChatFocusStatus::Changed, p.started_ms, now_ms, log);
        }
        if let Some(c) = self.confirming.take() {
            self.finish(&c.app, ChatFocusStatus::Changed, c.started_ms, now_ms, log);
        }
    }

    /// The user switched to `app`, which is set up for chat focus. Replaces an attempt in flight.
    pub fn begin_switch<B: FocusBackend<El = El>>(
        &mut self,
        b: &mut B,
        app: &str,
        spec: Option<UiElementSpec>,
        now_ms: u64,
        log: &mut Vec<FocusLogLine>,
    ) {
        self.cancel_in_flight(now_ms, log);
        log.push(FocusLogLine(format!("attempt app={app} learned={}", spec.is_some())));
        self.pending = Some(Pending {
            app: app.to_string(),
            spec,
            stamp: b.input_stamp(),
            started_ms: now_ms,
            next_scan_ms: now_ms,
            scans: 0,
        });
    }

    fn finish(&mut self, app: &str, status: ChatFocusStatus, started_ms: u64, now_ms: u64, log: &mut Vec<FocusLogLine>) {
        self.statuses.insert(app.to_string(), status);
        log.push(FocusLogLine(format!(
            "result app={app} status={} elapsed_ms={}",
            status.code(),
            now_ms.saturating_sub(started_ms)
        )));
    }

    /// The composer for `app` in `window`: the remembered one if still valid, else a fresh search.
    /// A failed search says why in the log.
    fn target<B: FocusBackend<El = El>>(
        &mut self,
        b: &mut B,
        app: &str,
        window: &El,
        spec: Option<&UiElementSpec>,
        log: &mut Vec<FocusLogLine>,
    ) -> Option<El> {
        if let Some((w, t)) = self.bindings.get(app).cloned() {
            if &w == window && b.usable(&t, window).is_ok() {
                return Some(t);
            }
            self.bindings.remove(app);
        }
        let found = match spec {
            Some(s) => b.resolve(window, s),
            None => b.discover(window).ok_or_else(|| "no unique composer by id/placeholder".to_string()),
        }
        .and_then(|el| b.usable(&el, window).map(|()| el));
        match found {
            Ok(el) => {
                self.bindings.insert(app.to_string(), (window.clone(), el.clone()));
                Some(el)
            }
            Err(why) => {
                let inputs = b.describe_inputs(window);
                log.push(FocusLogLine(format!(
                    "lookup app={app} learned={} failed=\"{why}\" inputs={inputs}",
                    spec.is_some()
                )));
                None
            }
        }
    }

    /// Advance the attempt in flight; call every ~150 ms while [`Self::busy`].
    pub fn step<B: FocusBackend<El = El>>(&mut self, b: &mut B, now_ms: u64, log: &mut Vec<FocusLogLine>) {
        if let Some(c) = self.confirming.take() {
            let front = b.frontmost();
            let status = if front.as_deref() != Some(c.app.as_str()) || b.input_stamp() != c.stamp {
                Some(ChatFocusStatus::Changed)
            } else if b.is_focused(&c.app, &c.target) {
                Some(ChatFocusStatus::Restored)
            } else if now_ms.saturating_sub(c.started_ms) >= CONFIRM_WINDOW_MS {
                Some(ChatFocusStatus::Unconfirmed)
            } else {
                None
            };
            match status {
                Some(s) => self.finish(&c.app, s, c.started_ms, now_ms, log),
                None => self.confirming = Some(c),
            }
            return;
        }
        let Some(mut p) = self.pending.take() else {
            return;
        };
        let front = b.frontmost();
        if front.as_deref() != Some(p.app.as_str()) || b.input_stamp() != p.stamp {
            self.finish(&p.app, ChatFocusStatus::Changed, p.started_ms, now_ms, log);
            return;
        }
        let out_of_time = now_ms.saturating_sub(p.started_ms) >= SWITCH_WINDOW_MS;
        if p.scans > 0 && now_ms < p.next_scan_ms {
            if out_of_time {
                let missing = if p.spec.is_some() {
                    ChatFocusStatus::Rebind
                } else {
                    ChatFocusStatus::ManualNeeded
                };
                self.finish(&p.app, missing, p.started_ms, now_ms, log);
            } else {
                self.pending = Some(p);
            }
            return;
        }
        b.prepare(&p.app);
        let Some(window) = b.window(&p.app) else {
            if out_of_time {
                self.finish(&p.app, ChatFocusStatus::Unavailable, p.started_ms, now_ms, log);
            } else {
                self.statuses.insert(p.app.clone(), ChatFocusStatus::Loading);
                self.pending = Some(p);
            }
            return;
        };
        if b.modal(&window) {
            self.finish(&p.app, ChatFocusStatus::Blocked, p.started_ms, now_ms, log);
            return;
        }
        let app = p.app.clone();
        let Some(target) = self.target(b, &app, &window, p.spec.as_ref(), log) else {
            p.scans += 1;
            let missing = if p.spec.is_some() {
                ChatFocusStatus::Rebind
            } else {
                ChatFocusStatus::ManualNeeded
            };
            if p.scans >= SWITCH_SCANS || out_of_time {
                self.finish(&app, missing, p.started_ms, now_ms, log);
            } else {
                let delay = SCAN_BACKOFF_MS
                    .get(p.scans as usize)
                    .copied()
                    .unwrap_or(*SCAN_BACKOFF_MS.last().unwrap());
                p.next_scan_ms = now_ms.saturating_add(delay);
                self.statuses.insert(app, ChatFocusStatus::Loading);
                self.pending = Some(p);
            }
            return;
        };
        let state = match b.focused(&app) {
            Some(f) => context(b, f, &window, &target),
            None => Context::Clear,
        };
        let early = match state {
            Context::Already => Some(ChatFocusStatus::Already),
            Context::Editing => Some(ChatFocusStatus::Editing),
            Context::Blocked => Some(ChatFocusStatus::Blocked),
            Context::Unavailable => Some(ChatFocusStatus::Unavailable),
            Context::Clear => None,
        };
        if let Some(s) = early {
            self.finish(&app, s, p.started_ms, now_ms, log);
            return;
        }
        // Last look right before writing: the user may have acted during the search.
        if b.frontmost().as_deref() != Some(app.as_str()) || b.input_stamp() != p.stamp {
            self.finish(&app, ChatFocusStatus::Changed, p.started_ms, now_ms, log);
            return;
        }
        let accepted = b.focus(&target);
        log.push(FocusLogLine(format!("focus_request app={app} accepted={accepted}")));
        if b.is_focused(&app, &target) {
            self.finish(&app, ChatFocusStatus::Restored, p.started_ms, now_ms, log);
        } else {
            self.confirming = Some(Confirming {
                app,
                target,
                stamp: p.stamp,
                started_ms: now_ms,
            });
        }
    }

    /// Right before voice starts in `app`: one immediate attempt, no waiting (v0.3.1
    /// `ensure_focused_for_voice`).
    pub fn focus_for_voice<B: FocusBackend<El = El>>(
        &mut self,
        b: &mut B,
        app: &str,
        spec: Option<&UiElementSpec>,
        log: &mut Vec<FocusLogLine>,
    ) -> ChatFocusStatus {
        self.focus_for_voice_cancellable(b, app, spec, || false, log)
    }

    /// Like [`Self::focus_for_voice`], but aborts before any focus write once `cancelled()` turns
    /// true (for example after the caller's voice-start wait timed out and injected the IME
    /// hotkey), and cancels any in-flight switch attempt so it cannot race with the voice take.
    pub fn focus_for_voice_cancellable<B: FocusBackend<El = El>, F: Fn() -> bool>(
        &mut self,
        b: &mut B,
        app: &str,
        spec: Option<&UiElementSpec>,
        cancelled: F,
        log: &mut Vec<FocusLogLine>,
    ) -> ChatFocusStatus {
        // Never allow an earlier switch retry to steal focus mid-voice-take.
        self.pending = None;
        self.confirming = None;
        let status = self.voice_attempt(b, app, spec, &cancelled, log);
        self.statuses.insert(app.to_string(), status);
        log.push(FocusLogLine(format!("voice app={app} status={}", status.code())));
        status
    }

    fn voice_attempt<B: FocusBackend<El = El>, F: Fn() -> bool>(
        &mut self,
        b: &mut B,
        app: &str,
        spec: Option<&UiElementSpec>,
        cancelled: &F,
        log: &mut Vec<FocusLogLine>,
    ) -> ChatFocusStatus {
        if cancelled() || b.frontmost().as_deref() != Some(app) {
            return ChatFocusStatus::Changed;
        }
        let Some(window) = b.window(app) else {
            return ChatFocusStatus::Loading;
        };
        if b.modal(&window) {
            return ChatFocusStatus::Blocked;
        }
        // Fast path: if keyboard focus is already inside any edit field or a blocked menu/dialog,
        // leave it untouched immediately without walking the accessibility tree.
        if let Some(f) = b.focused(app) {
            let cached = self
                .bindings
                .get(app)
                .and_then(|(w, t)| (w == &window).then_some(t));
            match context_opt(b, f, &window, cached) {
                Context::Already => return ChatFocusStatus::Already,
                Context::Editing => return ChatFocusStatus::Editing,
                Context::Blocked => return ChatFocusStatus::Blocked,
                Context::Clear | Context::Unavailable => {}
            }
        }
        if cancelled() {
            return ChatFocusStatus::Changed;
        }
        b.prepare(app);
        let Some(target) = self.target(b, app, &window, spec, log) else {
            return if spec.is_some() {
                ChatFocusStatus::Rebind
            } else {
                ChatFocusStatus::ManualNeeded
            };
        };
        if cancelled() || b.frontmost().as_deref() != Some(app) {
            return ChatFocusStatus::Changed;
        }
        if let Some(f) = b.focused(app) {
            match context(b, f, &window, &target) {
                Context::Already => return ChatFocusStatus::Already,
                Context::Editing => return ChatFocusStatus::Editing,
                Context::Blocked => return ChatFocusStatus::Blocked,
                Context::Unavailable => return ChatFocusStatus::Unavailable,
                Context::Clear => {}
            }
        }
        if cancelled() {
            return ChatFocusStatus::Changed;
        }
        b.focus(&target);
        if b.is_focused(app, &target) {
            ChatFocusStatus::Restored
        } else {
            ChatFocusStatus::Unconfirmed
        }
    }

    /// The composer currently remembered for `app` (used to keep page scrolling off it).
    pub fn composer(&self, app: &str) -> Option<&El> {
        self.bindings.get(app).map(|(_, t)| t)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Element ids: 1 = window, 2 = composer (text area), 3 = search field, 4 = message list.
    #[derive(Default)]
    struct Fake {
        front: Option<String>,
        window_ready: bool,
        modal: bool,
        composer_visible: bool,
        focused: u32,
        accept_focus: bool,
        stamp: u64,
        focus_calls: u32,
        discover_calls: u32,
        roles: HashMap<u32, &'static str>,
    }

    fn fake() -> Fake {
        let mut f = Fake {
            front: Some("com.example.chat".into()),
            window_ready: true,
            composer_visible: true,
            focused: 4,
            accept_focus: true,
            ..Fake::default()
        };
        f.roles = HashMap::from([(1, "AXWindow"), (2, "AXTextArea"), (3, "AXTextField"), (4, "AXList")]);
        f
    }

    impl FocusBackend for Fake {
        type El = u32;
        fn frontmost(&mut self) -> Option<String> {
            self.front.clone()
        }
        fn window(&mut self, _app: &str) -> Option<u32> {
            self.window_ready.then_some(1)
        }
        fn modal(&mut self, _w: &u32) -> bool {
            self.modal
        }
        fn focused(&mut self, _app: &str) -> Option<u32> {
            Some(self.focused)
        }
        fn role(&mut self, el: &u32) -> Option<String> {
            self.roles.get(el).map(|r| r.to_string())
        }
        fn subrole(&mut self, _el: &u32) -> String {
            String::new()
        }
        fn parent(&mut self, el: &u32) -> Option<u32> {
            (*el != 1).then_some(1)
        }
        fn usable(&mut self, el: &u32, _w: &u32) -> Result<(), String> {
            if *el == 2 && self.composer_visible { Ok(()) } else { Err("gone".into()) }
        }
        fn discover(&mut self, _w: &u32) -> Option<u32> {
            self.discover_calls += 1;
            self.composer_visible.then_some(2)
        }
        fn resolve(&mut self, _w: &u32, _s: &UiElementSpec) -> Result<u32, String> {
            if self.composer_visible { Ok(2) } else { Err("missing".into()) }
        }
        fn focus(&mut self, el: &u32) -> bool {
            self.focus_calls += 1;
            if self.accept_focus {
                self.focused = *el;
            }
            true
        }
        fn is_focused(&mut self, _app: &str, el: &u32) -> bool {
            self.focused == *el
        }
        fn input_stamp(&mut self) -> Vec<u64> {
            vec![self.stamp]
        }
    }

    const APP: &str = "com.example.chat";

    fn run(e: &mut ChatFocusEngine<u32>, b: &mut Fake, from_ms: u64) -> u64 {
        let mut log = Vec::new();
        let mut t = from_ms;
        while e.busy() && t < from_ms + 10_000 {
            e.step(b, t, &mut log);
            t += 150;
        }
        t
    }

    #[test]
    fn focuses_the_composer_after_a_switch_and_remembers_it() {
        let (mut e, mut b) = (ChatFocusEngine::new(), fake());
        e.begin_switch(&mut b, APP, None, 0, &mut Vec::new());
        run(&mut e, &mut b, 0);
        assert_eq!(e.statuses()[APP], ChatFocusStatus::Restored);
        assert_eq!(b.focused, 2);
        // Next switch reuses the composer without searching the window again.
        b.focused = 4;
        e.begin_switch(&mut b, APP, None, 5_000, &mut Vec::new());
        run(&mut e, &mut b, 5_000);
        assert_eq!((b.discover_calls, b.focused), (1, 2));
    }

    #[test]
    fn waits_for_a_late_window_within_the_switch_window() {
        let (mut e, mut b) = (ChatFocusEngine::new(), fake());
        b.window_ready = false;
        e.begin_switch(&mut b, APP, None, 0, &mut Vec::new());
        let mut log = Vec::new();
        e.step(&mut b, 0, &mut log);
        assert_eq!(e.statuses()[APP], ChatFocusStatus::Loading);
        b.window_ready = true;
        run(&mut e, &mut b, 600);
        assert_eq!(e.statuses()[APP], ChatFocusStatus::Restored);
    }

    #[test]
    fn yields_when_the_user_acts_after_the_switch() {
        let (mut e, mut b) = (ChatFocusEngine::new(), fake());
        b.window_ready = false;
        e.begin_switch(&mut b, APP, None, 0, &mut Vec::new());
        e.step(&mut b, 0, &mut Vec::new());
        b.stamp += 1; // a click
        b.window_ready = true;
        run(&mut e, &mut b, 150);
        assert_eq!(e.statuses()[APP], ChatFocusStatus::Changed);
        assert_eq!(b.focus_calls, 0);
    }

    #[test]
    fn never_takes_focus_from_another_edit_field_or_a_dialog() {
        let (mut e, mut b) = (ChatFocusEngine::new(), fake());
        b.focused = 3; // the search field
        e.begin_switch(&mut b, APP, None, 0, &mut Vec::new());
        run(&mut e, &mut b, 0);
        assert_eq!(e.statuses()[APP], ChatFocusStatus::Editing);
        b.focused = 4;
        b.modal = true;
        e.begin_switch(&mut b, APP, None, 5_000, &mut Vec::new());
        run(&mut e, &mut b, 5_000);
        assert_eq!(e.statuses()[APP], ChatFocusStatus::Blocked);
        assert_eq!(b.focus_calls, 0);
    }

    #[test]
    fn an_unrecognised_composer_asks_to_learn_instead_of_guessing() {
        let (mut e, mut b) = (ChatFocusEngine::new(), fake());
        b.composer_visible = false;
        e.begin_switch(&mut b, APP, None, 0, &mut Vec::new());
        run(&mut e, &mut b, 0);
        assert_eq!(e.statuses()[APP], ChatFocusStatus::ManualNeeded);
        assert_eq!((b.discover_calls, b.focus_calls), (SWITCH_SCANS, 0));
        // A learned control that is gone asks to learn again, and the log says why.
        e.begin_switch(&mut b, APP, Some(UiElementSpec::default()), 5_000, &mut Vec::new());
        let mut log = Vec::new();
        e.step(&mut b, 5_000, &mut log);
        assert!(log.iter().any(|l| l.0.contains("failed=\"missing\"")), "{log:?}");
        run(&mut e, &mut b, 5_150);
        assert_eq!(e.statuses()[APP], ChatFocusStatus::Rebind);
    }

    #[test]
    fn reports_success_only_once_focus_is_read_back() {
        let (mut e, mut b) = (ChatFocusEngine::new(), fake());
        b.accept_focus = false;
        e.begin_switch(&mut b, APP, None, 0, &mut Vec::new());
        run(&mut e, &mut b, 0);
        assert_eq!(e.statuses()[APP], ChatFocusStatus::Unconfirmed);
        assert_eq!(b.focus_calls, 1, "one focus request per switch");
    }

    #[test]
    fn leaving_the_app_cancels_the_attempt() {
        let (mut e, mut b) = (ChatFocusEngine::new(), fake());
        b.window_ready = false;
        e.begin_switch(&mut b, APP, None, 0, &mut Vec::new());
        e.step(&mut b, 0, &mut Vec::new());
        b.front = Some("com.other".into());
        run(&mut e, &mut b, 150);
        assert_eq!(e.statuses()[APP], ChatFocusStatus::Changed);
    }

    #[test]
    fn voice_focuses_at_once_and_leaves_an_open_edit_alone() {
        let (mut e, mut b) = (ChatFocusEngine::new(), fake());
        assert_eq!(e.focus_for_voice(&mut b, APP, None, &mut Vec::new()), ChatFocusStatus::Restored);
        assert_eq!(e.focus_for_voice(&mut b, APP, None, &mut Vec::new()), ChatFocusStatus::Already);
        b.focused = 3;
        assert_eq!(e.focus_for_voice(&mut b, APP, None, &mut Vec::new()), ChatFocusStatus::Editing);
        assert_eq!(b.focus_calls, 1);
    }

    #[test]
    fn voice_focus_fast_paths_when_already_in_edit_field_without_scanning() {
        let (mut e, mut b) = (ChatFocusEngine::new(), fake());
        b.composer_visible = false; // even if lookup would fail/rebind
        b.focused = 2; // user is already inside an editable box
        let status = e.focus_for_voice(&mut b, APP, Some(&UiElementSpec::default()), &mut Vec::new());
        assert_eq!(status, ChatFocusStatus::Editing);
        assert_eq!((b.discover_calls, b.focus_calls), (0, 0));
    }

    #[test]
    fn voice_focus_honors_cancellation_and_clears_pending_switch() {
        let (mut e, mut b) = (ChatFocusEngine::new(), fake());
        b.window_ready = false;
        e.begin_switch(&mut b, APP, None, 0, &mut Vec::new());
        e.step(&mut b, 0, &mut Vec::new());
        assert!(e.busy());

        b.window_ready = true;
        let status = e.focus_for_voice_cancellable(&mut b, APP, None, || true, &mut Vec::new());
        assert_eq!(status, ChatFocusStatus::Changed);
        assert!(!e.busy(), "pending switch must be cleared so it cannot fire mid-voice");
        assert_eq!((b.discover_calls, b.focus_calls), (0, 0));
    }

    #[test]
    fn switch_backoff_catches_lazy_electron_composer_after_two_seconds() {
        let (mut e, mut b) = (ChatFocusEngine::new(), fake());
        b.composer_visible = false;
        e.begin_switch(&mut b, APP, None, 0, &mut Vec::new());
        let mut log = Vec::new();
        let mut t = 0u64;
        while t < 2_000 {
            e.step(&mut b, t, &mut log);
            t += 150;
        }
        assert!(e.busy(), "should still be waiting for lazy AX tree at 2s");
        assert!(b.discover_calls < SWITCH_SCANS, "backoff must not exhaust all scans in 300ms");
        b.composer_visible = true;
        run(&mut e, &mut b, t);
        assert_eq!(e.statuses()[APP], ChatFocusStatus::Restored);
        assert_eq!(b.focused, 2);
    }

    #[test]
    fn composer_signature_cascade_survives_electron_dom_drift_and_never_guesses() {
        let learned_chain = vec![
            "AXTextField|Edit|composer-box".to_string(),
            "AXGroup|Pane|footer".to_string(),
            "AXGroup|Pane|chat-pane".to_string(),
            "AXGroup|Pane|root".to_string(),
            "AXWindow|Chrome_WidgetWin_1|".to_string(),
        ];
        let sig = build_composer_signature(&learned_chain, "AXTextField|Edit|composer-box|textbox", "composer-box");
        assert!(sig.starts_with(COMPOSER_SIG_PREFIX));
        assert!(sig.len() <= 128, "must satisfy validate_chat_focus_config limit: {}", sig.len());

        // Tier 2: semantic AutomationId survives complete ancestor rewrite even alongside a search box.
        let search = composer_candidate_from_chain(
            &["AXTextField|Edit|search".into(), "AXWindow|Chrome_WidgetWin_1|".into()],
            "AXTextField|Edit|search|searchbox",
            "search",
            "AXTextField".into(),
            true,
            false,
        );
        let drifted_composer = composer_candidate_from_chain(
            &[
                "AXTextField|Edit|composer-box".into(),
                "AXTextArea|Document|web-root".into(),
                "AXWindow|Chrome_WidgetWin_1|".into(),
            ],
            "AXTextField|Edit|composer-box|textbox",
            "composer-box",
            "AXTextField".into(),
            true,
            false,
        );
        assert_eq!(select_composer(&sig, "AXTextField", &[search.clone(), drifted_composer]), Ok(1));

        // Tier 3: local 3-level tail survives outer Pane -> Document shift when no AutomationId exists.
        let anon_chain = vec![
            "AXTextArea|RichEdit|".to_string(),
            "AXGroup|ComposerWrap|".to_string(),
            "AXGroup|Footer|".to_string(),
            "AXGroup|Pane|".to_string(),
            "AXWindow|Chrome_WidgetWin_1|".to_string(),
        ];
        let anon_sig = build_composer_signature(&anon_chain, "AXTextArea|RichEdit||textbox", "");
        let outer_shifted = composer_candidate_from_chain(
            &[
                "AXTextArea|RichEdit|".into(),
                "AXGroup|ComposerWrap|".into(),
                "AXGroup|Footer|".into(),
                "AXTextArea|Document|".into(),
                "AXWindow|Chrome_WidgetWin_1|".into(),
            ],
            "AXTextArea|RichEdit||textbox",
            "",
            "AXTextArea".into(),
            true,
            false,
        );
        assert_eq!(select_composer(&anon_sig, "AXTextArea", &[search.clone(), outer_shifted]), Ok(1));

        // Legacy `struct:<64hex>`: rescues a drifted Electron app when the learned role is unique,
        // but refuses to guess when two visible inputs share the same role.
        let legacy_sig = format!("{COMPOSER_SIG_PREFIX}{}", sha256_hex(b"old-chain"));
        let only_textarea = composer_candidate_from_chain(
            &["AXTextArea|Document|".into(), "AXWindow|Chrome_WidgetWin_1|".into()],
            "AXTextArea|Document||textbox",
            "",
            "AXTextArea".into(),
            true,
            false,
        );
        assert_eq!(
            select_composer(&legacy_sig, "AXTextArea", &[search.clone(), only_textarea.clone()]),
            Ok(1)
        );
        assert!(
            select_composer(&legacy_sig, "AXTextArea", &[only_textarea.clone(), only_textarea]).is_err(),
            "must refuse to guess among multiple ambiguous visible edit fields"
        );
    }
}
