//! Windows Raw Input canonical trigger mapper (`hid:7:*` + `win:*:*`), device-path VID/PID parser,
//! and fail-open `WH_KEYBOARD_LL` <-> `WM_INPUT` correlation filter (ported from proven 0.3.2 logic).

use std::collections::{BTreeSet, VecDeque};

/// Map Windows Set-1 scan code + Raw Input flags (`flags & 6`) to canonical HID Page 7 usage.
/// Matches 0.3.2 `input_codes.py` `WINDOWS_KEYS` 1:1.
pub fn windows_scan_to_hid7(scan: u16, raw_flags: u16) -> Option<u32> {
    let ext = raw_flags & 0x06;
    let usage = match (scan, ext) {
        // Digits 1-9, 0 (top row)
        (0x02, 0) => 30,
        (0x03, 0) => 31,
        (0x04, 0) => 32,
        (0x05, 0) => 33,
        (0x06, 0) => 34,
        (0x07, 0) => 35,
        (0x08, 0) => 36,
        (0x09, 0) => 37,
        (0x0A, 0) => 38,
        (0x0B, 0) => 39,
        // Enter, Esc, Backspace, Tab, Space
        (0x1C, 0) => 40,
        (0x01, 0) => 41,
        (0x0E, 0) => 42,
        (0x0F, 0) => 43,
        (0x39, 0) => 44,
        // F1-F12
        (0x3B, 0) => 58,
        (0x3C, 0) => 59,
        (0x3D, 0) => 60,
        (0x3E, 0) => 61,
        (0x3F, 0) => 62,
        (0x40, 0) => 63,
        (0x41, 0) => 64,
        (0x42, 0) => 65,
        (0x43, 0) => 66,
        (0x44, 0) => 67,
        (0x57, 0) => 68,
        (0x58, 0) => 69,
        // Navigation cluster (E0)
        (0x52, 2) => 73, // Insert
        (0x47, 2) => 74, // Home
        (0x49, 2) => 75, // PageUp
        (0x53, 2) => 76, // Delete
        (0x4F, 2) => 77, // End
        (0x51, 2) => 78, // PageDown
        (0x4D, 2) => 79, // Right
        (0x4B, 2) => 80, // Left
        (0x50, 2) => 81, // Down
        (0x48, 2) => 82, // Up
        // Numpad
        (0x35, 2) => 84, // /
        (0x37, 0) => 85, // *
        (0x4A, 0) => 86, // -
        (0x4E, 0) => 87, // +
        (0x1C, 2) => 88, // Numpad Enter
        (0x4F, 0) => 89, // 1
        (0x50, 0) => 90, // 2
        (0x51, 0) => 91, // 3
        (0x4B, 0) => 92, // 4
        (0x4C, 0) => 93, // 5
        (0x4D, 0) => 94, // 6
        (0x47, 0) => 95, // 7
        (0x48, 0) => 96, // 8
        (0x49, 0) => 97, // 9
        (0x52, 0) => 98, // 0
        (0x53, 0) => 99, // .
        // Application / Menu
        (0x5D, 2) => 101,
        _ => return None,
    };
    Some(usage)
}

