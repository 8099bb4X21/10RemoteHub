//! Platform backend trait implemented natively by macOS (`hal-macos`) and Windows (`hal-windows`).

use remotehub_core::model::{MouseAction, UiElementOp, UiElementSpec};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WindowOp {
    Minimize,
    Close,
    QuitApp,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PickedUiElement {
    pub application: String,
    pub spec: UiElementSpec,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningAppInfo {
    pub app_id: String,
    pub name: String,
    pub pid: u32,
}

/// Launchable desktop application discovered from running windows, Desktop (including Windows
/// hidden Public Desktop), Start Menu, or macOS `/Applications`, for the「打开 / 收起 App」picker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchableAppInfo {
    pub name: String,
    pub path: String,
    /// `"running"`, `"desktop"`, `"start_menu"`, or `"applications"`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppMenuEntry {
    pub path: Vec<String>,
    pub display: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub shortcut: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatFocusAppEntry {
    pub name: String,
    /// `"auto"` (auto-detect chat composer) or `"manual"` (prefer user-picked control spec).
    #[serde(default = "default_chat_focus_mode")]
    pub mode: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spec: Option<UiElementSpec>,
    /// Preserved lossless V0.3.2 legacy locator (`{ version, build, signature }`) so saving settings
    /// never silently discards an unmigrated V0.3.2 manual binding before the user re-picks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locator: Option<serde_json::Value>,
    /// Learned message-history area (where page keys scroll); `None` = find it automatically.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_spec: Option<UiElementSpec>,
    /// 「翻页键滚动聊天记录」: while this app is in front, the 向上/向下翻页 actions scroll its
    /// message history and leave the composer focused.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub page_scroll: bool,
}

/// Latest chat-focus outcome for one app, for the settings page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatFocusStatusEntry {
    pub app: String,
    pub code: String,
    pub message: String,
    /// Unix milliseconds.
    pub at_ms: u64,
}

impl ChatFocusAppEntry {
    pub fn has_legacy_unmigrated_locator(&self) -> bool {
        self.mode == "manual" && self.spec.is_none() && self.locator.is_some()
    }
}

fn default_chat_focus_mode() -> String {
    "auto".to_string()
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatFocusConfig {
    /// Auto-focus chat input box whenever switching into an enabled whitelisted app.
    #[serde(default)]
    pub enabled: bool,
    /// Auto-focus chat input box right before starting voice dictation.
    #[serde(default = "default_true")]
    pub voice_auto_focus: bool,
    /// Whitelisted chat apps keyed by bundle ID (macOS) or `exe:<name>.exe` (Windows).
    #[serde(default)]
    pub apps: BTreeMap<String, ChatFocusAppEntry>,
}

impl Default for ChatFocusConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            voice_auto_focus: true,
            apps: BTreeMap::new(),
        }
    }
}

/// Browser & self-app blocklists matching V0.3.2 `desktop/remotehub/chat_focus.py:18` & `model.py:46` (R7-09).
pub const CHAT_FOCUS_BLOCKED_BROWSERS: &[&str] = &[
    "com.apple.safari",
    "com.google.chrome",
    "com.microsoft.edgemac",
    "org.mozilla.firefox",
    "com.brave.browser",
    "com.operasoftware.opera",
    "exe:chrome.exe",
    "exe:msedge.exe",
    "exe:firefox.exe",
    "exe:brave.exe",
    "exe:opera.exe",
    "exe:vivaldi.exe",
    "exe:arc.exe",
    "exe:iexplore.exe",
];

pub const CHAT_FOCUS_SELF_APP_IDS: &[&str] = &[
    "org.remotehub.desktop",
    "exe:10remotehub.exe",
    "exe:remotehub.exe",
    "exe:10remotehub",
    "exe:remotehub",
];

