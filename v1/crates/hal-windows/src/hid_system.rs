//! Reader for the HID **System Control** collection (power/sleep/wake keys).
//!
//! Why a dedicated reader: the power key of a 2.4G receiver lives in a `System Control`
//! top-level collection (`usage page 1 / usage 0x80`). Windows does not deliver that collection
//! through Raw Input — the HID class driver consumes it and hands it to the power manager — but a
//! plain shared HID handle can still read its reports (verified on `1915:1025`: `03 01` on press,
//! `03 00` on release, where `03` is the report id and the payload is a usage bitmap).
//!
//! This is read-only: it does **not** prevent Windows from acting on the key. Stop that with the
//! Windows power-button setting, or by taking the interface over.

use std::mem::size_of;
use std::ptr;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use remotehub_core::model::RawKeyPacket;
use remotehub_core::source::SourceEvent;
use remotehub_core::trace_log;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces,
    SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HIDP_CAPS, HIDP_STATUS_SUCCESS, HidD_FreePreparsedData, HidD_GetHidGuid, HidD_GetPreparsedData,
    HidP_GetCaps,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, GENERIC_READ, GetLastError, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile,
};

/// Keeps the system-control reader alive; dropping it leaves the thread blocked until exit.
pub struct SystemControlReader {
    stop: Arc<AtomicBool>,
}

impl SystemControlReader {
    /// Start reading the System Control collection of `vid:pid`. Safe to call when absent: the
    /// thread retries until the device shows up.
    pub fn spawn(
        vid: u16,
        pid: u16,
        on_event: Arc<dyn Fn(SourceEvent) + Send + Sync>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        std::thread::Builder::new()
            .name("remotehub-hid-sysctl".to_string())
            .spawn(move || {
                while !thread_stop.load(Ordering::Acquire) {
                    let failure = read_until_error(vid, pid, &on_event, &thread_stop);
                    if thread_stop.load(Ordering::Acquire) {
                        break;
                    }
                    trace_log!(
                        remotehub_core::trace::TraceLevel::Warn, "hid_sysctl_retry",
                        "vendor" => vid,
                        "product" => pid,
                        "reason" => failure.unwrap_or_else(|| "closed".to_string())
                    );
                    for _ in 0..20 {
                        if thread_stop.load(Ordering::Acquire) {
                            break;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                }
            })
            .ok();
        Self { stop }
    }

    /// Ask the reader to stop; the blocking read is released when the process exits.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Open the system-control collection and forward every usage edge until it fails.
fn read_until_error(
    vid: u16,
    pid: u16,
    on_event: &Arc<dyn Fn(SourceEvent) + Send + Sync>,
    stop: &AtomicBool,
) -> Option<String> {
    let path = find_system_control_path(vid, pid)?;
    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    let handle = unsafe {
        CreateFileW(
            wide.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Some(format!("open_failed err={}", unsafe { GetLastError() }));
    }

    let mut held: std::collections::BTreeSet<u16> = std::collections::BTreeSet::new();
    let mut buffer = [0u8; 16];
    loop {
        if stop.load(Ordering::Acquire) {
            unsafe { CloseHandle(handle) };
            return None;
        }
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
            unsafe { CloseHandle(handle) };
            return Some(format!("read_failed err={}", unsafe { GetLastError() }));
        }
        let report = &buffer[..read as usize];
        let hex = RawKeyPacket::bytes_to_hex(report);
        // Payload is a usage bitmap; `03 01` = report id 3, System Power Down (0x81) pressed.
        let payload = if report.len() >= 2 { report[1] } else { report[0] };
        let mut usages: std::collections::BTreeSet<u16> = std::collections::BTreeSet::new();
        for bit in 0..8u16 {
            if payload & (1 << bit) != 0 {
                usages.insert(0x81 + bit);
            }
        }
        trace_log!(
            remotehub_core::trace::TraceLevel::Debug, "hid_sysctl_raw",
            "report" => &hex,
            "usages" => format!("{usages:?}")
        );
        // Edges only: the collection reports the full bitmap on every change.
        for usage in usages.difference(&held) {
            emit(on_event, *usage, true, &hex, report, vid, pid);
        }
        for usage in held.difference(&usages) {
            emit(on_event, *usage, false, &hex, report, vid, pid);
        }
        held = usages;
    }
}

fn emit(
    on_event: &Arc<dyn Fn(SourceEvent) + Send + Sync>,
    usage: u16,
    down: bool,
    hex: &str,
    report: &[u8],
    vendor: u16,
    product: u16,
) {
    let trigger = format!("hid:1:{usage}");
    trace_log!(
        remotehub_core::trace::TraceLevel::Info, "key_rx",
        "trigger" => &trigger,
        "down" => down,
        "device" => "hid_system"
    );
    let raw_packet = RawKeyPacket {
        source: "captured".to_string(),
        transport: "hid_system".to_string(),
        vendor,
        product,
        interface: None,
        report_id: report.first().copied(),
        usage_page: Some(1),
        usage: Some(u32::from(usage)),
        press_hex: if down { hex.to_string() } else { String::new() },
        release_hex: if down { String::new() } else { hex.to_string() },
    };
    on_event(SourceEvent::Key {
        trigger,
        down,
        raw_packet: Some(raw_packet),
    });
}

/// HID interface path whose top-level collection is System Control (`usage page 1 / usage 0x80`).
fn find_system_control_path(vid: u16, pid: u16) -> Option<String> {
    let lower_vid = format!("vid_{vid:04x}");
    let lower_pid = format!("pid_{pid:04x}");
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
            return None;
        }
        let mut index = 0u32;
        let mut found: Option<String> = None;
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
            let path_ptr = buffer.as_ptr().add(4) as *const u16;
            let max_chars = buffer.len().saturating_sub(4) / 2;
            let mut len = 0usize;
            while len < max_chars && *path_ptr.add(len) != 0 {
                len += 1;
            }
            let path = String::from_utf16_lossy(std::slice::from_raw_parts(path_ptr, len));
            let lower = path.to_ascii_lowercase();
            if !lower.contains(&lower_vid) || !lower.contains(&lower_pid) {
                continue;
            }
            if let Some(caps) = caps_for_path(&path) {
                if caps.UsagePage == 1 && caps.Usage == 0x80 {
                    found = Some(path);
                    break;
                }
            }
        }
        SetupDiDestroyDeviceInfoList(set);
        found
    }
}

fn caps_for_path(path: &str) -> Option<HIDP_CAPS> {
    let wide: Vec<u16> = path.encode_utf16().chain(Some(0)).collect();
    unsafe {
        // Query-only open (0 access) is enough for the caps and is allowed even for keyboards.
        let handle = CreateFileW(
            wide.as_ptr(),
            0,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            ptr::null(),
            OPEN_EXISTING,
            0,
            ptr::null_mut(),
        );
        if handle == INVALID_HANDLE_VALUE {
            return None;
        }
        let mut preparsed: isize = 0;
        if HidD_GetPreparsedData(handle, &mut preparsed) == 0 || preparsed == 0 {
            CloseHandle(handle);
            return None;
        }
        let mut caps: HIDP_CAPS = std::mem::zeroed();
        let status = HidP_GetCaps(preparsed, &mut caps);
        HidD_FreePreparsedData(preparsed);
        CloseHandle(handle);
        if status == HIDP_STATUS_SUCCESS {
            Some(caps)
        } else {
            None
        }
    }
}