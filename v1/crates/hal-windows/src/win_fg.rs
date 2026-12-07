//! Foreground process + integrity level snapshot for injection diagnostics.
//!
//! `SendInput` has no reliable error channel: when UIPI blocks synthetic input the call may still
//! report success, so "nothing happened and no error" tells the user nothing. Recording, next to
//! every injection, *which* foreground process was targeted and whether it runs at a higher
//! integrity level than us turns that dead end into a single readable log line.
//!
//! Only the executable name (never the full path), the pid, and the integrity level are exposed.

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetForegroundWindow, GetWindowThreadProcessId, IsHungAppWindow,
};

/// Mandatory integrity RIDs, as stored in the token's last SID sub-authority.
const SECURITY_MANDATORY_UNTRUSTED_RID: u32 = 0x0000;
const SECURITY_MANDATORY_LOW_RID: u32 = 0x1000;
const SECURITY_MANDATORY_MEDIUM_RID: u32 = 0x2000;
const SECURITY_MANDATORY_HIGH_RID: u32 = 0x3000;
const SECURITY_MANDATORY_SYSTEM_RID: u32 = 0x4000;
const SECURITY_MANDATORY_PROTECTED_RID: u32 = 0x5000;

/// Human name for an integrity RID; the comparison is by range because Windows only guarantees
/// the ordering, not the exact values used by third-party wobble.
pub fn integrity_level_name(rid: u32) -> &'static str {
    if rid >= SECURITY_MANDATORY_PROTECTED_RID {
        "protected"
    } else if rid >= SECURITY_MANDATORY_SYSTEM_RID {
        "system"
    } else if rid >= SECURITY_MANDATORY_HIGH_RID {
        "high"
    } else if rid >= SECURITY_MANDATORY_MEDIUM_RID {
        "medium"
    } else if rid >= SECURITY_MANDATORY_LOW_RID {
        "low"
    } else if rid >= SECURITY_MANDATORY_UNTRUSTED_RID {
        "untrusted"
    } else {
        "unknown"
    }
}

/// Window handle of the foreground window that will receive injected input.
pub fn foreground_window() -> windows_sys::Win32::Foundation::HWND {
    unsafe { GetForegroundWindow() }
}

/// Owning process of the foreground window.
pub fn foreground_pid() -> Option<u32> {
    let hwnd = foreground_window();
    if hwnd.is_null() {
        return None;
    }
    let mut pid = 0u32;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
    }
    (pid != 0).then_some(pid)
}

/// Bare executable name of a process (lower-case, no directory), or `None` when it cannot be
/// opened (protected processes).
pub fn process_exe_name(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            return None;
        }
        let mut buf = vec![0u16; 512];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(handle, 0, buf.as_mut_ptr(), &mut size);
        CloseHandle(handle);
        if ok == 0 || size == 0 {
            return None;
        }
        let full = String::from_utf16_lossy(&buf[..size as usize]);
        Some(
            std::path::Path::new(&full)
                .file_name()?
                .to_string_lossy()
                .to_ascii_lowercase(),
        )
    }
}

/// Integrity RID of a process token.
fn process_integrity_rid(pid: u32) -> Option<u32> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let mut token: HANDLE = std::ptr::null_mut();
        let opened = OpenProcessToken(process, TOKEN_QUERY, &mut token);
        CloseHandle(process);
        if opened == 0 || token.is_null() {
            return None;
        }
        // Pointer-aligned scratch buffer for TOKEN_MANDATORY_LABEL (one SID + attributes).
        let mut buf = [0usize; 8];
        let mut needed = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenIntegrityLevel,
            buf.as_mut_ptr().cast::<c_void>(),
            (buf.len() * std::mem::size_of::<usize>()) as u32,
            &mut needed,
        );
        CloseHandle(token);
        if ok == 0 {
            return None;
        }
        let label = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let sid = label.Label.Sid;
        if sid.is_null() {
            return None;
        }
        let count_ptr = GetSidSubAuthorityCount(sid);
        if count_ptr.is_null() {
            return None;
        }
        let count = *count_ptr as u32;
        if count == 0 {
            return None;
        }
        let rid_ptr = GetSidSubAuthority(sid, count - 1);
        if rid_ptr.is_null() {
            return None;
        }
        Some(*rid_ptr)
    }
}

