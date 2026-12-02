//! macOS keycode tables, CoreGraphics `CGEvent` input injection, and `CGSGetSymbolicHotKeyValue`.

use remotehub_core::model::MouseAction;

/// Map canonical 10RemoteHub key name to macOS virtual keycode (`kVK_*`).
pub fn mac_vk_code(name: &str) -> Option<u16> {
    let code = match name {
        "a" => 0x00,
        "s" => 0x01,
        "d" => 0x02,
        "f" => 0x03,
        "h" => 0x04,
        "g" => 0x05,
        "z" => 0x06,
        "x" => 0x07,
        "c" => 0x08,
        "v" => 0x09,
        "b" => 0x0B,
        "q" => 0x0C,
        "w" => 0x0D,
        "e" => 0x0E,
        "r" => 0x0F,
        "y" => 0x10,
        "t" => 0x11,
        "1" => 0x12,
        "2" => 0x13,
        "3" => 0x14,
        "4" => 0x15,
        "6" => 0x16,
        "5" => 0x17,
        "=" => 0x18,
        "9" => 0x19,
        "7" => 0x1A,
        "-" => 0x1B,
        "8" => 0x1C,
        "0" => 0x1D,
        "]" => 0x1E,
        "o" => 0x1F,
        "u" => 0x20,
        "[" => 0x21,
        "i" => 0x22,
        "p" => 0x23,
        "enter" => 0x24,
        "l" => 0x25,
        "j" => 0x26,
        "'" => 0x27,
        "k" => 0x28,
        ";" => 0x29,
        "\\" => 0x2A,
        "," => 0x2B,
        "/" => 0x2C,
        "n" => 0x2D,
        "m" => 0x2E,
        "." => 0x2F,
        "tab" => 0x30,
        "space" => 0x31,
        "`" => 0x32,
        "backspace" => 0x33,
        "esc" => 0x35,
        "cmd" => 0x37,
        "shift" => 0x38,
        "alt" => 0x3A,
        "ctrl" => 0x3B,
        "rshift" => 0x3C,
        "ralt" => 0x3D,
        "rctrl" => 0x3E,
        "rcmd" => 0x36,
        "f17" => 0x40,
        "f18" => 0x4F,
        "f19" => 0x50,
        "f20" => 0x5A,
        "f5" => 0x60,
        "f6" => 0x61,
        "f7" => 0x62,
        "f3" => 0x63,
        "f8" => 0x64,
        "f9" => 0x65,
        "f11" => 0x67,
        "f13" => 0x69,
        "f16" => 0x6A,
        "f14" => 0x6B,
        "f10" => 0x6D,
        "f12" => 0x6F,
        "f15" => 0x71,
        "insert" => 0x72,
        "home" => 0x73,
        "pageup" => 0x74,
        "delete" => 0x75,
        "f4" => 0x76,
        "end" => 0x77,
        "f2" => 0x78,
        "pagedown" => 0x79,
        "f1" => 0x7A,
        "left" => 0x7B,
        "right" => 0x7C,
        "down" => 0x7D,
        "up" => 0x7E,
        _ => return None,
    };
    Some(code)
}

/// Map macOS symbolic hotkey operation name to its CGS symbolic hotkey ID.
pub fn mac_symbolic_hotkey_id(op: &str) -> Option<u32> {
    match op {
        "menu_bar" => Some(7),
        "dock" => Some(8),
        "focus_next_window" => Some(9),
        "focus_toolbar" => Some(10),
        "focus_floating" => Some(11),
        "next_window" | "previous_window" => Some(27),
        "screenshot_full" => Some(28),
        "screenshot_full_clipboard" => Some(29),
        "screenshot_region" => Some(30),
        "screenshot_region_clipboard" => Some(31),
        "overview" => Some(32),
        "app_overview" => Some(33),
        "show_desktop" => Some(36),
        "toggle_dock" => Some(52),
        "status_menu" => Some(57),
        "previous_input" => Some(60),
        "next_input" => Some(61),
        "system_search" => Some(64),
        "finder_search" => Some(65),
        "space_left" => Some(79),
        "space_right" => Some(81),
        "screenshot" => Some(184),
        _ => None,
    }
}