/// Validate a chat-focus whitelist app ID against V0.3.2 `chat_focus.py:110-120` & `model.py:53,71` (R7-09).
pub fn validate_chat_focus_app_id(app_id: &str) -> Result<(), String> {
    if app_id.is_empty()
        || app_id != app_id.trim()
        || app_id.contains('/')
        || app_id.contains('\\')
        || app_id.contains('\0')
    {
        return Err(format!("应用标识无效：{app_id}"));
    }
    let lower = app_id.to_ascii_lowercase();
    if CHAT_FOCUS_SELF_APP_IDS.contains(&lower.as_str()) {
        return Err(format!("不能把当前遥控器软件自身加入聚焦白名单：{app_id}"));
    }
    if CHAT_FOCUS_BLOCKED_BROWSERS.contains(&lower.as_str()) {
        return Err(format!(
            "暂不支持把整个浏览器加入聊天聚焦白名单，请选择桌面聊天应用：{app_id}"
        ));
    }
    if let Some(rest) = app_id.strip_prefix("exe:") {
        if rest.is_empty()
            || rest.len() > 181
            || rest.contains(':')
            || rest == "."
            || rest == ".."
            || rest.ends_with('.')
        {
            return Err(format!("应用标识格式无效：{app_id}"));
        }
        let mut chars = rest.chars();
        let Some(first) = chars.next() else {
            return Err(format!("应用标识格式无效：{app_id}"));
        };
        if !(first.is_ascii_lowercase() || first.is_ascii_digit())
            || !chars.all(|c| {
                c.is_ascii_lowercase()
                    || c.is_ascii_digit()
                    || matches!(c, '.' | '_' | ' ' | '(' | ')' | '+' | '-')
            })
        {
            return Err(format!("应用标识格式无效：{app_id}"));
        }
    } else {
        if app_id.len() < 2
            || app_id.len() > 200
            || app_id.contains(':')
            || app_id == "."
            || app_id == ".."
            || app_id.ends_with('.')
        {
            return Err(format!("应用标识格式无效：{app_id}"));
        }
        let mut chars = app_id.chars();
        let Some(first) = chars.next() else {
            return Err(format!("应用标识格式无效：{app_id}"));
        };
        if !first.is_ascii_alphanumeric()
            || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        {
            return Err(format!("应用标识格式无效：{app_id}"));
        }
    }
    Ok(())
}

/// Validate an in-memory `ChatFocusConfig` before saving or applying (R7-09).
pub fn validate_chat_focus_config(cfg: &ChatFocusConfig) -> Result<(), String> {
    if cfg.apps.len() > 24 {
        return Err("聊天聚焦应用数量超过 24 个上限".to_string());
    }
    for (app_id, entry) in &cfg.apps {
        validate_chat_focus_app_id(app_id)?;
        let name_len = entry.name.chars().count();
        if entry.name.trim().is_empty() || name_len > 200 {
            return Err(format!("应用 {app_id} 的名称长度无效"));
        }
        if entry.mode != "auto" && entry.mode != "manual" {
            return Err(format!("应用 {app_id} 的聚焦模式无效：{}", entry.mode));
        }
        for spec in [&entry.spec, &entry.history_spec].into_iter().flatten() {
            if spec.role.chars().count() > 64
                || spec.label.chars().count() > 200
                || spec.app_name.chars().count() > 200
                || spec.signature.len() > 128
            {
                return Err(format!("应用 {app_id} 的已学习控件无效"));
            }
        }
    }
    Ok(())
}

/// Strict validator for persisted `chat-focus.json` and backup `chat_focus` payloads.
/// Rejects structurally invalid objects such as `{}` that would otherwise silently default
/// `voice_auto_focus = true` and clear the user's app whitelist (parity with V0.3.2 `chat_focus.py:102`).
pub fn parse_persisted_chat_focus_value(val: &serde_json::Value) -> Result<ChatFocusConfig, String> {
    let obj = val
        .as_object()
        .ok_or_else(|| "chat-focus 配置必须是 JSON 对象".to_string())?;
    if !obj.get("enabled").is_some_and(serde_json::Value::is_boolean) {
        return Err("chat-focus 配置缺少布尔字段 enabled".to_string());
    }
    let apps_obj = obj
        .get("apps")
        .and_then(serde_json::Value::as_object)
        .ok_or_else(|| "chat-focus 配置缺少对象字段 apps".to_string())?;
    if apps_obj.len() > 24 {
        return Err("聊天聚焦应用数量超过 24 个上限".to_string());
    }
    if let Some(vaf) = obj.get("voice_auto_focus") {
        if !vaf.is_boolean() {
            return Err("chat-focus 配置字段 voice_auto_focus 必须是布尔值".to_string());
        }
    }
    // Strictly validate every persisted app entry (parity with V0.3.2 `chat_focus.py:109-126`, R6-06, R7-09).
    for (app_id, raw_entry) in apps_obj {
        validate_chat_focus_app_id(app_id)?;
        let entry_obj = raw_entry
            .as_object()
            .ok_or_else(|| format!("应用 {app_id} 的聚焦配置必须是对象"))?;
        let name = entry_obj
            .get("name")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("应用 {app_id} 缺少有效的 name 字段"))?;
        let name_len = name.chars().count();
        if name.trim().is_empty() || name_len > 200 {
            return Err(format!("应用 {app_id} 的名称长度无效"));
        }
        let mode = entry_obj
            .get("mode")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| format!("应用 {app_id} 缺少有效的 mode 字段"))?;
        if mode != "auto" && mode != "manual" {
            return Err(format!("应用 {app_id} 的聚焦模式无效：{mode}"));
        }
        if !entry_obj
            .get("enabled")
            .is_some_and(serde_json::Value::is_boolean)
        {
            return Err(format!("应用 {app_id} 缺少布尔字段 enabled"));
        }
    }
    let cfg: ChatFocusConfig =
        serde_json::from_value(val.clone()).map_err(|e| format!("chat-focus 配置格式无效：{e}"))?;
    validate_chat_focus_config(&cfg)?;
    Ok(cfg)
}

