//! Read-only HID capability probe for unsupported receivers.
//!
//! Why this exists: exclusive takeover (the "接管后按键不再调系统音量/移动光标" feature) needs the
//! app to read the receiver's key interface itself. Before binding a device to WinUSB we must know
//! what that interface actually reports: usage page/usage, input report length, and whether the
//! reports look like a standard boot keyboard.
//!
//! The probe **opens nothing exclusively and changes no driver binding**. It only:
//!
//! 1. enumerates HID interfaces of `VID:PID` through SetupAPI,
//! 2. opens each one shared-read (the system keeps its own copy of the input),
//! 3. asks HID for the preparsed caps (usage page, usage, input report byte length),
//! 4. reads a handful of input reports while the user presses keys and prints them as hex.
//!
//! Running it while the remote is in use is safe: keys still reach Windows exactly as before.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use serde::Serialize;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces,
    SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS, HidD_FreePreparsedData, HidD_GetAttributes,
    HidD_GetHidGuid, HidD_GetPreparsedData, HidD_GetProductString, HidP_GetCaps,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_READ, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile,
};
use windows_sys::Win32::System::IO::CancelIoEx;

/// One probed HID interface and the reports it produced.
#[derive(Debug, Clone, Serialize)]
pub struct ProbeInterface {
    /// `MI_02`, `MI_03`, ... extracted from the interface path, or `-` for a single-interface device.
    pub interface: String,
    /// Vendor/product string reported by HID (never the full device path).
    pub product: String,
    pub usage_page: u16,
    pub usage: u16,
    pub input_report_bytes: u16,
    /// Raw reports as lowercase hex, newest last.
    pub reports: Vec<String>,
    /// Boot-keyboard reading of each report (`mods=0x02 keys=hid:7:80,...`) when applicable.
    pub decoded: Vec<String>,
    /// Why this interface could not be opened/queried (e.g. a keyboard collection protected by
    /// Windows), absent when the probe succeeded.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Probe every HID interface of `vid:pid` for up to `seconds`, collecting up to 40 reports.
pub fn probe(vid: u16, pid: u16, seconds: u64) -> Result<Vec<ProbeInterface>, String> {
    let mut interfaces = Vec::new();
    unsafe {
        let mut hid_guid = std::mem::zeroed();
        HidD_GetHidGuid(&mut hid_guid);
        let set = SetupDiGetClassDevsW(
            &hid_guid,
            ptr::null(),
            ptr::null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        );
        if set == INVALID_HANDLE_VALUE as isize {
            return Err("无法枚举 HID 设备（SetupDiGetClassDevs 失败）".to_string());
        }
        let mut index = 0u32;
        loop {
            let mut data: SP_DEVICE_INTERFACE_DATA = std::mem::zeroed();
            data.cbSize = size_of::<SP_DEVICE_INTERFACE_DATA>() as u32;
            if SetupDiEnumDeviceInterfaces(set, ptr::null(), &hid_guid, index, &mut data) == 0 {
                break;
            }
            index += 1;

            let mut needed = 0u32;
            SetupDiGetDeviceInterfaceDetailW(
                set,
                &data,
                ptr::null_mut(),
                0,
                &mut needed,
                ptr::null_mut(),
            );
            if needed == 0 {
                continue;
            }
            let mut buffer = vec![0u8; needed as usize];
            let detail = buffer.as_mut_ptr() as *mut SP_DEVICE_INTERFACE_DETAIL_DATA_W;
            (*detail).cbSize = size_of::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>() as u32;
            if SetupDiGetDeviceInterfaceDetailW(
                set,
                &data,
                detail,
                needed,
                &mut needed,
                ptr::null_mut(),
            ) == 0
            {
                continue;
            }

            // `DevicePath` starts 4 bytes into the struct (cbSize is a DWORD).
            let path_ptr = buffer.as_ptr().add(4) as *const u16;
            let max_chars = buffer.len().saturating_sub(4) / 2;
            let mut len = 0usize;
            while len < max_chars && *path_ptr.add(len) != 0 {
                len += 1;
            }
            let path = String::from_utf16_lossy(std::slice::from_raw_parts(path_ptr, len));
            let lower = path.to_ascii_lowercase();
            if !lower.contains(&format!("vid_{vid:04x}"))
                || !lower.contains(&format!("pid_{pid:04x}"))
            {
                continue;
            }

            interfaces.push(probe_interface(&path, &lower, seconds));
        }
        SetupDiDestroyDeviceInfoList(set);
    }
    if interfaces.is_empty() {
        return Err(format!(
            "没有找到 {vid:04X}:{pid:04X} 的 HID 接口；请确认设备已插入，且不是已经被接管的状态。"
        ));
    }
    Ok(interfaces)
}

/// Open one HID interface read-only (shared), read its caps, then collect a few reports.
///
/// The result is always returned, with `error` set when Windows refuses the open. That is
/// important: a keyboard collection (the one that carries arrows/menu) cannot be opened by
/// user-mode code while the inbox `kbdhid` driver owns it, and the probe must say so instead of
/// silently omitting it.
fn probe_interface(path: &str, lower_path: &str, seconds: u64) -> ProbeInterface {
    let interface = interface_label(lower_path);
    let failed = |error: String| ProbeInterface {
        interface: interface.clone(),
        product: String::new(),
        usage_page: 0,
        usage: 0,
        input_report_bytes: 0,
        reports: Vec::new(),
        decoded: Vec::new(),
        error: Some(error),
    };
    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    unsafe {
        let handle = CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return failed(format!("open_failed err={}", GetLastError()));
        }

        let mut attributes: HIDD_ATTRIBUTES = std::mem::zeroed();
        attributes.Size = size_of::<HIDD_ATTRIBUTES>() as u32;
        let product = if HidD_GetAttributes(handle, &mut attributes) != 0 {
            let mut buf = [0u16; 128];
            let ok = HidD_GetProductString(
                handle,
                buf.as_mut_ptr().cast::<c_void>(),
                (buf.len() * 2) as u32,
            );
            if ok != 0 {
                let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
                String::from_utf16_lossy(&buf[..end])
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        let mut preparsed: isize = 0;
        if HidD_GetPreparsedData(handle, &mut preparsed) == 0 || preparsed == 0 {
            CloseHandle(handle);
            return failed(format!(
                "preparsed_failed err={} product={product}",
                GetLastError()
            ));
        }
        let mut caps: HIDP_CAPS = std::mem::zeroed();
        let status = HidP_GetCaps(preparsed, &mut caps);
        HidD_FreePreparsedData(preparsed);
        if status != HIDP_STATUS_SUCCESS {
            CloseHandle(handle);
            return failed(format!("caps_failed status={status:#x} product={product}"));
        }

        let reports = collect_reports(handle, seconds);
        // The reader thread is still blocked in ReadFile; closing the handle without cancelling
        // would wait for that pending I/O forever when the user never pressed a key.
        CancelIoEx(handle, ptr::null());
        CloseHandle(handle);

        let decoded = reports
            .iter()
            .map(|hex| describe_report(hex, caps.UsagePage, caps.Usage))
            .collect();
        ProbeInterface {
            interface,
            product,
            usage_page: caps.UsagePage,
            usage: caps.Usage,
            input_report_bytes: caps.InputReportByteLength,
            reports,
            decoded,
            error: None,
        }
    }
}

/// Collect up to 40 reports for `seconds`; the reader thread dies with the process (CLI use).
fn collect_reports(handle: HANDLE, seconds: u64) -> Vec<String> {
    let (tx, rx): (_, Receiver<Vec<u8>>) = channel();
    // Handles are plain pointers and not `Send`; the raw value is only used for `ReadFile`.
    let raw_handle = handle as isize;
    std::thread::spawn(move || {
        let handle = raw_handle as HANDLE;
        let mut buffer = [0u8; 64];
        loop {
            let mut read = 0u32;
            let ok = unsafe {
                ReadFile(
                    handle,
                    buffer.as_mut_ptr(),
                    buffer.len() as u32,
                    &mut read,
                    ptr::null_mut(),
                )
            };
            if ok == 0 || read == 0 {
                break;
            }
            let end = (read as usize).min(buffer.len());
            if tx.send(buffer[..end].to_vec()).is_err() {
                break;
            }
        }
    });

    let deadline = Instant::now() + Duration::from_secs(seconds);
    let mut reports = Vec::new();
    while reports.len() < 40 {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        match rx.recv_timeout(deadline - now) {
            Ok(bytes) => reports.push(bytes_to_hex(&bytes)),
            Err(_) => break,
        }
    }
    reports
}

/// `mi_02&col01` -> `MI_02`; a non-composite interface path yields `-`.
fn interface_label(lower_path: &str) -> String {
    let Some(pos) = lower_path.find("mi_") else {
        return "-".to_string();
    };
    let rest = &lower_path[pos + 3..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    if digits.is_empty() {
        "-".to_string()
    } else {
        format!("MI_{digits}").to_ascii_uppercase()
    }
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Human reading of one report for the common boot-keyboard layout (8 bytes, no report id).
fn describe_report(hex: &str, usage_page: u16, usage: u16) -> String {
    let bytes: Vec<u8> = (0..hex.len() / 2)
        .filter_map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok())
        .collect();
    if usage_page == 1 && usage == 6 && bytes.len() >= 8 {
        let modifiers = bytes[0];
        let mut keys = Vec::new();
        for value in &bytes[2..8] {
            if *value != 0 {
                keys.push(format!("hid:7:{value}"));
            }
        }
        let keys = if keys.is_empty() {
            "-".to_string()
        } else {
            keys.join(",")
        };
        return format!("mods=0x{modifiers:02x} keys={keys}");
    }
    format!("hex={hex}")
}

/// Live probe for one physical receiver; ignored by default because it needs the hardware.
pub fn parse_vid_pid(text: &str) -> Option<(u16, u16)> {
    let cleaned = text.trim().replace("0x", "").replace('X', "");
    let mut parts = cleaned.split([':', ',', '/']);
    let vid = u16::from_str_radix(parts.next()?.trim(), 16).ok()?;
    let pid = u16::from_str_radix(parts.next()?.trim(), 16).ok()?;
    Some((vid, pid))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vid_pid_accepts_common_forms() {
        assert_eq!(parse_vid_pid("1915:1025"), Some((0x1915, 0x1025)));
        assert_eq!(parse_vid_pid("0x1915,0x1025"), Some((0x1915, 0x1025)));
        assert_eq!(parse_vid_pid("1915/1025"), Some((0x1915, 0x1025)));
        assert_eq!(parse_vid_pid("bad"), None);
    }

    #[test]
    fn interface_label_extracts_mi_number() {
        assert_eq!(
            interface_label(r"\\?\hid#vid_1915&pid_1025&mi_02&col01#7&1"),
            "MI_02"
        );
        assert_eq!(interface_label(r"\\?\hid#vid_1915&pid_1025#7&1"), "-");
    }

    #[test]
    fn boot_keyboard_reports_decode_to_hid_triggers() {
        // Left arrow down, no modifier.
        let reading = describe_report("0000500000000000", 1, 6);
        assert!(reading.contains("mods=0x00"));
        assert!(reading.contains("hid:7:80"));
        // Menu key (0x65) with left shift.
        let reading = describe_report("0200650000000000", 1, 6);
        assert!(reading.contains("mods=0x02"));
        assert!(reading.contains("hid:7:101"));
        // A non-keyboard collection keeps the raw hex.
        assert_eq!(describe_report("0102", 12, 1), "hex=0102");
    }

    /// Live probe for one physical receiver; ignored by default because it needs the hardware.
    ///
    /// `cargo test -p remotehub-hal-windows live_probe -- --ignored --nocapture`
    #[test]
    #[ignore = "needs a real receiver plugged in"]
    fn live_probe_prints_caps_and_reports() {
        let interfaces = probe(0x1915, 0x1025, 5).expect("probe should find the receiver");
        for interface in interfaces {
            println!(
                "{} product={} usage={}/{} report_bytes={} error={:?} reports={:?} decoded={:?}",
                interface.interface,
                interface.product,
                interface.usage_page,
                interface.usage,
                interface.input_report_bytes,
                interface.error,
                interface.reports,
                interface.decoded
            );
        }
    }
}