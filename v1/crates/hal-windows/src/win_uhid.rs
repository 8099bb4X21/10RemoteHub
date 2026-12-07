//! Virtual HID injection through WinUHid (https://github.com/cgutman/WinUHid).
//!
//! Why: some input methods (Doubao / 豆包, Qianwen) ignore synthetic `SendInput` events, because
//! Windows marks them `LLKHF_INJECTED`. A virtual HID keyboard is a real kernel HID device, so the
//! IME sees physical-looking keystrokes.
//!
//! The driver is optional: when `WinUHid.dll` or the driver is missing, every call returns `Err`
//! and `win_keys` falls back to `SendInput`. Reports are state-based, so a small held-key table
//! keeps overlapping holds (voice trigger + a shortcut) consistent and always ends with a full
//! zero report, which prevents the Win/Alt modifier from sticking.

use std::collections::BTreeMap;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use remotehub_core::trace::TraceLevel;
use remotehub_core::trace_log;

const KEYBOARD_REPORT_DESCRIPTOR: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25,
    0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x05,
    0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95, 0x01, 0x75, 0x03, 0x91,
    0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x73, 0x05, 0x07, 0x19, 0x00, 0x29, 0x73,
    0x81, 0x00, 0xC0,
];

const CONSUMER_REPORT_DESCRIPTOR: &[u8] = &[
    0x05, 0x0C, 0x09, 0x01, 0xA1, 0x01, 0x15, 0x00, 0x26, 0xFF, 0x03, 0x19, 0x00, 0x2A, 0xFF,
    0x03, 0x75, 0x10, 0x95, 0x01, 0x81, 0x00, 0xC0,
];

#[repr(C, packed)]
struct WinUHidDeviceConfig {
    supported_events: i32,
    vendor_id: u16,
    product_id: u16,
    version_number: u16,
    report_descriptor_length: u16,
    report_descriptor: *const u8,
    container_id: [u8; 16],
    instance_id: *const u16,
    hardware_ids: *const u16,
    read_report_period_us: u32,
}

type FnGetVersion = unsafe extern "system" fn() -> u32;
type FnCreateDevice = unsafe extern "system" fn(*const WinUHidDeviceConfig) -> *mut c_void;
type FnStartDevice = unsafe extern "system" fn(*mut c_void, *mut c_void, *mut c_void) -> i32;
type FnSubmitReport = unsafe extern "system" fn(*mut c_void, *const u8, u32) -> i32;
type FnDestroyDevice = unsafe extern "system" fn(*mut c_void);

struct Api {
    module: windows_sys::Win32::Foundation::HMODULE,
    create: FnCreateDevice,
    start: FnStartDevice,
    submit: FnSubmitReport,
    destroy: FnDestroyDevice,
}

struct Devices {
    api: Api,
    keyboard: *mut c_void,
    consumer: *mut c_void,
    /// Physical key state: VK -> number of owners currently holding it.
    held: BTreeMap<u16, u32>,
}

impl Drop for Devices {
    fn drop(&mut self) {
        unsafe {
            if !self.keyboard.is_null() {
                (self.api.destroy)(self.keyboard);
            }
            if !self.consumer.is_null() {
                (self.api.destroy)(self.consumer);
            }
            if !self.api.module.is_null() {
                windows_sys::Win32::Foundation::FreeLibrary(self.api.module);
            }
        }
    }
}

// Handles are only touched under `DEVICES`, which serialises access.
unsafe impl Send for Devices {}

static DEVICES: Mutex<Option<Devices>> = Mutex::new(None);
static INIT_TRIED: AtomicBool = AtomicBool::new(false);