pub fn parse_persisted_chat_focus_json(raw: &str) -> Result<ChatFocusConfig, String> {
    let val: serde_json::Value =
        serde_json::from_str(raw).map_err(|e| format!("chat-focus JSON 解析失败：{e}"))?;
    parse_persisted_chat_focus_value(&val)
}

/// Shared normalization applied by BOTH desktop GUI and CLI when importing a backup bundle so
/// protocol voice keys and `remote.voice.auto_focus` stay identical regardless of entry point.
pub fn normalize_imported_library_with_chat_focus(
    lib: &mut remotehub_core::model::RemoteLibrary,
    chat_focus: Option<&ChatFocusConfig>,
) {
    for remote in &mut lib.remotes {
        remote.bind_protocol_voice_keys();
    }
    if let Some(cf) = chat_focus {
        if let Some(remote) = lib.active_remote_mut() {
            remote.voice.auto_focus = cf.voice_auto_focus;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionsSnapshot {
    pub accessibility_granted: bool,
    pub input_monitoring_granted: bool,
    pub virtual_mic_installed: bool,
    pub driver_service_installed: bool,
    pub platform: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DetectedDevice {
    pub id: String,
    pub name: String,
    pub transport: String,
    pub vendor: u16,
    pub product: u16,
    pub vendor_id_source: Option<u8>,
    pub voice_protocol: Option<String>,
    pub exclusive_ready: bool,
    pub needs_takeover: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
}

/// Screen geometry of the focused input target, in global logical points (top-left origin):
/// `[x, y, width, height]`. Used to place the nine-key overlay next to the caret (v0.3.1
/// `input_anchor.py`). Every field is optional: secure fields, other apps' UI races and
/// missing permissions simply yield `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct InputAnchor {
    pub field: Option<[f64; 4]>,
    pub caret: Option<[f64; 4]>,
    pub window: Option<[f64; 4]>,
}

/// A connected HID device the key readers skip because none of its interfaces declares the
/// keyboard (7) or consumer (12) page. The add dialog classifies it into a v0.3.1 boundary
/// (vendor page, system control, gamepad buttons, …) and offers「复制给 AI 的求助」.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UnlistedDevice {
    pub name: String,
    pub transport: String,
    pub vendor: u16,
    pub product: u16,
    /// Top-level `(usage page, usage)` collections of the skipped interfaces.
    pub collections: Vec<(u32, u32)>,
    /// Input usage pages declared by the skipped interfaces.
    pub pages: Vec<u32>,
    /// The same `(transport, vendor, product)` also has a readable key interface.
    pub listed: bool,
    /// Paired with the computer's own Bluetooth, but the OS failed to load its keys (Windows:
    /// the HID-over-GATT service node did not start). Only a dongle (直连) can read it.
    #[serde(default)]
    pub rejected_by_system: bool,
}

/// Explicit enrollment target during Add Remote key-learning so enrolling a 2nd remote
/// (USB or BLE) captures from the wizard's target instead of the currently active remote.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LearnTarget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vendor: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ble_address: Option<String>,
    /// Transport discriminator (`"usb"`, `"ble"`, `"hid"`) so a USB enrollment target never accepts
    /// packets from a BLE source sharing the same VID/PID (and vice versa).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_id: Option<String>,
}

/// Result of 「检查虚拟声卡」: a test tone played into the virtual mic, heard on its recording side.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VirtualMicCheck {
    pub detected: bool,
    pub latency_ms: Option<u32>,
    pub tone_over_baseline_db: f32,
}