/// Reverse map a `hid:7:<usage>` or `win:<scan>:<flags>` trigger to `(scan_code, is_extended)`.
pub fn windows_scan_for_trigger(trigger: &str) -> Option<(u16, bool)> {
    let t = trigger.trim();
    if let Some(rest) = t.strip_prefix("win:") {
        let mut parts = rest.split(':');
        let scan: u16 = parts.next()?.parse().ok()?;
        let flags: u16 = parts.next()?.parse().ok()?;
        if parts.next().is_some() || scan == 0 {
            return None;
        }
        return Some((scan, (flags & 0x02) != 0));
    }
    let usage: u32 = t.strip_prefix("hid:7:")?.parse().ok()?;
    let pair = match usage {
        30..=39 => ((usage - 30 + 2) as u16, false),
        40 => (0x1C, false),
        41 => (0x01, false),
        42 => (0x0E, false),
        43 => (0x0F, false),
        44 => (0x39, false),
        58..=67 => ((usage - 58 + 0x3B) as u16, false),
        68 => (0x57, false),
        69 => (0x58, false),
        73 => (0x52, true),
        74 => (0x47, true),
        75 => (0x49, true),
        76 => (0x53, true),
        77 => (0x4F, true),
        78 => (0x51, true),
        79 => (0x4D, true),
        80 => (0x4B, true),
        81 => (0x50, true),
        82 => (0x48, true),
        84 => (0x35, true),
        85 => (0x37, false),
        86 => (0x4A, false),
        87 => (0x4E, false),
        88 => (0x1C, true),
        89 => (0x4F, false),
        90 => (0x50, false),
        91 => (0x51, false),
        92 => (0x4B, false),
        93 => (0x4C, false),
        94 => (0x4D, false),
        95 => (0x47, false),
        96 => (0x48, false),
        97 => (0x49, false),
        98 => (0x52, false),
        99 => (0x53, false),
        101 => (0x5D, true),
        _ => return None,
    };
    Some(pair)
}

/// Map HID Consumer Control Page 12 usage to Windows Virtual-Key code seen in `WH_KEYBOARD_LL`.
pub fn windows_vk_for_consumer_trigger(trigger: &str) -> Option<u16> {
    let usage: u32 = trigger.trim().strip_prefix("hid:12:")?.parse().ok()?;
    let vk = match usage {
        181 => 0xB0, // VK_MEDIA_NEXT_TRACK
        182 => 0xB1, // VK_MEDIA_PREV_TRACK
        183 => 0xB2, // VK_MEDIA_STOP
        205 => 0xB3, // VK_MEDIA_PLAY_PAUSE
        226 => 0xAD, // VK_VOLUME_MUTE
        233 => 0xAF, // VK_VOLUME_UP
        234 => 0xAE, // VK_VOLUME_DOWN
        387 => 0xB5, // VK_LAUNCH_MEDIA_SELECT
        394 => 0xB4, // VK_LAUNCH_MAIL
        402 => 0xB7, // VK_LAUNCH_APP2
        404 => 0xB6, // VK_LAUNCH_APP1
        545 => 0xAA, // VK_BROWSER_SEARCH
        547 => 0xAC, // VK_BROWSER_HOME
        548 => 0xA6, // VK_BROWSER_BACK
        549 => 0xA7, // VK_BROWSER_FORWARD
        550 => 0xA9, // VK_BROWSER_STOP
        551 => 0xA8, // VK_BROWSER_REFRESH
        554 => 0xAB, // VK_BROWSER_FAVORITES
        _ => return None,
    };
    Some(vk)
}

/// Normalize a Windows `RAWKEYBOARD` event to `hid:7:<usage>` when mapped, else `win:<scan>:<ext>`.
pub fn canonical_win_keyboard_trigger(scan: u16, vkey: u16, raw_flags: u16) -> Option<String> {
    if vkey == 0 || vkey == 0xFF || scan == 0 {
        return None;
    }
    if let Some(usage) = windows_scan_to_hid7(scan, raw_flags) {
        return Some(format!("hid:7:{usage}"));
    }
    let ext = raw_flags & 0x06;
    Some(format!("win:{scan}:{ext}"))
}

/// Legacy vkey-based trigger formatter retained for compatibility.
pub fn canonical_win_trigger(vkey: u16, raw_flags: u16) -> Option<String> {
    if vkey == 0 || vkey == 0xFF {
        return None;
    }
    let ext = raw_flags & 0x06;
    Some(format!("win:{vkey}:{ext}"))
}