/// Try to load the DLL and create both virtual devices. Idempotent; failures are cached for the
/// session so a missing driver never slows down every keystroke.
pub fn ensure_init() -> bool {
    if DEVICES.lock().map(|d| d.is_some()).unwrap_or(false) {
        return true;
    }
    if INIT_TRIED.swap(true, Ordering::SeqCst) {
        return false;
    }
    match init_devices() {
        Ok(devices) => {
            trace_log!(TraceLevel::Info, "uhid_ready", "devices" => 2);
            *DEVICES.lock().unwrap() = Some(devices);
            true
        }
        Err(err) => {
            trace_log!(TraceLevel::Warn, "uhid_unavailable", "reason" => &err);
            #[cfg(debug_assertions)]
            eprintln!("WinUHid unavailable: {err}");
            false
        }
    }
}

/// Whether the virtual HID is ready (never triggers loading).
pub fn is_ready() -> bool {
    DEVICES.lock().map(|d| d.is_some()).unwrap_or(false)
}

/// Press or release the named keys (`ctrl`, `ralt`, `e`, `enter`, ...).
///
/// The engine calls this for mapped shortcuts, modifier holds, and the voice trigger; the held
/// table makes overlapping calls compose instead of overwriting each other.
pub fn send_keys(keys: &[String], down: bool) -> Result<(), String> {
    if keys.is_empty() {
        return Ok(());
    }
    if !ensure_init() {
        return Err("WinUHid unavailable".to_string());
    }
    let mut vks = Vec::with_capacity(keys.len());
    for key in keys {
        let (vk, _extended) = crate::win_keys::win_vk_code(key)
            .ok_or_else(|| format!("WinUHid 不支持按键：{key}"))?;
        vks.push(vk);
    }
    let mut guard = DEVICES.lock().map_err(|_| "WinUHid lock poisoned")?;
    let devices = guard.as_mut().ok_or("WinUHid not open")?;
    if down {
        devices.press(&vks)
    } else {
        devices.release(&vks)
    }
}

/// Tap a chord: press, hold briefly, release.
pub fn tap_keys(keys: &[String], hold_ms: u64) -> Result<(), String> {
    send_keys(keys, true)?;
    std::thread::sleep(Duration::from_millis(hold_ms.clamp(10, 500)));
    send_keys(keys, false)
}

/// Media keys through the Consumer Control device (`volume_up`, `mute`, `play_pause`, ...).
pub fn send_media(op: &str) -> Result<(), String> {
    let usage = media_usage(op).ok_or_else(|| format!("未知媒体操作：{op}"))?;
    if !ensure_init() {
        return Err("WinUHid unavailable".to_string());
    }
    let mut guard = DEVICES.lock().map_err(|_| "WinUHid lock poisoned")?;
    let devices = guard.as_mut().ok_or("WinUHid not open")?;
    devices.submit_consumer(Some(usage))?;
    std::thread::sleep(Duration::from_millis(12));
    devices.submit_consumer(None)
}

/// Release everything the virtual keyboard/consumer still hold (panic or sleep/resume cleanup).
pub fn release_all() -> Result<(), String> {
    let mut guard = DEVICES.lock().map_err(|_| "WinUHid lock poisoned")?;
    let Some(devices) = guard.as_mut() else {
        return Ok(());
    };
    devices.held.clear();
    devices.submit_keyboard(&[])?;
    devices.submit_consumer(None)
}

impl Devices {
    fn press(&mut self, vks: &[u16]) -> Result<(), String> {
        // Consumer keys cannot be combined with a keyboard chord.
        if let Some(usage_vk) = vks.iter().copied().find(|vk| media_usage_vk(*vk).is_some()) {
            if vks.len() != 1 {
                return Err("Consumer Control keys cannot be combined".to_string());
            }
            let usage = media_usage_vk(usage_vk).unwrap();
            return self.submit_consumer(Some(usage));
        }
        let mut modifiers = Vec::new();
        let mut others = Vec::new();
        for vk in vks {
            if modifier_bit(*vk).is_some() {
                modifiers.push(*vk);
            } else {
                others.push(*vk);
            }
        }
        modifiers.sort_by_key(|vk| modifier_rank(*vk));
        // Multiple modifiers are added step by step (4 ms), matching a real keyboard; several
        // IMEs (WeChat Ctrl+Win, Qianwen Win+Alt) only react to that sequence.
        for vk in &modifiers {
            *self.held.entry(*vk).or_insert(0) += 1;
            self.submit_current()?;
            if modifiers.len() > 1 {
                std::thread::sleep(Duration::from_millis(4));
            }
        }
        if !others.is_empty() {
            for vk in &others {
                *self.held.entry(*vk).or_insert(0) += 1;
            }
            self.submit_current()?;
        }
        Ok(())
    }