/// Generic modifier mask plus the device-side bit real keyboards set (`NX_DEVICE{L,R}*KEYMASK`),
/// so apps that tell left from right Option / Command / Shift / Control see the intended side.
pub fn mac_modifier_flag(name: &str) -> u64 {
    match name {
        "shift" => 0x0002_0000 | 0x02,
        "ctrl" => 0x0004_0000 | 0x01,
        "alt" => 0x0008_0000 | 0x20,
        "cmd" => 0x0010_0000 | 0x08,
        "rshift" => 0x0002_0000 | 0x04,
        "rctrl" => 0x0004_0000 | 0x2000,
        "ralt" => 0x0008_0000 | 0x40,
        "rcmd" => 0x0010_0000 | 0x10,
        _ => 0,
    }
}

/// Bitmask index for each tracked held modifier key (`send_keys` -> `tap_keys` inheritance).
pub fn mac_modifier_bit(name: &str) -> u32 {
    match name {
        "shift" => 1 << 0,
        "ctrl" => 1 << 1,
        "alt" => 1 << 2,
        "cmd" => 1 << 3,
        "rshift" => 1 << 4,
        "rctrl" => 1 << 5,
        "ralt" => 1 << 6,
        "rcmd" => 1 << 7,
        _ => 0,
    }
}

/// Convert a bitmask of held modifiers into the exact CoreGraphics `CGEventFlags` mask.
pub fn mac_flags_from_held_bits(bits: u32) -> u64 {
    const NAMES: [&str; 8] = ["shift", "ctrl", "alt", "cmd", "rshift", "rctrl", "ralt", "rcmd"];
    let mut flags = 0u64;
    for (idx, name) in NAMES.iter().enumerate() {
        if (bits & (1u32 << idx)) != 0 {
            flags |= mac_modifier_flag(name);
        }
    }
    flags
}

