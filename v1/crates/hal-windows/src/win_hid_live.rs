//! Live Windows Raw Input (`WM_INPUT` `RIDEV_INPUTSINK`) reader, device enumerator,
//! and fail-open per-device `WH_KEYBOARD_LL` suppression hook.
//!
//! Guarantees:
//! - Strictly filters `WM_INPUT` by `raw.header.hDevice` `(VID, PID)` so the user's own PC keyboard
//!   NEVER triggers remote actions or gets blocked by `WH_KEYBOARD_LL`.
//! - Supports `learn_mode` with optional target `(VID, PID)` for adding brand-new USB/BT remotes.
//! - Emits `SourceEvent::StatusChanged` (Ready / WaitingForDevice) for generic USB & Bluetooth HID remotes.

use crate::raw_input::{
    SuppressionFilter, canonical_win_keyboard_trigger, parse_bt_pnp_vid_pid_source,
    parse_raw_device_vid_pid,
};
#[cfg(target_os = "windows")]
use crate::raw_input::{clean_device_name, instance_id_from_interface_path, is_bluetooth_device_instance};
use remotehub_core::model::{Connection, ConnectionTransport};
use remotehub_core::source::SourceEvent;
use remotehub_runtime::DetectedDevice;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(target_os = "windows")]
use std::thread;
use std::thread::JoinHandle;