/// Shared Bluetooth PnP `VID&..._PID&...` parser supporting BOTH long (`VID&000[12]XXXX`)
/// and short (`VID&0[12]XXXX` / `VID&[12]XXXX`) Windows HID path forms (R7-12).
/// Returns `(vendor_id, product_id, vendor_id_source)` where `vendor_id_source` is `1` (BT SIG) or `2` (USB-IF).
pub fn parse_bt_pnp_vid_pid_source(path: &str) -> Option<(u16, u16, u8)> {
    let up = path.to_ascii_uppercase();
    let pos = up.find("VID&")?;
    let tail = &up[pos + 4..];
    let vid_digits: String = tail.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    if vid_digits.len() < 5 || vid_digits.len() > 8 {
        return None;
    }
    let prefix = &vid_digits[..vid_digits.len() - 4];
    let vsrc = match u16::from_str_radix(prefix, 16) {
        Ok(1) => 1u8,
        Ok(2) => 2u8,
        _ => return None,
    };
    let vid = u16::from_str_radix(&vid_digits[vid_digits.len() - 4..], 16).ok()?;
    let after_vid = &tail[vid_digits.len()..];
    let pid_pos = after_vid.find("PID&")?;
    let pid_slice = &after_vid[pid_pos + 4..];
    if pid_slice.len() < 4 {
        return None;
    }
    let pid = u16::from_str_radix(&pid_slice[..4], 16).ok()?;
    Some((vid, pid, vsrc))
}