/// Output playback audio device selectable for remote-microphone routing (parity with V0.3.2 `ui/voice.py:405`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioOutputDeviceInfo {
    /// Stable OS identifier (CoreAudio UID, WASAPI endpoint ID, or device name fallback).
    pub id: String,
    /// Human-readable friendly display name.
    pub name: String,
    /// True when this device is the bundled / official virtual microphone output.
    pub is_virtual_mic: bool,
}

/// Complete platform execution & sensing contract for 100% 0.3.2 desktop feature parity.
pub trait PlatformBackend: Send + Sync {
    fn platform_name(&self) -> &'static str;

    // -- Input injection -----------------------------------------------------
    fn send_keys(&self, keys: &[String], down: bool) -> Result<(), String>;
    fn tap_keys(&self, keys: &[String]) -> Result<(), String>;
    fn send_media(&self, op: &str) -> Result<(), String>;
    fn scroll(&self, up: bool) -> Result<(), String>;
    /// Re-inject a physical key that has no configured action.
    ///
    /// Needed only for exclusive reading (WinUSB): Windows never sees those keys, so unmapped
    /// buttons would otherwise lose their original system behaviour.
    fn pass_through_trigger(&self, _trigger: &str, _down: bool) -> Result<(), String> {
        Ok(())
    }
    fn mouse_button(&self, button: MouseAction, down: bool) -> Result<(), String>;
    fn mouse_double_click(&self) -> Result<(), String>;
    fn move_mouse_delta(&self, _dx: i32, _dy: i32) -> Result<(), String> {
        Ok(())
    }
    fn type_text(&self, text: &str, enter: bool) -> Result<(), String>;

