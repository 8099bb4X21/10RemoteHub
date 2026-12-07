//! Central desktop runtime orchestrator connecting `InputSource` -> Gestures/Holds/Overlays/Voice -> `PlatformBackend`.

use crate::overlays::{HudSnapshot, OverlayEffect, OverlayManager};
use crate::platform::{ChatFocusConfig, LearnTarget, PlatformBackend, WindowOp};
use crate::voice_session::{VoiceEvent, VoiceSession};
use remotehub_core::diagnostics::{CollectorStage, DiagnosticEvent, DiagnosticRing};
use remotehub_core::gestures::{
    DEFAULT_HOLD_TIMEOUT_MS, GestureEvent, HoldTracker, KeyGesture, REPEAT_INITIAL_DELAY_MS,
};
use remotehub_core::model::{
    Action, AppLayer, HoldMode, MacroStep, MicSource, MouseAction, MouseMoveSpec, Profile,
    RawKeyPacket, Remote, RemoteLibrary, effective_button,
};
use remotehub_core::nine_key::PinyinDictionary;
use remotehub_core::protocols::VoiceProtocolId;
use remotehub_core::source::{ChannelHealth, HealthCode, SourceEvent, SourceStatus, TransportKind};
use remotehub_core::trace::TraceLevel;
use remotehub_core::trace_log;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

fn learned_key_default_down() -> bool {
    true
}