/// Parse `(vendor, product, transport)` from a Windows `RIDI_DEVICENAME` path.
///
/// Handles both USB (`\\?\HID#VID_0416&PID_0602...`) and Bluetooth Classic/LE
/// (`\\?\HID#{00001124-...}_VID&0002620A_PID&0407...`, short `VID&021234_PID&5678`, or `BTHENUM`/`BTHLE`).
/// Returns `None` for PS/2 / ACPI built-in laptop keyboards (`ACPI#PNP0303`).
pub fn parse_raw_device_vid_pid(path: &str) -> Option<(u16, u16, &'static str)> {
    let up = path.to_ascii_uppercase();
    if up.contains("ACPI#") || up.contains("ROOT#") {
        return None;
    }
    // Pattern 1: Bluetooth PnP style `VID&0{0,3}[12]XXXX_PID&YYYY` (long & short forms, R7-12)
    if let Some((vid, pid, _vsrc)) = parse_bt_pnp_vid_pid_source(&up) {
        return Some((vid, pid, "蓝牙"));
    }

    let is_bt = up.contains("BTHENUM")
        || up.contains("BTHLE")
        || up.contains("00001124-0000-1000-8000-00805F9B34FB")
        || up.contains("00001812-0000-1000-8000-00805F9B34FB");
    let transport = if is_bt { "蓝牙" } else { "USB" };

    // Pattern 2: Standard USB / HID style `VID_XXXX&PID_YYYY`
    if let Some(pos) = up.find("VID_") {
        let rest = &up[pos + 4..];
        if rest.len() >= 4 {
            if let Ok(vid) = u16::from_str_radix(&rest[..4], 16) {
                if let Some(pid_pos) = rest.find("PID_") {
                    let pid_slice = &rest[pid_pos + 4..];
                    if pid_slice.len() >= 4 {
                        if let Ok(pid) = u16::from_str_radix(&pid_slice[..4], 16) {
                            return Some((vid, pid, transport));
                        }
                    }
                }
            }
        }
    }
    None
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum WatchKey {
    Scan(u16, bool),
    Vk(u16),
}

const LLKHF_EXTENDED: u32 = 0x01;
const LLKHF_LOWER_IL_INJECTED: u32 = 0x02;
const LLKHF_INJECTED: u32 = 0x10;
const LLKHF_UP: u32 = 0x80;

/// Fail-open per-device Raw Input <-> `WH_KEYBOARD_LL` source correlation filter.
///
/// Guarantees:
/// - Injected events (`LLKHF_INJECTED`) are ALWAYS passed through.
/// - Keys from the user's main PC keyboard are ALWAYS passed through.
/// - Only keys proven to come from an allowed remote handle within `window_ms` are swallowed.
#[derive(Debug, Clone)]
pub struct SuppressionFilter {
    suppressed_triggers: BTreeSet<String>,
    watched_scans: BTreeSet<(u16, bool)>,
    watched_vks: BTreeSet<u16>,
    recent: VecDeque<(u64, WatchKey, bool, bool)>,
    remote_held: BTreeSet<WatchKey>,
    other_held: BTreeSet<WatchKey>,
    /// Watched keys the hook deliberately let through, waiting for their Raw Input record.
    ///
    /// When the record turns out to come from an accepted remote, the physical key reached the
    /// foreground app as well: that is a "leak" and the concrete cause of a double action
    /// (e.g. the remote's Left both moves the caret and changes the volume).
    passed: VecDeque<(u64, WatchKey, bool)>,
    window_ms: u64,
}

/// How long a "hook let this key through" mark may wait for its Raw Input record.
const HOOK_PASS_WINDOW_MS: u64 = 120;

impl Default for SuppressionFilter {
    fn default() -> Self {
        Self {
            suppressed_triggers: BTreeSet::new(),
            watched_scans: BTreeSet::new(),
            watched_vks: BTreeSet::new(),
            recent: VecDeque::with_capacity(128),
            remote_held: BTreeSet::new(),
            other_held: BTreeSet::new(),
            passed: VecDeque::with_capacity(16),
            window_ms: 55,
        }
    }
}

impl SuppressionFilter {
    pub fn set_triggers(&mut self, triggers: &[String]) {
        self.suppressed_triggers.clear();
        self.watched_scans.clear();
        self.watched_vks.clear();
        for t in triggers {
            let trimmed = t.trim();
            if trimmed.is_empty() {
                continue;
            }
            self.suppressed_triggers.insert(trimmed.to_string());
            if let Some(scan_pair) = windows_scan_for_trigger(trimmed) {
                self.watched_scans.insert(scan_pair);
            }
            if let Some(vk) = windows_vk_for_consumer_trigger(trimmed) {
                self.watched_vks.insert(vk);
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.watched_scans.is_empty() && self.watched_vks.is_empty()
    }

    /// Legacy compatibility helper used by unit tests.
    pub fn should_suppress(&self, vkey: u16, raw_flags: u16) -> bool {
        canonical_win_trigger(vkey, raw_flags)
            .is_some_and(|code| self.suppressed_triggers.contains(&code))
    }

    fn prune(&mut self, now_ms: u64) {
        let cutoff = now_ms.saturating_sub(self.window_ms);
        while let Some(&(ts, _, _, _)) = self.recent.front() {
            if ts < cutoff {
                self.recent.pop_front();
            } else {
                break;
            }
        }
    }

    pub fn record_raw_keyboard(
        &mut self,
        now_ms: u64,
        scan: u16,
        extended: bool,
        down: bool,
        is_remote: bool,
    ) -> bool {
        self.prune(now_ms);
        let key = WatchKey::Scan(scan, extended);
        // Did the hook let this very event through? Consume the mark (whatever the device) so a
        // later remote press cannot inherit it, and report a leak only for the accepted remote.
        let mut leaked = false;
        if let Some(idx) = self
            .passed
            .iter()
            .position(|&(_, k, d)| k == key && d == down)
        {
            self.passed.remove(idx);
            leaked = is_remote;
        }
        if self.recent.len() >= 128 {
            self.recent.pop_front();
        }
        self.recent.push_back((now_ms, key, down, is_remote));
        let held = if is_remote {
            &mut self.remote_held
        } else {
            &mut self.other_held
        };
        if down {
            held.insert(key);
        } else {
            held.remove(&key);
        }
        leaked
    }

    /// Remember that the hook passed a watched key to the foreground app.
    ///
    /// The matching Raw Input record arrives a few milliseconds later; if it belongs to the
    /// remote, the key reached both the app and Windows, which is what makes a mapped button act
    /// twice (the remote's Left moves the caret *and* the injected Volume Up fires).
    pub fn note_hook_pass(&mut self, now_ms: u64, key: WatchKey, down: bool) {
        let cutoff = now_ms.saturating_sub(HOOK_PASS_WINDOW_MS);
        while let Some(&(ts, _, _)) = self.passed.front() {
            if ts < cutoff {
                self.passed.pop_front();
            } else {
                break;
            }
        }
        if self.passed.len() >= 64 {
            self.passed.pop_front();
        }
        self.passed.push_back((now_ms, key, down));
    }

    pub fn record_raw_consumer(&mut self, now_ms: u64, trigger: &str, down: bool, is_remote: bool) {
        let Some(vk) = windows_vk_for_consumer_trigger(trigger) else {
            return;
        };
        self.prune(now_ms);
        let key = WatchKey::Vk(vk);
        if self.recent.len() >= 128 {
            self.recent.pop_front();
        }
        self.recent.push_back((now_ms, key, down, is_remote));
        let held = if is_remote {
            &mut self.remote_held
        } else {
            &mut self.other_held
        };
        if down {
            held.insert(key);
        } else {
            held.remove(&key);
        }
    }

    pub fn release_device(&mut self, is_remote: bool) {
        if is_remote {
            self.remote_held.clear();
        } else {
            self.other_held.clear();
        }
    }

    /// Forget that one key is still held by the remote.
    ///
    /// Used when a key-up was swallowed without ever producing a Raw Input record (the release is
    /// gone, so nothing will ever clear the entry) and when the owning device disappears.
    pub fn forget_key(&mut self, key: WatchKey) {
        self.remote_held.remove(&key);
    }

    /// Same as [`Self::forget_key`] for a trigger name (`hid:7:101`, `hid:12:233`, `win:...`).
    pub fn forget_trigger(&mut self, trigger: &str) {
        if let Some((scan, extended)) = windows_scan_for_trigger(trigger) {
            self.remote_held.remove(&WatchKey::Scan(scan, extended));
        }
        if let Some(vk) = windows_vk_for_consumer_trigger(trigger) {
            self.remote_held.remove(&WatchKey::Vk(vk));
        }
    }

    pub fn classify_hook_key(&self, vk: u16, scan: u16, flags: u32) -> Option<(WatchKey, bool)> {
        if (flags & (LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED)) != 0 {
            return None;
        }
        let down = (flags & LLKHF_UP) == 0;
        if self.watched_vks.contains(&vk) {
            return Some((WatchKey::Vk(vk), down));
        }
        if scan > 0 {
            let ext = (flags & LLKHF_EXTENDED) != 0;
            if self.watched_scans.contains(&(scan, ext)) {
                return Some((WatchKey::Scan(scan, ext), down));
            }
        }
        None
    }

    /// Decide from already-recorded `WM_INPUT` events:
    /// - `Some(true)` => proven remote key (SWALLOW)
    /// - `Some(false)` => proven non-remote key (PASS THROUGH)
    /// - `None` => no raw event correlated yet (wait briefly then fail-open to PASS THROUGH)
    pub fn decide_from_recorded(&mut self, now_ms: u64, key: WatchKey, down: bool) -> Option<bool> {
        self.decide_from_recorded_ex(now_ms, key, down, true)
            .map(HookVerdict::swallow)
    }

    /// Correlation with an explicit switch for the "still held" fallback.
    ///
    /// The hook must call this with `allow_held_fallback = false` first. The fallback answers
    /// from `remote_held` **immediately**, and swallowing immediately means Windows never
    /// generates the Raw Input record for that event: a key-up would be lost forever, leaving the
    /// key stuck down in both this filter and the engine. Only after giving Raw Input a bounded
    /// wait may the hook fall back.
    pub fn decide_from_recorded_ex(
        &mut self,
        now_ms: u64,
        key: WatchKey,
        down: bool,
        allow_held_fallback: bool,
    ) -> Option<HookVerdict> {
        self.prune(now_ms);
        if let Some(idx) = self
            .recent
            .iter()
            .position(|&(_, k, d, _)| k == key && d == down)
        {
            let (_, _, _, is_remote) = self.recent.remove(idx).unwrap();
            return Some(if is_remote {
                HookVerdict::RemoteRecord
            } else {
                HookVerdict::OtherRecord
            });
        }
        if !allow_held_fallback {
            return None;
        }
        if self.remote_held.contains(&key) && !self.other_held.contains(&key) {
            return Some(HookVerdict::HeldFallback);
        }
        if self.other_held.contains(&key) && !self.remote_held.contains(&key) {
            return Some(HookVerdict::OtherRecord);
        }
        None
    }
}

/// Outcome of matching one hook event against the recently recorded Raw Input events.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HookVerdict {
    /// A fresh Raw Input record proved the key comes from an accepted remote: swallow it.
    RemoteRecord,
    /// A fresh Raw Input record proved the key comes from another device: pass it through.
    OtherRecord,
    /// No fresh record; the key is still marked held by the remote. Swallow, but note that the
    /// matching Raw Input event will never arrive, so the release must be repaired by hand.
    HeldFallback,
}

impl HookVerdict {
    /// Whether the foreground app must not see this key.
    pub fn swallow(self) -> bool {
        !matches!(self, HookVerdict::OtherRecord)
    }

    /// Whether the answer came from the held set instead of a fresh Raw Input record.
    pub fn from_fallback(self) -> bool {
        matches!(self, HookVerdict::HeldFallback)
    }
}

/// Device instance ID behind a `RIDI_DEVICENAME` interface path:
/// `\\?\HID#VID_0416&PID_0602&MI_01#8&2feb92ea&0&0000#{4d1e55b2-…}` → `HID\VID_0416&PID_0602&MI_01\8&2feb92ea&0&0000`
/// (instance IDs never contain `#`; the last segment is the interface class GUID).
pub fn instance_id_from_interface_path(path: &str) -> Option<String> {
    let body = path.strip_prefix(r"\\?\").or_else(|| path.strip_prefix(r"\??\"))?;
    let (id, class) = body.rsplit_once('#')?;
    (class.starts_with('{') && !id.is_empty()).then(|| id.replace('#', "\\"))
}

/// The node that carries a Bluetooth remote's own name (as Windows Settings shows it, renames
/// included): `BTHLE\Dev_<address>` for LE, `BTHENUM\Dev_<address>` for Classic.
pub fn is_bluetooth_device_instance(instance_id: &str) -> bool {
    let up = instance_id.to_ascii_uppercase();
    up.starts_with(r"BTHLE\DEV_") || up.starts_with(r"BTHENUM\DEV_")
}

/// A device name read from Windows, or `None` when it is empty.
pub fn clean_device_name(raw: &str) -> Option<String> {
    let name = raw.trim_matches(|c: char| c == '\0' || c.is_whitespace());
    (!name.is_empty()).then(|| name.to_string())
}

#[cfg(test)]
mod device_name_tests {
    use super::*;

    #[test]
    fn interface_paths_map_to_instance_ids() {
        assert_eq!(
            instance_id_from_interface_path(
                r"\\?\HID#{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&0218d1_PID&9450_REV&011b_16074e42378b&Col01#a&2fbb4c6a&0&0000#{884b96c3-56ef-11d1-bc8c-00a0c91405dd}"
            )
            .as_deref(),
            Some(r"HID\{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&0218d1_PID&9450_REV&011b_16074e42378b&Col01\a&2fbb4c6a&0&0000")
        );
        assert_eq!(
            instance_id_from_interface_path(r"\\?\HID#VID_0416&PID_0602&MI_01#8&2feb92ea&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}").as_deref(),
            Some(r"HID\VID_0416&PID_0602&MI_01\8&2feb92ea&0&0000")
        );
        assert_eq!(instance_id_from_interface_path("HID#VID_0416"), None);
    }

    #[test]
    fn only_the_bluetooth_device_node_names_the_remote() {
        assert!(is_bluetooth_device_instance(r"BTHLE\Dev_16074e42378b\8&327f0ef6&0&16074e42378b"));
        assert!(is_bluetooth_device_instance(r"BTHENUM\DEV_001A7DDA7113\7&1&BLUETOOTHDEVICE_001A7DDA7113"));
        // The HID-over-GATT service node is named "Bluetooth Low Energy GATT compliant HID device".
        assert!(!is_bluetooth_device_instance(
            r"BTHLEDevice\{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&0218d1_PID&9450_REV&011b_16074e42378b\9&395279ed&0&0023"
        ));
        assert_eq!(clean_device_name(" Living Room Remote\0\0").as_deref(), Some("Living Room Remote"));
        assert_eq!(clean_device_name("\0"), None);
    }
}
