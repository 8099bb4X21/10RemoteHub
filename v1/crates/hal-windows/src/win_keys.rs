//! Complete Windows Virtual-Key table and live Win32 `SendInput` injector.

use remotehub_core::model::MouseAction;

/// Map canonical 10RemoteHub key name to Win32 Virtual-Key code (`VK_*`).
pub fn win_vk_code(name: &str) -> Option<(u16, bool /* extended */)> {
    if name.len() == 1 {
        let b = name.as_bytes()[0];
        if b.is_ascii_lowercase() {
            return Some((0x41 + u16::from(b - b'a'), false));
        }
        if b.is_ascii_digit() {
            return Some((0x30 + u16::from(b - b'0'), false));
        }
    }
    if let Some(rest) = name.strip_prefix('f') {
        if let Ok(n) = rest.parse::<u16>() {
            if (1..=24).contains(&n) {
                return Some((0x70 + (n - 1), false));
            }
        }
    }
    let pair = match name {
        "-" => (0xBD, false),
        "=" => (0xBB, false),
        "[" => (0xDB, false),
        "]" => (0xDD, false),
        "\\" => (0xDC, false),
        ";" => (0xBA, false),
        "'" => (0xDE, false),
        "," => (0xBC, false),
        "." => (0xBE, false),
        "/" => (0xBF, false),
        "`" => (0xC0, false),
        "backspace" => (0x08, false),
        "tab" => (0x09, false),
        "enter" => (0x0D, false),
        "shift" => (0x10, false),
        "ctrl" => (0x11, false),
        "alt" => (0x12, false),
        "rshift" => (0xA1, false), // VK_RSHIFT
        "rctrl" => (0xA3, true),   // VK_RCONTROL
        "ralt" => (0xA5, true),    // VK_RMENU
        "rcmd" => (0x5C, true),    // VK_RWIN
        "esc" => (0x1B, false),
        "space" => (0x20, false),
        "pageup" => (0x21, true),
        "pagedown" => (0x22, true),
        "end" => (0x23, true),
        "home" => (0x24, true),
        "left" => (0x25, true),
        "up" => (0x26, true),
        "right" => (0x27, true),
        "down" => (0x28, true),
        "print_screen" => (0x2C, true),
        "insert" => (0x2D, true),
        "delete" => (0x2E, true),
        "cmd" => (0x5B, true), // VK_LWIN
        "menu" => (0x5D, true),
        _ => return None,
    };
    Some(pair)
}

pub fn win_media_vk(op: &str) -> Option<u16> {
    match op {
        "mute" => Some(0xAD),
        "volume_down" => Some(0xAE),
        "volume_up" => Some(0xAF),
        "next_track" => Some(0xB0),
        "previous_track" => Some(0xB1),
        "play_pause" => Some(0xB3),
        _ => None,
    }
}