    fn release(&mut self, vks: &[u16]) -> Result<(), String> {
        if vks.iter().any(|vk| media_usage_vk(*vk).is_some()) {
            return self.submit_consumer(None);
        }
        for vk in vks {
            if let Some(count) = self.held.get_mut(vk) {
                if *count > 1 {
                    *count -= 1;
                } else {
                    self.held.remove(vk);
                }
            }
        }
        self.submit_current()
    }

    fn submit_current(&mut self) -> Result<(), String> {
        let held: Vec<u16> = self.held.keys().copied().collect();
        // A full zero report when nothing is held doubles as the guaranteed key-up: Explorer
        // sometimes drops the last report, which would leave Win/Alt stuck.
        self.submit_keyboard(&held)
    }

    fn submit_keyboard(&mut self, vks: &[u16]) -> Result<(), String> {
        let report = build_keyboard_report(vks)?;
        let ok = unsafe { (self.api.submit)(self.keyboard, report.as_ptr(), report.len() as u32) };
        if ok == 0 {
            return Err("WinUHidSubmitInputReport 失败".to_string());
        }
        Ok(())
    }

    fn submit_consumer(&mut self, usage: Option<u16>) -> Result<(), String> {
        let report = usage.unwrap_or(0).to_le_bytes();
        let ok = unsafe { (self.api.submit)(self.consumer, report.as_ptr(), report.len() as u32) };
        if ok == 0 {
            return Err("WinUHid consumer report 失败".to_string());
        }
        Ok(())
    }
}

fn modifier_bit(vk: u16) -> Option<u8> {
    match vk {
        0x11 | 0xA2 => Some(0x01),
        0x10 | 0xA0 => Some(0x02),
        0x12 | 0xA4 => Some(0x04),
        0x5B => Some(0x08),
        0xA3 => Some(0x10),
        0xA1 => Some(0x20),
        0xA5 => Some(0x40),
        0x5C => Some(0x80),
        _ => None,
    }
}

fn modifier_rank(vk: u16) -> u8 {
    match vk {
        0x11 | 0xA2 | 0xA3 => 0,
        0x10 | 0xA0 | 0xA1 => 1,
        0x5B | 0x5C => 2,
        0x12 | 0xA4 | 0xA5 => 3,
        _ => 4,
    }
}

fn vk_usage(vk: u16) -> Option<u8> {
    if modifier_bit(vk).is_some() {
        return None;
    }
    Some(match vk {
        0x08 => 0x2A,
        0x09 => 0x2B,
        0x0D => 0x28,
        0x1B => 0x29,
        0x20 => 0x2C,
        0x21 => 0x4B,
        0x22 => 0x4E,
        0x23 => 0x4D,
        0x24 => 0x4A,
        0x25 => 0x50,
        0x26 => 0x52,
        0x27 => 0x4F,
        0x28 => 0x51,
        0x2C => 0x46, // PrintScreen
        0x2D => 0x49,
        0x2E => 0x4C,
        0x5D => 0x65,
        0x70..=0x7B => (vk - 0x70 + 0x3A) as u8, // F1-F12
        0x41..=0x5A => (vk - 0x41 + 0x04) as u8, // a-z
        0x31..=0x39 => (vk - 0x31 + 0x1E) as u8, // 1-9
        0x30 => 0x27,                             // 0
        0xBD => 0x2D,
        0xBB => 0x2E,
        0xDB => 0x2F,
        0xDD => 0x30,
        0xDC => 0x31,
        0xBA => 0x33,
        0xDE => 0x34,
        0xC0 => 0x35,
        0xBC => 0x36,
        0xBE => 0x37,
        0xBF => 0x38,
        _ => return None,
    })
}