/// Event order and flags for pressing (in order) or releasing (in reverse order) `keys`: every
/// event carries exactly the modifiers held after it, like real hardware. A released modifier's
/// own flag is cleared on its key-up; keeping it set makes apps that watch modifier state
/// (hold-to-talk input methods) believe the key is still held.
pub fn key_event_sequence(keys: &[String], down: bool) -> Vec<(&str, u64)> {
    // Recompute from the keys still held (not by clearing bits): left and right variants share
    // the generic mask, which must stay set while either side is held.
    let mut held: Vec<&str> = if down {
        Vec::new()
    } else {
        keys.iter().map(String::as_str).collect()
    };
    let ordered: Vec<&String> = if down {
        keys.iter().collect()
    } else {
        keys.iter().rev().collect()
    };
    ordered
        .into_iter()
        .map(|k| {
            if down {
                held.push(k.as_str());
            } else if let Some(pos) = held.iter().rposition(|h| *h == k.as_str()) {
                held.remove(pos);
            }
            let flags = held.iter().fold(0u64, |f, h| f | mac_modifier_flag(h));
            (k.as_str(), flags)
        })
        .collect()
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::time::{Duration, Instant};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGSize {
        width: f64,
        height: f64,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGRect {
        origin: CGPoint,
        size: CGSize,
    }

    const K_CG_HID_EVENT_TAP: u32 = 0;
    const K_CG_SCROLL_EVENT_UNIT_LINE: u32 = 1;

    const K_CG_EVENT_LEFT_MOUSE_DOWN: u32 = 1;
    const K_CG_EVENT_LEFT_MOUSE_UP: u32 = 2;
    const K_CG_EVENT_RIGHT_MOUSE_DOWN: u32 = 3;
    const K_CG_EVENT_RIGHT_MOUSE_UP: u32 = 4;
    const K_CG_EVENT_MOUSE_MOVED: u32 = 5;
    const K_CG_EVENT_LEFT_MOUSE_DRAGGED: u32 = 6;
    const K_CG_EVENT_OTHER_MOUSE_DOWN: u32 = 25;
    const K_CG_EVENT_OTHER_MOUSE_UP: u32 = 26;
    const K_CG_MOUSE_EVENT_CLICK_STATE: u32 = 1;
    const K_CG_MOUSE_EVENT_DELTA_X: u32 = 4;
    const K_CG_MOUSE_EVENT_DELTA_Y: u32 = 5;

    static LEFT_HELD: AtomicBool = AtomicBool::new(false);
    static LAST_LEFT_CLICK: Mutex<Option<(Instant, CGPoint, i64)>> = Mutex::new(None);
    /// Modifiers currently held via `send_keys(..., true)` (e.g. App Switcher `cmd`, Hold/Latch
    /// modifiers), so subsequent `tap_keys(["tab"])` / `tap_keys(["shift", "tab"])` /
    /// `tap_keys(["esc"])` inherit the held modifier flags instead of clearing them to 0!
    static HELD_MOD_BITS: AtomicU32 = AtomicU32::new(0);
    static LAST_MOD_DOWN: Mutex<Option<Instant>> = Mutex::new(None);

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreate(source: *const c_void) -> *mut c_void;
        fn CGEventGetLocation(event: *const c_void) -> CGPoint;
        fn CGGetActiveDisplayList(
            max_displays: u32,
            active_displays: *mut u32,
            display_count: *mut u32,
        ) -> i32;
        fn CGDisplayBounds(display: u32) -> CGRect;
        fn CGEventCreateKeyboardEvent(
            source: *const c_void,
            virtual_key: u16,
            key_down: bool,
        ) -> *mut c_void;
        fn CGEventSetFlags(event: *mut c_void, flags: u64);
        fn CGEventKeyboardSetUnicodeString(
            event: *mut c_void,
            string_length: usize,
            unicode_string: *const u16,
        );
        fn CGEventCreateScrollWheelEvent(
            source: *const c_void,
            units: u32,
            wheel_count: u32,
            wheel1: i32,
        ) -> *mut c_void;
        fn CGEventCreateMouseEvent(
            source: *const c_void,
            mouse_type: u32,
            mouse_cursor_position: CGPoint,
            mouse_button: u32,
        ) -> *mut c_void;
        fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
        fn CGEventPost(tap: u32, event: *mut c_void);
        fn CFRelease(cf: *const c_void);
        fn CGSGetSymbolicHotKeyValue(
            hot_key: u32,
            out_key_equivalent: *mut u16,
            out_virtual_key_code: *mut u16,
            out_modifiers: *mut u32,
        ) -> i32;
        fn CGSIsSymbolicHotKeyEnabled(hot_key: u32) -> bool;
    }

    /// Press or release `keys` with hardware-like flags (see [`key_event_sequence`]).
    pub fn send_keys(keys: &[String], down: bool) -> Result<(), String> {
        for (k, _) in key_event_sequence(keys, down) {
            let vk = mac_vk_code(k).ok_or_else(|| format!("macOS 不支持此按键：{k}"))?;
            let bit = mac_modifier_bit(k);
            let cur = HELD_MOD_BITS.load(Ordering::SeqCst);
            let next_bits = if bit != 0 {
                if down { cur | bit } else { cur & !bit }
            } else {
                cur
            };
            let held = mac_flags_from_held_bits(next_bits);
            unsafe {
                let ev = CGEventCreateKeyboardEvent(ptr::null(), vk, down);
                if ev.is_null() {
                    return Err("无法创建键盘事件，请确认已授予辅助功能权限".to_string());
                }
                CGEventSetFlags(ev, held);
                CGEventPost(K_CG_HID_EVENT_TAP, ev);
                CFRelease(ev);
            }
            if bit != 0 {
                if down {
                    HELD_MOD_BITS.fetch_or(bit, Ordering::SeqCst);
                    if let Ok(mut guard) = LAST_MOD_DOWN.lock() {
                        *guard = Some(Instant::now());
                    }
                } else {
                    HELD_MOD_BITS.fetch_and(!bit, Ordering::SeqCst);
                }
            }
        }
        Ok(())
    }

    pub fn tap_keys(keys: &[String]) -> Result<(), String> {
        let held_flags = mac_flags_from_held_bits(HELD_MOD_BITS.load(Ordering::SeqCst));
        let mut flags = held_flags;
        let mut main_keys = Vec::new();
        for k in keys {
            let f = mac_modifier_flag(k);
            if f != 0 {
                flags |= f;
            } else {
                main_keys.push(k.as_str());
            }
        }
        if main_keys.is_empty() {
            // Modifier-only tap (e.g. voice trigger chord `["alt"]`)
            send_keys(keys, true)?;
            std::thread::sleep(Duration::from_millis(25));
            return send_keys(keys, false);
        }
        // When a modifier was just pressed (e.g. App Switcher Cmd down -> Tab), give WindowServer
        // ~65 ms to latch the modifier state before tapping the main key, matching v0.3.2.
        if held_flags != 0 {
            if let Ok(guard) = LAST_MOD_DOWN.lock() {
                if let Some(at) = *guard {
                    let elapsed = at.elapsed();
                    let min_gap = Duration::from_millis(65);
                    if elapsed < min_gap {
                        std::thread::sleep(min_gap - elapsed);
                    }
                }
            }
        }
        for mk in main_keys {
            let vk = mac_vk_code(mk).ok_or_else(|| format!("macOS 不支持此按键：{mk}"))?;
            unsafe {
                let down = CGEventCreateKeyboardEvent(ptr::null(), vk, true);
                let up = CGEventCreateKeyboardEvent(ptr::null(), vk, false);
                if down.is_null() || up.is_null() {
                    if !down.is_null() {
                        CFRelease(down);
                    }
                    if !up.is_null() {
                        CFRelease(up);
                    }
                    return Err("无法发送组合键，请确认已授予辅助功能权限".to_string());
                }
                CGEventSetFlags(down, flags);
                CGEventSetFlags(up, flags);
                CGEventPost(K_CG_HID_EVENT_TAP, down);
                if held_flags != 0 {
                    std::thread::sleep(Duration::from_millis(25));
                }
                CGEventPost(K_CG_HID_EVENT_TAP, up);
                CFRelease(down);
                CFRelease(up);
            }
        }
        Ok(())
    }

    pub fn trigger_symbolic_hotkey(op: &str) -> Result<bool, String> {
        let Some(id) = mac_symbolic_hotkey_id(op) else {
            return Ok(false);
        };
        unsafe {
            if !CGSIsSymbolicHotKeyEnabled(id) {
                return Ok(false);
            }
            let mut equiv: u16 = 0;
            let mut vkey: u16 = 0;
            let mut mods: u32 = 0;
            if CGSGetSymbolicHotKeyValue(id, &mut equiv, &mut vkey, &mut mods) != 0 {
                return Ok(false);
            }
            let mut flags = u64::from(mods);
            if op == "previous_window" {
                flags |= mac_modifier_flag("shift");
            }
            let down = CGEventCreateKeyboardEvent(ptr::null(), vkey, true);
            let up = CGEventCreateKeyboardEvent(ptr::null(), vkey, false);
            if down.is_null() || up.is_null() {
                return Err("无法发送系统快捷键，请确认已授予辅助功能权限".to_string());
            }
            CGEventSetFlags(down, flags);
            CGEventSetFlags(up, flags);
            CGEventPost(K_CG_HID_EVENT_TAP, down);
            CGEventPost(K_CG_HID_EVENT_TAP, up);
            CFRelease(down);
            CFRelease(up);
        }
        Ok(true)
    }

    pub fn scroll(lines: i32) -> Result<(), String> {
        unsafe {
            let ev = CGEventCreateScrollWheelEvent(
                ptr::null(),
                K_CG_SCROLL_EVENT_UNIT_LINE,
                1,
                lines,
            );
            if ev.is_null() {
                return Err("无法发送滚轮事件".to_string());
            }
            CGEventPost(K_CG_HID_EVENT_TAP, ev);
            CFRelease(ev);
        }
        Ok(())
    }

    fn current_mouse_pos() -> CGPoint {
        unsafe {
            let ev = CGEventCreate(ptr::null());
            if ev.is_null() {
                return CGPoint { x: 0.0, y: 0.0 };
            }
            let p = CGEventGetLocation(ev);
            CFRelease(ev);
            p
        }
    }

    fn clamp_to_active_displays(target: CGPoint) -> CGPoint {
        let mut displays = [0u32; 16];
        let mut count = 0u32;
        let rc = unsafe {
            CGGetActiveDisplayList(
                displays.len() as u32,
                displays.as_mut_ptr(),
                &mut count,
            )
        };
        if rc != 0 || count == 0 {
            return target;
        }
        let n = (count as usize).min(displays.len());
        let mut best = target;
        let mut best_dist_sq = f64::INFINITY;
        for &d in &displays[..n] {
            let rect = unsafe { CGDisplayBounds(d) };
            if rect.size.width <= 0.0 || rect.size.height <= 0.0 {
                continue;
            }
            let min_x = rect.origin.x;
            let max_x = rect.origin.x + (rect.size.width - 1.0).max(0.0);
            let min_y = rect.origin.y;
            let max_y = rect.origin.y + (rect.size.height - 1.0).max(0.0);
            let cx = target.x.clamp(min_x, max_x);
            let cy = target.y.clamp(min_y, max_y);
            let dx = target.x - cx;
            let dy = target.y - cy;
            let dist_sq = dx * dx + dy * dy;
            if dist_sq == 0.0 {
                return target;
            }
            if dist_sq < best_dist_sq {
                best_dist_sq = dist_sq;
                best = CGPoint { x: cx, y: cy };
            }
        }
        best
    }

    pub fn mouse_button(button: MouseAction, down: bool) -> Result<(), String> {
        let is_left = matches!(button, MouseAction::Left | MouseAction::LeftDouble);
        let (ev_type, btn_num) = match (button, down) {
            (MouseAction::Left | MouseAction::LeftDouble, true) => (K_CG_EVENT_LEFT_MOUSE_DOWN, 0),
            (MouseAction::Left | MouseAction::LeftDouble, false) => (K_CG_EVENT_LEFT_MOUSE_UP, 0),
            (MouseAction::Right, true) => (K_CG_EVENT_RIGHT_MOUSE_DOWN, 1),
            (MouseAction::Right, false) => (K_CG_EVENT_RIGHT_MOUSE_UP, 1),
            (MouseAction::Middle, true) => (K_CG_EVENT_OTHER_MOUSE_DOWN, 2),
            (MouseAction::Middle, false) => (K_CG_EVENT_OTHER_MOUSE_UP, 2),
        };
        let pos = current_mouse_pos();
        let click_state = if is_left {
            let mut guard = LAST_LEFT_CLICK.lock().unwrap_or_else(|e| e.into_inner());
            let now = Instant::now();
            if down {
                let next = match *guard {
                    Some((prev_at, prev_pos, prev_count))
                        if now.duration_since(prev_at) <= Duration::from_millis(450)
                            && (pos.x - prev_pos.x).hypot(pos.y - prev_pos.y) <= 8.0 =>
                    {
                        (prev_count + 1).min(3)
                    }
                    _ => 1,
                };
                *guard = Some((now, pos, next));
                Some(next)
            } else {
                let count = match *guard {
                    Some((_, _, prev_count)) => {
                        *guard = Some((now, pos, prev_count));
                        prev_count
                    }
                    None => 1,
                };
                Some(count)
            }
        } else {
            None
        };
        unsafe {
            let ev = CGEventCreateMouseEvent(ptr::null(), ev_type, pos, btn_num);
            if ev.is_null() {
                return Err("无法发送鼠标事件".to_string());
            }
            if let Some(cs) = click_state {
                CGEventSetIntegerValueField(ev, K_CG_MOUSE_EVENT_CLICK_STATE, cs);
            }
            CGEventPost(K_CG_HID_EVENT_TAP, ev);
            CFRelease(ev);
        }
        if is_left {
            LEFT_HELD.store(down, Ordering::SeqCst);
        }
        Ok(())
    }

    pub fn move_mouse_delta(dx: i32, dy: i32) -> Result<(), String> {
        if dx == 0 && dy == 0 {
            return Ok(());
        }
        let cur = current_mouse_pos();
        let next = clamp_to_active_displays(CGPoint {
            x: cur.x + f64::from(dx),
            y: cur.y + f64::from(dy),
        });
        let dragging = LEFT_HELD.load(Ordering::SeqCst);
        let ev_type = if dragging {
            K_CG_EVENT_LEFT_MOUSE_DRAGGED
        } else {
            K_CG_EVENT_MOUSE_MOVED
        };
        unsafe {
            let ev = CGEventCreateMouseEvent(ptr::null(), ev_type, next, 0);
            if ev.is_null() {
                return Err("无法发送鼠标移动事件".to_string());
            }
            CGEventSetIntegerValueField(ev, K_CG_MOUSE_EVENT_DELTA_X, i64::from(dx));
            CGEventSetIntegerValueField(ev, K_CG_MOUSE_EVENT_DELTA_Y, i64::from(dy));
            CGEventPost(K_CG_HID_EVENT_TAP, ev);
            CFRelease(ev);
        }
        Ok(())
    }

    pub fn mouse_double_click() -> Result<(), String> {
        LEFT_HELD.store(false, Ordering::SeqCst);
        if let Ok(mut guard) = LAST_LEFT_CLICK.lock() {
            *guard = None;
        }
        let pos = current_mouse_pos();
        unsafe {
            for click_state in [1i64, 2i64] {
                let d = CGEventCreateMouseEvent(ptr::null(), K_CG_EVENT_LEFT_MOUSE_DOWN, pos, 0);
                let u = CGEventCreateMouseEvent(ptr::null(), K_CG_EVENT_LEFT_MOUSE_UP, pos, 0);
                if d.is_null() || u.is_null() {
                    return Err("无法发送鼠标双击事件".to_string());
                }
                CGEventSetIntegerValueField(d, K_CG_MOUSE_EVENT_CLICK_STATE, click_state);
                CGEventSetIntegerValueField(u, K_CG_MOUSE_EVENT_CLICK_STATE, click_state);
                CGEventPost(K_CG_HID_EVENT_TAP, d);
                CGEventPost(K_CG_HID_EVENT_TAP, u);
                CFRelease(d);
                CFRelease(u);
            }
        }
        Ok(())
    }

    pub fn type_text(text: &str, enter: bool) -> Result<(), String> {
        // Line breaks typed as characters do not become new lines in every app: multi-line text
        // is pasted like v0.3.1 `input_text` (it stays on the clipboard).
        if text.contains(['\n', '\r']) {
            paste_text(text)?;
        } else {
            type_chars(text)?;
        }
        if enter {
            tap_keys(&["enter".to_string()])?;
        }
        Ok(())
    }

    fn paste_text(text: &str) -> Result<(), String> {
        use std::io::Write;
        use std::process::{Command, Stdio};
        let mut child = Command::new("/usr/bin/pbcopy")
            .env("LC_CTYPE", "UTF-8")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("无法写入剪贴板：{e}"))?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(text.as_bytes())
                .map_err(|e| format!("无法写入剪贴板：{e}"))?;
        }
        let status = child.wait().map_err(|e| format!("无法写入剪贴板：{e}"))?;
        if !status.success() {
            return Err("无法写入剪贴板".to_string());
        }
        tap_keys(&["cmd".to_string(), "v".to_string()])
    }

    /// Unicode keyboard events of up to 16 UTF-16 units, never splitting a surrogate pair.
    fn type_chars(text: &str) -> Result<(), String> {
        let mut chunks: Vec<Vec<u16>> = Vec::new();
        let mut buf = [0u16; 2];
        for ch in text.chars() {
            let units = ch.encode_utf16(&mut buf);
            match chunks.last_mut() {
                Some(last) if last.len() + units.len() <= 16 => last.extend_from_slice(units),
                _ => chunks.push(units.to_vec()),
            }
        }
        for chunk in &chunks {
            unsafe {
                let down = CGEventCreateKeyboardEvent(ptr::null(), 0, true);
                let up = CGEventCreateKeyboardEvent(ptr::null(), 0, false);
                if down.is_null() || up.is_null() {
                    return Err("无法输入文字，请检查辅助功能权限".to_string());
                }
                CGEventKeyboardSetUnicodeString(down, chunk.len(), chunk.as_ptr());
                CGEventKeyboardSetUnicodeString(up, chunk.len(), chunk.as_ptr());
                CGEventPost(K_CG_HID_EVENT_TAP, down);
                CGEventPost(K_CG_HID_EVENT_TAP, up);
                CFRelease(down);
                CFRelease(up);
            }
        }
        Ok(())
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> u8;
    }

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const std::ffi::c_char) -> *mut c_void;
        fn sel_registerName(name: *const std::ffi::c_char) -> *mut c_void;
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
        fn objc_msgSend();
    }

    fn nx_media_key_code(op: &str) -> Option<isize> {
        // Apple <IOKit/hidsystem/ev_keymap.h> NX_KEYTYPE_* constants
        match op {
            "volume_up" => Some(0),      // NX_KEYTYPE_SOUND_UP
            "volume_down" => Some(1),    // NX_KEYTYPE_SOUND_DOWN
            "mute" => Some(7),           // NX_KEYTYPE_MUTE
            "play_pause" => Some(16),    // NX_KEYTYPE_PLAY
            "next_track" => Some(17),    // NX_KEYTYPE_NEXT
            "previous_track" => Some(18), // NX_KEYTYPE_PREVIOUS
            _ => None,
        }
    }

    pub fn send_media(op: &str) -> Result<(), String> {
        let nx_key = nx_media_key_code(op).ok_or_else(|| format!("未知媒体操作：{op}"))?;
        unsafe {
            if AXIsProcessTrusted() == 0 {
                return Err("请在系统设置中允许 10RemoteHub 的辅助功能权限".to_string());
            }
            let pool = objc_autoreleasePoolPush();
            let ns_event_cls = objc_getClass(c"NSEvent".as_ptr());
            let sel_other = sel_registerName(
                c"otherEventWithType:location:modifierFlags:timestamp:windowNumber:context:subtype:data1:data2:"
                    .as_ptr(),
            );
            let sel_cgevent = sel_registerName(c"CGEvent".as_ptr());
            if ns_event_cls.is_null() || sel_other.is_null() || sel_cgevent.is_null() {
                objc_autoreleasePoolPop(pool);
                return Err("无法初始化 macOS 媒体键事件".to_string());
            }
            type MsgOtherEvent = unsafe extern "C" fn(
                *mut c_void,
                *mut c_void,
                usize,
                CGPoint,
                usize,
                f64,
                isize,
                *mut c_void,
                i16,
                isize,
                isize,
            ) -> *mut c_void;
            type MsgPtr0 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
            let send_other: MsgOtherEvent = std::mem::transmute(objc_msgSend as *const ());
            let send_ptr0: MsgPtr0 = std::mem::transmute(objc_msgSend as *const ());

            // NSEventTypeSystemDefined = 14, subtype = 8 (NX_SUBTYPE_AUX_CONTROL_BUTTONS)
            for flags in [0x0A00usize, 0x0B00usize] {
                let data1 = (nx_key << 16) | (flags as isize);
                let ev = send_other(
                    ns_event_cls,
                    sel_other,
                    14,
                    CGPoint { x: 0.0, y: 0.0 },
                    flags,
                    0.0,
                    0,
                    ptr::null_mut(),
                    8,
                    data1,
                    -1,
                );
                if !ev.is_null() {
                    let cg_ev = send_ptr0(ev, sel_cgevent);
                    if !cg_ev.is_null() {
                        CGEventPost(K_CG_HID_EVENT_TAP, cg_ev);
                    }
                }
            }
            objc_autoreleasePoolPop(pool);
        }
        Ok(())
    }

    pub fn frontmost_bundle_id() -> Option<String> {
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let ws_cls = objc_getClass(c"NSWorkspace".as_ptr());
            if ws_cls.is_null() {
                objc_autoreleasePoolPop(pool);
                return None;
            }
            type MsgPtr0 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
            type MsgUtf8 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *const std::ffi::c_char;
            let send_ptr0: MsgPtr0 = std::mem::transmute(objc_msgSend as *const ());
            let send_utf8: MsgUtf8 = std::mem::transmute(objc_msgSend as *const ());

            let ws = send_ptr0(ws_cls, sel_registerName(c"sharedWorkspace".as_ptr()));
            if ws.is_null() {
                objc_autoreleasePoolPop(pool);
                return None;
            }
            let app = send_ptr0(ws, sel_registerName(c"frontmostApplication".as_ptr()));
            if app.is_null() {
                objc_autoreleasePoolPop(pool);
                return None;
            }
            let bid = send_ptr0(app, sel_registerName(c"bundleIdentifier".as_ptr()));
            let out = if bid.is_null() {
                None
            } else {
                let cstr = send_utf8(bid, sel_registerName(c"UTF8String".as_ptr()));
                if cstr.is_null() {
                    None
                } else {
                    let s = std::ffi::CStr::from_ptr(cstr).to_string_lossy().trim().to_string();
                    (!s.is_empty()).then_some(s)
                }
            };
            objc_autoreleasePoolPop(pool);
            out
        }
    }
}