    // -- OS & App automation -------------------------------------------------
    fn run_common(&self, target: &str) -> Result<(), String>;
    fn toggle_app(&self, path: &str) -> Result<(), String>;
    fn open_file(&self, path: &str, application: Option<&str>) -> Result<(), String>;
    fn window_op(&self, op: WindowOp) -> Result<(), String>;
    fn run_mac_shortcut(&self, name: &str) -> Result<(), String>;
    fn list_mac_shortcuts(&self) -> Vec<String>;
    fn run_ui_element(
        &self,
        application: &str,
        op: UiElementOp,
        spec: &UiElementSpec,
    ) -> Result<(), String>;
    fn pick_ui_element(&self) -> Result<PickedUiElement, String>;
    /// Non-blocking single-shot hover probe used by the interactive 20-second control picker.
    fn probe_ui_element(
        &self,
        _target_app: Option<&str>,
        _op: UiElementOp,
    ) -> Result<Option<PickedUiElement>, String> {
        self.pick_ui_element().map(Some)
    }
    fn list_running_apps(&self) -> Vec<RunningAppInfo> {
        Vec::new()
    }
    fn list_launchable_apps(&self) -> Vec<LaunchableAppInfo> {
        Vec::new()
    }
    fn list_app_menus(&self, _application: &str) -> Result<Vec<AppMenuEntry>, String> {
        Err("当前系统暂不支持读取应用菜单栏。".to_string())
    }
    /// Open native OS file/app picker (`kind`: `"app"` or `"file"`). Returns `Ok(None)` if cancelled.
    fn pick_path_dialog(&self, _kind: &str) -> Result<Option<String>, String> {
        Err("当前系统暂不支持系统文件选择器。".to_string())
    }
    fn run_app_menu(&self, application: &str, path: &[String]) -> Result<(), String>;
    fn foreground_app_id(&self) -> Option<String>;
    /// Probe whether the OS native Alt+Tab / Cmd+Tab app switcher currently has focus.
    /// Returns `None` on platforms or test mocks that cannot probe it.
    fn is_app_switcher_open(&self) -> Option<bool> {
        None
    }
    fn focus_chat_input(&self) -> Result<bool, String>;
    /// Read-only geometry of the focused text field / caret / window (see [`InputAnchor`]).
    fn focused_input_anchor(&self) -> InputAnchor {
        InputAnchor::default()
    }
    /// Focus either a manually picked control OR generic chat input while enforcing app identity.
    /// When `spec` is `Some`, failure to replay the manual control NEVER silently falls back to generic focus.
    fn focus_chat_input_for_app(
        &self,
        expected_app: Option<&str>,
        spec: Option<&UiElementSpec>,
    ) -> Result<bool, String> {
        if let Some(want) = expected_app.map(str::trim).filter(|s| !s.is_empty()) {
            // Require positive confirmation of the live foreground app whenever an explicit target
            // is specified; if foreground identity is unavailable (`None`), skip focusing safely!
            let Some(live) = self
                .foreground_app_id()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
            else {
                return Ok(false);
            };
            if !live.eq_ignore_ascii_case(want) {
                return Ok(false);
            }
        }
        if let Some(s) = spec {
            self.run_ui_element(expected_app.unwrap_or(""), UiElementOp::Focus, s)
                .map(|()| true)
        } else {
            self.focus_chat_input()
        }
    }
    fn focus_chat_input_with_spec(&self, spec: Option<&UiElementSpec>) -> Result<bool, String> {
        self.focus_chat_input_for_app(None, spec)
    }
    /// The user switched to `app`, an app set up for chat focus. Must not block: platforms with a
    /// chat-focus worker queue it there (wait for the window, yield to the user, confirm).
    fn chat_focus_on_switch(&self, app: &str, spec: Option<&UiElementSpec>) {
        let _ = self.focus_chat_input_for_app(Some(app), spec);
    }
    /// Right before voice starts: focus the composer now (bounded wait).
    fn chat_focus_for_voice(&self, app: Option<&str>, spec: Option<&UiElementSpec>) {
        let _ = self.focus_chat_input_for_app(app, spec);
    }
    /// Scroll `app`'s message history one page without moving keyboard focus. `Ok(false)` when
    /// the platform cannot, so the caller sends the plain page key instead.
    fn scroll_chat_history(
        &self,
        _app: &str,
        _history: Option<&UiElementSpec>,
        _composer: Option<&UiElementSpec>,
        _up: bool,
    ) -> Result<bool, String> {
        Ok(false)
    }
    /// Hover probe for 「学习聊天记录区域」: the scrollable area under the pointer.
    fn probe_history_area(&self, _target_app: Option<&str>) -> Result<Option<PickedUiElement>, String> {
        Err("当前系统暂不支持学习聊天记录区域。".to_string())
    }
    /// Hover probe for 「学习输入框」: the edit field under the pointer, saved by structure.
    /// Platforms without one use the generic focus probe.
    fn probe_composer(&self, target_app: Option<&str>) -> Result<Option<PickedUiElement>, String> {
        self.probe_ui_element(target_app, UiElementOp::Focus)
    }
    /// Learned controls changed: drop anything remembered for `app`.
    fn chat_focus_forget(&self, _app: &str) {}
    /// Latest chat-focus outcome per app.
    fn chat_focus_statuses(&self) -> Vec<ChatFocusStatusEntry> {
        Vec::new()
    }