fn build_keyboard_report(vks: &[u16]) -> Result<[u8; 8], String> {
    let mut modifier = 0u8;
    let mut usages = Vec::new();
    for &vk in vks {
        if let Some(bit) = modifier_bit(vk) {
            modifier |= bit;
            continue;
        }
        let usage = vk_usage(vk).ok_or_else(|| format!("WinUHid 不支持 VK 0x{vk:02X}"))?;
        if !usages.contains(&usage) {
            usages.push(usage);
        }
    }
    if usages.len() > 6 {
        return Err("WinUHid 键盘最多同时 6 个非修饰键".to_string());
    }
    let mut report = [0u8; 8];
    report[0] = modifier;
    for (index, usage) in usages.into_iter().enumerate() {
        report[2 + index] = usage;
    }
    Ok(report)
}

fn media_usage(op: &str) -> Option<u16> {
    Some(match op {
        "mute" => 0x00E2,
        "volume_down" => 0x00EA,
        "volume_up" => 0x00E9,
        "next_track" => 0x00B5,
        "previous_track" => 0x00B6,
        "play_pause" => 0x00CD,
        _ => return None,
    })
}

fn media_usage_vk(vk: u16) -> Option<u16> {
    match vk {
        0xAD => Some(0x00E2),
        0xAE => Some(0x00EA),
        0xAF => Some(0x00E9),
        0xB0 => Some(0x00B5),
        0xB1 => Some(0x00B6),
        0xB3 => Some(0x00CD),
        _ => None,
    }
}

fn dll_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(path) = std::env::var("REMOTEHUB_WINUHID_DLL") {
        let trimmed = path.trim();
        if !trimmed.is_empty() {
            out.push(PathBuf::from(trimmed));
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            out.push(dir.join("WinUHid.dll"));
            out.push(dir.join("winuhid").join("WinUHid.dll"));
            out.push(dir.join("resources").join("winuhid").join("WinUHid.dll"));
        }
    }
    if let Some(manifest) = option_env!("CARGO_MANIFEST_DIR") {
        out.push(
            PathBuf::from(manifest)
                .join("resources")
                .join("winuhid")
                .join("WinUHid.dll"),
        );
    }
    out
}

fn init_devices() -> Result<Devices, String> {
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    let path = dll_candidates()
        .into_iter()
        .find(|candidate| candidate.is_file())
        .ok_or_else(|| "未找到 WinUHid.dll（随安装包提供）".to_string())?;
    let wide: Vec<u16> = path
        .to_string_lossy()
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let module = unsafe { LoadLibraryW(wide.as_ptr()) };
    if module.is_null() {
        return Err(format!("加载 WinUHid.dll 失败：{}", path.display()));
    }

    unsafe fn symbol<T>(
        module: windows_sys::Win32::Foundation::HMODULE,
        name: &[u8],
    ) -> Result<T, String> {
        let proc = unsafe { GetProcAddress(module, name.as_ptr()) };
        let Some(proc) = proc else {
            return Err(format!(
                "WinUHid.dll 缺少 {}",
                String::from_utf8_lossy(name).trim_end_matches('\0')
            ));
        };
        Ok(unsafe { std::mem::transmute_copy(&proc) })
    }

    let result = (|| -> Result<Devices, String> {
        let get_version: FnGetVersion = unsafe { symbol(module, b"WinUHidGetDriverInterfaceVersion\0")? };
        let create: FnCreateDevice = unsafe { symbol(module, b"WinUHidCreateDevice\0")? };
        let start: FnStartDevice = unsafe { symbol(module, b"WinUHidStartDevice\0")? };
        let submit: FnSubmitReport = unsafe { symbol(module, b"WinUHidSubmitInputReport\0")? };
        let destroy: FnDestroyDevice = unsafe { symbol(module, b"WinUHidDestroyDevice\0")? };

        let version = unsafe { get_version() };
        if version < 1 {
            return Err(format!("WinUHid 驱动不可用（接口版本 {version}）"));
        }
        let api = Api {
            module,
            create,
            start,
            submit,
            destroy,
        };
        let keyboard = create_device(&api, KEYBOARD_REPORT_DESCRIPTOR, 1, "10RemoteHubKeyboard")?;
        let consumer = match create_device(&api, CONSUMER_REPORT_DESCRIPTOR, 2, "10RemoteHubConsumer") {
            Ok(handle) => handle,
            Err(err) => {
                unsafe { (api.destroy)(keyboard) };
                return Err(err);
            }
        };
        let mut devices = Devices {
            api,
            keyboard,
            consumer,
            held: BTreeMap::new(),
        };
        // Start from a clean state.
        let _ = devices.submit_keyboard(&[]);
        let _ = devices.submit_consumer(None);
        Ok(devices)
    })();

    if result.is_err() {
        unsafe {
            windows_sys::Win32::Foundation::FreeLibrary(module);
        }
    }
    result
}