pub fn cg_send_media(op: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        native::send_media(op)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = op;
        Err("仅支持 macOS".to_string())
    }
}

pub fn mac_frontmost_bundle_id() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        native::frontmost_bundle_id()
    }
    #[cfg(not(target_os = "macos"))]
    {
        None
    }
}

pub fn cg_send_keys(keys: &[String], down: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        native::send_keys(keys, down)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (keys, down);
        Err("仅支持 macOS".to_string())
    }
}

pub fn cg_tap_keys(keys: &[String]) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        native::tap_keys(keys)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = keys;
        Err("仅支持 macOS".to_string())
    }
}

pub fn cg_symbolic_hotkey(op: &str) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        native::trigger_symbolic_hotkey(op)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = op;
        Ok(false)
    }
}

/// System Settings 「自然滚动」 (`com.apple.swipescrolldirection`, on unless set to false).
/// Read at most every 2 s: a long-press repeat scrolls every 80 ms.
pub fn natural_scrolling() -> bool {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, bool)>> = Mutex::new(None);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, value)) = *cache {
        if at.elapsed() < Duration::from_secs(2) {
            return value;
        }
    }
    let value = std::process::Command::new("/usr/bin/defaults")
        .args(["read", "-g", "com.apple.swipescrolldirection"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() != "0")
        .unwrap_or(true);
    *cache = Some((Instant::now(), value));
    value
}