/// Privacy-safe one-line description of an action for the debug trace.
///
/// Text keeps only its shape (`len=.. lines=..`), never the content; file paths and application
/// locators are not repeated, because the exported trace leaves the machine.
fn action_trace_detail(action: &Action) -> String {
    match action {
        Action::Shortcut { keys } => format!("shortcut:{}", keys.join("+")),
        Action::Common { target } => format!("common:{target}"),
        Action::Hold { keys, target } => format!("hold:{target:?}:{}", keys.join("+")),
        Action::Text { text, .. } => {
            format!("text:{}", remotehub_core::trace::text_shape(text))
        }
        Action::Macro { steps, .. } => format!("macro:steps={}", steps.len()),
        Action::Grid { cells, .. } => format!("grid:cells={}", cells.len()),
        other => other.kind_str().to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum UiNotification {
    Toast {
        message: String,
        is_error: bool,
    },
    HudChanged(HudSnapshot),
    StatusChanged(SourceStatus),
    LearnedKey {
        trigger: String,
        /// Press (`true`) or release (`false`). Releases let the add dialog's 「试按一次」
        /// tell a complete press/release pair from down-only or missing-release keys.
        #[serde(default = "learned_key_default_down")]
        down: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        raw_packet: Option<RawKeyPacket>,
    },
    KeyPressed {
        button_id: String,
        button_name: String,
        down: bool,
        configured: bool,
        layer_name: Option<String>,
    },
    LibraryChanged,
    /// A remote on the computer's own Bluetooth sent keys the OS dropped (seen below its HID
    /// stack): the add dialog offers the 补键组件 or the dongle.
    KeysDropped {
        vendor: u16,
        product: u16,
    },
    VoiceActive {
        active: bool,
    },
    VoiceLevel {
        level: u8,
    },
    /// Battery level of a saved remote (`None` once its link is gone).
    Battery {
        remote_id: String,
        percent: Option<u8>,
    },
}

/// At or below this a remote's battery counts as low: one reminder per connection.
pub const LOW_BATTERY_PERCENT: u8 = 20;

const REPEAT_INTERVAL_MS: u64 = 80;
/// How long a receiver-opened USB voice stream waits for the voice key's HID press.
const UNCLAIMED_USB_STREAM_MS: u64 = 1_500;

/// Immediate micro-step (px) on each direction key press in Mouse Move Mode.
const MOUSE_MOVE_TAP_PX: i32 = 8;
/// Grace delay (ms) after key-down before continuous accelerated movement starts.
const MOUSE_MOVE_HOLD_DELAY_MS: u64 = 120;
/// Duration (ms) over which continuous movement ramps from min to max speed.
const MOUSE_MOVE_RAMP_MS: f64 = 1_100.0;
/// Initial continuous speed (px/s) right after the hold grace delay.
const MOUSE_MOVE_MIN_SPEED: f64 = 180.0;
/// Peak continuous speed (px/s) at full acceleration.
const MOUSE_MOVE_MAX_SPEED: f64 = 1_400.0;
/// Safety ceiling (ms) in case a remote key-up packet is dropped while moving.
const MOUSE_MOVE_MAX_HOLD_MS: u64 = 30_000;

#[derive(Debug, Clone)]
struct MouseMoveState {
    opener_id: String,
    opener_closes_on_tap: bool,
    up_id: String,
    down_id: String,
    left_id: String,
    right_id: String,
    ok_id: String,
    back_id: Option<String>,
    opener_label: String,
    ok_label: String,
    back_label: String,
    dir_up: bool,
    dir_down: bool,
    dir_left: bool,
    dir_right: bool,
    left_held: bool,
    move_started_ms: u64,
    last_step_ms: u64,
    rem_x: f64,
    rem_y: f64,
}

impl MouseMoveState {
    fn any_direction_held(&self) -> bool {
        self.dir_up || self.dir_down || self.dir_left || self.dir_right
    }

    fn active_dir_label(&self) -> String {
        let mut parts = Vec::with_capacity(2);
        if self.dir_up && !self.dir_down {
            parts.push("up");
        } else if self.dir_down && !self.dir_up {
            parts.push("down");
        }
        if self.dir_left && !self.dir_right {
            parts.push("left");
        } else if self.dir_right && !self.dir_left {
            parts.push("right");
        }
        parts.join("_")
    }

    fn to_hud_snapshot(&self) -> HudSnapshot {
        HudSnapshot::MouseMove {
            active_dir: self.active_dir_label(),
            left_held: self.left_held,
            opener_label: self.opener_label.clone(),
            ok_label: self.ok_label.clone(),
            back_label: self.back_label.clone(),
        }
    }
}

const KNOWN_CHAT_APPS: &[&str] = &[
    "com.tencent.xinwechat",
    "com.electron.lark",
    "com.alibaba.dingtalkmac",
    "com.tencent.qq",
    "com.tinyspeck.slackmacgap",
    "com.hnc.discord",
    "ru.keepcoder.telegram",
    "com.apple.mobilesms",
    "exe:wechat.exe",
    "exe:weixin.exe",
    "exe:feishu.exe",
    "exe:lark.exe",
    "exe:dingtalk.exe",
    "exe:qq.exe",
    "exe:tim.exe",
    "exe:slack.exe",
    "exe:discord.exe",
    "exe:telegram.exe",
    "exe:wxwork.exe",
];

pub fn is_known_chat_app(app_id: &str) -> bool {
    let low = app_id.trim().to_ascii_lowercase();
    KNOWN_CHAT_APPS.iter().any(|&c| c == low)
}

#[derive(Debug, Clone)]
struct RepeatState {
    owner_id: String,
    action: Action,
    next_fire_ms: u64,
    expires_at_ms: u64,
}

#[derive(Debug, Clone)]
struct PendingMacro {
    owner_id: String,
    remaining: VecDeque<MacroStep>,
    next_step_at_ms: u64,
}

/// Default auto-repeatable single actions when no double/long gesture is assigned
/// (directional keys, page up/down, scroll, volume, backspace/delete).
pub fn is_repeatable_action(action: &Action) -> bool {
    match action {
        Action::Common { target } => matches!(
            target.as_str(),
            "scroll_up" | "scroll_down" | "page_up" | "page_down" | "volume_up" | "volume_down"
        ),
        Action::Shortcut { keys } => {
            let main: Vec<&str> = keys
                .iter()
                .map(String::as_str)
                .filter(|k| !remotehub_core::model::MODIFIERS.contains(k))
                .collect();
            main.len() == 1
                && matches!(
                    main[0],
                    "up" | "down" | "left" | "right" | "pageup" | "pagedown" | "backspace" | "delete"
                )
        }
        _ => false,
    }
}

/// Common operations that stay harmless when fired over and over: they step through something
/// (scroll, pages, volume, tracks, tabs, windows, desktops) or undo. Locking the screen,
/// screenshots, launching tools, toggles and switchers are left out. Mirrors
/// `REPEATABLE_COMMON` in the desktop app's `presentation.ts`.
pub const REPEATABLE_COMMON: [&str; 17] = [
    "scroll_up",
    "scroll_down",
    "page_up",
    "page_down",
    "volume_up",
    "volume_down",
    "previous_track",
    "next_track",
    "next_tab",
    "previous_tab",
    "next_window",
    "previous_window",
    "space_left",
    "space_right",
    "win_desktop_left",
    "win_desktop_right",
    "undo",
];

/// Actions eligible for explicit user-configured `Action::RepeatSingle` on long-press.
/// Excludes stateful overlays, modifier holds, mouse buttons, macros, window/app quits and
/// common operations outside [`REPEATABLE_COMMON`].
pub fn can_repeat_single_action(action: &Action) -> bool {
    match action {
        Action::Shortcut { .. }
        | Action::Text { .. }
        | Action::UiElement { .. }
        | Action::AppMenu { .. }
        | Action::MacShortcut { .. } => true,
        Action::Common { target } => REPEATABLE_COMMON.contains(&target.as_str()),
        _ => false,
    }
}

pub struct RuntimeEngine {
    pub config_dir: PathBuf,
    pub library: RemoteLibrary,
    /// Dedicated chat-input auto-focus whitelist & per-app manual locator preferences (`chat-focus.json`).
    pub chat_focus: ChatFocusConfig,
    /// Non-empty when an existing `chat-focus.json` failed to read or parse on startup.
    /// Prevents edits from overwriting the user's unreadable file before explicit recovery!
    pub chat_focus_load_error: Option<String>,
    /// Non-empty when an existing `remotes.json` failed to read/parse/validate on startup.
    /// Prevents any subsequent save from silently overwriting the user's real file!
    pub load_error: Option<String>,
    pub status: SourceStatus,
    pub diagnostics: DiagnosticRing,
    pub foreground_app: Option<String>,
    pub learn_mode: bool,
    learn_target: Option<LearnTarget>,
    pub paused: bool,
    source_statuses: HashMap<String, SourceStatus>,
    gestures: HashMap<String, KeyGesture>,
    mod_holds: HoldTracker<Vec<String>>,
    /// Tracks owners currently holding a non-latched `HoldMode::Hold` modifier so physical key-up
    /// ALWAYS releases them even across app-layer switches or open HUD overlays (without releasing `Latch`).
    mod_hold_release_on_up: BTreeSet<String>,
    mouse_holds: HoldTracker<MouseAction>,
    active_repeat: Option<RepeatState>,
    pending_macro: Option<PendingMacro>,
    voice: VoiceSession,
    voice_generation: u64,
    pending_collector_voice_stop: bool,
    active_voice_trigger: Option<String>,
    /// A USB `0416:0602` stream the receiver opened on its own before the voice key's HID press
    /// reached us: `(deadline_ms, source)`. Claimed by that press within the window, closed after.
    unclaimed_usb_stream: Option<(u64, Option<String>)>,
    disk_fingerprint: Option<String>,
    chat_focus_disk_fingerprint: Option<String>,
    voice_frames_sent: u32,
    voice_last_pcm_ms: Option<u64>,
    voice_gaps: u32,
    voice_decode_drops: u32,
    voice_output_drops: u32,
    overlays: OverlayManager,
    mouse_move: Option<MouseMoveState>,
    app_switcher_holding_mod: Option<Vec<String>>,
    app_switcher_seen_open: bool,
    suppressed_devices: BTreeSet<(u16, u16)>,
    /// Battery per source: (remote id, percent).
    batteries: HashMap<String, (String, u8)>,
    /// Remotes already reminded of a low battery during this connection.
    battery_low_warned: BTreeSet<String>,
}

fn parse_chat_focus_result(raw_opt: Option<String>, read_err: Option<String>) -> (ChatFocusConfig, Option<String>) {
    if let Some(err) = read_err {
        return (
            ChatFocusConfig {
                enabled: false,
                voice_auto_focus: false,
                apps: BTreeMap::new(),
            },
            Some(format!(
                "无法读取 chat-focus.json（已保护原文件未被覆盖）：{err}"
            )),
        );
    }
    match raw_opt {
        Some(raw) => match crate::platform::parse_persisted_chat_focus_json(&raw) {
            Ok(cfg) => (cfg, None),
            Err(err) => (
                ChatFocusConfig {
                    enabled: false,
                    voice_auto_focus: false,
                    apps: BTreeMap::new(),
                },
                Some(format!(
                    "读取 chat-focus.json 失败（已保护原文件未被覆盖）：{err}"
                )),
            ),
        },
        None => (ChatFocusConfig::default(), None),
    }
}

fn load_chat_focus_from_dir(
    config_dir: &std::path::Path,
) -> (ChatFocusConfig, Option<String>, Option<String>) {
    match remotehub_core::model::load_chat_focus_raw_with_fingerprint(config_dir) {
        Ok((raw_opt, fp)) => {
            let (cfg, err) = parse_chat_focus_result(raw_opt, None);
            (cfg, err, Some(fp))
        }
        Err(err) => {
            let (cfg, err) = parse_chat_focus_result(None, Some(err.to_string()));
            (cfg, err, None)
        }
    }
}

impl RuntimeEngine {
    pub fn new(config_dir: PathBuf, dict: Option<Arc<PinyinDictionary>>) -> Self {
        let ((lib_res, cf_res), disk_fingerprint, chat_focus_disk_fingerprint) =
            remotehub_core::model::load_library_and_chat_focus_with_fingerprints(&config_dir);
        let (library, load_error) = match lib_res {
            Ok((lib, _)) => (lib, None),
            Err(err) => (
                RemoteLibrary::default(),
                Some(format!(
                    "读取现有配置文件失败（已保护原文件未被覆盖）：{err}"
                )),
            ),
        };
        let (chat_focus, chat_focus_load_error) = match cf_res {
            Ok(raw_opt) => parse_chat_focus_result(raw_opt, None),
            Err(err) => parse_chat_focus_result(None, Some(err.to_string())),
        };
        Self {
            config_dir,
            library,
            chat_focus,
            chat_focus_load_error,
            load_error,
            status: SourceStatus {
                source_id: "waiting".to_string(),
                transport: TransportKind::OsHid,
                keys: ChannelHealth::Unavailable {
                    code: HealthCode::WaitingForDevice,
                    hint: "等待遥控器接入，请插入接收器或连接蓝牙后点「重新检测」。".to_string(),
                },
                voice: ChannelHealth::NotApplicable,
                exclusive_keys: false,
            },
            diagnostics: DiagnosticRing::new(128),
            foreground_app: None,
            learn_mode: false,
            learn_target: None,
            paused: false,
            source_statuses: HashMap::new(),
            gestures: HashMap::new(),
            mod_holds: HoldTracker::new(),
            mod_hold_release_on_up: BTreeSet::new(),
            mouse_holds: HoldTracker::new(),
            active_repeat: None,
            pending_macro: None,
            voice: VoiceSession::new(),
            voice_generation: 0,
            pending_collector_voice_stop: false,
            active_voice_trigger: None,
            unclaimed_usb_stream: None,
            disk_fingerprint,
            chat_focus_disk_fingerprint,
            voice_frames_sent: 0,
            voice_last_pcm_ms: None,
            voice_gaps: 0,
            voice_decode_drops: 0,
            voice_output_drops: 0,
            overlays: OverlayManager::new(dict),
            mouse_move: None,
            app_switcher_holding_mod: None,
            app_switcher_seen_open: false,
            suppressed_devices: BTreeSet::new(),
            batteries: HashMap::new(),
            battery_low_warned: BTreeSet::new(),
        }
    }

    pub fn voice_generation(&self) -> u64 {
        self.voice_generation
    }

    pub fn disk_fingerprint(&self) -> Option<&str> {
        self.disk_fingerprint.as_deref()
    }

    pub fn chat_focus_disk_fingerprint(&self) -> Option<&str> {
        self.chat_focus_disk_fingerprint.as_deref()
    }

    /// Returns `true` (and clears the flag) if a prior `set_library`, `apply_committed_state`,
    /// or `release_all` cancelled a pending OR active remote voice session and requires collectors
    /// to receive `set_voice_active(false)` (R5-09).
    pub fn take_pending_collector_voice_stop(&mut self) -> bool {
        let was = self.pending_collector_voice_stop;
        self.pending_collector_voice_stop = false;
        was
    }

    pub fn reload_chat_focus_from_disk(&mut self) -> Result<(), String> {
        let (cfg, err, fp) = load_chat_focus_from_dir(&self.config_dir);
        self.chat_focus_load_error = err.clone();
        match err {
            Some(e) => {
                // Keep the previous valid whitelist/settings intact instead of widening auto-focus!
                Err(e)
            }
            None => {
                self.chat_focus = cfg;
                self.chat_focus_disk_fingerprint = fp;
                Ok(())
            }
        }
    }

    /// Apply an already disk-committed library (and optional chat_focus) along with BOTH file
    /// fingerprints without mutating disk. Used after transactional backup restore & IPC reload (R8-03).
    pub fn apply_committed_state_with_fingerprints(
        &mut self,
        lib: RemoteLibrary,
        chat_focus: Option<ChatFocusConfig>,
        new_lib_fingerprint: Option<String>,
        new_cf_fingerprint: Option<String>,
        platform: &dyn PlatformBackend,
    ) -> Vec<UiNotification> {
        let mut notes = Vec::new();
        self.release_all(platform, &mut notes);
        self.library = lib;
        self.load_error = None;
        self.disk_fingerprint = new_lib_fingerprint
            .or_else(|| remotehub_core::model::remotes_file_fingerprint_unlocked(&self.config_dir).ok());
        if let Some(cf) = chat_focus {
            self.chat_focus = cf;
            self.chat_focus_load_error = None;
            self.chat_focus_disk_fingerprint = new_cf_fingerprint
                .or_else(|| remotehub_core::model::chat_focus_file_fingerprint_unlocked(&self.config_dir).ok());
        } else if new_cf_fingerprint.is_some() {
            self.chat_focus_disk_fingerprint = new_cf_fingerprint;
        }
        self.sync_suppression(platform);
        let combined = self.recompute_status();
        if self.status != combined {
            self.status = combined.clone();
            notes.push(UiNotification::StatusChanged(combined));
        }
        notes.push(UiNotification::LibraryChanged);
        notes
    }

    /// Apply an already disk-committed library (and optional chat_focus) to in-memory runtime state
    /// without mutating disk or merging prior settings. Used after transactional backup restore.
    pub fn apply_committed_state_with_fingerprint(
        &mut self,
        lib: RemoteLibrary,
        chat_focus: Option<ChatFocusConfig>,
        new_fingerprint: Option<String>,
        platform: &dyn PlatformBackend,
    ) -> Vec<UiNotification> {
        self.apply_committed_state_with_fingerprints(lib, chat_focus, new_fingerprint, None, platform)
    }

    pub fn apply_committed_state(
        &mut self,
        lib: RemoteLibrary,
        chat_focus: Option<ChatFocusConfig>,
        platform: &dyn PlatformBackend,
    ) -> Vec<UiNotification> {
        self.apply_committed_state_with_fingerprints(lib, chat_focus, None, None, platform)
    }

    pub fn save_chat_focus_config_checked(
        &mut self,
        cfg: ChatFocusConfig,
        expected_cf_revision: Option<&str>,
        platform_name: &str,
    ) -> Result<(Vec<UiNotification>, Option<String>), String> {
        if let Some(ref err) = self.chat_focus_load_error {
            return Err(format!(
                "{err}。为避免覆盖原文件，已阻止保存；请先备份或修复 chat-focus.json。"
            ));
        }
        if let (Some(want), Some(cur)) = (expected_cf_revision, self.chat_focus_disk_fingerprint.as_deref()) {
            if want != cur {
                return Err(
                    "聊天输入框配置已被其他操作或外部进程修改，请刷新后再保存以避免覆盖外部更改"
                        .to_string(),
                );
            }
        }
        crate::platform::validate_chat_focus_config(&cfg)?;
        let text = serde_json::to_string_pretty(&cfg)
            .map_err(|e| format!("序列化聊天输入框设置失败：{e}"))?;

        let mut notes = Vec::new();
        let needs_lib_sync = self.load_error.is_none()
            && self
                .library
                .active_remote()
                .is_some_and(|r| r.voice.auto_focus != cfg.voice_auto_focus);

        let expected_cf = expected_cf_revision.or(self.chat_focus_disk_fingerprint.as_deref());
        if needs_lib_sync {
            let mut next_lib = self.library.clone();
            if let Some(remote) = next_lib.active_remote_mut() {
                remote.voice.auto_focus = cfg.voice_auto_focus;
            }
            // Enforce optimistic concurrency check on BOTH `remotes.json` AND `chat-focus.json` (R7-01, R8-03)!
            let (new_lib_fp, new_cf_fp) =
                remotehub_core::model::commit_library_and_chat_focus_checked(
                    &self.config_dir,
                    &next_lib,
                    Some(platform_name),
                    Some(&text),
                    self.disk_fingerprint.as_deref(),
                    expected_cf,
                )
                .map_err(|e| format!("保存聊天输入框设置失败：{e}"))?;
            self.library = next_lib;
            self.disk_fingerprint = Some(new_lib_fp);
            self.chat_focus_disk_fingerprint = new_cf_fp;
            self.chat_focus = cfg;
            notes.push(UiNotification::LibraryChanged);
        } else {
            // Also verify `remotes.json` fingerprint on chat-only saves (when remotes.json is valid)
            // so an external CLI change to `voice.auto_focus` never leaves both files out of sync (R9-02)!
            let expected_lib = if self.load_error.is_none() {
                self.disk_fingerprint.as_deref()
            } else {
                None
            };
            let new_cf_fp = remotehub_core::model::commit_chat_focus_only_checked(
                &self.config_dir,
                &text,
                expected_cf,
                expected_lib,
            )
            .map_err(|e| format!("保存聊天输入框设置失败：{e}"))?;
            self.chat_focus_disk_fingerprint = Some(new_cf_fp);
            self.chat_focus = cfg;
        }
        Ok((notes, self.chat_focus_disk_fingerprint.clone()))
    }

    pub fn save_chat_focus_config(
        &mut self,
        cfg: ChatFocusConfig,
        platform_name: &str,
    ) -> Result<Vec<UiNotification>, String> {
        Ok(self.save_chat_focus_config_checked(cfg, None, platform_name)?.0)
    }

    /// Back up an unreadable `remotes.json` into `backups/remotes-corrupt-<ts>.json` and clear
    /// the write-protection lock so the user can consciously recover or import a backup.
    pub fn backup_and_clear_load_error(&mut self) -> Result<Option<PathBuf>, String> {
        let primary = self.config_dir.join("remotes.json");
        let mut backed_up = None;
        if primary.exists() {
            let backups = self.config_dir.join("backups");
            std::fs::create_dir_all(&backups).map_err(|e| format!("无法创建备份目录：{e}"))?;
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let dst = backups.join(format!("remotes-corrupt-{ts}.json"));
            std::fs::copy(&primary, &dst).map_err(|e| format!("备份原配置失败：{e}"))?;
            backed_up = Some(dst);
        }
        self.load_error = None;
        self.disk_fingerprint =
            remotehub_core::model::remotes_file_fingerprint_unlocked(&self.config_dir).ok();
        Ok(backed_up)
    }

    fn active_ble_address(&self) -> Option<String> {
        let remote = self.library.active_remote()?;
        for conn in &remote.connections {
            if conn.transport == remotehub_core::model::ConnectionTransport::Bluetooth {
                for unit in &conn.units {
                    let u = unit.trim();
                    if u.len() == 17 && u.chars().filter(|&c| c == ':').count() == 5 {
                        return Some(u.to_ascii_uppercase());
                    }
                }
            }
        }
        None
    }

    fn active_remote_uses_0416(&self) -> bool {
        self.library.active_remote().is_some_and(|remote| {
            remote.voice_protocol == Some(VoiceProtocolId::Usb04160602)
                || remote
                    .connections
                    .iter()
                    .any(remotehub_core::model::Connection::is_bundled_receiver)
        })
    }

    fn active_remote_uses_ble(&self) -> bool {
        self.library.active_remote().is_some_and(|remote| {
            matches!(
                remote.voice_protocol,
                Some(VoiceProtocolId::Fiber0d | VoiceProtocolId::AtvVoice | VoiceProtocolId::HidMsbc)
            ) || remote
                .connections
                .iter()
                .any(|c| c.transport == remotehub_core::model::ConnectionTransport::Bluetooth)
        })
    }

    fn source_relevant_to_active_remote(&self, st: &SourceStatus) -> bool {
        let Some(_remote) = self.library.active_remote() else {
            return true;
        };
        let uses_0416 = self.active_remote_uses_0416();
        let uses_ble_direct = self.active_remote_uses_ble();
        match st.transport {
            TransportKind::UsbDirect => uses_0416,
            TransportKind::BleDirect => {
                if !uses_ble_direct {
                    return false;
                }
                if let (Some(want), Some(peer)) =
                    (self.active_ble_address(), st.source_id.strip_prefix("ble:"))
                {
                    if peer != "dongle" && !peer.eq_ignore_ascii_case(&want) {
                        return false;
                    }
                }
                true
            }
            TransportKind::OsHid => true,
            _ => true,
        }
    }

    fn expected_voice_source_id(&self) -> Option<&'static str> {
        let remote = self.library.active_remote()?;
        match remote.voice_protocol {
            Some(VoiceProtocolId::Usb04160602) => Some("usb:0416:0602"),
            Some(VoiceProtocolId::Fiber0d | VoiceProtocolId::AtvVoice | VoiceProtocolId::HidMsbc) => Some("ble:dongle"),
            None => None,
        }
    }

    fn source_matches_voice(&self, source_id: Option<&str>) -> bool {
        let Some(sid) = source_id else {
            return true;
        };
        let Some(expected) = self.expected_voice_source_id() else {
            return false;
        };
        if expected == "usb:0416:0602" {
            return sid == "usb:0416:0602";
        }
        if expected == "ble:dongle" {
            if sid == "ble:dongle" {
                return true;
            }
            if let Some(peer) = sid.strip_prefix("ble:") {
                if let Some(want) = self.active_ble_address() {
                    return peer.eq_ignore_ascii_case(&want);
                }
                return true;
            }
        }
        false
    }

    fn source_matches_key(&self, source_id: Option<&str>) -> bool {
        let Some(sid) = source_id else {
            return true;
        };
        if self.library.active_remote().is_none() {
            return true;
        }
        if sid == "usb:0416:0602" {
            return self.active_remote_uses_0416();
        }
        if sid == "ble:dongle" || sid.starts_with("ble:") {
            if !self.active_remote_uses_ble() {
                return false;
            }
            if let (Some(want), Some(peer)) =
                (self.active_ble_address(), sid.strip_prefix("ble:"))
            {
                if peer != "dongle" && !peer.eq_ignore_ascii_case(&want) {
                    return false;
                }
            }
            return true;
        }
        true
    }

    fn voice_hardware_channel_ready(
        &self,
        remote: &Remote,
        platform: &dyn PlatformBackend,
    ) -> bool {
        if self.status.voice_ready() {
            return true;
        }
        let explicit_dev = remote.voice.output_device.trim();
        !explicit_dev.is_empty()
            && matches!(
                self.status.voice,
                ChannelHealth::Unavailable {
                    code: HealthCode::VirtualMicMissing,
                    ..
                }
            )
            && platform.is_audio_device_ready(Some(explicit_dev)).is_ok()
    }

    fn recompute_status(&mut self) -> SourceStatus {
        let pool: Vec<&SourceStatus> = self
            .source_statuses
            .values()
            .filter(|st| self.source_relevant_to_active_remote(st))
            .collect();

        // V0.3.2 parity (`test_issue_fixes_032.py:97`): if 0416:0602's exclusive key interface
        // (MI_04) is taken over / inactive and unclaimed, NEVER let shared OS HID / Raw Input
        // mask it with a fake green `keys=Ready`! Preserve the truthful MI_04 unavailable state
        // while keeping voice health decoupled.
        let mi04_unclaimed = self.active_remote_uses_0416()
            && pool.iter().any(|st| {
                st.source_id == "usb:0416:0602"
                    && matches!(
                        st.keys,
                        ChannelHealth::Unavailable {
                            code: HealthCode::DriverInterfaceInactive,
                            ..
                        }
                    )
            });

        let mut best_keys: Option<&SourceStatus> = None;
        let mut best_voice: Option<&SourceStatus> = None;
        for &st in &pool {
            if st.voice_ready() {
                best_voice = Some(st);
            }
            if mi04_unclaimed && st.transport == TransportKind::OsHid {
                continue;
            }
            if st.keys_ready() {
                let replace = match best_keys {
                    None => true,
                    Some(prev) => {
                        (st.exclusive_keys && !prev.exclusive_keys)
                            || (st.voice_ready() && !prev.voice_ready())
                    }
                };
                if replace {
                    best_keys = Some(st);
                }
            }
        }
        if mi04_unclaimed && best_keys.is_none() {
            if let Some(&usb_st) = pool.iter().find(|st| st.source_id == "usb:0416:0602") {
                let mut merged = usb_st.clone();
                if let ChannelHealth::Unavailable { ref mut hint, .. } = merged.keys {
                    let has_shared_hid = pool
                        .iter()
                        .any(|st| st.transport == TransportKind::OsHid && st.keys_ready());
                    if has_shared_hid && !hint.contains("部分按键") {
                        *hint = format!("仅部分按键可用，完整按键独占接口（MI_04）尚未就绪：{hint}");
                    }
                }
                if !merged.voice_ready() {
                    if let Some(v) = best_voice {
                        merged.voice = v.voice.clone();
                    }
                }
                return merged;
            }
        }
        if let Some(k) = best_keys {
            let mut merged = k.clone();
            if !merged.voice_ready() {
                if let Some(v) = best_voice {
                    merged.voice = v.voice.clone();
                }
            }
            return merged;
        }
        if let Some(v) = best_voice {
            return v.clone();
        }
        if let Some(&err) = pool.iter().find(|s| {
            !matches!(
                s.keys,
                ChannelHealth::Unavailable {
                    code: HealthCode::WaitingForDevice,
                    ..
                }
            )
        }) {
            return err.clone();
        }
        pool.into_iter()
            .next()
            .cloned()
            .unwrap_or_else(|| SourceStatus {
                source_id: "waiting".to_string(),
                transport: TransportKind::OsHid,
                keys: ChannelHealth::Unavailable {
                    code: HealthCode::WaitingForDevice,
                    hint: "等待遥控器接入，请插入接收器或连接蓝牙后点「重新检测」。".to_string(),
                },
                voice: ChannelHealth::NotApplicable,
                exclusive_keys: false,
            })
    }

    pub fn set_dictionary(&mut self, dict: Arc<PinyinDictionary>) {
        self.overlays.set_dictionary(dict);
    }

    pub fn hud_snapshot(&self) -> HudSnapshot {
        let ov = self.overlays.snapshot();
        if !matches!(ov, HudSnapshot::Hidden) {
            return ov;
        }
        if let Some(mm) = &self.mouse_move {
            return mm.to_hud_snapshot();
        }
        HudSnapshot::Hidden
    }

    /// True while continuous cursor movement is active and needs ~60 Hz ticks.
    pub fn needs_fast_tick(&self) -> bool {
        !self.paused
            && !self.learn_mode
            && self
                .mouse_move
                .as_ref()
                .is_some_and(MouseMoveState::any_direction_held)
    }

    fn exit_mouse_move(
        &mut self,
        platform: &dyn PlatformBackend,
        notes: &mut Vec<UiNotification>,
    ) {
        if let Some(mm) = self.mouse_move.take() {
            if mm.left_held {
                let _ = platform.mouse_button(MouseAction::Left, false);
            }
            notes.push(UiNotification::HudChanged(self.hud_snapshot()));
        }
    }

    pub fn set_paused(
        &mut self,
        paused: bool,
        platform: &dyn PlatformBackend,
    ) -> (Option<bool>, Vec<UiNotification>) {
        let mut notes = Vec::new();
        let had_remote_voice = self.voice.owner()
            == Some(crate::voice_session::VoiceOwner::RemoteMic)
            || self.voice.has_pending_remote_start();
        self.paused = paused;
        if paused {
            self.release_all(platform, &mut notes);
        }
        (
            (paused && had_remote_voice).then_some(false),
            notes,
        )
    }

    pub fn force_stop_voice(
        &mut self,
        platform: &dyn PlatformBackend,
    ) -> (Option<bool>, Vec<UiNotification>) {
        let mut notes = Vec::new();
        let had_remote = self.voice.owner() == Some(crate::voice_session::VoiceOwner::RemoteMic)
            || self.voice.has_pending_remote_start();
        let vevs = self.voice.cancel(platform);
        self.active_voice_trigger = None;
        if had_remote {
            self.voice_generation = self.voice_generation.wrapping_add(1);
        }
        self.translate_voice_events(vevs, 0, &mut notes);
        (had_remote.then_some(false), notes)
    }

    pub fn click_grid_cell(
        &mut self,
        index: usize,
        now_ms: u64,
        platform: &dyn PlatformBackend,
    ) -> Vec<UiNotification> {
        let mut notes = Vec::new();
        if let Some(action) = self.overlays.click_grid_cell(index) {
            notes.push(UiNotification::HudChanged(self.hud_snapshot()));
            let _ = self.execute_action_inner("grid-click", &action, now_ms, platform, &mut notes);
        }
        notes
    }

    pub fn cycle_profile_now(
        &mut self,
        now_ms: u64,
        platform: &dyn PlatformBackend,
    ) -> Vec<UiNotification> {
        let mut notes = Vec::new();
        if let Err(err) = self.cycle_profile(now_ms, platform, &mut notes) {
            notes.push(UiNotification::Toast {
                message: err,
                is_error: true,
            });
        }
        notes
    }

    /// Whether the floating voice-status HUD pill should appear while voice input is active.
    pub fn show_voice_hud_enabled(&self) -> bool {
        self.library
            .settings
            .get("show_voice_hud")
            .and_then(|v| v.as_bool())
            .unwrap_or(true)
    }

    pub fn set_voice_hud_enabled(
        &mut self,
        enabled: bool,
        platform_name: &str,
    ) -> Result<Vec<UiNotification>, String> {
        if let Some(ref err) = self.load_error {
            return Err(format!(
                "{err}。为避免覆盖损坏的原配置，已阻止写入界面设置；请先备份或修复原 remotes.json。"
            ));
        }
        let prev = self
            .library
            .settings
            .insert("show_voice_hud".to_string(), serde_json::Value::Bool(enabled));
        if let Err(err) = self.save_library_guarded(platform_name) {
            match prev {
                Some(old) => {
                    self.library
                        .settings
                        .insert("show_voice_hud".to_string(), old);
                }
                None => {
                    self.library.settings.remove("show_voice_hud");
                }
            }
            return Err(err);
        }
        let mut notes = vec![UiNotification::LibraryChanged];
        if !enabled && self.overlays.hide_voice_status() {
            notes.push(UiNotification::HudChanged(self.hud_snapshot()));
        } else if enabled && self.voice.is_active() {
            let is_remote = self.voice.owner() == Some(crate::voice_session::VoiceOwner::RemoteMic);
            let label = if is_remote {
                "正在收音 · 遥控器麦克风".to_string()
            } else {
                "正在语音输入 · 电脑麦克风".to_string()
            };
            if self.overlays.show_voice_status(label, is_remote) {
                notes.push(UiNotification::HudChanged(self.hud_snapshot()));
            }
        }
        Ok(notes)
    }

    /// Enter or leave key-learning mode cleanly, cancelling any in-flight gestures, repeats,
    /// held modifiers, macros, or active voice sessions so entering learn mode can never fire a stale action.
    /// Returns `(voice_stop_cmd, notifications)` so callers can stop hardware voice streams and emit HUD/UI updates.
    pub fn set_learn_mode(
        &mut self,
        enabled: bool,
        platform: &dyn PlatformBackend,
    ) -> (Option<bool>, Vec<UiNotification>) {
        self.set_learn_mode_for(enabled, None, platform)
    }

    /// Enter or leave key-learning mode with an optional explicit enrollment target (e.g. when adding
    /// a second USB or BLE remote in the wizard while another remote is currently active).
    pub fn set_learn_mode_for(
        &mut self,
        enabled: bool,
        target: Option<LearnTarget>,
        platform: &dyn PlatformBackend,
    ) -> (Option<bool>, Vec<UiNotification>) {
        let mut notes = Vec::new();
        let had_remote_voice = self.voice.owner()
            == Some(crate::voice_session::VoiceOwner::RemoteMic)
            || self.voice.has_pending_remote_start();
        self.learn_mode = enabled;
        self.learn_target = if enabled { target } else { None };
        if enabled {
            self.release_all(platform, &mut notes);
        }
        ((enabled && had_remote_voice).then_some(false), notes)
    }

    fn source_matches_learn_target(
        &self,
        source_id: Option<&str>,
        raw_packet: Option<&RawKeyPacket>,
    ) -> bool {
        let Some(target) = self.learn_target.as_ref() else {
            return self.source_matches_key(source_id);
        };
        if let Some(want_sid) = target
            .source_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return source_id.is_some_and(|s| s.eq_ignore_ascii_case(want_sid));
        }
        let is_ble_source = source_id.is_some_and(|s| s.starts_with("ble:"))
            || raw_packet.is_some_and(|p| {
                p.transport.eq_ignore_ascii_case("ble_direct")
                    || p.transport.eq_ignore_ascii_case("mobile_ble_gatt")
                    || p.transport.eq_ignore_ascii_case("os_hid_ble")
            });
        let is_explicit_usb_source = source_id.is_some_and(|s| s.starts_with("usb:"))
            || raw_packet.is_some_and(|p| {
                p.transport.eq_ignore_ascii_case("usb_direct")
                    || p.transport.eq_ignore_ascii_case("os_hid_usb")
            });
        if let Some(want_tr) = target
            .transport
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let want_ble = want_tr.eq_ignore_ascii_case("ble")
                || want_tr.eq_ignore_ascii_case("bluetooth")
                || want_tr.eq_ignore_ascii_case("ble_direct");
            if want_ble {
                // Reject explicit USB sources; allow BLE direct or OS-paired BLE HID (or untagged generic os_hid when VID/PID matches).
                if is_explicit_usb_source || (!is_ble_source && raw_packet.is_some_and(|p| !p.transport.eq_ignore_ascii_case("os_hid"))) {
                    return false;
                }
            } else if is_ble_source {
                return false;
            }
        }
        if let Some(want_ble) = target
            .ble_address
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return match source_id.and_then(|s| s.strip_prefix("ble:")) {
                Some(peer) => peer == "dongle" || peer.eq_ignore_ascii_case(want_ble),
                None => false,
            };
        }
        if let (Some(v), Some(p)) = (target.vendor, target.product) {
            if v != 0 || p != 0 {
                if (v, p) == (0x0416, 0x0602) {
                    if is_ble_source {
                        return false;
                    }
                } else if source_id == Some("usb:0416:0602") {
                    return false;
                }
                if let Some(pkt) = raw_packet {
                    if pkt.vendor != 0 || pkt.product != 0 {
                        return (pkt.vendor, pkt.product) == (v, p);
                    }
                }
                return true;
            }
        }
        self.source_matches_key(source_id)
    }

    /// Guarded save path shared by ALL persistence entrypoints (`set_library`, update prefs, onboarding, etc.).
    /// Guarantees an unreadable/corrupt `remotes.json` can NEVER be overwritten until explicitly backed up,
    /// AND rejects writes when an external writer (such as CLI) modified `remotes.json` on disk (R6-03)!
    pub fn save_library_guarded(&mut self, platform_name: &str) -> Result<PathBuf, String> {
        if let Some(ref err) = self.load_error {
            return Err(format!(
                "{err}。为避免覆盖原文件，已阻止写入；请先备份或修复原 remotes.json。"
            ));
        }
        let new_fp = self
            .library
            .save_to_dir_if_unchanged(
                &self.config_dir,
                Some(platform_name),
                self.disk_fingerprint.as_deref(),
            )
            .map_err(|e| e.to_string())?;
        self.disk_fingerprint = Some(new_fp);
        Ok(self.config_dir.join("remotes.json"))
    }

    pub fn set_library(
        &mut self,
        lib: RemoteLibrary,
        platform: &dyn PlatformBackend,
    ) -> Result<Vec<UiNotification>, String> {
        self.set_library_checked(lib, None, platform)
    }

    /// Optimistic-concurrency library save supporting BOTH frontend snapshot revision check
    /// (`expected_revision`, catching stale payloads after IPC reload) AND on-disk fingerprint CAS (R7-01).
    /// A voice session (remote mic or PC-mic trigger) is running.
    pub fn voice_busy(&self) -> bool {
        self.voice.is_active() || self.voice.has_pending_remote_start()
    }

    /// Read-only numeric PCM level summary of the last completed remote-mic take (for diagnostics).
    pub fn last_voice_take_stats(&self) -> Option<crate::voice_session::PcmTakeSummary> {
        self.voice.last_take_stats()
    }

    pub fn voice_started_at_ms(&self) -> u64 {
        self.voice.started_at_ms()
    }

    pub fn set_library_checked(
        &mut self,
        mut lib: RemoteLibrary,
        expected_revision: Option<&str>,
        platform: &dyn PlatformBackend,
    ) -> Result<Vec<UiNotification>, String> {
        if let Some(ref err) = self.load_error {
            return Err(format!(
                "{err}。为避免覆盖原文件，已阻止直接保存；请先修复或备份恢复原 remotes.json。"
            ));
        }
        if let (Some(want), Some(cur)) = (expected_revision, self.disk_fingerprint.as_deref()) {
            if want != cur {
                return Err(
                    "界面配置版本已过期（配置已被外部更新），请刷新后再保存以避免覆盖外部更改"
                        .to_string(),
                );
            }
        }

        // Preserve live-captured raw_packets on matching triggers if a frontend edit didn't echo them back.
        let mut captured_by_key: HashMap<(String, String, String), RawKeyPacket> = HashMap::new();
        for rem in &self.library.remotes {
            for prof in &rem.profiles {
                for btn in &prof.buttons {
                    if let Some(pkt) = &btn.raw_packet {
                        if pkt.is_captured() && !btn.trigger.is_empty() {
                            captured_by_key.insert(
                                (rem.id.clone(), btn.id.clone(), btn.trigger.clone()),
                                pkt.clone(),
                            );
                        }
                    }
                }
            }
        }
        if !captured_by_key.is_empty() {
            for rem in &mut lib.remotes {
                for prof in &mut rem.profiles {
                    for btn in &mut prof.buttons {
                        if btn.trigger.is_empty() {
                            continue;
                        }
                        let already_captured =
                            btn.raw_packet.as_ref().is_some_and(RawKeyPacket::is_captured);
                        if !already_captured {
                            if let Some(saved) = captured_by_key.get(&(
                                rem.id.clone(),
                                btn.id.clone(),
                                btn.trigger.clone(),
                            )) {
                                btn.raw_packet = Some(saved.clone());
                            }
                        }
                    }
                }
            }
        }

        // Preserve persisted engine-level settings (e.g. update preferences) if not echoed back by UI saves.
        for (k, v) in &self.library.settings {
            lib.settings.entry(k.clone()).or_insert_with(|| v.clone());
        }
        for remote in &mut lib.remotes {
            remote.bind_protocol_voice_keys();
        }

        let new_fp = lib
            .save_to_dir_if_unchanged(
                &self.config_dir,
                Some(platform.platform_name()),
                self.disk_fingerprint.as_deref(),
            )
            .map_err(|e| e.to_string())?;
        self.disk_fingerprint = Some(new_fp);

        // Release any active held modifiers, mouse buttons, macros, overlays, or voice before swapping!
        // Keep `suppressed_stale_source` intact so any delayed BLE confirmation from the cancelled
        // pre-reload voice request is still suppressed instead of unexpectedly starting recording!
        let mut notes = Vec::new();
        self.release_all(platform, &mut notes);
        self.library = lib;
        self.sync_suppression(platform);
        let combined = self.recompute_status();
        if self.status != combined {
            self.status = combined.clone();
            notes.push(UiNotification::StatusChanged(combined));
        }
        notes.push(UiNotification::LibraryChanged);
        Ok(notes)
    }

    /// Drop only idle gestures on foreground app / layer switch (parity with V0.3.2
    /// `controller_profiles.py:_drop_idle_gestures`), preserving any held button so physical
    /// release cleanly stops repeats or releases held modifiers.
    fn drop_idle_gestures(&mut self) {
        self.gestures.retain(|_, g| {
            if g.is_holding() {
                true
            } else {
                let _ = g.cancel();
                false
            }
        });
    }

    pub fn update_foreground_app(&mut self, app_id: Option<String>) {
        if self.foreground_app != app_id {
            self.foreground_app = app_id;
            self.drop_idle_gestures();
        }
    }

    /// Unified chat-input auto-focus decision shared by BOTH foreground app-switch and voice start.
    ///
    /// Resolves whether chat-input focus should run right now for the live foreground app, returning:
    /// - `None`: do not focus (feature disabled, app not in explicit whitelist, or unmigrated manual locator)
    /// - `Some((authorized_app, None))`: auto-detect chat composer in `authorized_app`
    /// - `Some((authorized_app, Some(spec)))`: focus user's explicit manually picked control spec in `authorized_app`
    fn resolve_chat_focus_target(
        &mut self,
        for_voice: bool,
        remote_voice_auto_focus: bool,
        platform: &dyn PlatformBackend,
    ) -> Option<(Option<String>, Option<remotehub_core::model::UiElementSpec>)> {
        let live_fg = platform
            .foreground_app_id()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if let Some(ref f) = live_fg {
            self.foreground_app = Some(f.clone());
        }
        if for_voice {
            if !self.chat_focus.voice_auto_focus || !remote_voice_auto_focus {
                return None;
            }
        } else if !self.chat_focus.enabled {
            return None;
        }
        // When an explicit whitelist is configured, live foreground identity MUST be positively
        // confirmed (never fall back to a stale cached `self.foreground_app` when live query fails!).
        let fg = if !self.chat_focus.apps.is_empty() {
            live_fg?
        } else {
            match live_fg.or_else(|| {
                self.foreground_app
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
            }) {
                Some(f) => f,
                None => {
                    // Never invoke generic foreground focus when foreground identity is unknown
                    // (could be a blocked browser or 10RemoteHub itself, R9-04)!
                    return None;
                }
            }
        };
        // Runtime safety guard (R7-09, R8-06): NEVER focus browsers or self-app regardless of
        // whether an explicit allowlist is populated or empty!
        if crate::platform::validate_chat_focus_app_id(&fg).is_err() {
            return None;
        }
        if !self.chat_focus.apps.is_empty() {
            let (_, entry) = self
                .chat_focus
                .apps
                .iter()
                .find(|(k, e)| e.enabled && k.eq_ignore_ascii_case(&fg))?;
            if entry.mode == "manual" {
                return entry.spec.clone().map(|s| (Some(fg.clone()), Some(s)));
            }
            return Some((Some(fg), None));
        }
        if for_voice || is_known_chat_app(&fg) {
            Some((Some(fg), None))
        } else {
            None
        }
    }

    pub fn update_foreground_app_with_platform(
        &mut self,
        app_id: Option<String>,
        platform: &dyn PlatformBackend,
    ) {
        if self.foreground_app == app_id {
            return;
        }
        trace_log!(
            TraceLevel::Debug, "fg_change",
            "from" => self.foreground_app.as_deref().unwrap_or("-"),
            "to" => app_id.as_deref().unwrap_or("-")
        );
        self.foreground_app = app_id;
        self.drop_idle_gestures();
        if self.paused || self.learn_mode {
            return;
        }
        if let Some((Some(app), spec_opt)) = self.resolve_chat_focus_target(false, true, platform) {
            platform.chat_focus_on_switch(&app, spec_opt.as_ref());
        }
    }

    /// 「翻页键滚动聊天记录」 target: the front app when it is set up for chat focus with page
    /// scrolling on, with its learned history area and composer.
    fn chat_history_target(
        &self,
        platform: &dyn PlatformBackend,
    ) -> Option<(String, Option<remotehub_core::model::UiElementSpec>, Option<remotehub_core::model::UiElementSpec>)> {
        let fg = platform.foreground_app_id()?;
        let fg = fg.trim();
        let (app, entry) = self
            .chat_focus
            .apps
            .iter()
            .find(|(k, e)| e.enabled && e.page_scroll && k.eq_ignore_ascii_case(fg))?;
        let composer = (entry.mode == "manual").then(|| entry.spec.clone()).flatten();
        Some((app.clone(), entry.history_spec.clone(), composer))
    }

    pub fn sync_suppression(&mut self, platform: &dyn PlatformBackend) {
        let mut next_devices = BTreeSet::new();
        let triggers: Vec<String> = if let Some((remote, profile)) = self.active_remote_and_profile()
        {
            for conn in &remote.connections {
                next_devices.insert((conn.vendor, conn.product));
            }
            profile
                .buttons
                .iter()
                .filter(|b| b.configurable())
                .flat_map(|b| b.all_triggers().into_iter().map(str::to_string))
                .collect()
        } else {
            Vec::new()
        };

        // Clear suppression on any previously suppressed device that is no longer active!
        for &(v, p) in &self.suppressed_devices {
            if !next_devices.contains(&(v, p)) {
                let _ = platform.sync_suppressed_keys(v, p, &[]);
            }
        }
        for &(v, p) in &next_devices {
            let _ = platform.sync_suppressed_keys(v, p, &triggers);
        }
        trace_log!(
            TraceLevel::Debug, "suppress_sync",
            "devices" => next_devices.len(),
            "triggers" => triggers.len(),
            "removed" => self.suppressed_devices.len().saturating_sub(next_devices.len())
        );
        self.suppressed_devices = next_devices;
    }

    /// Process one hardware/source event and return `(voice_stream_cmd, ui_notifications)`.
    pub fn handle_source_event(
        &mut self,
        event: SourceEvent,
        now_ms: u64,
        platform: &dyn PlatformBackend,
    ) -> (Option<bool>, Vec<UiNotification>) {
        self.handle_source_event_from(None, event, now_ms, platform)
    }

    /// Source-identified variant preventing cross-talk between simultaneous USB & BLE voice receivers.
    pub fn handle_source_event_from(
        &mut self,
        source_id: Option<&str>,
        event: SourceEvent,
        now_ms: u64,
        platform: &dyn PlatformBackend,
    ) -> (Option<bool>, Vec<UiNotification>) {
        let mut notes = Vec::new();
        let mut voice_cmd = None;

        match event {
            SourceEvent::StatusChanged(st) => {
                let stage = if st.keys_ready() && st.voice_ready() {
                    CollectorStage::Ready
                } else if st.keys_ready() {
                    CollectorStage::KeysOnlyReady
                } else if matches!(
                    st.keys,
                    ChannelHealth::Unavailable {
                        code: HealthCode::WaitingForDevice,
                        ..
                    }
                ) {
                    CollectorStage::NoDevice
                } else if matches!(
                    st.keys,
                    ChannelHealth::Unavailable {
                        code: HealthCode::DriverInterfaceInactive
                            | HealthCode::DeviceBusy
                            | HealthCode::PermissionMissing,
                        ..
                    }
                ) {
                    CollectorStage::ClaimFailed
                } else {
                    CollectorStage::SessionError
                };
                // Detailed per-interface failures arrive via `SourceEvent::CollectorDiagnostic`;
                // do not synthesize a bogus `interface=4` on generic StatusChanged transitions.
                let diag_interface = if st.source_id == "usb:0416:0602"
                    && st.keys_ready()
                    && !st.voice_ready()
                {
                    Some(3)
                } else {
                    None
                };
                self.diagnostics.push(DiagnosticEvent::Collector {
                    stage,
                    interface: diag_interface,
                    errno: None,
                });
                // The system Bluetooth voice link reports keys as not applicable while connected.
                if !st.keys_ready() && !st.voice_ready() {
                    self.forget_battery(&st.source_id, &mut notes);
                }
                self.source_statuses.insert(st.source_id.clone(), st);
                let combined = self.recompute_status();
                if self.status != combined {
                    self.status = combined.clone();
                    notes.push(UiNotification::StatusChanged(combined));
                }
            }
            SourceEvent::Battery(percent) => {
                if let Some(sid) = source_id {
                    self.record_battery(sid, percent, now_ms, &mut notes);
                }
            }
            SourceEvent::CollectorDiagnostic {
                stage,
                interface,
                errno,
            } => {
                self.diagnostics.push(DiagnosticEvent::Collector {
                    stage,
                    interface,
                    errno,
                });
            }
            SourceEvent::CancelKeys(triggers) => {
                // Device-scoped removal cancellation (R5-18, R6-13): cancel pending gestures,
                // release held modifiers/mouse/repeat, AND end any voice session / push-to-talk
                // trigger key owned by the removed device WITHOUT executing mapped click actions!
                let cancel_set: BTreeSet<String> = triggers.into_iter().collect();
                let mut should_cancel_voice = self
                    .active_voice_trigger
                    .as_ref()
                    .is_some_and(|vt| cancel_set.contains(vt));
                if let Some((_, profile)) = self.active_remote_and_profile() {
                    let mut cancel_btn_ids = BTreeSet::new();
                    for b in &profile.buttons {
                        if b.all_triggers().iter().any(|t| cancel_set.contains(*t)) {
                            cancel_btn_ids.insert(b.id.clone());
                            if b.role == "voice" || matches!(b.action, Action::Voice) {
                                should_cancel_voice = true;
                            }
                        }
                    }
                    for btn_id in &cancel_btn_ids {
                        if let Some(mut g) = self.gestures.remove(btn_id) {
                            for ev in g.cancel() {
                                if let GestureEvent::Released(Action::Hold { keys, .. }) = ev {
                                    let _ = platform.send_keys(&keys, false);
                                }
                            }
                        }
                        if let Some(keys) = self.mod_holds.release(btn_id) {
                            let _ = platform.send_keys(&keys, false);
                        }
                        self.mod_hold_release_on_up.remove(btn_id);
                        if let Some(btn) = self.mouse_holds.release(btn_id) {
                            let _ = platform.mouse_button(btn, false);
                        }
                        if self
                            .active_repeat
                            .as_ref()
                            .is_some_and(|r| r.owner_id == *btn_id)
                        {
                            self.active_repeat = None;
                        }
                    }
                }
                // Also release any gesture/hold keyed directly by raw trigger string if any
                for trig in cancel_set {
                    if let Some(mut g) = self.gestures.remove(&trig) {
                        for ev in g.cancel() {
                            if let GestureEvent::Released(Action::Hold { keys, .. }) = ev {
                                let _ = platform.send_keys(&keys, false);
                            }
                        }
                    }
                }
                if should_cancel_voice
                    && (self.voice.is_active() || self.voice.has_pending_remote_start())
                {
                    let (need_collector_stop, vevs) = self.voice.cancel_with_collector_stop(platform);
                    self.active_voice_trigger = None;
                    if need_collector_stop {
                        self.pending_collector_voice_stop = true;
                        self.voice_generation = self.voice_generation.wrapping_add(1);
                        voice_cmd = Some(false);
                    }
                    self.translate_voice_events(vevs, now_ms, &mut notes);
                }
            }
            SourceEvent::Disconnected => {
                // Only release active runtime state if disconnect came from the active voice/key source or untagged.
                let ignore_inactive_source = source_id.is_some_and(|sid| {
                    self.source_statuses
                        .get(sid)
                        .is_some_and(|st| !self.source_relevant_to_active_remote(st))
                        || !self.source_matches_key(Some(sid))
                });
                self.diagnostics.push(DiagnosticEvent::Collector {
                    stage: CollectorStage::KeyReadStopped,
                    interface: None,
                    errno: None,
                });
                // Evict/downgrade any lingering Ready record for the disconnected source so stale Ready health never sticks!
                if let Some(sid) = source_id {
                    self.forget_battery(sid, &mut notes);
                    if let Some(prev) = self.source_statuses.get_mut(sid) {
                        if prev.keys_ready() || prev.voice_ready() {
                            prev.keys = ChannelHealth::Unavailable {
                                code: HealthCode::WaitingForDevice,
                                hint: "设备已断开连接，请唤醒或重新连接。".to_string(),
                            };
                            prev.voice = ChannelHealth::NotApplicable;
                            prev.exclusive_keys = false;
                        }
                    }
                    let combined = self.recompute_status();
                    if self.status != combined {
                        self.status = combined.clone();
                        notes.push(UiNotification::StatusChanged(combined));
                    }
                }
                if !ignore_inactive_source {
                    self.release_all(platform, &mut notes);
                }
            }
            SourceEvent::VoiceStart => {
                if !self.source_matches_voice(source_id) {
                    return (None, notes);
                }
                if self.paused || self.learn_mode {
                    let _ = self.voice.consume_suppressed_stale_start(source_id);
                    return (Some(false), notes);
                }
                if let Some(remote) = self.library.active_remote().cloned() {
                    let usb_receiver = remote.voice_protocol == Some(VoiceProtocolId::Usb04160602);
                    if usb_receiver
                        && remote.supports_remote_mic()
                        && remote.voice.mic_source != MicSource::Remote
                    {
                        // The receiver opens its stream on the voice key by itself; nothing will
                        // use it, so close it now instead of leaving the remote's LED on.
                        voice_cmd = Some(false);
                    }
                    if usb_receiver
                        && remote.voice.mic_source == MicSource::Remote
                        && remote.supports_remote_mic()
                        && !self.voice.is_active()
                        && !self.voice.is_awaiting_remote_start(now_ms)
                    {
                        // The receiver opened the stream before the voice key's HID press arrived
                        // (it answers the key itself): hold it for that press instead of dropping
                        // it, but never open the microphone without the press.
                        self.unclaimed_usb_stream =
                            Some((now_ms.saturating_add(UNCLAIMED_USB_STREAM_MS), source_id.map(str::to_string)));
                    } else if remote.voice.mic_source == MicSource::Remote && remote.supports_remote_mic()
                    {
                        // FIBER0D / ATV Voice send vendor voice-start directly when the physical
                        // voice key is pressed (and suppress redundant HID voice key events).
                        let hardware_key_direct = matches!(
                            remote.voice_protocol,
                            Some(VoiceProtocolId::Fiber0d | VoiceProtocolId::AtvVoice | VoiceProtocolId::HidMsbc)
                        ) && self.voice_hardware_channel_ready(&remote, platform);
                        if !self.voice.is_active() {
                            self.voice_frames_sent = 0;
                            self.voice_last_pcm_ms = None;
                            self.voice_gaps = 0;
                            self.voice_decode_drops = 0;
                            self.voice_output_drops = 0;
                        }
                        let focus_target =
                            self.resolve_chat_focus_target(true, remote.voice.auto_focus, platform);
                        let (cmd, vevs) = self.voice.on_remote_stream_start_with_admission(
                            &remote.voice,
                            now_ms,
                            hardware_key_direct,
                            source_id,
                            focus_target
                                .as_ref()
                                .map(|(a, s)| (a.as_deref(), s.as_ref())),
                            platform,
                        );
                        voice_cmd = cmd;
                        self.translate_voice_events(vevs, now_ms, &mut notes);
                    }
                }
            }
            SourceEvent::VoiceDropped(count) => {
                if !self.source_matches_voice(source_id) {
                    return (None, notes);
                }
                if self.voice.is_active() {
                    self.voice_decode_drops = self.voice_decode_drops.saturating_add(count);
                }
            }
            SourceEvent::VoicePcm16k(pcm) => {
                if !self.source_matches_voice(source_id) {
                    return (None, notes);
                }
                if self.paused || self.learn_mode {
                    return (Some(false), notes);
                }
                let was_active = self.voice.is_active();
                if was_active {
                    if let Some(prev_ms) = self.voice_last_pcm_ms {
                        // Normal 20ms PCM frames arriving > 35ms apart indicate a missed arrival slot.
                        if now_ms.saturating_sub(prev_ms) > 35 {
                            self.voice_gaps = self.voice_gaps.saturating_add(1);
                        }
                    }
                    self.voice_last_pcm_ms = Some(now_ms);
                }
                let (delivered, vevs) = self.voice.on_remote_pcm(&pcm, now_ms, platform);
                if was_active {
                    if delivered {
                        self.voice_frames_sent = self.voice_frames_sent.saturating_add(1);
                    } else if !pcm.is_empty() && self.voice.is_active() {
                        self.voice_output_drops = self.voice_output_drops.saturating_add(1);
                    }
                }
                self.translate_voice_events(vevs, now_ms, &mut notes);
            }
            SourceEvent::VoiceEnd => {
                if !self.source_matches_voice(source_id) {
                    return (None, notes);
                }
                self.unclaimed_usb_stream = None;
                let vevs = self.voice.on_remote_stream_end(now_ms, platform);
                self.translate_voice_events(vevs, now_ms, &mut notes);
            }
            SourceEvent::Key {
                trigger,
                down,
                raw_packet,
            } => {
                trace_log!(
                    TraceLevel::Info, "key_in",
                    "trigger" => &trigger,
                    "down" => down,
                    "source" => source_id.unwrap_or("-")
                );
                if self.learn_mode {
                    if self.source_matches_learn_target(source_id, raw_packet.as_ref()) {
                        notes.push(UiNotification::LearnedKey {
                            trigger,
                            down,
                            raw_packet,
                        });
                    } else {
                        trace_log!(
                            TraceLevel::Debug, "engine_skip",
                            "reason" => "learn_target_mismatch",
                            "trigger" => &trigger
                        );
                    }
                    return (None, notes);
                }
                if !self.source_matches_key(source_id) {
                    trace_log!(
                        TraceLevel::Warn, "engine_skip",
                        "reason" => "source_not_active",
                        "trigger" => &trigger,
                        "source" => source_id.unwrap_or("-")
                    );
                    return (None, notes);
                }
                if self.paused {
                    trace_log!(
                        TraceLevel::Debug, "engine_skip",
                        "reason" => "paused",
                        "trigger" => &trigger
                    );
                    // While paused, never fire new actions, but allow key-up to cleanly release any residual holds/repeats.
                    if !down {
                        self.active_repeat = None;
                    }
                    return (None, notes);
                }
                if let Some(pkt) = raw_packet.as_ref() {
                    if self.record_observed_packet(&trigger, down, pkt, platform) {
                        notes.push(UiNotification::LibraryChanged);
                    }
                }
                let exclusive_source = raw_packet
                    .as_ref()
                    .is_some_and(|pkt| pkt.transport == "usb_direct");
                if down && self.uses_app_layers() {
                    // The tick only polls the front app every ~0.4 s: a key pressed right after
                    // switching apps must already get that app's layer.
                    if let Some(fg) = platform.foreground_app_id() {
                        self.update_foreground_app_with_platform(Some(fg), platform);
                    }
                }
                voice_cmd = self.handle_key_trigger(
                    &trigger,
                    down,
                    now_ms,
                    platform,
                    &mut notes,
                    exclusive_source,
                );
            }
        }

        (voice_cmd, notes)
    }

    /// Periodic 20–50ms timer tick for gesture timeouts, hold expiration, overlays, async macros, and voice 60s limit.
    pub fn tick(
        &mut self,
        now_ms: u64,
        platform: &dyn PlatformBackend,
    ) -> (Option<bool>, Vec<UiNotification>) {
        let mut notes = Vec::new();

        // 0. Overlay timeouts (CheatSheet 6s, AppSwitcher 1.2s idle / 15s cap, HUD toast 2.6s)
        let (hud_changed, ov_effect) = self.overlays.tick(now_ms);
        if hud_changed {
            notes.push(UiNotification::HudChanged(self.hud_snapshot()));
        }
        self.handle_overlay_effect(ov_effect, now_ms, platform, &mut notes);

        // 0a. If the OS native app switcher closed externally (e.g. mouse click or OS dismiss on
        // Windows), immediately release the held Alt/Cmd modifier and hide the HUD so it never sticks.
        if self.overlays.is_app_switcher() {
            match platform.is_app_switcher_open() {
                Some(true) => self.app_switcher_seen_open = true,
                Some(false) if self.app_switcher_seen_open => {
                    self.app_switcher_seen_open = false;
                    if let Some(mod_keys) = self.app_switcher_holding_mod.take() {
                        let _ = platform.send_keys(&mod_keys, false);
                    }
                    self.overlays.close();
                    notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                }
                _ => {}
            }
        }

        // 0b. Continuous accelerated cursor motion while Mouse Move Mode holds a direction key.
        if !self.paused && !self.learn_mode {
            let mut move_delta: Option<(i32, i32)> = None;
            let mut hud_dirty = false;
            if let Some(mm) = self.mouse_move.as_mut() {
                if mm.any_direction_held() {
                    let held_ms = now_ms.saturating_sub(mm.move_started_ms);
                    if held_ms >= MOUSE_MOVE_MAX_HOLD_MS {
                        mm.dir_up = false;
                        mm.dir_down = false;
                        mm.dir_left = false;
                        mm.dir_right = false;
                        mm.rem_x = 0.0;
                        mm.rem_y = 0.0;
                        hud_dirty = true;
                    } else if held_ms < MOUSE_MOVE_HOLD_DELAY_MS {
                        mm.last_step_ms = now_ms;
                    } else {
                        let dt_ms = now_ms.saturating_sub(mm.last_step_ms).min(100);
                        if dt_ms > 0 {
                            mm.last_step_ms = now_ms;
                            let raw_x = (i32::from(mm.dir_right) - i32::from(mm.dir_left)) as f64;
                            let raw_y = (i32::from(mm.dir_down) - i32::from(mm.dir_up)) as f64;
                            let len = raw_x.hypot(raw_y);
                            if len > 0.0 {
                                let ramp = ((held_ms - MOUSE_MOVE_HOLD_DELAY_MS) as f64
                                    / MOUSE_MOVE_RAMP_MS)
                                    .clamp(0.0, 1.0);
                                let speed = MOUSE_MOVE_MIN_SPEED
                                    + (MOUSE_MOVE_MAX_SPEED - MOUSE_MOVE_MIN_SPEED) * (ramp * ramp);
                                let dist = speed * (dt_ms as f64 / 1000.0);
                                mm.rem_x += (raw_x / len) * dist;
                                mm.rem_y += (raw_y / len) * dist;
                                let dx = mm.rem_x.trunc() as i32;
                                let dy = mm.rem_y.trunc() as i32;
                                mm.rem_x -= f64::from(dx);
                                mm.rem_y -= f64::from(dy);
                                if dx != 0 || dy != 0 {
                                    move_delta = Some((dx, dy));
                                }
                            }
                        }
                    }
                }
            }
            if let Some((dx, dy)) = move_delta {
                let _ = platform.move_mouse_delta(dx, dy);
            }
            if hud_dirty {
                notes.push(UiNotification::HudChanged(self.hud_snapshot()));
            }
        }

        // 1. Gesture timers (never fire stale gestures while in learn mode or paused)
        if !self.learn_mode && !self.paused {
            let mut fired: Vec<(String, GestureEvent)> = Vec::new();
            for (btn_id, gesture) in &mut self.gestures {
                for ev in gesture.tick(now_ms) {
                    fired.push((btn_id.clone(), ev));
                }
            }
            for (btn_id, ev) in fired {
                self.dispatch_gesture_event(&btn_id, ev, now_ms, platform, &mut notes);
            }
        }

        // 2. Bounded modifier & mouse hold timeouts (60s)
        for (owner, keys) in self.mod_holds.expire_due(now_ms) {
            self.mod_hold_release_on_up.remove(&owner);
            let _ = platform.send_keys(&keys, false);
        }
        for (_, btn) in self.mouse_holds.expire_due(now_ms) {
            let _ = platform.mouse_button(btn, false);
        }

        // 2b. Repeatable held button auto-repeat (bounded by 60s safety ceiling)
        if !self.learn_mode && !self.paused {
            let expired = self
                .active_repeat
                .as_ref()
                .is_some_and(|r| now_ms >= r.expires_at_ms);
            if expired {
                self.active_repeat = None;
            }
            let due_repeat = self.active_repeat.as_mut().and_then(|r| {
                if now_ms >= r.next_fire_ms {
                    r.next_fire_ms = now_ms + REPEAT_INTERVAL_MS;
                    Some((r.owner_id.clone(), r.action.clone()))
                } else {
                    None
                }
            });
            if let Some((owner_id, action)) = due_repeat {
                self.execute_action(&owner_id, &action, now_ms, platform, &mut notes);
            }
        } else {
            self.active_repeat = None;
        }

        // 2c. Non-blocking async macro step progression (at most ONE step per tick so Back abort,
        // HID input, and HUD updates stay responsive even for zero-delay multi-step macros!)
        if !self.paused && !self.learn_mode {
            let ready_step = self.pending_macro.as_mut().and_then(|m| {
                if now_ms >= m.next_step_at_ms {
                    m.remaining.pop_front().map(|s| (m.owner_id.clone(), s))
                } else {
                    None
                }
            });
            if let Some((owner_id, step)) = ready_step {
                // v0.3.1: a failing step stops the rest of the chain (the error toast says why).
                if self
                    .execute_action_checked(&owner_id, &step.action, now_ms, platform, &mut notes)
                    .is_err()
                {
                    self.pending_macro = None;
                } else if let Some(m) = self.pending_macro.as_mut() {
                    if m.remaining.is_empty() {
                        self.pending_macro = None;
                    } else {
                        let delay = u64::from(step.delay_ms.min(10_000));
                        m.next_step_at_ms = now_ms.saturating_add(delay);
                    }
                }
            }
        }

        // 3. Voice 60s expiration
        let (need_stop_stream, vevs) = self.voice.tick(now_ms, platform);
        self.translate_voice_events(vevs, now_ms, &mut notes);
        // A receiver-opened USB stream no voice key press claimed is closed again.
        let unclaimed_expired = self
            .unclaimed_usb_stream
            .as_ref()
            .is_some_and(|(until, _)| now_ms > *until);
        if unclaimed_expired {
            self.unclaimed_usb_stream = None;
        }
        let voice_cmd = (need_stop_stream || unclaimed_expired).then_some(false);

        (voice_cmd, notes)
    }

    /// Safe shutdown releasing every held modifier, mouse button, voice chord, and suppression.
    pub fn shutdown(&mut self, platform: &dyn PlatformBackend) -> Vec<UiNotification> {
        let mut notes = Vec::new();
        self.release_all(platform, &mut notes);
        let devs: Vec<(u16, u16)> = self.suppressed_devices.iter().copied().collect();
        self.suppressed_devices.clear();
        for (v, p) in devs {
            let _ = platform.sync_suppressed_keys(v, p, &[]);
        }
        notes
    }

    fn release_all(&mut self, platform: &dyn PlatformBackend, notes: &mut Vec<UiNotification>) {
        self.active_repeat = None;
        self.pending_macro = None;
        for (_, g) in self.gestures.drain() {
            let mut g = g;
            for ev in g.cancel() {
                if let GestureEvent::Released(Action::Hold { keys, .. }) = ev {
                    let _ = platform.send_keys(&keys, false);
                }
            }
        }
        for (_, keys) in self.mod_holds.release_all() {
            let _ = platform.send_keys(&keys, false);
        }
        self.mod_hold_release_on_up.clear();
        for (_, btn) in self.mouse_holds.release_all() {
            let _ = platform.mouse_button(btn, false);
        }
        if let Some(mod_keys) = self.app_switcher_holding_mod.take() {
            let _ = platform.send_keys(&mod_keys, false);
        }
        self.app_switcher_seen_open = false;
        let had_mouse_move = if let Some(mm) = self.mouse_move.take() {
            if mm.left_held {
                let _ = platform.mouse_button(MouseAction::Left, false);
            }
            true
        } else {
            false
        };
        if self.overlays.is_visible() || had_mouse_move {
            self.overlays.close();
            notes.push(UiNotification::HudChanged(HudSnapshot::Hidden));
        }
        let (need_collector_stop, vevs) = self.voice.cancel_with_collector_stop(platform);
        self.active_voice_trigger = None;
        if need_collector_stop {
            self.pending_collector_voice_stop = true;
            self.voice_generation = self.voice_generation.wrapping_add(1);
        }
        self.translate_voice_events(vevs, 0, notes);
    }

    fn active_remote_and_profile(&self) -> Option<(&Remote, &Profile)> {
        let remote = self.library.active_remote()?;
        let profile = remote.active_profile()?;
        Some((remote, profile))
    }

    /// Opportunistically captures the first live press/release hardware packet onto matching buttons.
    /// Applies the capture to a candidate clone FIRST and publishes into `self.library` ONLY after
    /// `save_to_dir_if_unchanged` succeeds so a disk conflict never poisons memory or blocks retries (R9-03).
    fn record_observed_packet(
        &mut self,
        trigger: &str,
        down: bool,
        incoming: &RawKeyPacket,
        platform: &dyn PlatformBackend,
    ) -> bool {
        if incoming.is_empty() || self.load_error.is_some() {
            return false;
        }
        let mut candidate = self.library.clone();
        let mut updated = false;
        if let Some(remote) = candidate.active_remote_mut() {
            for profile in &mut remote.profiles {
                for btn in &mut profile.buttons {
                    if !btn.matches_trigger(trigger) {
                        continue;
                    }
                    match &mut btn.raw_packet {
                        Some(existing) => {
                            if existing.merge_observed(incoming, down) {
                                updated = true;
                            }
                        }
                        None => {
                            btn.raw_packet = Some(incoming.clone());
                            updated = true;
                        }
                    }
                }
            }
        }
        if !updated {
            return false;
        }
        match candidate.save_to_dir_if_unchanged(
            &self.config_dir,
            Some(platform.platform_name()),
            self.disk_fingerprint.as_deref(),
        ) {
            Ok(new_fp) => {
                self.library = candidate;
                self.disk_fingerprint = Some(new_fp);
                true
            }
            Err(_) => false,
        }
    }

    /// The saved remote a battery reading belongs to: the remote paired with that dongle
    /// address, or for the computer's own Bluetooth link the active remote that uses it.
    fn remote_for_battery_source(&self, source_id: &str) -> Option<&Remote> {
        if source_id == remotehub_core::system_ble_voice::SYSTEM_BLE_SOURCE_ID {
            return self.library.active_remote().filter(|r| {
                r.connections
                    .iter()
                    .any(remotehub_core::model::Connection::is_system_bluetooth)
            });
        }
        let addr = source_id.strip_prefix("ble:")?;
        self.library.remotes.iter().find(|r| {
            r.connections
                .iter()
                .any(|c| c.units.iter().any(|u| u.eq_ignore_ascii_case(addr)))
        })
    }

    fn record_battery(
        &mut self,
        source_id: &str,
        percent: u8,
        now_ms: u64,
        notes: &mut Vec<UiNotification>,
    ) {
        // Remotes answer 0 while they have not measured yet (2026-11-30: `2717:32B8` and
        // `0416:0300` read 0 right after connecting, 81–94 % otherwise); a remote that talks to
        // us is never really empty.
        if percent == 0 {
            return;
        }
        let percent = percent.min(100);
        let Some(remote) = self.remote_for_battery_source(source_id) else {
            return;
        };
        let (remote_id, name) = (remote.id.clone(), remote.name.clone());
        self.batteries
            .insert(source_id.to_string(), (remote_id.clone(), percent));
        notes.push(UiNotification::Battery {
            remote_id: remote_id.clone(),
            percent: Some(percent),
        });
        if percent <= LOW_BATTERY_PERCENT {
            if self.battery_low_warned.insert(remote_id) {
                let message = format!("「{name}」电量低（{percent}%），请及时更换电池或充电");
                notes.push(UiNotification::Toast {
                    message: message.clone(),
                    is_error: true,
                });
                self.overlays.show_toast(message, true, now_ms);
                notes.push(UiNotification::HudChanged(self.hud_snapshot()));
            }
        } else if percent > LOW_BATTERY_PERCENT.saturating_add(5) {
            // New batteries: remind again if it runs low later.
            self.battery_low_warned.remove(&remote_id);
        }
    }

    /// The link behind `source_id` is gone: its reading is stale, and the next connection
    /// reminds again when still low.
    fn forget_battery(&mut self, source_id: &str, notes: &mut Vec<UiNotification>) {
        if let Some((remote_id, _)) = self.batteries.remove(source_id) {
            self.battery_low_warned.remove(&remote_id);
            notes.push(UiNotification::Battery {
                remote_id,
                percent: None,
            });
        }
    }

    /// Latest battery level per saved remote id (only remotes connected right now).
    pub fn battery_levels(&self) -> BTreeMap<String, u8> {
        self.batteries.values().cloned().collect()
    }

    fn uses_app_layers(&self) -> bool {
        self.active_remote_and_profile().is_some_and(|(remote, profile)| {
            remote.voice.app_layers_enabled && profile.app_layers.iter().any(|l| l.enabled)
        })
    }

    fn active_app_layer<'a>(&self, remote: &Remote, profile: &'a Profile) -> Option<&'a AppLayer> {
        if !remote.voice.app_layers_enabled {
            return None;
        }
        let fg = self.foreground_app.as_deref()?;
        profile
            .app_layers
            .iter()
            .find(|l| l.enabled && l.app_id.eq_ignore_ascii_case(fg))
    }

    fn handle_key_trigger(
        &mut self,
        trigger: &str,
        down: bool,
        now_ms: u64,
        platform: &dyn PlatformBackend,
        notes: &mut Vec<UiNotification>,
        exclusive_source: bool,
    ) -> Option<bool> {
        let (remote_clone, eff_btn, layer_name) = {
            let Some((remote, profile)) = self.active_remote_and_profile() else {
                trace_log!(
                    TraceLevel::Warn, "engine_skip",
                    "reason" => "no_active_remote_or_profile",
                    "trigger" => trigger
                );
                return None;
            };
            let raw_btn = profile
                .buttons
                .iter()
                .find(|b| b.matches_trigger(trigger))
                .or_else(|| {
                    // Fallback for legacy/unmigrated 0416:0602 configs whose marked voice button
                    // kept an empty trigger while receiving the fixed `hid:7:62` voice code.
                    let is_0416 = remote.voice_protocol
                        == Some(remotehub_core::protocols::VoiceProtocolId::Usb04160602)
                        || remote.connections.iter().any(|c| {
                            (c.vendor, c.product) == remotehub_core::protocols::RECEIVER_0416_0602
                        });
                    if is_0416 && trigger == remotehub_core::model::RECEIVER_0416_VOICE_TRIGGER {
                        profile
                            .buttons
                            .iter()
                            .find(|b| b.role == "voice" && b.trigger.is_empty())
                    } else {
                        None
                    }
                });
            let Some(raw_btn) = raw_btn else {
                trace_log!(
                    TraceLevel::Warn, "engine_skip",
                    "reason" => "button_not_mapped",
                    "trigger" => trigger,
                    "profile" => &profile.id
                );
                return None;
            };
            if !raw_btn.configurable() {
                trace_log!(
                    TraceLevel::Warn, "engine_skip",
                    "reason" => "button_not_configurable",
                    "trigger" => trigger,
                    "button" => &raw_btn.id
                );
                return None;
            }
            let layer = self.active_app_layer(remote, profile);
            let lname = layer
                .filter(|l| l.overrides.contains_key(&raw_btn.id))
                .map(|l| l.name.clone());
            (remote.clone(), effective_button(raw_btn, layer), lname)
        };

        let is_voice_btn = matches!(eff_btn.action, Action::Voice)
            || (eff_btn.role == "voice" && eff_btn.action.is_none());
        let configured = !eff_btn.action.is_none()
            || !eff_btn.double_action.is_none()
            || !eff_btn.long_action.is_none()
            || is_voice_btn;
        trace_log!(
            TraceLevel::Info, "button",
            "id" => &eff_btn.id,
            "name" => &eff_btn.name,
            "down" => down,
            "configured" => configured,
            "layer" => layer_name.as_deref().unwrap_or("-"),
            "tap" => action_trace_detail(&eff_btn.action),
            "double" => action_trace_detail(&eff_btn.double_action),
            "long" => action_trace_detail(&eff_btn.long_action)
        );
        notes.push(UiNotification::KeyPressed {
            button_id: eff_btn.id.clone(),
            button_name: eff_btn.name.clone(),
            down,
            configured,
            layer_name,
        });

        // Exclusive reading (WinUSB) means Windows never sees this key. An unmapped button must
        // still keep its original system behaviour, so re-inject the physical key instead of
        // dropping it silently.
        if !configured && exclusive_source {
            let _ = platform.pass_through_trigger(trigger, down);
            return None;
        }

        // 0. Back key aborts any in-flight async multi-step macro cleanly
        if down && self.pending_macro.is_some() && eff_btn.role == "back" {
            self.pending_macro = None;
            let msg = "已中止正在执行的动作链".to_string();
            notes.push(UiNotification::Toast {
                message: msg.clone(),
                is_error: false,
            });
            self.overlays.show_toast(msg, false, now_ms);
            notes.push(UiNotification::HudChanged(self.hud_snapshot()));
            return None;
        }

        // 0b. Unconditional release cleanup BEFORE HUD interception or app-layer re-dispatch:
        // Releases any repeat, mouse hold, non-latched modifier hold, or held KeyGesture owned by
        // this physical button, even if the foreground app changed or a HUD overlay opened mid-hold.
        if !down {
            let mut cleaned_active_hold = false;
            if self
                .active_repeat
                .as_ref()
                .is_some_and(|r| r.owner_id == eff_btn.id)
            {
                self.active_repeat = None;
                cleaned_active_hold = true;
            }
            if let Some(released) = self.mouse_holds.release(&eff_btn.id) {
                let _ = platform.mouse_button(released, false);
                cleaned_active_hold = true;
            }
            if self.mod_hold_release_on_up.remove(&eff_btn.id) {
                if let Some(keys) = self.mod_holds.release(&eff_btn.id) {
                    let _ = platform.send_keys(&keys, false);
                    cleaned_active_hold = true;
                }
            }
            let has_held_gesture = self
                .gestures
                .get(&eff_btn.id)
                .is_some_and(KeyGesture::is_holding);
            if has_held_gesture {
                let gevs = self
                    .gestures
                    .get_mut(&eff_btn.id)
                    .map(|g| g.handle(false, now_ms))
                    .unwrap_or_default();
                for ev in gevs {
                    self.dispatch_gesture_event(&eff_btn.id, ev, now_ms, platform, notes);
                }
                let remove_gesture = !KeyGesture::needed(&eff_btn.double_action, &eff_btn.long_action)
                    || self.gestures.get(&eff_btn.id).is_some_and(|g| {
                        g.is_idle()
                            && !g.matches_actions(
                                &eff_btn.action,
                                &eff_btn.double_action,
                                &eff_btn.long_action,
                            )
                    });
                if remove_gesture {
                    self.gestures.remove(&eff_btn.id);
                }
                return None;
            }
            if cleaned_active_hold {
                return None;
            }
        }

        // 0c. Unconditional release for any held direction or left-drag inside Mouse Move Mode,
        // even if a transient interactive HUD opened while a key was held.
        if !down {
            if let Some(mm) = self.mouse_move.as_mut() {
                let mut handled_release = false;
                let mut release_left = false;
                if eff_btn.id == mm.up_id && mm.dir_up {
                    mm.dir_up = false;
                    handled_release = true;
                } else if eff_btn.id == mm.down_id && mm.dir_down {
                    mm.dir_down = false;
                    handled_release = true;
                } else if eff_btn.id == mm.left_id && mm.dir_left {
                    mm.dir_left = false;
                    handled_release = true;
                } else if eff_btn.id == mm.right_id && mm.dir_right {
                    mm.dir_right = false;
                    handled_release = true;
                } else if eff_btn.id == mm.ok_id && mm.left_held {
                    mm.left_held = false;
                    release_left = true;
                    handled_release = true;
                }
                if handled_release {
                    if !mm.any_direction_held() {
                        mm.rem_x = 0.0;
                        mm.rem_y = 0.0;
                    }
                    if release_left {
                        if let Err(e) = platform.mouse_button(MouseAction::Left, false) {
                            notes.push(UiNotification::Toast {
                                message: e,
                                is_error: true,
                            });
                        }
                    }
                    notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                    return None;
                }
            }
        }

        // 1. If an interactive HUD overlay is open, let it intercept navigation & keypad buttons.
        if self.overlays.is_open() {
            let (consumed, effect) = self.overlays.handle_button(&eff_btn, down, now_ms);
            if consumed {
                trace_log!(
                    TraceLevel::Debug, "engine_skip",
                    "reason" => "overlay_consumed",
                    "button" => &eff_btn.id,
                    "down" => down
                );
                notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                self.handle_overlay_effect(effect, now_ms, platform, notes);
                return None;
            }
        }

        // 1b. Mouse Move Mode intercepts its 5 control keys (up/down/left/right/ok), optional
        // Back exit key, and dedicated opener tap-to-exit. All other keys pass through normally.
        if self.mouse_move.is_some() {
            enum MmAction {
                Ignore,
                MoveTap(i32, i32),
                LeftDown,
                Exit,
                ExitOpener,
                PassThrough,
            }
            let act = {
                let mm = self.mouse_move.as_mut().unwrap();
                if eff_btn.id == mm.up_id
                    || eff_btn.id == mm.down_id
                    || eff_btn.id == mm.left_id
                    || eff_btn.id == mm.right_id
                {
                    if down {
                        let was_any = mm.any_direction_held();
                        let (already, step) = if eff_btn.id == mm.up_id {
                            let a = mm.dir_up;
                            mm.dir_up = true;
                            (a, (0, -MOUSE_MOVE_TAP_PX))
                        } else if eff_btn.id == mm.down_id {
                            let a = mm.dir_down;
                            mm.dir_down = true;
                            (a, (0, MOUSE_MOVE_TAP_PX))
                        } else if eff_btn.id == mm.left_id {
                            let a = mm.dir_left;
                            mm.dir_left = true;
                            (a, (-MOUSE_MOVE_TAP_PX, 0))
                        } else {
                            let a = mm.dir_right;
                            mm.dir_right = true;
                            (a, (MOUSE_MOVE_TAP_PX, 0))
                        };
                        if already {
                            MmAction::Ignore
                        } else {
                            if !was_any {
                                mm.move_started_ms = now_ms;
                                mm.last_step_ms = now_ms;
                                mm.rem_x = 0.0;
                                mm.rem_y = 0.0;
                            }
                            MmAction::MoveTap(step.0, step.1)
                        }
                    } else {
                        MmAction::Ignore
                    }
                } else if eff_btn.id == mm.ok_id {
                    if down {
                        if mm.left_held {
                            MmAction::Ignore
                        } else {
                            mm.left_held = true;
                            MmAction::LeftDown
                        }
                    } else {
                        MmAction::Ignore
                    }
                } else if mm.back_id.as_deref() == Some(eff_btn.id.as_str()) {
                    if down {
                        MmAction::Exit
                    } else {
                        MmAction::Ignore
                    }
                } else if mm.opener_closes_on_tap && eff_btn.id == mm.opener_id {
                    if down {
                        MmAction::ExitOpener
                    } else {
                        MmAction::Ignore
                    }
                } else {
                    MmAction::PassThrough
                }
            };
            match act {
                MmAction::Ignore => return None,
                MmAction::MoveTap(dx, dy) => {
                    if let Err(e) = platform.move_mouse_delta(dx, dy) {
                        notes.push(UiNotification::Toast {
                            message: e,
                            is_error: true,
                        });
                    }
                    notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                    return None;
                }
                MmAction::LeftDown => {
                    if let Err(e) = platform.mouse_button(MouseAction::Left, true) {
                        notes.push(UiNotification::Toast {
                            message: e,
                            is_error: true,
                        });
                    }
                    notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                    return None;
                }
                MmAction::Exit => {
                    self.exit_mouse_move(platform, notes);
                    return None;
                }
                MmAction::ExitOpener => {
                    self.gestures.remove(&eff_btn.id);
                    self.exit_mouse_move(platform, notes);
                    return None;
                }
                MmAction::PassThrough => {}
            }
        }

        // 2. Direct voice button
        if is_voice_btn {
            let voice_channel_ready = self.voice_hardware_channel_ready(&remote_clone, platform);
            let expected_src = self.expected_voice_source_id();
            let focus_target =
                self.resolve_chat_focus_target(true, remote_clone.voice.auto_focus, platform);
            let (cmd, vevs) = self.voice.on_voice_key(
                down,
                &remote_clone.voice,
                remote_clone.supports_remote_mic(),
                voice_channel_ready,
                expected_src,
                focus_target
                    .as_ref()
                    .map(|(a, s)| (a.as_deref(), s.as_ref())),
                now_ms,
                platform,
            );
            let mut cmd = cmd;
            if cmd == Some(true) {
                if let Some((until, src)) = self.unclaimed_usb_stream.take() {
                    if now_ms <= until {
                        // The receiver's stream is already open: start the take on it now.
                        self.voice_frames_sent = 0;
                        self.voice_last_pcm_ms = None;
                        self.voice_gaps = 0;
                        self.voice_decode_drops = 0;
                        self.voice_output_drops = 0;
                        let focus_target = self.resolve_chat_focus_target(
                            true,
                            remote_clone.voice.auto_focus,
                            platform,
                        );
                        let (start_cmd, start_evs) = self.voice.on_remote_stream_start_with_admission(
                            &remote_clone.voice,
                            now_ms,
                            false,
                            src.as_deref(),
                            focus_target
                                .as_ref()
                                .map(|(a, s)| (a.as_deref(), s.as_ref())),
                            platform,
                        );
                        self.translate_voice_events(start_evs, now_ms, notes);
                        cmd = start_cmd;
                    }
                }
            }
            if down && (self.voice.is_active() || self.voice.has_pending_remote_start()) {
                self.active_voice_trigger = Some(trigger.to_string());
            } else if !self.voice.is_active() && !self.voice.has_pending_remote_start() {
                self.active_voice_trigger = None;
            }
            if cmd.is_some() {
                self.voice_generation = self.voice_generation.wrapping_add(1);
            }
            self.translate_voice_events(vevs, now_ms, notes);
            return cmd;
        }

        // 3. Direct mouse button (exclusive single-button hold/release)
        if let Action::Mouse { target } = eff_btn.action {
            if target == MouseAction::LeftDouble {
                if down {
                    if let Err(e) = platform.mouse_double_click() {
                        notes.push(UiNotification::Toast {
                            message: e,
                            is_error: true,
                        });
                    }
                }
            } else if down {
                self.mouse_holds
                    .hold(&eff_btn.id, target, now_ms, DEFAULT_HOLD_TIMEOUT_MS);
                if let Err(e) = platform.mouse_button(target, true) {
                    notes.push(UiNotification::Toast {
                        message: e,
                        is_error: true,
                    });
                }
            }
            return None;
        }

        // 4. Multi-gesture buttons use KeyGesture; simple single-action buttons fire immediately on down.
        if KeyGesture::needed(&eff_btn.double_action, &eff_btn.long_action) {
            if down {
                let stale = self.gestures.get(&eff_btn.id).is_some_and(|g| {
                    g.is_idle()
                        && !g.matches_actions(
                            &eff_btn.action,
                            &eff_btn.double_action,
                            &eff_btn.long_action,
                        )
                });
                if stale {
                    self.gestures.remove(&eff_btn.id);
                }
            }
            let g = self.gestures.entry(eff_btn.id.clone()).or_insert_with(|| {
                KeyGesture::new(
                    eff_btn.action.clone(),
                    eff_btn.double_action.clone(),
                    eff_btn.long_action.clone(),
                )
            });
            let gevs = g.handle(down, now_ms);
            for ev in gevs {
                self.dispatch_gesture_event(&eff_btn.id, ev, now_ms, platform, notes);
            }
        } else if !eff_btn.action.is_none() {
            if down {
                self.execute_action(&eff_btn.id, &eff_btn.action, now_ms, platform, notes);
                let repeat_enabled = is_repeatable_action(&eff_btn.action)
                    || (matches!(eff_btn.long_action, Action::RepeatSingle)
                        && can_repeat_single_action(&eff_btn.action));
                if repeat_enabled {
                    self.active_repeat = Some(RepeatState {
                        owner_id: eff_btn.id.clone(),
                        action: eff_btn.action.clone(),
                        next_fire_ms: now_ms + REPEAT_INITIAL_DELAY_MS,
                        expires_at_ms: now_ms.saturating_add(DEFAULT_HOLD_TIMEOUT_MS),
                    });
                } else {
                    self.active_repeat = None;
                }
            } else {
                if let Action::Hold {
                    target: HoldMode::Hold,
                    ..
                } = &eff_btn.action
                {
                    if let Some(keys) = self.mod_holds.release(&eff_btn.id) {
                        let _ = platform.send_keys(&keys, false);
                    }
                }
            }
        } else if !down {
            // Release ONLY momentary Hold modifiers if app-layer muted this button to None;
            // NEVER release a HoldMode::Latch modifier on physical key-up!
            if self.mod_hold_release_on_up.remove(&eff_btn.id) {
                if let Some(keys) = self.mod_holds.release(&eff_btn.id) {
                    let _ = platform.send_keys(&keys, false);
                }
            }
        }
        None
    }

    fn dispatch_gesture_event(
        &mut self,
        owner_id: &str,
        ev: GestureEvent,
        now_ms: u64,
        platform: &dyn PlatformBackend,
        notes: &mut Vec<UiNotification>,
    ) {
        match ev {
            GestureEvent::Triggered(action) => {
                self.execute_action(owner_id, &action, now_ms, platform, notes);
            }
            GestureEvent::Released(action) => match action {
                Action::Hold { .. } => {
                    if let Some(keys) = self.mod_holds.release(owner_id) {
                        let _ = platform.send_keys(&keys, false);
                    }
                }
                Action::CheatSheet if self.overlays.is_cheat_sheet() => {
                    self.overlays.close();
                    notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                }
                _ => {}
            },
            GestureEvent::RepeatStart(action) => {
                if can_repeat_single_action(&action) {
                    self.execute_action(owner_id, &action, now_ms, platform, notes);
                    self.active_repeat = Some(RepeatState {
                        owner_id: owner_id.to_string(),
                        action,
                        next_fire_ms: now_ms.saturating_add(REPEAT_INTERVAL_MS),
                        expires_at_ms: now_ms.saturating_add(DEFAULT_HOLD_TIMEOUT_MS),
                    });
                }
            }
            GestureEvent::RepeatStop => {
                if self
                    .active_repeat
                    .as_ref()
                    .is_some_and(|r| r.owner_id == owner_id)
                {
                    self.active_repeat = None;
                }
            }
        }
    }

    fn handle_overlay_effect(
        &mut self,
        effect: OverlayEffect,
        now_ms: u64,
        platform: &dyn PlatformBackend,
        notes: &mut Vec<UiNotification>,
    ) {
        match effect {
            OverlayEffect::None => {}
            OverlayEffect::RunAction(action) => {
                self.execute_action("overlay", &action, now_ms, platform, notes);
            }
            OverlayEffect::CommitText(text) => {
                if let Err(e) = platform.type_text(&text, false) {
                    notes.push(UiNotification::Toast {
                        message: e,
                        is_error: true,
                    });
                }
            }
            OverlayEffect::AppSwitcherStep { forward } => {
                let step_keys = if forward {
                    vec!["tab".to_string()]
                } else {
                    vec!["shift".to_string(), "tab".to_string()]
                };
                let _ = platform.tap_keys(&step_keys);
            }
            OverlayEffect::AppSwitcherCommit => {
                self.app_switcher_seen_open = false;
                if let Some(mod_keys) = self.app_switcher_holding_mod.take() {
                    let _ = platform.send_keys(&mod_keys, false);
                }
            }
            OverlayEffect::AppSwitcherCancel => {
                self.app_switcher_seen_open = false;
                let _ = platform.tap_keys(&["esc".to_string()]);
                if let Some(mod_keys) = self.app_switcher_holding_mod.take() {
                    let _ = platform.send_keys(&mod_keys, false);
                }
            }
            OverlayEffect::Toast(message) => {
                notes.push(UiNotification::Toast {
                    message,
                    is_error: false,
                });
            }
        }
    }

    pub fn execute_action(
        &mut self,
        owner_id: &str,
        action: &Action,
        now_ms: u64,
        platform: &dyn PlatformBackend,
        notes: &mut Vec<UiNotification>,
    ) {
        trace_log!(
            TraceLevel::Info, "action",
            "owner" => owner_id,
            "what" => action_trace_detail(action)
        );
        if let Err(err) = self.execute_action_inner(owner_id, action, now_ms, platform, notes) {
            trace_log!(
                TraceLevel::Warn, "action_error",
                "owner" => owner_id,
                "what" => action_trace_detail(action),
                "err" => &err
            );
            notes.push(UiNotification::Toast {
                message: err.clone(),
                is_error: true,
            });
            self.overlays.show_toast(err, true, now_ms);
            notes.push(UiNotification::HudChanged(self.hud_snapshot()));
        }
    }

    /// Execute an action and return any execution error directly (used by UI `test_action`).
    pub fn execute_action_checked(
        &mut self,
        owner_id: &str,
        action: &Action,
        now_ms: u64,
        platform: &dyn PlatformBackend,
        notes: &mut Vec<UiNotification>,
    ) -> Result<(), String> {
        trace_log!(
            TraceLevel::Info, "action",
            "owner" => owner_id,
            "what" => action_trace_detail(action)
        );
        let res = self.execute_action_inner(owner_id, action, now_ms, platform, notes);
        if let Err(ref err) = res {
            trace_log!(
                TraceLevel::Warn, "action_error",
                "owner" => owner_id,
                "what" => action_trace_detail(action),
                "err" => err
            );
            notes.push(UiNotification::Toast {
                message: err.clone(),
                is_error: true,
            });
        }
        res
    }

    fn execute_action_inner(
        &mut self,
        owner_id: &str,
        action: &Action,
        now_ms: u64,
        platform: &dyn PlatformBackend,
        notes: &mut Vec<UiNotification>,
    ) -> Result<(), String> {
        match action {
            Action::None | Action::Voice | Action::RepeatSingle => Ok(()),
            Action::Shortcut { keys } => platform.tap_keys(keys),
            Action::Common { target } => {
                if target == "app_switcher" {
                    let mod_key = if platform.platform_name() == "darwin" {
                        vec!["cmd".to_string()]
                    } else {
                        vec!["alt".to_string()]
                    };
                    platform.send_keys(&mod_key, true)?;
                    if let Err(err) = platform.tap_keys(&["tab".to_string()]) {
                        let _ = platform.send_keys(&mod_key, false);
                        return Err(err);
                    }
                    // On platforms that can probe the native switcher (Windows), verify it actually
                    // opened; poll briefly so fast PCs return immediately while busy Win11 PCs don't
                    // get a spurious 2nd Tab. Retry Tab once if still closed, and if UIPI blocked it
                    // (e.g. elevated foreground window), release Alt immediately instead of showing a fake HUD.
                    let mut seen_open = false;
                    if let Some(mut open) = platform.is_app_switcher_open() {
                        for _ in 0..4 {
                            if open {
                                break;
                            }
                            std::thread::sleep(std::time::Duration::from_millis(40));
                            open = platform.is_app_switcher_open().unwrap_or(false);
                        }
                        if !open {
                            let _ = platform.tap_keys(&["tab".to_string()]);
                            for _ in 0..4 {
                                open = platform.is_app_switcher_open().unwrap_or(false);
                                if open {
                                    break;
                                }
                                std::thread::sleep(std::time::Duration::from_millis(40));
                            }
                            if !open {
                                open = platform.is_app_switcher_open().unwrap_or(false);
                            }
                        }
                        if !open {
                            let _ = platform.send_keys(&mod_key, false);
                            return Err(
                                "系统未弹出应用切换器（当前前台窗口可能具有管理员权限，Windows 会拦截普通程序发送 Alt+Tab；请先切回普通窗口，或以管理员身份运行 10RemoteHub）"
                                    .to_string(),
                            );
                        }
                        seen_open = true;
                    }
                    self.app_switcher_holding_mod = Some(mod_key);
                    self.app_switcher_seen_open = seen_open;
                    self.overlays.open_app_switcher(owner_id.to_string(), now_ms);
                    notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                    Ok(())
                } else {
                    if matches!(target.as_str(), "page_up" | "page_down") {
                        if let Some((app, history, composer)) = self.chat_history_target(platform) {
                            if platform.scroll_chat_history(
                                &app,
                                history.as_ref(),
                                composer.as_ref(),
                                target == "page_up",
                            )? {
                                return Ok(());
                            }
                        }
                    }
                    platform.run_common(target)
                }
            }
            Action::Hold { keys, target } => match target {
                HoldMode::Hold => {
                    self.mod_holds
                        .hold(owner_id, keys.clone(), now_ms, DEFAULT_HOLD_TIMEOUT_MS);
                    self.mod_hold_release_on_up.insert(owner_id.to_string());
                    platform.send_keys(keys, true)
                }
                HoldMode::Latch => {
                    self.mod_hold_release_on_up.remove(owner_id);
                    if let Some(prev) =
                        self.mod_holds
                            .toggle(owner_id, keys.clone(), now_ms, DEFAULT_HOLD_TIMEOUT_MS)
                    {
                        platform.send_keys(&prev, false)
                    } else {
                        platform.send_keys(keys, true)
                    }
                }
            },
            Action::ToggleApp { target } => platform.toggle_app(target),
            Action::File {
                target,
                application,
            } => platform.open_file(
                target,
                (!application.is_empty()).then_some(application.as_str()),
            ),
            Action::MinimizeWindow => platform.window_op(WindowOp::Minimize),
            Action::CloseWindow => platform.window_op(WindowOp::Close),
            Action::QuitApp => platform.window_op(WindowOp::QuitApp),
            Action::Text { text, enter } => platform.type_text(text, *enter),
            Action::Grid { target, cells } => {
                self.overlays.open_grid(target.clone(), cells.clone());
                notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                Ok(())
            }
            Action::NineKey { spec } => {
                // v0.3.1 `_run_overlay_action`: an incomplete layout would leave keys that type
                // nothing; without a `back` key the opening key must be a real button so the
                // panel can be closed again.
                let missing = remotehub_core::nine_key::missing_required_bindings(&spec.bindings);
                if !spec.bindings.is_empty() && !missing.is_empty() {
                    return Err(format!(
                        "九键键位不完整（还缺 {}），请在「设置九键键位」里登记全部键位。",
                        missing.join("、")
                    ));
                }
                let opener = self.active_remote_and_profile().and_then(|(_, profile)| {
                    profile.buttons.iter().find(|b| b.id == owner_id).cloned()
                });
                let back_known = spec.bindings.contains_key("back")
                    || (spec.bindings.is_empty()
                        && self.active_remote_and_profile().is_some_and(|(_, p)| {
                            p.buttons.iter().any(|b| crate::overlays::is_back_role(b))
                        }));
                if !back_known && opener.is_none() {
                    return Err("请从实体遥控器上唤起九键输入".to_string());
                }
                let mut names = self
                    .active_remote_and_profile()
                    .map(|(_, profile)| crate::overlays::nine_key_slot_names(spec, profile))
                    .unwrap_or_default();
                let exit_key = if back_known { None } else { opener };
                if let Some(btn) = &exit_key {
                    let types_a_slot = crate::overlays::types_a_nine_key_slot(&spec.bindings, btn);
                    names.insert("exit".to_string(), btn.name.clone());
                    names.insert(
                        "exit_mode".to_string(),
                        if types_a_slot { "hold" } else { "tap" }.to_string(),
                    );
                }
                self.overlays.open_nine_key_from(
                    spec,
                    names,
                    exit_key.as_ref().map(|b| b.id.as_str()),
                );
                notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                Ok(())
            }
            Action::CheatSheet => {
                if let Some((remote, profile)) = self.active_remote_and_profile() {
                    let rid = remote.id.clone();
                    let rname = remote.name.clone();
                    let prof = profile.clone();
                    let layer = self.active_app_layer(remote, profile).cloned();
                    self.overlays
                        .open_cheat_sheet_for(rid, rname, &prof, layer.as_ref(), now_ms);
                    notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                }
                Ok(())
            }
            Action::Macro { steps, .. } => {
                // Execute step 0 immediately and schedule any subsequent steps onto `pending_macro`
                // (even when `delay_ms == 0`, one step per tick) so long/multi-step macros NEVER
                // monopolize the engine lock and Back key cancellation stays responsive at every step!
                self.pending_macro = None;
                let mut queue: VecDeque<MacroStep> = steps.iter().cloned().collect();
                if let Some(first) = queue.pop_front() {
                    self.execute_action_inner(owner_id, &first.action, now_ms, platform, notes)?;
                    if !queue.is_empty() {
                        let delay = u64::from(first.delay_ms.min(10_000));
                        self.pending_macro = Some(PendingMacro {
                            owner_id: owner_id.to_string(),
                            remaining: queue,
                            next_step_at_ms: now_ms.saturating_add(delay),
                        });
                    }
                }
                Ok(())
            }
            Action::CycleProfile => self.cycle_profile(now_ms, platform, notes),
            Action::UiElement {
                application,
                target,
                spec,
            } => platform.run_ui_element(application, *target, spec),
            Action::AppMenu { application, spec } => platform.run_app_menu(application, &spec.path),
            Action::Mouse { target } => {
                if *target == MouseAction::LeftDouble {
                    platform.mouse_double_click()
                } else {
                    platform
                        .mouse_button(*target, true)
                        .and_then(|()| platform.mouse_button(*target, false))
                }
            }
            Action::MouseMove { spec } => {
                if self.mouse_move.is_some() {
                    self.exit_mouse_move(platform, notes);
                    return Ok(());
                }
                let state = self.resolve_mouse_move_state(owner_id, spec)?;
                self.mouse_move = Some(state);
                notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                Ok(())
            }
            Action::MacShortcut { target } => platform.run_mac_shortcut(target),
        }
    }

    fn resolve_mouse_move_state(
        &self,
        owner_id: &str,
        spec: &MouseMoveSpec,
    ) -> Result<MouseMoveState, String> {
        let Some((remote, profile)) = self.active_remote_and_profile() else {
            return Err("当前没有激活的遥控器配置，无法进入鼠标移动模式".to_string());
        };
        let layer = self.active_app_layer(remote, profile);
        let opener_btn = profile
            .buttons
            .iter()
            .find(|b| b.id == owner_id)
            .map(|raw| effective_button(raw, layer));
        let opener_closes_on_tap = opener_btn.as_ref().is_some_and(|b| {
            b.action.is_none() || matches!(b.action, Action::MouseMove { .. })
        });
        let opener_label = opener_btn
            .as_ref()
            .map(|b| b.name.clone())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| "触发键".to_string());

        let resolve_required = |slot: &str, label: &str| -> Result<(String, String), String> {
            if let Some(id) = spec.bindings.get(slot).map(String::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                if id == owner_id {
                    return Err(format!(
                        "鼠标移动模式的「{label}」不能与触发键相同，请先在设置中修改键位"
                    ));
                }
                let btn = profile.buttons.iter().find(|b| b.id == id).ok_or_else(|| {
                    format!("鼠标移动模式的「{label}」绑定按键不存在，请重新指定键位")
                })?;
                return Ok((btn.id.clone(), btn.name.clone()));
            }
            if !spec.bindings.is_empty() {
                return Err(format!(
                    "鼠标移动模式缺少「{label}」按键绑定，请先补全全部 5 个控制键"
                ));
            }
            let btn = profile
                .buttons
                .iter()
                .find(|b| b.configurable() && b.id != owner_id && b.role.eq_ignore_ascii_case(slot))
                .ok_or_else(|| {
                    format!("未自动识别到「{label}」按键，请在「设置鼠标控制键」里手动指定")
                })?;
            Ok((btn.id.clone(), btn.name.clone()))
        };

        let (up_id, _) = resolve_required("up", "上")?;
        let (down_id, _) = resolve_required("down", "下")?;
        let (left_id, _) = resolve_required("left", "左")?;
        let (right_id, _) = resolve_required("right", "右")?;
        let (ok_id, ok_name) = resolve_required("ok", "确定")?;

        let control_ids = [
            up_id.as_str(),
            down_id.as_str(),
            left_id.as_str(),
            right_id.as_str(),
            ok_id.as_str(),
        ];
        let mut seen = BTreeSet::new();
        for id in control_ids {
            if !seen.insert(id) {
                return Err("鼠标移动模式的 5 个控制键不能重复绑定同一个按键".to_string());
            }
        }

        let back_btn = spec
            .bindings
            .get("back")
            .map(String::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .and_then(|id| {
                if seen.contains(id) {
                    None
                } else {
                    profile.buttons.iter().find(|b| b.id == id)
                }
            })
            .or_else(|| {
                profile.buttons.iter().find(|b| {
                    b.configurable()
                        && b.id != owner_id
                        && !seen.contains(b.id.as_str())
                        && crate::overlays::is_back_role(b)
                })
            });

        Ok(MouseMoveState {
            opener_id: owner_id.to_string(),
            opener_closes_on_tap,
            up_id,
            down_id,
            left_id,
            right_id,
            ok_id,
            back_id: back_btn.map(|b| b.id.clone()),
            opener_label,
            ok_label: if ok_name.trim().is_empty() {
                "确定".to_string()
            } else {
                ok_name
            },
            back_label: back_btn
                .map(|b| b.name.clone())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_default(),
            dir_up: false,
            dir_down: false,
            dir_left: false,
            dir_right: false,
            left_held: false,
            move_started_ms: 0,
            last_step_ms: 0,
            rem_x: 0.0,
            rem_y: 0.0,
        })
    }

    fn cycle_profile(
        &mut self,
        now_ms: u64,
        platform: &dyn PlatformBackend,
        notes: &mut Vec<UiNotification>,
    ) -> Result<(), String> {
        let Some(remote) = self.library.active_remote() else {
            return Ok(());
        };
        if remote.profiles.len() < 2 {
            return Ok(());
        }
        let cur_idx = remote
            .profiles
            .iter()
            .position(|p| p.id == remote.active_profile_id)
            .unwrap_or(0);
        let next_idx = (cur_idx + 1) % remote.profiles.len();
        let next_id = remote.profiles[next_idx].id.clone();
        let next_name = remote.profiles[next_idx].name.clone();

        // Refuse profile cycling when `load_error` is active (e.g. malformed IPC reload, R8-19)
        // AND persist candidate BEFORE mutating in-memory state or emitting success toast (R7-02)!
        if let Some(ref err) = self.load_error {
            return Err(format!(
                "切换配置方案失败（原配置文件存在读取错误，请先修复或备份恢复）：{err}"
            ));
        }
        let mut candidate = self.library.clone();
        if let Some(remote_mut) = candidate.active_remote_mut() {
            remote_mut.active_profile_id = next_id.clone();
        }
        let new_fp = candidate
            .save_to_dir_if_unchanged(
                &self.config_dir,
                Some(platform.platform_name()),
                self.disk_fingerprint.as_deref(),
            )
            .map_err(|e| format!("切换配置方案失败（配置已被外部修改）：{e}"))?;
        self.release_all(platform, notes);
        self.library = candidate;
        self.disk_fingerprint = Some(new_fp);
        self.sync_suppression(platform);
        let msg = format!("已切换配置方案：{next_name}");
        notes.push(UiNotification::LibraryChanged);
        notes.push(UiNotification::Toast {
            message: msg.clone(),
            is_error: false,
        });
        self.overlays.show_toast(msg, false, now_ms);
        notes.push(UiNotification::HudChanged(self.hud_snapshot()));
        Ok(())
    }

    fn translate_voice_events(
        &mut self,
        vevs: Vec<VoiceEvent>,
        now_ms: u64,
        notes: &mut Vec<UiNotification>,
    ) {
        for ev in vevs {
            match ev {
                VoiceEvent::Started { owner } => {
                    self.diagnostics.push(DiagnosticEvent::VoiceSession {
                        active: true,
                        frames: 0,
                        gaps: 0,
                        decode_drops: 0,
                        output_drops: 0,
                    });
                    notes.push(UiNotification::VoiceActive { active: true });
                    if self.show_voice_hud_enabled() {
                        let remote_mic = matches!(owner, crate::voice_session::VoiceOwner::RemoteMic);
                        let label = if remote_mic {
                            "正在收音 · 遥控器麦克风".to_string()
                        } else {
                            "正在语音输入 · 电脑麦克风".to_string()
                        };
                        if self.overlays.show_voice_status(label, remote_mic) {
                            notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                        }
                    }
                }
                VoiceEvent::Level(level) => {
                    notes.push(UiNotification::VoiceLevel { level });
                    if self.show_voice_hud_enabled() && self.overlays.update_voice_level(level) {
                        notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                    }
                }
                VoiceEvent::Stopped => {
                    self.diagnostics.push(DiagnosticEvent::VoiceSession {
                        active: false,
                        frames: self.voice_frames_sent,
                        gaps: self.voice_gaps,
                        decode_drops: self.voice_decode_drops,
                        output_drops: self.voice_output_drops,
                    });
                    self.voice_last_pcm_ms = None;
                    notes.push(UiNotification::VoiceLevel { level: 0 });
                    notes.push(UiNotification::VoiceActive { active: false });
                    if self.overlays.hide_voice_status() {
                        notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                    }
                }
                VoiceEvent::Notice(message) => {
                    notes.push(UiNotification::Toast {
                        message,
                        is_error: false,
                    });
                }
                VoiceEvent::Expired => {
                    self.diagnostics.push(DiagnosticEvent::VoiceSession {
                        active: false,
                        frames: self.voice_frames_sent,
                        gaps: self.voice_gaps,
                        decode_drops: self.voice_decode_drops,
                        output_drops: self.voice_output_drops,
                    });
                    self.voice_last_pcm_ms = None;
                    let msg = "已达到单次 60 秒录音上限，自动结束本次语音".to_string();
                    notes.push(UiNotification::VoiceLevel { level: 0 });
                    notes.push(UiNotification::VoiceActive { active: false });
                    notes.push(UiNotification::Toast {
                        message: msg.clone(),
                        is_error: false,
                    });
                    self.overlays.show_toast(msg, false, now_ms);
                    notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                }
                VoiceEvent::Error { reason, message } => {
                    self.diagnostics.push(DiagnosticEvent::Error { reason });
                    notes.push(UiNotification::VoiceLevel { level: 0 });
                    notes.push(UiNotification::VoiceActive { active: false });
                    notes.push(UiNotification::Toast {
                        message: message.clone(),
                        is_error: true,
                    });
                    self.overlays.show_toast(message, true, now_ms);
                    notes.push(UiNotification::HudChanged(self.hud_snapshot()));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::{DetectedDevice, PermissionsSnapshot, PickedUiElement};
    use remotehub_core::model::{
        Button, Connection, ConnectionTransport, Profile, UiElementOp, UiElementSpec, VoiceConfig,
    };
    use std::sync::Mutex;

    struct MockPlatform {
        calls: Mutex<Vec<String>>,
        name: &'static str,
    }

    impl Default for MockPlatform {
        fn default() -> Self {
            Self { calls: Mutex::default(), name: "darwin" }
        }
    }

    impl MockPlatform {
        fn record(&self, call: String) -> Result<(), String> {
            self.calls.lock().unwrap().push(call);
            Ok(())
        }
    }

    mod mapping_e2e_tests {
        include!("mapping_e2e_tests.rs");
    }


    impl PlatformBackend for MockPlatform {
        fn platform_name(&self) -> &'static str {
            self.name
        }
        fn send_keys(&self, keys: &[String], down: bool) -> Result<(), String> {
            self.calls.lock().unwrap().push(format!(
                "keys:{}:{}",
                keys.join("+"),
                if down { "down" } else { "up" }
            ));
            Ok(())
        }
        fn tap_keys(&self, keys: &[String]) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("tap:{}", keys.join("+")));
            Ok(())
        }
        fn send_media(&self, op: &str) -> Result<(), String> {
            self.calls.lock().unwrap().push(format!("media:{op}"));
            Ok(())
        }
        fn scroll(&self, up: bool) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push(if up { "scroll_up" } else { "scroll_down" }.into());
            Ok(())
        }
        fn mouse_button(&self, button: MouseAction, down: bool) -> Result<(), String> {
            self.record(format!("mouse:{button:?}:{down}"))
        }
        fn mouse_double_click(&self) -> Result<(), String> {
            self.record("mouse:double".into())
        }
        fn move_mouse_delta(&self, dx: i32, dy: i32) -> Result<(), String> {
            self.record(format!("move:{dx},{dy}"))
        }
        fn type_text(&self, text: &str, enter: bool) -> Result<(), String> {
            self.record(format!("text:{text}:{enter}"))
        }
        fn run_common(&self, target: &str) -> Result<(), String> {
            self.calls.lock().unwrap().push(format!("common:{target}"));
            Ok(())
        }
        fn toggle_app(&self, target: &str) -> Result<(), String> {
            self.record(format!("app:{target}"))
        }
        fn open_file(&self, target: &str, app: Option<&str>) -> Result<(), String> {
            self.record(format!("file:{target}:{}", app.unwrap_or("")))
        }
        fn window_op(&self, op: WindowOp) -> Result<(), String> {
            self.record(format!("window:{op:?}"))
        }
        fn run_mac_shortcut(&self, name: &str) -> Result<(), String> {
            self.record(format!("mac:{name}"))
        }
        fn list_mac_shortcuts(&self) -> Vec<String> {
            Vec::new()
        }
        fn run_ui_element(&self, app: &str, op: UiElementOp, spec: &UiElementSpec) -> Result<(), String> {
            self.record(format!("ui:{app}:{op:?}:{}", spec.signature))
        }
        fn pick_ui_element(&self) -> Result<PickedUiElement, String> {
            Err("n/a".into())
        }
        fn run_app_menu(&self, app: &str, path: &[String]) -> Result<(), String> {
            self.record(format!("menu:{app}:{}", path.join("/")))
        }
        fn foreground_app_id(&self) -> Option<String> {
            None
        }
        fn focus_chat_input(&self) -> Result<bool, String> {
            self.calls.lock().unwrap().push("focus_chat".into());
            Ok(true)
        }
        fn audio_start(&self, gain_db: f32, switch: bool) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("audio_start:{gain_db}:{switch}"));
            Ok(())
        }
        fn audio_feed_pcm16k(&self, _: &[u8]) -> Result<(), String> {
            Ok(())
        }
        fn audio_stop(&self) {
            self.calls.lock().unwrap().push("audio_stop".into());
        }
        fn is_virtual_mic_ready(&self) -> bool {
            true
        }
        fn autostart_enabled(&self) -> bool {
            false
        }
        fn set_autostart(&self, _: bool) -> Result<(), String> {
            Ok(())
        }
        fn permissions_status(&self) -> PermissionsSnapshot {
            PermissionsSnapshot {
                accessibility_granted: true,
                input_monitoring_granted: true,
                virtual_mic_installed: true,
                driver_service_installed: false,
                platform: "darwin".into(),
            }
        }
        fn open_permission_settings(&self, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn list_detected_devices(&self) -> Vec<DetectedDevice> {
            Vec::new()
        }
        fn sync_suppressed_keys(&self, _: u16, _: u16, _: &[String]) -> Result<(), String> {
            Ok(())
        }
        fn trigger_exclusive_takeover(&self, _: bool) -> Result<String, String> {
            Ok("ok".into())
        }
    }

    #[test]
    fn hold_repeat_fires_for_repeatable_actions_and_stops_on_release() {
        assert!(is_repeatable_action(&Action::Common {
            target: "volume_up".into()
        }));
        assert!(is_repeatable_action(&Action::Shortcut {
            keys: vec!["down".into()]
        }));
        assert!(!is_repeatable_action(&Action::Common {
            target: "play_pause".into()
        }));

        let tmp = std::env::temp_dir().join(format!("rh-repeat-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let mut eng = RuntimeEngine::new(tmp.clone(), None);
        let plat = MockPlatform::default();
        let lib = RemoteLibrary {
            version: 2,
            active: "r1".into(),
            remotes: vec![Remote {
                id: "r1".into(),
                name: "测试遥控器".into(),
                connections: vec![Connection {
                    transport: ConnectionTransport::Bluetooth,
                    vendor: 0x620A,
                    product: 0x0407,
                    units: Vec::new(),
                    vendor_id_source: None,
                }],
                voice_protocol: None,
                active_profile_id: "p1".into(),
                voice: VoiceConfig::default(),
                profiles: vec![Profile {
                    id: "p1".into(),
                    name: "默认".into(),
                    vendor: 0x620A,
                    product: 0x0407,
                    image: String::new(),
                    version: 1,
                    buttons: vec![Button {
                        id: "b-up".into(),
                        name: "上".into(),
                        trigger: "hid:7:82".into(),
                        extra_triggers: Vec::new(),
                        role: "up".into(),
                        rect: [0.0, 0.0, 0.1, 0.1],
                        action: Action::Common {
                            target: "scroll_up".into(),
                        },
                        double_action: Action::None,
                        long_action: Action::None,
                        raw_packet: None,
                    }],
                    app_layers: Vec::new(),
                }],
            }],
            settings: Default::default(),
        };
        eng.set_library(lib, &plat).unwrap();

        eng.handle_source_event(
            SourceEvent::Key {
                trigger: "hid:7:82".into(),
                down: true,
                raw_packet: None,
            },
            1000,
            &plat,
        );
        assert_eq!(plat.calls.lock().unwrap().len(), 1);
        eng.tick(1300, &plat);
        assert_eq!(plat.calls.lock().unwrap().len(), 1);
        eng.tick(1360, &plat);
        assert_eq!(plat.calls.lock().unwrap().len(), 2);
        eng.tick(1440, &plat);
        assert_eq!(plat.calls.lock().unwrap().len(), 3);
        eng.handle_source_event(
            SourceEvent::Key {
                trigger: "hid:7:82".into(),
                down: false,
                raw_packet: None,
            },
            1460,
            &plat,
        );
        eng.tick(1600, &plat);
        assert_eq!(plat.calls.lock().unwrap().len(), 3);
        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn multi_source_status_does_not_clobber_ready_hid_with_waiting_usb() {
        let tmp = std::env::temp_dir().join(format!("rh-status-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        let mut eng = RuntimeEngine::new(tmp.clone(), None);
        let plat = MockPlatform::default();

        eng.handle_source_event(
            SourceEvent::StatusChanged(SourceStatus {
                source_id: "macos:iohid".into(),
                transport: TransportKind::OsHid,
                keys: ChannelHealth::Ready,
                voice: ChannelHealth::NotApplicable,
                exclusive_keys: false,
            }),
            100,
            &plat,
        );
        assert!(eng.status.keys_ready());

        eng.handle_source_event(
            SourceEvent::StatusChanged(SourceStatus {
                source_id: "usb:0416:0602".into(),
                transport: TransportKind::UsbDirect,
                keys: ChannelHealth::Unavailable {
                    code: HealthCode::WaitingForDevice,
                    hint: "waiting".into(),
                },
                voice: ChannelHealth::NotApplicable,
                exclusive_keys: false,
            }),
            200,
            &plat,
        );
        assert!(eng.status.keys_ready());
        assert_eq!(eng.status.source_id, "macos:iohid");
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