/// Integrity level name of a process.
pub fn process_integrity_level(pid: u32) -> &'static str {
    process_integrity_rid(pid)
        .map(integrity_level_name)
        .unwrap_or("unknown")
}

/// Window class of the foreground window (e.g. `Progman` for the desktop, `CabinetWClass` for a
/// File Explorer window). Classes are stable system identifiers, not user data.
pub fn foreground_window_class() -> String {
    let hwnd = foreground_window();
    if hwnd.is_null() {
        return "none".to_string();
    }
    let mut buf = [0u16; 128];
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return "unknown".to_string();
    }
    String::from_utf16_lossy(&buf[..len as usize])
}

/// Whether the foreground window's thread is not pumping messages. A hung foreground thread makes
/// `SendInput` report success while nothing is delivered, so it must be visible in the trace.
pub fn foreground_hung() -> bool {
    let hwnd = foreground_window();
    if hwnd.is_null() {
        return false;
    }
    unsafe { IsHungAppWindow(hwnd) != 0 }
}

/// One-line description of the injection target and our own level.
pub fn foreground_snapshot() -> String {
    let our_il = process_integrity_level(std::process::id());
    let class = foreground_window_class();
    let hung = u8::from(foreground_hung());
    match foreground_pid() {
        Some(pid) => {
            let exe = process_exe_name(pid).unwrap_or_else(|| "unknown".to_string());
            format!(
                "exe={exe} pid={pid} class={class} hung={hung} il={} self_il={our_il}",
                process_integrity_level(pid)
            )
        }
        None => format!("exe=none pid=0 class={class} hung={hung} il=unknown self_il={our_il}"),
    }
}

/// Whether a virtual key is currently reported as down, for stuck-modifier detection.
fn key_down(vk: u16) -> u8 {
    let state = unsafe { GetAsyncKeyState(i32::from(vk)) };
    u8::from((state as u16 & 0x8000) != 0)
}

/// Compact modifier state: a stuck injected Win/Ctrl/Alt/Shift shows up as `1` after release.
pub fn modifier_state() -> String {
    const VK_LWIN: u16 = 0x5B;
    const VK_RWIN: u16 = 0x5C;
    const VK_LCONTROL: u16 = 0xA2;
    const VK_RCONTROL: u16 = 0xA3;
    const VK_LMENU: u16 = 0xA4;
    const VK_RMENU: u16 = 0xA5;
    const VK_LSHIFT: u16 = 0xA0;
    const VK_RSHIFT: u16 = 0xA1;
    format!(
        "lwin={} rwin={} lctrl={} rctrl={} lalt={} ralt={} lshift={} rshift={}",
        key_down(VK_LWIN),
        key_down(VK_RWIN),
        key_down(VK_LCONTROL),
        key_down(VK_RCONTROL),
        key_down(VK_LMENU),
        key_down(VK_RMENU),
        key_down(VK_LSHIFT),
        key_down(VK_RSHIFT),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn integrity_names_follow_windows_rids() {
        assert_eq!(integrity_level_name(0x0000), "untrusted");
        assert_eq!(integrity_level_name(0x1000), "low");
        assert_eq!(integrity_level_name(0x2000), "medium");
        assert_eq!(integrity_level_name(0x2040), "medium");
        assert_eq!(integrity_level_name(0x3000), "high");
        assert_eq!(integrity_level_name(0x4000), "system");
        assert_eq!(integrity_level_name(0x5000), "protected");
    }

    #[test]
    fn own_process_level_is_readable() {
        let il = process_integrity_level(std::process::id());
        assert_ne!(il, "unknown");
    }

    #[test]
    fn snapshot_has_stable_keys() {
        let snap = foreground_snapshot();
        assert!(snap.starts_with("exe="));
        assert!(snap.contains(" class="));
        assert!(snap.contains(" hung="));
        assert!(snap.contains(" il="));
        assert!(snap.contains("self_il="));
    }
}