/// Wheel lines for 「向上/向下滚动」. Posted scroll events are flipped by 「自然滚动」 like a
/// real wheel, so undo that: 向上滚动 always moves toward the top of the document
/// (2026-11-28 mapping e2e: they went the wrong way with 自然滚动 on).
pub fn scroll_wheel_lines(up: bool, natural: bool) -> i32 {
    let toward_top = if natural { -4 } else { 4 };
    if up { toward_top } else { -toward_top }
}

pub fn cg_scroll(up: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        native::scroll(scroll_wheel_lines(up, natural_scrolling()))
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = up;
        Err("仅支持 macOS".to_string())
    }
}

pub fn cg_mouse_button(button: MouseAction, down: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        native::mouse_button(button, down)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (button, down);
        Err("仅支持 macOS".to_string())
    }
}

pub fn cg_mouse_double_click() -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        native::mouse_double_click()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("仅支持 macOS".to_string())
    }
}

pub fn cg_move_mouse_delta(dx: i32, dy: i32) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        native::move_mouse_delta(dx, dy)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (dx, dy);
        Err("仅支持 macOS".to_string())
    }
}

pub fn cg_type_text(text: &str, enter: bool) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        native::type_text(text, enter)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (text, enter);
        Err("仅支持 macOS".to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scroll_up_moves_toward_the_top_with_either_scroll_direction() {
        // Same sign convention as the chat history pager (mac_chat_focus::scroll_history).
        assert_eq!(scroll_wheel_lines(true, true), -4);
        assert_eq!(scroll_wheel_lines(false, true), 4);
        assert_eq!(scroll_wheel_lines(true, false), 4);
        assert_eq!(scroll_wheel_lines(false, false), -4);
    }

    fn keys(list: &[&str]) -> Vec<String> {
        list.iter().map(|k| k.to_string()).collect()
    }

    #[test]
    fn modifier_flags_follow_hardware_on_press_and_release() {
        let alt = mac_modifier_flag("alt");
        let cmd = mac_modifier_flag("cmd");
        // Hold-to-talk trigger: the Option key-up must clear the Option flag.
        assert_eq!(key_event_sequence(&keys(&["alt"]), true), vec![("alt", alt)]);
        assert_eq!(key_event_sequence(&keys(&["alt"]), false), vec![("alt", 0)]);
        // Chord: modifiers accumulate on press, drop in reverse on release.
        assert_eq!(
            key_event_sequence(&keys(&["cmd", "alt", "space"]), true),
            vec![("cmd", cmd), ("alt", cmd | alt), ("space", cmd | alt)]
        );
        assert_eq!(
            key_event_sequence(&keys(&["cmd", "alt", "space"]), false),
            vec![("space", cmd | alt), ("alt", cmd), ("cmd", 0)]
        );
    }

    #[test]
    fn right_modifiers_use_right_key_codes_and_device_bits() {
        assert_eq!(mac_vk_code("ralt"), Some(0x3D));
        assert_eq!(mac_vk_code("rcmd"), Some(0x36));
        let ralt = mac_modifier_flag("ralt");
        assert_eq!(ralt & 0x0008_0000, 0x0008_0000);
        assert_eq!(ralt & 0x40, 0x40);
        assert_eq!(mac_modifier_flag("alt") & 0x40, 0);
        assert_eq!(key_event_sequence(&keys(&["ralt"]), false), vec![("ralt", 0)]);
        // Releasing one side keeps the generic Option mask while the other side is held.
        let both = keys(&["alt", "ralt"]);
        let seq = key_event_sequence(&both, false);
        assert_eq!(seq[0], ("ralt", mac_modifier_flag("alt")));
        assert_eq!(seq[1], ("alt", 0));
    }

    #[test]
    fn held_modifier_bits_reconstruct_flags_for_app_switcher_and_holds() {
        let cmd_bit = mac_modifier_bit("cmd");
        let shift_bit = mac_modifier_bit("shift");
        assert_ne!(cmd_bit, 0);
        assert_eq!(mac_flags_from_held_bits(0), 0);
        assert_eq!(mac_flags_from_held_bits(cmd_bit), mac_modifier_flag("cmd"));
        assert_eq!(
            mac_flags_from_held_bits(cmd_bit | shift_bit),
            mac_modifier_flag("cmd") | mac_modifier_flag("shift")
        );
        assert_eq!(mac_flags_from_held_bits(cmd_bit & !cmd_bit), 0);
    }
}