    // -- Audio / Virtual Mic -------------------------------------------------
    fn audio_start(&self, gain_db: f32, switch_default_input: bool) -> Result<(), String>;
    fn audio_start_with_device(
        &self,
        gain_db: f32,
        switch_default_input: bool,
        _output_device: Option<&str>,
    ) -> Result<(), String> {
        self.audio_start(gain_db, switch_default_input)
    }
    fn audio_feed_pcm16k(&self, pcm_le16: &[u8]) -> Result<(), String>;
    /// Feed PCM and report whether the frame was actually delivered (`Ok(true)`) or dropped due to output queue backpressure (`Ok(false)`).
    fn audio_feed_pcm16k_tracked(&self, pcm_le16: &[u8]) -> Result<bool, String> {
        self.audio_feed_pcm16k(pcm_le16).map(|()| true)
    }
    fn audio_stop(&self);
    /// 「录下遥控器的声音」(troubleshooting): save each following remote-mic take — what was sent
    /// to the virtual mic and what its recording side delivered — into `dir`; `None` stops.
    /// Returns false where the platform cannot record takes.
    fn set_voice_take_recording(&self, dir: Option<std::path::PathBuf>) -> bool {
        let _ = dir;
        false
    }
    /// 「检查虚拟声卡」: play a test tone into the virtual mic and listen for it on its recording side.
    fn check_virtual_mic(&self, output_device: Option<&str>) -> Result<VirtualMicCheck, String> {
        let _ = output_device;
        Err("当前系统暂不支持检查虚拟声卡".into())
    }
    /// During a remote-mic take: whether a recognizer (input method) records from the virtual
    /// microphone. `None` when the platform cannot tell; the take then waits a fixed lead-in.
    fn audio_recognizer_listening(&self) -> Option<bool> {
        None
    }
    /// Delay (ms) between switching the system default input device and sending the recognition
    /// trigger hotkey. On macOS, changing `kAudioHardwarePropertyDefaultInputDevice` triggers a
    /// ~300 ms debounced route-change callback in IMEs such as DoubaoIme; firing the hotkey before
    /// that settles causes the IME to tear down and rebuild its capture session mid-utterance.
    /// Returns `0` when no default-input switch occurred or on platforms that do not need it.
    fn audio_post_switch_trigger_delay_ms(&self) -> u64 {
        0
    }
    /// Stop audio playback and return an error if restoring the system default microphone failed.
    fn audio_stop_checked(&self) -> Result<(), String> {
        self.audio_stop();
        Ok(())
    }
    fn list_audio_output_devices(&self) -> Vec<AudioOutputDeviceInfo> {
        Vec::new()
    }
    fn is_virtual_mic_ready(&self) -> bool;
    /// Check whether either the explicitly configured audio output device OR (when `None`) the
    /// standard built-in virtual microphone is ready. Explicit routes never fail just because the
    /// default bundled virtual mic isn't installed.
    fn is_audio_device_ready(&self, output_device: Option<&str>) -> Result<(), String> {
        if let Some(wanted) = output_device.map(str::trim).filter(|s| !s.is_empty()) {
            let decoded = remotehub_core::model::decode_legacy_v03_output_device(wanted);
            let found = self.list_audio_output_devices().into_iter().any(|dev| {
                dev.id.eq_ignore_ascii_case(wanted)
                    || dev.id.eq_ignore_ascii_case(&decoded)
                    || dev.name.eq_ignore_ascii_case(wanted)
                    || dev.name.eq_ignore_ascii_case(&decoded)
            });
            return if found {
                Ok(())
            } else {
                Err(format!(
                    "未找到指定的音频输出设备「{wanted}」，请检查音频路由设置或改选「用电脑麦克风」。"
                ))
            };
        }
        if self.is_virtual_mic_ready() {
            Ok(())
        } else {
            Err("虚拟麦克风尚未就绪，请在「语音」页检查虚拟麦克风或改选「用电脑麦克风」。".to_string())
        }
    }
    fn install_virtual_mic(&self) -> Result<String, String> {
        Err("当前系统安装包已内置虚拟麦克风，无需单独安装。".to_string())
    }

    // -- System integration --------------------------------------------------
    fn autostart_enabled(&self) -> bool;
    fn set_autostart(&self, enabled: bool) -> Result<(), String>;
    /// Upgrade a legacy autostart entry (created without `--start-hidden`) in place.
    /// Returns `Ok(true)` if an existing entry was updated, or `Ok(false)` if autostart
    /// is disabled or already configured for silent startup.
    fn migrate_autostart_if_needed(&self) -> Result<bool, String> {
        Ok(false)
    }
    fn permissions_status(&self) -> PermissionsSnapshot;
    fn open_permission_settings(&self, kind: &str) -> Result<(), String>;
    fn list_detected_devices(&self) -> Vec<DetectedDevice>;
    /// Read-only list of connected HID devices without readable key interfaces.
    fn list_unlisted_devices(&self) -> Vec<UnlistedDevice> {
        Vec::new()
    }
    fn sync_suppressed_keys(
        &self,
        vendor: u16,
        product: u16,
        triggers: &[String],
    ) -> Result<(), String>;
    fn trigger_exclusive_takeover(&self, enable: bool) -> Result<String, String>;
    fn trigger_exclusive_takeover_for(
        &self,
        enable: bool,
        vendor: Option<u16>,
        product: Option<u16>,
        instance_id: Option<&str>,
    ) -> Result<String, String> {
        let _ = (vendor, product, instance_id);
        self.trigger_exclusive_takeover(enable)
    }
    /// Bind/restore one explicit interface of a receiver (used for exclusive keyboard reading).
    ///
    /// The default refuses: platforms without per-interface driver control cannot offer it.
    fn trigger_exclusive_interface_takeover(
        &self,
        _enable: bool,
        _vendor: u16,
        _product: u16,
        _interface: u8,
    ) -> Result<String, String> {
        Err("当前平台不支持按接口切换驱动".to_string())
    }
    fn confirm_exclusive_takeover(&self, _keep: bool) -> Result<(), String> {
        Ok(())
    }
}