fn create_device(
    api: &Api,
    descriptor: &[u8],
    product_id: u16,
    instance_id: &str,
) -> Result<*mut c_void, String> {
    let mut wide: Vec<u16> = instance_id.encode_utf16().chain(std::iter::once(0)).collect();
    let config = WinUHidDeviceConfig {
        supported_events: 0,
        vendor_id: 0,
        product_id,
        version_number: 1,
        report_descriptor_length: descriptor.len() as u16,
        report_descriptor: descriptor.as_ptr(),
        container_id: [0u8; 16],
        instance_id: wide.as_mut_ptr(),
        hardware_ids: std::ptr::null(),
        read_report_period_us: 0,
    };
    let device = unsafe { (api.create)(&config) };
    if device.is_null() {
        return Err(format!("WinUHidCreateDevice 失败（{instance_id}）"));
    }
    if unsafe { (api.start)(device, std::ptr::null_mut(), std::ptr::null_mut()) } == 0 {
        unsafe { (api.destroy)(device) };
        return Err(format!("WinUHidStartDevice 失败（{instance_id}）"));
    }
    Ok(device)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_use_boot_layout_and_modifier_bits() {
        assert_eq!(build_keyboard_report(&[0x11, 0x43]).unwrap()[0], 0x01); // Ctrl+C
        assert_eq!(build_keyboard_report(&[0xA5]).unwrap()[0], 0x40); // right Alt
        assert_eq!(build_keyboard_report(&[0x5B, 0x45]).unwrap()[0], 0x08); // Win+E
        let report = build_keyboard_report(&[0xA5]).unwrap();
        assert_eq!(&report[2..], &[0, 0, 0, 0, 0, 0]);
    }

    /// Live check of the installed driver + bundled DLL; ignored by default.
    ///
    /// `REMOTEHUB_WINUHID_DLL=<repo>/v1/apps/desktop/src-tauri/resources/winuhid/WinUHid.dll`
    #[test]
    #[ignore = "needs the WinUHid driver installed"]
    fn live_init_and_tap_right_alt() {
        assert!(ensure_init(), "WinUHid unavailable");
        send_keys(&["ralt".to_string()], true).unwrap();
        std::thread::sleep(Duration::from_millis(80));
        send_keys(&["ralt".to_string()], false).unwrap();
    }

    #[test]
    fn media_usages_map_to_consumer_page() {
        assert_eq!(media_usage("volume_up"), Some(0x00E9));
        assert_eq!(media_usage_vk(0xAF), Some(0x00E9));
        assert_eq!(media_usage("nope"), None);
    }
}