/// Pure cross-platform parser extracting Bluetooth `vendor_id_source`
/// (`VID&0001xxxx` / `VID&01xxxx` = 1 BT SIG, `VID&0002xxxx` / `VID&02xxxx` = 2 USB-IF)
/// and V0.3.2-compatible physical-serial `unit_key` (`sha256(serial.casefold())`, NEVER hashing
/// transient Windows PnP instance segments containing `&`) from a Windows HID device path (R6-11).
pub fn parse_win_raw_device_identity(path: &str) -> (Option<String>, Option<u8>) {
    let up = path.to_ascii_uppercase();
    // Share the exact same long/short Bluetooth PnP VID& parser as `parse_raw_device_vid_pid` (R7-12).
    let vsrc = parse_bt_pnp_vid_pid_source(&up).map(|(_, _, src)| src);
    let is_bt = vsrc.is_some()
        || up.contains("BTHENUM")
        || up.contains("BTHLE")
        || up.contains("00001124-0000-1000-8000-00805F9B34FB")
        || up.contains("00001812-0000-1000-8000-00805F9B34FB");
    // V0.3.2 parity (`windows_probe_metadata.py:121-124`, `windows_probe.py:205`):
    // Only USB devices with a genuine physical serial (no `&`, not all zeros) yield a `unit_key`,
    // computed as `sha256(serial.to_lowercase().as_bytes())`.
    let unit_key = if is_bt {
        None
    } else {
        path.split('#')
            .nth(2)
            .map(str::trim)
            .filter(|seg| {
                !seg.is_empty()
                    && !seg.contains('&')
                    && seg.chars().any(|c| c != '0')
            })
            .map(|seg| Connection::sha256_unit_key(&seg.to_lowercase()))
    };
    (unit_key, vsrc)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct WinLearnFilter {
    pub active: bool,
    pub target_pair: Option<(u16, u16)>,
}

/// Read-only enumeration of Windows USB & Bluetooth HID devices via `GetRawInputDeviceList`.
pub fn enumerate_win_hid_devices() -> Vec<DetectedDevice> {
    #[cfg(target_os = "windows")]
    {
        native::enumerate_hid_devices()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

/// Returns `true` when at least one keyboard device OTHER than `(exclude_vid, exclude_pid)`
/// is attached (including built-in laptop PS/2 / ACPI / I2C keyboards), so taking over a
/// generic USB HID receiver never strands the user without keyboard input.
/// Remotes paired with the computer's own Bluetooth whose keys Windows refused to load: the
/// HID-over-GATT service node did not start (a non-standard report map is rejected with
/// code 10). Only the dongle (直连) can read them.
pub fn list_rejected_bluetooth_remotes() -> Vec<remotehub_runtime::UnlistedDevice> {
    #[cfg(target_os = "windows")]
    {
        native::list_rejected_bluetooth_remotes()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

pub fn has_other_keyboard_device(exclude_vid: u16, exclude_pid: u16) -> bool {
    #[cfg(target_os = "windows")]
    {
        native::has_other_keyboard_device(exclude_vid, exclude_pid)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (exclude_vid, exclude_pid);
        true
    }
}

pub struct WinRawInputReader {
    stop: Arc<AtomicBool>,
    accepted_connections: Arc<Mutex<Vec<Connection>>>,
    learn_filter: Arc<Mutex<WinLearnFilter>>,
    suppression: Arc<Mutex<SuppressionFilter>>,
    pairs_dirty: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl WinRawInputReader {
    pub fn spawn<F>(connections: Vec<Connection>, on_event: F) -> Self
    where
        F: Fn(SourceEvent) + Send + Sync + 'static,
    {
        let stop = Arc::new(AtomicBool::new(false));
        let accepted_connections = Arc::new(Mutex::new(connections));
        let learn_filter = Arc::new(Mutex::new(WinLearnFilter::default()));
        let suppression = Arc::new(Mutex::new(SuppressionFilter::default()));
        let pairs_dirty = Arc::new(AtomicBool::new(true));

        #[cfg(target_os = "windows")]
        let worker = {
            let stop_bg = Arc::clone(&stop);
            let conns_bg = Arc::clone(&accepted_connections);
            let learn_bg = Arc::clone(&learn_filter);
            let sup_bg = Arc::clone(&suppression);
            let dirty_bg = Arc::clone(&pairs_dirty);
            let cb = Arc::new(on_event);
            thread::Builder::new()
                .name("remotehub-win-rawinput".to_string())
                .spawn(move || {
                    native::run_raw_input_loop(stop_bg, conns_bg, learn_bg, sup_bg, dirty_bg, cb)
                })
                .ok()
        };

        #[cfg(not(target_os = "windows"))]
        let worker = {
            let _ = on_event;
            let _ = canonical_win_keyboard_trigger;
            let _ = parse_raw_device_vid_pid;
            let _ = ConnectionTransport::Usb;
            None
        };

        Self {
            stop,
            accepted_connections,
            learn_filter,
            suppression,
            pairs_dirty,
            worker,
        }
    }

    pub fn set_accepted_connections(&self, connections: Vec<Connection>) {
        *self.accepted_connections.lock().unwrap() = connections;
        self.pairs_dirty.store(true, Ordering::SeqCst);
    }

    pub fn set_learn_mode(&self, active: bool, target_pair: Option<(u16, u16)>) {
        *self.learn_filter.lock().unwrap() = WinLearnFilter {
            active,
            target_pair,
        };
    }

    pub fn set_suppressed_triggers(&self, triggers: &[String]) {
        self.suppression.lock().unwrap().set_triggers(triggers);
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

impl Drop for WinRawInputReader {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "windows")]
mod native {
    use super::*;
    use remotehub_core::model::RawKeyPacket;
    use remotehub_core::protocols::RECEIVER_0416_0602;
    use remotehub_core::source::{ChannelHealth, HealthCode, SourceStatus, TransportKind};
    use remotehub_core::trace::TraceLevel;
    use remotehub_core::trace_log;
    use crate::raw_input::{HookVerdict, WatchKey};
    use std::collections::{BTreeMap, HashMap, HashSet};
    use std::ffi::OsStr;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use std::time::Instant;
    use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::Input::{
        GetRawInputData, GetRawInputDeviceInfoW, GetRawInputDeviceList, HRAWINPUT, RAWINPUT,
        RAWINPUTDEVICE, RAWINPUTDEVICELIST, RAWINPUTHEADER, RID_INPUT, RIDEV_DEVNOTIFY,
        RIDEV_INPUTSINK, RIDEV_REMOVE, RIDI_DEVICENAME, RIM_TYPEHID, RIM_TYPEKEYBOARD,
        RegisterRawInputDevices,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        HC_ACTION, HHOOK, HWND_MESSAGE, KBDLLHOOKSTRUCT, MSG, MsgWaitForMultipleObjects, PM_REMOVE,
        PeekMessageW, QS_RAWINPUT, RegisterClassW, SetWindowsHookExW, TranslateMessage,
        UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_INPUT, WM_INPUT_DEVICE_CHANGE, WM_KEYDOWN,
        WM_KEYUP, WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW,
    };

    const LLKHF_UP_BIT: u32 = 0x80;

    /// Standard 2- or 3-byte Consumer Control report: `[report_id?, usage_lo, usage_hi]`.
    fn consumer_usage(report: &[u8]) -> Option<u16> {
        match report.len() {
            2 => Some(u16::from_le_bytes([report[0], report[1]])),
            3 => Some(u16::from_le_bytes([report[1], report[2]])),
            _ => None,
        }
    }

    /// System Control report: 1-byte usage, or `[usage, 0]` / `[report_id, usage]` with a usage in
    /// `0x80..=0x8F` (System Power Down, Sleep, Wake, Menu...). The remote's power key lives here.
    fn system_control_usage(report: &[u8]) -> Option<u16> {
        match report.len() {
            1 => Some(u16::from(report[0])),
            2 => {
                if report[1] == 0 && (0x80..=0x8F).contains(&report[0]) {
                    Some(u16::from(report[0]))
                } else if (0x80..=0x8F).contains(&report[1]) {
                    Some(u16::from(report[1]))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    /// `(usage_page, usage)` for one HID input report; System Control wins over Consumer because
    /// both are registered and the report shape is the only distinction Raw Input gives us.
    fn decode_hid_usage(report: &[u8]) -> Option<(u8, u16)> {
        if let Some(usage) = system_control_usage(report) {
            return Some((1, usage));
        }
        consumer_usage(report).map(|usage| (12, usage))
    }

    /// How long a watched hook event may wait for a Raw Input record to already be queued.
    ///
    /// The raw-input thread is normally blocked *inside* this hook, so the record for the current
    /// event is posted only after the hook returns. The wait therefore only catches records that
    /// were already pending (typically the previous event), and it must stay short: every watched
    /// key pays it. Correctness does not depend on it — a swallowed release is repaired below.
    const RAW_INPUT_DRAIN_WAIT_MS: u32 = 6;

    /// Convert `KBDLLHOOKSTRUCT.flags` (LLKHF_*) to the Raw Input flags the trigger table uses
    /// (`RI_KEY_E0` = 0x02 extended, `RI_KEY_BREAK` = 0x01 released).
    ///
    /// Mixing them up turns `hid:7:101` into `win:93:0`, which then never matches the engine's
    /// held key and makes the release repair a no-op.
    fn hook_flags_to_raw(flags: u32) -> u16 {
        let mut raw = 0u16;
        if flags & 0x01 != 0 {
            raw |= 0x02;
        }
        if flags & LLKHF_UP_BIT != 0 {
            raw |= 0x01;
        }
        raw
    }

    fn device_name_for_handle(handle: HANDLE) -> Option<String> {
        if handle.is_null() {
            return None;
        }
        unsafe {
            let mut chars = 0u32;
            let rc = GetRawInputDeviceInfoW(handle, RIDI_DEVICENAME, ptr::null_mut(), &mut chars);
            if rc == u32::MAX || chars == 0 || chars > 2048 {
                return None;
            }
            let mut buf = vec![0u16; chars as usize];
            let got = GetRawInputDeviceInfoW(
                handle,
                RIDI_DEVICENAME,
                buf.as_mut_ptr().cast(),
                &mut chars,
            );
            if got == u32::MAX {
                return None;
            }
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(String::from_utf16_lossy(&buf[..len]))
        }
    }

    // CTL_CODE(FILE_DEVICE_KEYBOARD=0x0B, 111/112, METHOD_OUT_DIRECT=2, FILE_ANY_ACCESS=0)
    const IOCTL_HID_GET_PRODUCT_STRING: u32 = 0x000B_01BE;
    const IOCTL_HID_GET_SERIALNUMBER_STRING: u32 = 0x000B_01C2;

    /// One HID string (product, serial) of the device at `path`, opened without access rights.
    fn query_hid_string(path: &str, ioctl: u32) -> Option<String> {
        use std::ffi::c_void;
        use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
        use windows_sys::Win32::Storage::FileSystem::{
            CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
        };
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn DeviceIoControl(
                h_device: HANDLE,
                dw_io_control_code: u32,
                lp_in_buffer: *const c_void,
                n_in_buffer_size: u32,
                lp_out_buffer: *mut c_void,
                n_out_buffer_size: u32,
                lp_bytes_returned: *mut u32,
                lp_overlapped: *mut c_void,
            ) -> i32;
        }

        let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            let h = CreateFileW(
                wide.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                ptr::null(),
                OPEN_EXISTING,
                0,
                ptr::null_mut(),
            );
            if h == INVALID_HANDLE_VALUE || h.is_null() {
                return None;
            }
            let mut buf = [0u16; 128];
            let mut returned = 0u32;
            let ok = DeviceIoControl(
                h,
                ioctl,
                ptr::null(),
                0,
                buf.as_mut_ptr().cast(),
                (buf.len() * 2) as u32,
                &mut returned,
                ptr::null_mut(),
            );
            CloseHandle(h);
            if ok == 0 {
                return None;
            }
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            Some(String::from_utf16_lossy(&buf[..end]))
        }
    }

    fn query_hid_physical_serial_unit_key(path: &str) -> Option<String> {
        let serial = query_hid_string(path, IOCTL_HID_GET_SERIALNUMBER_STRING)?.trim().to_string();
        if serial.is_empty() || serial.contains('&') || !serial.chars().any(|c| c != '0') {
            return None;
        }
        Some(Connection::sha256_unit_key(&serial.to_lowercase()))
    }

    /// Friendly name of the Bluetooth device node above a HID collection (LE: HID → BTHLEDevice
    /// service → `BTHLE\Dev_<address>`). The HID product string of an LE remote is empty.
    fn bluetooth_device_name(path: &str) -> Option<String> {
        use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
            CM_DRP_FRIENDLYNAME, CM_Get_DevNode_Registry_PropertyW, CM_Get_Device_IDW,
            CM_Get_Parent, CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_SUCCESS,
        };
        let id = instance_id_from_interface_path(path)?;
        let wide: Vec<u16> = OsStr::new(&id).encode_wide().chain(Some(0)).collect();
        let text = |buf: &[u16]| {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..end])
        };
        unsafe {
            let mut node = 0u32;
            if CM_Locate_DevNodeW(&mut node, wide.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS {
                return None;
            }
            for _ in 0..4 {
                let mut parent = 0u32;
                if CM_Get_Parent(&mut parent, node, 0) != CR_SUCCESS {
                    return None;
                }
                node = parent;
                let mut buf = [0u16; 260];
                if CM_Get_Device_IDW(node, buf.as_mut_ptr(), buf.len() as u32, 0) != CR_SUCCESS {
                    return None;
                }
                if !is_bluetooth_device_instance(&text(&buf)) {
                    continue;
                }
                let (mut ty, mut len) = (0u32, (buf.len() * 2) as u32);
                buf.fill(0);
                if CM_Get_DevNode_Registry_PropertyW(
                    node,
                    CM_DRP_FRIENDLYNAME,
                    &mut ty,
                    buf.as_mut_ptr().cast(),
                    &mut len,
                    0,
                ) != CR_SUCCESS
                {
                    return None;
                }
                return clean_device_name(&text(&buf));
            }
        }
        None
    }

    pub fn list_rejected_bluetooth_remotes() -> Vec<remotehub_runtime::UnlistedDevice> {
        use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
            CM_DRP_FRIENDLYNAME, CM_Get_DevNode_Registry_PropertyW, CM_Get_DevNode_Status,
            CM_Get_Device_ID_List_SizeW, CM_Get_Device_ID_ListW, CM_Get_Parent,
            CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_SUCCESS,
        };
        // cfgmgr32.h: CM_GETIDLIST_FILTER_ENUMERATOR | CM_GETIDLIST_FILTER_PRESENT.
        const FILTER: u32 = 0x0000_0001 | 0x0000_0100;
        const HID_SERVICE: &str = "BTHLEDEVICE\\{00001812-0000-1000-8000-00805F9B34FB}";
        let enumerator: Vec<u16> = OsStr::new("BTHLEDEVICE").encode_wide().chain(Some(0)).collect();
        let text = |buf: &[u16]| {
            let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..end])
        };
        let mut out = Vec::new();
        unsafe {
            let mut len = 0u32;
            if CM_Get_Device_ID_List_SizeW(&mut len, enumerator.as_ptr(), FILTER) != CR_SUCCESS || len < 2 {
                return out;
            }
            let mut list = vec![0u16; len as usize];
            if CM_Get_Device_ID_ListW(enumerator.as_ptr(), list.as_mut_ptr(), len, FILTER) != CR_SUCCESS {
                return out;
            }
            for id in list.split(|&c| c == 0).filter(|s| !s.is_empty()).map(String::from_utf16_lossy) {
                if !id.to_ascii_uppercase().starts_with(HID_SERVICE) {
                    continue;
                }
                let wide: Vec<u16> = OsStr::new(&id).encode_wide().chain(Some(0)).collect();
                let mut node = 0u32;
                let (mut status, mut problem) = (0u32, 0u32);
                if CM_Locate_DevNodeW(&mut node, wide.as_ptr(), CM_LOCATE_DEVNODE_NORMAL) != CR_SUCCESS
                    || CM_Get_DevNode_Status(&mut status, &mut problem, node, 0) != CR_SUCCESS
                    || problem == 0
                {
                    continue;
                }
                let Some((vendor, product, _)) = parse_bt_pnp_vid_pid_source(&id) else { continue };
                // The remote's own name is on the BTHLE\Dev_<address> parent.
                let mut parent = 0u32;
                let mut buf = [0u16; 260];
                let (mut ty, mut blen) = (0u32, (buf.len() * 2) as u32);
                let name = (CM_Get_Parent(&mut parent, node, 0) == CR_SUCCESS
                    && CM_Get_DevNode_Registry_PropertyW(parent, CM_DRP_FRIENDLYNAME, &mut ty, buf.as_mut_ptr().cast(), &mut blen, 0)
                        == CR_SUCCESS)
                    .then(|| clean_device_name(&text(&buf)))
                    .flatten()
                    .unwrap_or_else(|| format!("蓝牙遥控器 ({vendor:04X}:{product:04X})"));
                out.push(remotehub_runtime::UnlistedDevice {
                    name,
                    transport: "蓝牙".into(),
                    vendor,
                    product,
                    collections: Vec::new(),
                    pages: Vec::new(),
                    listed: false,
                    rejected_by_system: true,
                });
            }
        }
        out
    }

    /// The name Windows shows for the device: a Bluetooth remote's own name, else the HID
    /// product string (a USB receiver's product name, or a Classic remote's name).
    fn system_device_name(path: &str, transport: &str) -> Option<String> {
        let bluetooth = (transport == "蓝牙").then(|| bluetooth_device_name(path)).flatten();
        bluetooth.or_else(|| query_hid_string(path, IOCTL_HID_GET_PRODUCT_STRING).and_then(|s| clean_device_name(&s)))
    }

    #[derive(Clone)]
    struct WinRawDeviceInfo {
        /// `RIDI_DEVICENAME` interface path.
        path: String,
        vid: u16,
        pid: u16,
        transport: &'static str,
        unit_key: Option<String>,
        vendor_id_source: Option<u8>,
    }

    fn list_raw_devices_info() -> Vec<(isize, WinRawDeviceInfo)> {
        unsafe {
            let mut count = 0u32;
            let entry_sz = size_of::<RAWINPUTDEVICELIST>() as u32;
            if GetRawInputDeviceList(ptr::null_mut(), &mut count, entry_sz) == u32::MAX
                || count == 0
                || count > 4096
            {
                return Vec::new();
            }
            let mut list = vec![
                RAWINPUTDEVICELIST {
                    hDevice: ptr::null_mut(),
                    dwType: 0,
                };
                count as usize
            ];
            let got = GetRawInputDeviceList(list.as_mut_ptr(), &mut count, entry_sz);
            if got == u32::MAX {
                return Vec::new();
            }
            let mut out = Vec::new();
            for item in list.into_iter().take(got as usize) {
                if item.dwType != RIM_TYPEKEYBOARD && item.dwType != RIM_TYPEHID {
                    continue;
                }
                if let Some(path) = device_name_for_handle(item.hDevice) {
                    if let Some((vid, pid, transport)) = parse_raw_device_vid_pid(&path) {
                        let (path_unit_key, vendor_id_source) = parse_win_raw_device_identity(&path);
                        let unit_key = if transport == "USB" {
                            query_hid_physical_serial_unit_key(&path).or(path_unit_key)
                        } else {
                            path_unit_key
                        };
                        out.push((
                            item.hDevice as isize,
                            WinRawDeviceInfo {
                                vid,
                                pid,
                                transport,
                                unit_key,
                                vendor_id_source,
                                path,
                            },
                        ));
                    }
                }
            }
            out
        }
    }

    pub fn has_other_keyboard_device(exclude_vid: u16, exclude_pid: u16) -> bool {
        unsafe {
            let mut count = 0u32;
            let entry_sz = size_of::<RAWINPUTDEVICELIST>() as u32;
            if GetRawInputDeviceList(ptr::null_mut(), &mut count, entry_sz) == u32::MAX
                || count == 0
                || count > 4096
            {
                return false;
            }
            let mut list = vec![
                RAWINPUTDEVICELIST {
                    hDevice: ptr::null_mut(),
                    dwType: 0,
                };
                count as usize
            ];
            let got = GetRawInputDeviceList(list.as_mut_ptr(), &mut count, entry_sz);
            if got == u32::MAX {
                return false;
            }
            for item in list.into_iter().take(got as usize) {
                if item.dwType != RIM_TYPEKEYBOARD {
                    continue;
                }
                let Some(path) = device_name_for_handle(item.hDevice) else {
                    continue;
                };
                match parse_raw_device_vid_pid(&path) {
                    // Built-in laptop PS/2, ACPI, I2C, or non-USB system keyboard
                    None => return true,
                    Some((v, p, _)) if (v, p) != (exclude_vid, exclude_pid) => return true,
                    _ => {}
                }
            }
            false
        }
    }

    pub fn enumerate_hid_devices() -> Vec<DetectedDevice> {
        let mut dedup: BTreeMap<(&'static str, u16, u16), DetectedDevice> = BTreeMap::new();
        for (_, info) in list_raw_devices_info() {
            let (vid, pid, transport) = (info.vid, info.pid, info.transport);
            if vid == 0 && pid == 0 {
                continue;
            }
            let is_0416 = (vid, pid) == RECEIVER_0416_0602;
            let prefix = if transport == "蓝牙" { "bt" } else { "usb" };
            dedup.entry((transport, vid, pid)).or_insert_with(|| DetectedDevice {
                id: format!("{prefix}:{vid:04x}:{pid:04x}"),
                name: if is_0416 {
                    "专用 USB 接收器 (0416:0602)".to_string()
                } else if let Some(name) = system_device_name(&info.path, transport) {
                    name
                } else if transport == "蓝牙" {
                    format!("蓝牙遥控器 ({vid:04X}:{pid:04X})")
                } else {
                    format!("USB 遥控器 ({vid:04X}:{pid:04X})")
                },
                transport: transport.to_string(),
                vendor: vid,
                product: pid,
                vendor_id_source: info.vendor_id_source,
                voice_protocol: is_0416.then(|| "usb-0416-0602".to_string()),
                exclusive_ready: is_0416,
                needs_takeover: is_0416,
                instance_id: None,
            });
        }
        dedup.into_values().collect()
    }

    struct LoopState {
        hwnd: HWND,
        hook: HHOOK,
        epoch: Instant,
        accepted_connections: Arc<Mutex<Vec<Connection>>>,
        learn_filter: Arc<Mutex<WinLearnFilter>>,
        suppression: Arc<Mutex<SuppressionFilter>>,
        on_event: Arc<dyn Fn(SourceEvent) + Send + Sync>,
        device_cache: HashMap<isize, Option<WinRawDeviceInfo>>,
        held_keys: HashMap<isize, HashSet<String>>,
        /// Per-device counter for "not our remote" drops, so a normal keyboard cannot flood the
        /// trace with one line per keystroke.
        foreign_drops: HashMap<String, u32>,
        /// Remote keys that reached Windows as well (the hook had to let them through).
        leak_count: u64,
        last_ready: bool,
    }

    thread_local! {
        static TLS_STATE: std::cell::RefCell<Option<LoopState>> = const { std::cell::RefCell::new(None) };
    }

    impl LoopState {
        fn now_ms(&self) -> u64 {
            self.epoch.elapsed().as_millis() as u64
        }

        /// Repair a key-up that had to be swallowed without a Raw Input record.
        ///
        /// Both `held_keys` and the filter's `remote_held` would otherwise stay "pressed"
        /// forever, and because a swallowed event never produces Raw Input, every later press of
        /// the same key would be swallowed before the engine could see it: the button stays dead
        /// until the process restarts. Clearing the state and telling the engine about the release
        /// it never received makes one lost record harmless.
        fn repair_swallowed_release(&mut self, trigger: &str, key: WatchKey) {
            let mut released = false;
            for held in self.held_keys.values_mut() {
                if held.remove(trigger) {
                    released = true;
                }
            }
            if let Ok(mut sup) = self.suppression.lock() {
                sup.forget_key(key);
            }
            trace_log!(
                TraceLevel::Warn, "key_repair",
                "trigger" => trigger,
                "reason" => "swallowed_release",
                "engine_notified" => released
            );
            if released {
                (self.on_event)(SourceEvent::Key {
                    trigger: trigger.to_string(),
                    down: false,
                    raw_packet: None,
                });
            }
        }

        fn accepts_info(conns: &[Connection], info: &WinRawDeviceInfo) -> bool {
            let tr = if info.transport == "蓝牙" {
                ConnectionTransport::Bluetooth
            } else {
                ConnectionTransport::Usb
            };
            conns.iter().any(|c| {
                c.accepts_hid_device(
                    tr,
                    info.vid,
                    info.pid,
                    info.unit_key.as_deref(),
                    info.vendor_id_source,
                )
            })
        }

        fn lookup_device(&mut self, handle: HANDLE) -> Option<WinRawDeviceInfo> {
            let key = handle as isize;
            if let Some(cached) = self.device_cache.get(&key) {
                return cached.clone();
            }
            let parsed = device_name_for_handle(handle).and_then(|p| {
                let (vid, pid, transport) = parse_raw_device_vid_pid(&p)?;
                let (unit_key, vendor_id_source) = parse_win_raw_device_identity(&p);
                Some(WinRawDeviceInfo {
                    vid,
                    pid,
                    transport,
                    unit_key,
                    vendor_id_source,
                    path: p,
                })
            });
            self.device_cache.insert(key, parsed.clone());
            parsed
        }

        /// Prune held-key ownership for any physical device no longer accepted by `conns` and
        /// emit `CancelKeys` ONLY for triggers not still held by any surviving accepted device (R9-05).
        fn prune_unaccepted_held_keys(&mut self, conns: &[Connection]) {
            let unaccepted: Vec<isize> = self
                .held_keys
                .keys()
                .copied()
                .filter(|hdev| {
                    !self
                        .device_cache
                        .get(hdev)
                        .and_then(|opt| opt.as_ref())
                        .is_some_and(|info| Self::accepts_info(conns, info))
                })
                .collect();
            if unaccepted.is_empty() {
                return;
            }
            let mut dropped = HashSet::new();
            for hdev in unaccepted {
                if let Some(keys) = self.held_keys.remove(&hdev) {
                    dropped.extend(keys);
                }
            }
            let mut to_cancel: Vec<String> = dropped
                .into_iter()
                .filter(|trig| !self.held_keys.values().any(|keys| keys.contains(trig)))
                .collect();
            to_cancel.sort();
            if !to_cancel.is_empty() {
                (self.on_event)(SourceEvent::CancelKeys(to_cancel));
            }
        }

        fn refresh_presence(&mut self, force: bool) {
            let conns = self
                .accepted_connections
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            let live = list_raw_devices_info();
            let mut ready = false;
            for (h, info) in live {
                if Self::accepts_info(&conns, &info) {
                    ready = true;
                }
                self.device_cache.insert(h, Some(info));
            }
            self.prune_unaccepted_held_keys(&conns);
            if !force && self.last_ready == ready {
                return;
            }
            let was_ready = self.last_ready;
            self.last_ready = ready;
            if ready {
                (self.on_event)(SourceEvent::StatusChanged(SourceStatus {
                    source_id: "windows:rawinput".to_string(),
                    transport: TransportKind::OsHid,
                    keys: ChannelHealth::Ready,
                    voice: ChannelHealth::NotApplicable,
                    exclusive_keys: false,
                }));
            } else if force || was_ready {
                (self.on_event)(SourceEvent::StatusChanged(SourceStatus {
                    source_id: "windows:rawinput".to_string(),
                    transport: TransportKind::OsHid,
                    keys: ChannelHealth::Unavailable {
                        code: HealthCode::WaitingForDevice,
                        hint: "等待已配置的 USB 或蓝牙遥控器连接。".to_string(),
                    },
                    voice: ChannelHealth::NotApplicable,
                    exclusive_keys: false,
                }));
                if was_ready {
                    (self.on_event)(SourceEvent::Disconnected);
                }
            }
        }

        fn handle_wm_input(&mut self, lparam: LPARAM) {
            let mut size = 0u32;
            let hdr_size = size_of::<RAWINPUTHEADER>() as u32;
            unsafe {
                GetRawInputData(
                    lparam as HRAWINPUT,
                    RID_INPUT,
                    ptr::null_mut(),
                    &mut size,
                    hdr_size,
                );
                if size < hdr_size || size > 4096 {
                    return;
                }
                let mut buf = vec![0u8; size as usize];
                if GetRawInputData(
                    lparam as HRAWINPUT,
                    RID_INPUT,
                    buf.as_mut_ptr().cast(),
                    &mut size,
                    hdr_size,
                ) != size
                {
                    return;
                }
                let raw = &*(buf.as_ptr() as *const RAWINPUT);
                let hdev = raw.header.hDevice;
                let dev_info = self.lookup_device(hdev);
                let learn = self
                    .learn_filter
                    .lock()
                    .map(|g| *g)
                    .unwrap_or_default();
                let is_remote = match dev_info.as_ref() {
                    Some(info) => {
                        if learn.active {
                            match learn.target_pair {
                                Some(target) => target == (info.vid, info.pid),
                                None => true,
                            }
                        } else {
                            self.accepted_connections
                                .lock()
                                .is_ok_and(|g| Self::accepts_info(&g, info))
                        }
                    }
                    None => false,
                };

                if raw.header.dwType == RIM_TYPEKEYBOARD {
                    let kb = raw.data.keyboard;
                    let dev_tag = dev_info
                        .as_ref()
                        .map(|info| format!("{}:{:04X}:{:04X}", info.transport, info.vid, info.pid))
                        .unwrap_or_else(|| format!("raw:{}", hdev as isize));
                    if kb.VKey == 0xFF || kb.MakeCode == 0 {
                        trace_log!(
                            TraceLevel::Debug, "key_raw_drop",
                            "reason" => "invalid_report",
                            "device" => dev_tag,
                            "vk" => kb.VKey,
                            "scan" => kb.MakeCode
                        );
                        return;
                    }
                    let down = (kb.Flags & 0x01) == 0; // RI_KEY_BREAK = 1
                    let extended = (kb.Flags & 0x02) != 0; // RI_KEY_E0 = 2
                    let now_ms = self.now_ms();
                    let leaked = self
                        .suppression
                        .lock()
                        .map(|mut sup| {
                            sup.record_raw_keyboard(
                                now_ms,
                                kb.MakeCode,
                                extended,
                                down,
                                is_remote,
                            )
                        })
                        .unwrap_or(false);
                    if !is_remote {
                        // Real keyboards and mice produce one event per keystroke; logging every
                        // one buries the remote's own timeline. Log the first drop per device and
                        // every 500th afterwards. Our own injected events (`raw:0`, no device
                        // record) stay unthrottled because they prove SendInput reached Windows.
                        let should_log = if dev_info.is_some() {
                            let seen = {
                                let counter = self
                                    .foreign_drops
                                    .entry(dev_tag.clone())
                                    .or_insert(0);
                                *counter += 1;
                                *counter
                            };
                            seen == 1 || seen % 500 == 0
                        } else {
                            true
                        };
                        if should_log {
                            trace_log!(
                                TraceLevel::Debug, "key_raw_drop",
                                "reason" => "not_accepted_device",
                                "device" => dev_tag,
                                "learn" => learn.active,
                                "vk" => kb.VKey,
                                "scan" => kb.MakeCode,
                                "down" => down
                            );
                        }
                        if !learn.active && self.held_keys.contains_key(&(hdev as isize)) {
                            let conns = self
                                .accepted_connections
                                .lock()
                                .map(|g| g.clone())
                                .unwrap_or_default();
                            self.prune_unaccepted_held_keys(&conns);
                        }
                        return;
                    }
                    let Some(trigger) = canonical_win_keyboard_trigger(kb.MakeCode, kb.VKey, kb.Flags)
                    else {
                        trace_log!(
                            TraceLevel::Warn, "key_raw_drop",
                            "reason" => "unmapped_scan",
                            "device" => dev_tag,
                            "vk" => kb.VKey,
                            "scan" => kb.MakeCode,
                            "flags" => kb.Flags
                        );
                        return;
                    };
                    if leaked {
                        self.leak_count = self.leak_count.saturating_add(1);
                        trace_log!(
                            TraceLevel::Warn, "key_leak",
                            "trigger" => &trigger,
                            "device" => dev_tag,
                            "vk" => kb.VKey,
                            "scan" => kb.MakeCode,
                            "down" => down,
                            "leaks" => self.leak_count
                        );
                    }
                    let hdev_key = hdev as isize;
                    if down {
                        let held = self.held_keys.entry(hdev_key).or_default();
                        if !held.insert(trigger.clone()) {
                            // A previous key-up never cleared the hold: every later press of this
                            // trigger is dropped until the device is removed. This is the exact
                            // shape of "the button works once and then goes dead".
                            trace_log!(
                                TraceLevel::Warn, "key_raw_drop",
                                "reason" => "held_without_release",
                                "device" => dev_tag,
                                "trigger" => trigger
                            );
                            return; // Ignore OS auto-repeat; runtime engine owns hold-repeat
                        }
                    } else {
                        let removed = self
                            .held_keys
                            .get_mut(&hdev_key)
                            .is_some_and(|held| held.remove(&trigger));
                        if !removed {
                            trace_log!(
                                TraceLevel::Debug, "key_raw_drop",
                                "reason" => "up_without_down",
                                "device" => dev_tag,
                                "trigger" => trigger
                            );
                            return;
                        }
                        // Emit logical key-up ONLY when the last physical accepted device holding
                        // `trigger` releases it (R8-08)!
                        let still_held_elsewhere = self
                            .held_keys
                            .iter()
                            .any(|(&other, keys)| other != hdev_key && keys.contains(&trigger));
                        if still_held_elsewhere {
                            trace_log!(
                                TraceLevel::Debug, "key_raw_drop",
                                "reason" => "still_held_elsewhere",
                                "device" => dev_tag,
                                "trigger" => trigger
                            );
                            return;
                        }
                    }
                    let (vid, pid, hid_transport) = match dev_info.as_ref() {
                        Some(info) if info.transport == "蓝牙" => (info.vid, info.pid, "os_hid_ble"),
                        Some(info) if info.transport == "USB" => (info.vid, info.pid, "os_hid_usb"),
                        Some(info) => (info.vid, info.pid, "os_hid"),
                        None => (0, 0, "os_hid"),
                    };
                    let payload_start = (hdr_size as usize).min(buf.len());
                    let payload_end = (payload_start + 64).min(buf.len());
                    let hex = RawKeyPacket::bytes_to_hex(&buf[payload_start..payload_end]);
                    let parsed_usage = RawKeyPacket::parse_hid_trigger(&trigger);
                    let raw_packet = RawKeyPacket {
                        source: "captured".to_string(),
                        transport: hid_transport.to_string(),
                        vendor: vid,
                        product: pid,
                        interface: None,
                        report_id: None,
                        usage_page: parsed_usage.map(|(p, _)| p),
                        usage: parsed_usage.map(|(_, u)| u),
                        press_hex: if down { hex.clone() } else { String::new() },
                        release_hex: if down { String::new() } else { hex },
                    };
                    trace_log!(
                        TraceLevel::Info, "key_rx",
                        "trigger" => &trigger,
                        "down" => down,
                        "device" => format!("{hid_transport}:{vid:04X}:{pid:04X}")
                    );
                    (self.on_event)(SourceEvent::Key {
                        trigger,
                        down,
                        raw_packet: Some(raw_packet),
                    });
                } else if raw.header.dwType == RIM_TYPEHID && is_remote {
                    // Best-effort Consumer Control (Page 12) report decoding for Bluetooth/USB remotes
                    let offset = hdr_size as usize;
                    if buf.len() >= offset + 8 {
                        let width = u32::from_le_bytes(buf[offset..offset + 4].try_into().unwrap()) as usize;
                        let count = u32::from_le_bytes(buf[offset + 4..offset + 8].try_into().unwrap()) as usize;
                        let data_start = offset + 8;
                        if width > 0 && count > 0 && data_start + width * count <= buf.len() {
                            for i in 0..count {
                                let rep = &buf[data_start + i * width..data_start + (i + 1) * width];
                                if let Some((page, usage)) = decode_hid_usage(rep) {
                                    self.handle_hid_report(
                                        hdev as isize,
                                        dev_info.as_ref(),
                                        rep,
                                        page,
                                        usage,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }

        fn handle_hid_report(
            &mut self,
            hdev_key: isize,
            dev_info: Option<&WinRawDeviceInfo>,
            report: &[u8],
            page: u8,
            usage: u16,
        ) {
            let prefix = format!("hid:{page}:");
            let now_ms = self.now_ms();
            let (vid, pid, hid_transport) = match dev_info {
                Some(info) if info.transport == "蓝牙" => (info.vid, info.pid, "os_hid_ble"),
                Some(info) if info.transport == "USB" => (info.vid, info.pid, "os_hid_usb"),
                Some(info) => (info.vid, info.pid, "os_hid"),
                None => (0, 0, "os_hid"),
            };
            let hex = RawKeyPacket::bytes_to_hex(report);
            if usage == 0 {
                // Release all currently held hid:12:* triggers on this device (suppressing logical
                // key-up for triggers still held by another accepted physical device, R8-08).
                let to_release: Vec<String> = self
                    .held_keys
                    .get(&hdev_key)
                    .map(|held| {
                        held.iter()
                            .filter(|t| t.starts_with(&prefix))
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                for trigger in to_release {
                    if let Some(held) = self.held_keys.get_mut(&hdev_key) {
                        held.remove(&trigger);
                    }
                    let still_held_elsewhere = self
                        .held_keys
                        .iter()
                        .any(|(&other, keys)| other != hdev_key && keys.contains(&trigger));
                    if still_held_elsewhere {
                        continue;
                    }
                    if let Ok(mut sup) = self.suppression.lock() {
                        sup.record_raw_consumer(now_ms, &trigger, false, true);
                    }
                    trace_log!(
                        TraceLevel::Info, "key_rx",
                        "trigger" => &trigger,
                        "down" => false,
                        "device" => format!("{hid_transport}:{vid:04X}:{pid:04X}")
                    );
                    let parsed = RawKeyPacket::parse_hid_trigger(&trigger);
                    (self.on_event)(SourceEvent::Key {
                        trigger,
                        down: false,
                        raw_packet: Some(RawKeyPacket {
                            source: "captured".to_string(),
                            transport: hid_transport.to_string(),
                            vendor: vid,
                            product: pid,
                            interface: None,
                            report_id: (report.len() == 3).then_some(report[0]),
                            usage_page: parsed.map(|(p, _)| p),
                            usage: parsed.map(|(_, u)| u),
                            press_hex: String::new(),
                            release_hex: hex.clone(),
                        }),
                    });
                }
            } else {
                let trigger = format!("hid:{page}:{usage}");
                let held = self.held_keys.entry(hdev_key).or_default();
                if held.insert(trigger.clone()) {
                    if let Ok(mut sup) = self.suppression.lock() {
                        sup.record_raw_consumer(now_ms, &trigger, true, true);
                    }
                    trace_log!(
                        TraceLevel::Info, "key_rx",
                        "trigger" => &trigger,
                        "down" => true,
                        "device" => format!("{hid_transport}:{vid:04X}:{pid:04X}")
                    );
                    (self.on_event)(SourceEvent::Key {
                        trigger,
                        down: true,
                        raw_packet: Some(RawKeyPacket {
                            source: "captured".to_string(),
                            transport: hid_transport.to_string(),
                            vendor: vid,
                            product: pid,
                            interface: None,
                            report_id: (report.len() == 3).then_some(report[0]),
                            usage_page: Some(u32::from(page)),
                            usage: Some(u32::from(usage)),
                            press_hex: hex,
                            release_hex: String::new(),
                        }),
                    });
                }
            }
        }

        fn handle_device_change(&mut self, wparam: WPARAM, lparam: LPARAM) {
            let hdev = lparam;
            if wparam == 2 {
                // GIDC_REMOVAL: cancel pending gestures & release OS-held outputs ONLY for triggers
                // not still actively held by another accepted device (R5-18, R7-14)!
                self.device_cache.remove(&hdev);
                if let Some(held) = self.held_keys.remove(&hdev) {
                    trace_log!(
                        TraceLevel::Warn, "device_removed",
                        "handle" => hdev as isize,
                        "held" => held.len()
                    );
                    let mut triggers: Vec<String> = held
                        .into_iter()
                        .filter(|t| !self.held_keys.values().any(|other| other.contains(t)))
                        .collect();
                    triggers.sort();
                    if !triggers.is_empty() {
                        // A removed device can never deliver the matching key-up, so the filter's
                        // "still held" entry must go too; otherwise the hook keeps swallowing the
                        // key after replug.
                        if let Ok(mut sup) = self.suppression.lock() {
                            for trigger in &triggers {
                                sup.forget_trigger(trigger);
                            }
                        }
                        (self.on_event)(SourceEvent::CancelKeys(triggers));
                    }
                } else {
                    trace_log!(TraceLevel::Debug, "device_removed", "handle" => hdev as isize);
                }
            } else {
                trace_log!(TraceLevel::Debug, "device_arrived", "handle" => hdev as isize);
            }
            self.refresh_presence(false);
        }

        fn drain_raw_input(&mut self) {
            unsafe {
                let mut msg: MSG = std::mem::zeroed();
                while PeekMessageW(&mut msg, self.hwnd, WM_INPUT_DEVICE_CHANGE, WM_INPUT, PM_REMOVE)
                    != 0
                {
                    if msg.message == WM_INPUT {
                        self.handle_wm_input(msg.lParam);
                    } else if msg.message == WM_INPUT_DEVICE_CHANGE {
                        self.handle_device_change(msg.wParam, msg.lParam);
                    }
                }
            }
        }
    }

    unsafe extern "system" fn wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if msg == WM_INPUT {
            TLS_STATE.with(|cell| {
                if let Ok(mut opt) = cell.try_borrow_mut() {
                    if let Some(st) = opt.as_mut() {
                        st.handle_wm_input(lparam);
                    }
                }
            });
            return 0;
        }
        if msg == WM_INPUT_DEVICE_CHANGE {
            TLS_STATE.with(|cell| {
                if let Ok(mut opt) = cell.try_borrow_mut() {
                    if let Some(st) = opt.as_mut() {
                        st.handle_device_change(wparam, lparam);
                    }
                }
            });
            return 0;
        }
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    unsafe extern "system" fn low_level_keyboard_proc(
        code: i32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        let mut swallow = false;
        let mut hook_handle: HHOOK = ptr::null_mut();

        if code == HC_ACTION as i32
            && lparam != 0
            && matches!(wparam as u32, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP)
        {
            let info = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
            let mut flags = info.flags;
            if matches!(wparam as u32, WM_KEYUP | WM_SYSKEYUP) {
                flags |= LLKHF_UP_BIT;
            }
            TLS_STATE.with(|cell| {
                if let Ok(mut opt) = cell.try_borrow_mut() {
                    if let Some(st) = opt.as_mut() {
                        hook_handle = st.hook;
                        // Never swallow anything during learn mode
                        let learning = st.learn_filter.lock().is_ok_and(|g| g.active);
                        if !learning {
                            let classified = st
                                .suppression
                                .lock()
                                .ok()
                                .and_then(|s| {
                                    s.classify_hook_key(info.vkCode as u16, info.scanCode as u16, flags)
                                });
                            if let Some((watch_key, down)) = classified {
                                st.drain_raw_input();
                                let now_ms = st.now_ms();
                                // Strict pass: only a fresh Raw Input record may decide here.
                                // The "still held" fallback answers immediately, and swallowing
                                // immediately stops Windows from generating this event's Raw Input
                                // record — which is how a key-up gets lost forever.
                                let mut verdict = st.suppression.lock().ok().and_then(|mut s| {
                                    s.decide_from_recorded_ex(now_ms, watch_key, down, false)
                                });
                                if verdict.is_none() {
                                    // Bounded wait for an already queued Raw Input record.
                                    let _ = unsafe {
                                        MsgWaitForMultipleObjects(
                                            0,
                                            ptr::null(),
                                            0,
                                            RAW_INPUT_DRAIN_WAIT_MS,
                                            QS_RAWINPUT,
                                        )
                                    };
                                    st.drain_raw_input();
                                    let now2 = st.now_ms();
                                    verdict = st.suppression.lock().ok().and_then(|mut s| {
                                        s.decide_from_recorded_ex(now2, watch_key, down, true)
                                    });
                                    if verdict.is_some_and(HookVerdict::from_fallback) && !down {
                                        // About to swallow a release nothing else knows about:
                                        // repair both state machines instead of dead-locking the key.
                                        if let Some(trigger) = canonical_win_keyboard_trigger(
                                            info.scanCode as u16,
                                            info.vkCode as u16,
                                            hook_flags_to_raw(flags),
                                        ) {
                                            st.repair_swallowed_release(&trigger, watch_key);
                                        }
                                    }
                                }
                                swallow = verdict.is_some_and(HookVerdict::swallow);
                                if !swallow {
                                    // Remember the pass so the Raw Input side can tell a real
                                    // keyboard key from a remote key that also reached Windows.
                                    let pass_ms = st.now_ms();
                                    if let Ok(mut sup) = st.suppression.lock() {
                                        sup.note_hook_pass(pass_ms, watch_key, down);
                                    }
                                }
                                // The hook decides whether the remote's own keystroke reaches
                                // Windows. "no_correlation" means the raw record was late or
                                // missing, so the physical key leaked to the foreground app.
                                trace_log!(
                                    TraceLevel::Debug, "hook",
                                    "vk" => info.vkCode,
                                    "scan" => info.scanCode,
                                    "down" => down,
                                    "flags" => flags,
                                    "watch" => format!("{watch_key:?}"),
                                    "verdict" => match verdict {
                                        Some(HookVerdict::RemoteRecord) => "remote_record",
                                        Some(HookVerdict::OtherRecord) => "other_record",
                                        Some(HookVerdict::HeldFallback) => "held_fallback",
                                        None => "no_correlation",
                                    },
                                    "swallow" => swallow
                                );
                            }
                        }
                    }
                }
            });
        }

        if swallow {
            return 1;
        }
        unsafe { CallNextHookEx(hook_handle, code, wparam, lparam) }
    }

    pub fn run_raw_input_loop(
        stop: Arc<AtomicBool>,
        accepted_connections: Arc<Mutex<Vec<Connection>>>,
        learn_filter: Arc<Mutex<WinLearnFilter>>,
        suppression: Arc<Mutex<SuppressionFilter>>,
        pairs_dirty: Arc<AtomicBool>,
        on_event: Arc<dyn Fn(SourceEvent) + Send + Sync>,
    ) {
        let class_name: Vec<u16> = OsStr::new("RemoteHubRawInputWnd")
            .encode_wide()
            .chain(Some(0))
            .collect();

        unsafe {
            let wc = WNDCLASSW {
                style: 0,
                lpfnWndProc: Some(wnd_proc),
                cbClsExtra: 0,
                cbWndExtra: 0,
                hInstance: ptr::null_mut(),
                hIcon: ptr::null_mut(),
                hCursor: ptr::null_mut(),
                hbrBackground: ptr::null_mut(),
                lpszMenuName: ptr::null(),
                lpszClassName: class_name.as_ptr(),
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                0,
                class_name.as_ptr(),
                class_name.as_ptr(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                ptr::null_mut(),
                ptr::null_mut(),
                ptr::null(),
            );
            if hwnd.is_null() {
                return;
            }
            let flags = RIDEV_INPUTSINK | RIDEV_DEVNOTIFY;
            let rid = [
                RAWINPUTDEVICE {
                    usUsagePage: 0x01,
                    usUsage: 0x06,
                    dwFlags: flags,
                    hwndTarget: hwnd,
                },
                RAWINPUTDEVICE {
                    usUsagePage: 0x0C,
                    usUsage: 0x01,
                    dwFlags: flags,
                    hwndTarget: hwnd,
                },
                // System Control (power/sleep/wake): the remote's power key lives here, and without
                // this registration Windows handles it silently and the app never sees it.
                RAWINPUTDEVICE {
                    usUsagePage: 0x01,
                    usUsage: 0x80,
                    dwFlags: flags,
                    hwndTarget: hwnd,
                },
            ];
            let _ = RegisterRawInputDevices(
                rid.as_ptr(),
                rid.len() as u32,
                size_of::<RAWINPUTDEVICE>() as u32,
            );

            let hook = SetWindowsHookExW(
                WH_KEYBOARD_LL,
                Some(low_level_keyboard_proc),
                ptr::null_mut(),
                0,
            );

            TLS_STATE.with(|cell| {
                let mut st = LoopState {
                    hwnd,
                    hook,
                    epoch: Instant::now(),
                    accepted_connections,
                    learn_filter,
                    suppression,
                    on_event,
                    device_cache: HashMap::new(),
                    held_keys: HashMap::new(),
                    foreign_drops: HashMap::new(),
                    leak_count: 0,
                    last_ready: false,
                };
                st.refresh_presence(true);
                *cell.borrow_mut() = Some(st);
            });

            let mut msg: MSG = std::mem::zeroed();
            while !stop.load(Ordering::Relaxed) {
                while PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                if pairs_dirty.swap(false, Ordering::SeqCst) {
                    TLS_STATE.with(|cell| {
                        if let Ok(mut opt) = cell.try_borrow_mut() {
                            if let Some(st) = opt.as_mut() {
                                st.refresh_presence(true);
                            }
                        }
                    });
                }
                thread::sleep(std::time::Duration::from_millis(6));
            }

            TLS_STATE.with(|cell| {
                *cell.borrow_mut() = None;
            });
            if !hook.is_null() {
                UnhookWindowsHookEx(hook);
            }
            let unreg = [
                RAWINPUTDEVICE {
                    usUsagePage: 0x01,
                    usUsage: 0x06,
                    dwFlags: RIDEV_REMOVE,
                    hwndTarget: ptr::null_mut(),
                },
                RAWINPUTDEVICE {
                    usUsagePage: 0x0C,
                    usUsage: 0x01,
                    dwFlags: RIDEV_REMOVE,
                    hwndTarget: ptr::null_mut(),
                },
                RAWINPUTDEVICE {
                    usUsagePage: 0x01,
                    usUsage: 0x80,
                    dwFlags: RIDEV_REMOVE,
                    hwndTarget: ptr::null_mut(),
                },
            ];
            let _ = RegisterRawInputDevices(
                unreg.as_ptr(),
                unreg.len() as u32,
                size_of::<RAWINPUTDEVICE>() as u32,
            );
            DestroyWindow(hwnd);
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn hook_flags_map_to_raw_input_flags() {
            // LLKHF_EXTENDED = 0x01, LLKHF_UP = 0x80; Raw Input uses RI_KEY_E0 = 0x02,
            // RI_KEY_BREAK = 0x01. Mixing them up silently renames `hid:7:101` to `win:93:0`.
            assert_eq!(hook_flags_to_raw(0x00), 0x00);
            assert_eq!(hook_flags_to_raw(0x01), 0x02);
            assert_eq!(hook_flags_to_raw(0x80), 0x01);
            assert_eq!(hook_flags_to_raw(0x81), 0x03);
        }

        #[test]
        fn repair_names_the_same_trigger_as_raw_input() {
            // Menu key: scan 0x5D, VK_APPS, extended. A repair with `win:93:0` would clear
            // nothing, because the engine holds this key as `hid:7:101`.
            assert_eq!(
                canonical_win_keyboard_trigger(0x5D, 0x5D, hook_flags_to_raw(0x01)).as_deref(),
                Some("hid:7:101")
            );
            assert_eq!(
                canonical_win_keyboard_trigger(0x5D, 0x5D, hook_flags_to_raw(0x81)).as_deref(),
                Some("hid:7:101")
            );
        }

        #[test]
        fn system_control_and_consumer_reports_are_told_apart() {
            // Power key as a bare System Control usage, and with a report id.
            assert_eq!(decode_hid_usage(&[0x81]), Some((1, 0x81)));
            assert_eq!(decode_hid_usage(&[0x81, 0x00]), Some((1, 0x81)));
            assert_eq!(decode_hid_usage(&[0x01, 0x81]), Some((1, 0x81)));
            // Consumer volume keys stay Consumer Control.
            assert_eq!(decode_hid_usage(&[0x01, 0xE9, 0x00]), Some((12, 0xE9)));
            assert_eq!(decode_hid_usage(&[0xE9, 0x00]), Some((12, 0xE9)));
            assert_eq!(decode_hid_usage(&[]), None);
        }
    }
}