#[cfg(target_os = "windows")]
mod native {
    use super::*;
    use std::mem::size_of;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    /// Tracks whether `Alt` is held via `send_keys` (e.g. App Switcher) so `tap_keys(["tab"])`
    /// honours the v0.3.2 `Alt down -> 70ms settle -> Tab down -> 25ms hold -> Tab up` timing
    /// instead of firing a 0-ms single-batch SendInput that Windows 10/11 frequently drops.
    static ALT_HELD: AtomicBool = AtomicBool::new(false);
    static LAST_ALT_DOWN: Mutex<Option<Instant>> = Mutex::new(None);
    use remotehub_core::trace::TraceLevel;
    use remotehub_core::trace_log;
    use windows_sys::Win32::Foundation::GetLastError;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
        KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
        MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
        MOUSEEVENTF_RIGHTUP, MAPVK_VK_TO_VSC, MOUSEEVENTF_WHEEL, MOUSEINPUT, MapVirtualKeyW,
        SendInput,
    };

    /// Send one batch and trace both the outcome and the window it was aimed at.
    ///
    /// `op` names the caller (`tap`, `send`, `media`, `mouse`, ...) so the trace can tell a key
    /// chord apart from a cursor move. The foreground snapshot matters because `SendInput` has no
    /// reliable UIPI error: a refused batch can look exactly like a delivered one.
    fn send_inputs(inputs: &[INPUT], op: &str) -> Result<(), String> {
        if inputs.is_empty() {
            return Ok(());
        }
        let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) };
        if sent == 0 {
            let err = unsafe { GetLastError() };
            trace_log!(
                TraceLevel::Warn, "inject_fail",
                "op" => op,
                "want" => inputs.len(),
                "err" => format!("{err:#x}"),
                "fg" => crate::win_fg::foreground_snapshot(),
                "mods" => crate::win_fg::modifier_state()
            );
            return Err("无法发送按键（可能目标窗口具有更高权限，请以管理员身份运行或切换窗口）".to_string());
        }
        if (sent as usize) < inputs.len() {
            trace_log!(
                TraceLevel::Warn, "inject_partial",
                "op" => op,
                "want" => inputs.len(),
                "sent" => sent,
                "fg" => crate::win_fg::foreground_snapshot()
            );
        } else {
            trace_log!(
                TraceLevel::Debug, "inject_ok",
                "op" => op,
                "want" => inputs.len(),
                "fg" => crate::win_fg::foreground_snapshot(),
                "mods" => crate::win_fg::modifier_state()
            );
        }
        Ok(())
    }

    fn key_input(vk: u16, extended: bool, down: bool) -> INPUT {
        let mut flags = 0u32;
        if extended {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        if !down {
            flags |= KEYEVENTF_KEYUP;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    // Real keyboards report a scan code too; apps and IMEs that read it from
                    // the key message otherwise see 0.
                    wScan: unsafe { MapVirtualKeyW(u32::from(vk), MAPVK_VK_TO_VSC) } as u16,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        }
    }

    pub fn send_keys(keys: &[String], down: bool) -> Result<(), String> {
        let mut batch = Vec::with_capacity(keys.len());
        let ordered: Vec<&String> = if down {
            keys.iter().collect()
        } else {
            keys.iter().rev().collect()
        };
        let touches_alt = ordered.iter().any(|k| matches!(k.as_str(), "alt" | "ralt"));
        for k in ordered {
            let (vk, ext) = win_vk_code(k).ok_or_else(|| format!("Windows 不支持此按键：{k}"))?;
            batch.push(key_input(vk, ext, down));
        }
        trace_log!(
            TraceLevel::Debug, "send_keys",
            "down" => down,
            "keys" => keys.join("+"),
            "alt_held" => ALT_HELD.load(Ordering::SeqCst)
        );
        send_inputs(&batch, "send")?;
        if touches_alt {
            ALT_HELD.store(down, Ordering::SeqCst);
            if down {
                if let Ok(mut guard) = LAST_ALT_DOWN.lock() {
                    *guard = Some(Instant::now());
                }
            }
        }
        Ok(())
    }

    pub fn tap_keys(keys: &[String]) -> Result<(), String> {
        let mut parsed = Vec::with_capacity(keys.len());
        for k in keys {
            parsed.push(win_vk_code(k).ok_or_else(|| format!("Windows 不支持此按键：{k}"))?);
        }
        trace_log!(
            TraceLevel::Debug, "tap_keys",
            "keys" => keys.join("+"),
            "slow_path" => ALT_HELD.load(Ordering::SeqCst)
        );
        if ALT_HELD.load(Ordering::SeqCst) {
            if let Ok(guard) = LAST_ALT_DOWN.lock() {
                if let Some(at) = *guard {
                    let elapsed = at.elapsed();
                    let min_gap = Duration::from_millis(70);
                    if elapsed < min_gap {
                        std::thread::sleep(min_gap - elapsed);
                    }
                }
            }
            let downs: Vec<INPUT> = parsed
                .iter()
                .map(|&(vk, ext)| key_input(vk, ext, true))
                .collect();
            let ups: Vec<INPUT> = parsed
                .iter()
                .rev()
                .map(|&(vk, ext)| key_input(vk, ext, false))
                .collect();
            send_inputs(&downs, "tap_down")?;
            std::thread::sleep(Duration::from_millis(25));
            return send_inputs(&ups, "tap_up");
        }
        let mut batch = Vec::with_capacity(keys.len() * 2);
        for &(vk, ext) in &parsed {
            batch.push(key_input(vk, ext, true));
        }
        for &(vk, ext) in parsed.iter().rev() {
            batch.push(key_input(vk, ext, false));
        }
        send_inputs(&batch, "tap")
    }

    pub fn send_media(op: &str) -> Result<(), String> {
        let vk = win_media_vk(op).ok_or_else(|| format!("未知媒体操作：{op}"))?;
        trace_log!(TraceLevel::Debug, "send_media", "op" => op);
        let batch = [key_input(vk, true, true), key_input(vk, true, false)];
        send_inputs(&batch, "media")
    }

    pub fn scroll(up: bool) -> Result<(), String> {
        let delta: i32 = if up { 360 } else { -360 };
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: delta as u32,
                    dwFlags: MOUSEEVENTF_WHEEL,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        send_inputs(&[input], "scroll")
    }

    pub fn mouse_button(button: MouseAction, down: bool) -> Result<(), String> {
        let flag = match (button, down) {
            (MouseAction::Left | MouseAction::LeftDouble, true) => MOUSEEVENTF_LEFTDOWN,
            (MouseAction::Left | MouseAction::LeftDouble, false) => MOUSEEVENTF_LEFTUP,
            (MouseAction::Right, true) => MOUSEEVENTF_RIGHTDOWN,
            (MouseAction::Right, false) => MOUSEEVENTF_RIGHTUP,
            (MouseAction::Middle, true) => MOUSEEVENTF_MIDDLEDOWN,
            (MouseAction::Middle, false) => MOUSEEVENTF_MIDDLEUP,
        };
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx: 0,
                    dy: 0,
                    mouseData: 0,
                    dwFlags: flag,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        send_inputs(&[input], "mouse")
    }

    pub fn mouse_double_click() -> Result<(), String> {
        for _ in 0..2 {
            mouse_button(MouseAction::Left, true)?;
            mouse_button(MouseAction::Left, false)?;
        }
        Ok(())
    }

    pub fn move_mouse_delta(dx: i32, dy: i32) -> Result<(), String> {
        if dx == 0 && dy == 0 {
            return Ok(());
        }
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    dx,
                    dy,
                    mouseData: 0,
                    dwFlags: MOUSEEVENTF_MOVE,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        send_inputs(&[input], "mouse_move")
    }

    /// Put `text` on the clipboard as `CF_UNICODETEXT`.
    fn set_clipboard_text(text: &str) -> Result<(), String> {
        use windows_sys::Win32::Foundation::GlobalFree;
        use windows_sys::Win32::System::DataExchange::{
            CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
        };
        use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
        const CF_UNICODETEXT: u32 = 13;
        let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        unsafe {
            // Another program may hold the clipboard for a moment.
            let mut opened = false;
            for _ in 0..10 {
                if OpenClipboard(std::ptr::null_mut()) != 0 {
                    opened = true;
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            if !opened {
                return Err("剪贴板正被其他程序占用，请稍后再试".to_string());
            }
            let result = (|| {
                EmptyClipboard();
                let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
                if mem.is_null() {
                    return Err("无法写入剪贴板".to_string());
                }
                let dst = GlobalLock(mem) as *mut u16;
                if dst.is_null() {
                    GlobalFree(mem);
                    return Err("无法写入剪贴板".to_string());
                }
                std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
                GlobalUnlock(mem);
                // The clipboard owns the memory once accepted.
                if SetClipboardData(CF_UNICODETEXT, mem).is_null() {
                    GlobalFree(mem);
                    return Err("无法写入剪贴板".to_string());
                }
                Ok(())
            })();
            CloseClipboard();
            result
        }
    }

    pub fn type_text(text: &str, enter: bool) -> Result<(), String> {
        // Text content is never logged: only its shape, so a trace can still tell an empty string
        // from a pasted paragraph and a single line from a multi-line clipboard fallback.
        trace_log!(
            TraceLevel::Info, "type_text",
            "shape" => remotehub_core::trace::text_shape(text),
            "path" => if text.contains(['\n', '\r']) { "clipboard" } else { "unicode" },
            "enter" => enter
        );
        // Line breaks typed as characters do not become new lines in browsers and chat boxes:
        // multi-line text is pasted like v0.3.1 `input_text` (it stays on the clipboard).
        if text.contains(['\n', '\r']) {
            set_clipboard_text(text)?;
            tap_keys(&["ctrl".to_string(), "v".to_string()])?;
            if enter {
                tap_keys(&["enter".to_string()])?;
            }
            return Ok(());
        }
        let mut batch = Vec::with_capacity(text.len() * 2 + 2);
        for unit in text.encode_utf16() {
            batch.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
            batch.push(INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: 0,
                        wScan: unit,
                        dwFlags: KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            });
        }
        send_inputs(&batch, "text")?;
        if enter {
            tap_keys(&["enter".to_string()])?;
        }
        Ok(())
    }
}

pub fn win_send_keys(keys: &[String], down: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        native::send_keys(keys, down)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (keys, down);
        Err("仅支持 Windows".to_string())
    }
}

pub fn win_tap_keys(keys: &[String]) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        native::tap_keys(keys)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = keys;
        Err("仅支持 Windows".to_string())
    }
}

pub fn win_send_media(op: &str) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        native::send_media(op)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = op;
        Err("仅支持 Windows".to_string())
    }
}

pub fn win_scroll(up: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        native::scroll(up)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = up;
        Err("仅支持 Windows".to_string())
    }
}

pub fn win_mouse_button(button: MouseAction, down: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        native::mouse_button(button, down)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (button, down);
        Err("仅支持 Windows".to_string())
    }
}

pub fn win_mouse_double_click() -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        native::mouse_double_click()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("仅支持 Windows".to_string())
    }
}

pub fn win_move_mouse_delta(dx: i32, dy: i32) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        native::move_mouse_delta(dx, dy)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (dx, dy);
        Err("仅支持 Windows".to_string())
    }
}

pub fn win_type_text(text: &str, enter: bool) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        native::type_text(text, enter)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (text, enter);
        Err("仅支持 Windows".to_string())
    }
}
