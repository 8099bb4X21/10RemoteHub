//! Live macOS `IOHIDManager` shared HID input reader & device enumerator for USB & Bluetooth HID remotes.
//!
//! Reads Keyboard (Page 7), Button (Page 9), and Consumer Control (Page 12) usages non-exclusively:
//! - Excludes built-in Apple keyboard/trackpad (`Built-In == true`) so the laptop keyboard never triggers actions.
//! - Filters by active remote `(vendor, product)` pairs in normal mode, and accepts the target (or any external)
//!   remote during `learn_mode` so brand-new remotes can be learned out of the box.
//! - Emits live `SourceEvent::StatusChanged` (Ready / WaitingForDevice) on attach, detach, and pair changes.

use remotehub_core::model::{Connection, ConnectionTransport};
use remotehub_core::source::SourceEvent;
use remotehub_runtime::{DetectedDevice, UnlistedDevice};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(target_os = "macos")]
use std::thread;
use std::thread::JoinHandle;

/// Whether an IOHID input value names one real key (v0.3.1 `hid_capture.c` filter).
///
/// For array-style reports (keyboard key-code bytes, a 16-bit consumer code) macOS also reports
/// the array element itself with usage `0xFFFFFFFF`; letting that through made every arrow, OK
/// and volume key of a `620A:0407` remote read as one `hid:7:4294967295` / `hid:12:…` key.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn is_key_usage(page: u32, usage: u32) -> bool {
    matches!(page, 7 | 9 | 12) && usage != 0 && usage <= 0xFFFF && !(page == 7 && usage < 4)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LearnFilter {
    pub active: bool,
    pub target_pair: Option<(u16, u16)>,
}

/// Read-only list of connected HID devices whose interfaces declare no keyboard/consumer page
/// (v0.3.1 `MacHIDProbe.unlisted`). Never opens a device.
pub fn enumerate_mac_unlisted_devices() -> Vec<UnlistedDevice> {
    #[cfg(target_os = "macos")]
    {
        native::enumerate_unlisted_devices()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

/// Read-only enumeration of connected external USB & Bluetooth HID remotes via `IOHIDManager`.
pub fn enumerate_mac_hid_devices() -> Vec<DetectedDevice> {
    #[cfg(target_os = "macos")]
    {
        native::enumerate_hid_devices()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

/// `(vendor, product)` pairs the shared reader may open. Never includes the `0416:0602` receiver
/// (owned exclusively by the root helper, which detaches its kernel HID driver) and never matches
/// "all devices": opening every HID device while the helper detaches the receiver raced inside
/// IOHIDFamily and panicked the kernel twice on 2026-11-27.
///
/// `learn_any_pairs` are the external remote-like devices found by a read-only enumeration while
/// learning without a chosen target.
pub fn shared_reader_pairs(
    connections: &[Connection],
    learn: LearnFilter,
    learn_any_pairs: &[(u16, u16)],
) -> std::collections::BTreeSet<(u16, u16)> {
    use remotehub_core::protocols::RECEIVER_0416_0602;
    const APPLE_VENDOR_ID: u16 = 0x05AC;
    let candidates: Vec<(u16, u16)> = if learn.active {
        match learn.target_pair {
            Some(pair) => vec![pair],
            None => learn_any_pairs
                .iter()
                .copied()
                .filter(|(v, _)| *v != APPLE_VENDOR_ID)
                .collect(),
        }
    } else {
        connections.iter().map(|c| (c.vendor, c.product)).collect()
    };
    candidates
        .into_iter()
        .filter(|&pair| pair != RECEIVER_0416_0602 && pair != (0, 0))
        .collect()
}

pub struct MacHidSharedReader {
    stop: Arc<AtomicBool>,
    accepted_connections: Arc<Mutex<Vec<Connection>>>,
    learn_filter: Arc<Mutex<LearnFilter>>,
    pairs_dirty: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
}

impl MacHidSharedReader {
    pub fn spawn<F>(connections: Vec<Connection>, on_event: F) -> Self
    where
        F: Fn(SourceEvent) + Send + Sync + 'static,
    {
        let stop = Arc::new(AtomicBool::new(false));
        let accepted_connections = Arc::new(Mutex::new(connections));
        let learn_filter = Arc::new(Mutex::new(LearnFilter::default()));
        let pairs_dirty = Arc::new(AtomicBool::new(true));

        #[cfg(target_os = "macos")]
        let worker = {
            let stop_bg = Arc::clone(&stop);
            let conns_bg = Arc::clone(&accepted_connections);
            let learn_bg = Arc::clone(&learn_filter);
            let dirty_bg = Arc::clone(&pairs_dirty);
            let cb = Arc::new(on_event);
            thread::Builder::new()
                .name("remotehub-mac-iohid".to_string())
                .spawn(move || native::run_iohid_loop(stop_bg, conns_bg, learn_bg, dirty_bg, cb))
                .ok()
        };

        #[cfg(not(target_os = "macos"))]
        let worker = {
            let _ = on_event;
            let _ = ConnectionTransport::Usb;
            None
        };

        Self {
            stop,
            accepted_connections,
            learn_filter,
            pairs_dirty,
            worker,
        }
    }

    pub fn set_accepted_connections(&self, connections: Vec<Connection>) {
        *self.accepted_connections.lock().unwrap() = connections;
        self.pairs_dirty.store(true, Ordering::SeqCst);
    }

    pub fn set_learn_mode(&self, active: bool, target_pair: Option<(u16, u16)>) {
        *self.learn_filter.lock().unwrap() = LearnFilter {
            active,
            target_pair,
        };
        self.pairs_dirty.store(true, Ordering::SeqCst);
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(h) = self.worker.take() {
            let _ = h.join();
        }
    }
}

impl Drop for MacHidSharedReader {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(target_os = "macos")]
mod native {
    use super::*;
    use remotehub_core::model::RawKeyPacket;

    /// Learn-time HID trace (`~/Library/Application Support/RemoteHub/logs/hid-learn.log`, capped
    /// at 512 KiB): manager opens, device arrivals/removals and every raw value while learning,
    /// filtered or not. A `18D1:9450` remote paired to macOS Bluetooth gave no test press at all
    /// (2026-11-27) and nothing showed whether macOS delivered its values.
    fn learn_diag(line: &str) {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let dir = std::path::Path::new(&home).join("Library/Application Support/RemoteHub/logs");
        let path = dir.join("hid-learn.log");
        let _ = std::fs::create_dir_all(&dir);
        if std::fs::metadata(&path).is_ok_and(|m| m.len() >= 512 * 1024) {
            let _ = std::fs::rename(&path, path.with_extension("log.1"));
        }
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            use std::io::Write;
            let _ = writeln!(f, "{ts:.3} {line}");
        }
    }

    fn learning(ctx: &CallbackCtx) -> bool {
        ctx.learn_filter.lock().is_ok_and(|g| g.active)
    }
    use remotehub_core::protocols::RECEIVER_0416_0602;
    use remotehub_core::source::{ChannelHealth, HealthCode, SourceStatus, TransportKind};
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::ptr;

    type CFIndex = isize;
    type IOReturn = i32;

    const K_CF_NUMBER_SINT32_TYPE: i32 = 3;
    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;
    const APPLE_VENDOR_ID: u16 = 0x05AC;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopDefaultMode: *const c_void;
        fn CFRunLoopGetCurrent() -> *mut c_void;
        fn CFRunLoopRunInMode(
            mode: *const c_void,
            seconds: f64,
            return_after_source_handled: u8,
        ) -> i32;
        fn CFStringCreateWithBytes(
            alloc: *const c_void,
            bytes: *const u8,
            num_bytes: CFIndex,
            encoding: u32,
            is_external: u8,
        ) -> *const c_void;
        fn CFStringGetCString(
            the_string: *const c_void,
            buffer: *mut u8,
            buffer_size: CFIndex,
            encoding: u32,
        ) -> u8;
        fn CFNumberGetValue(number: *const c_void, the_type: i32, value_ptr: *mut c_void) -> u8;
        fn CFBooleanGetValue(boolean: *const c_void) -> u8;
        fn CFGetTypeID(cf: *const c_void) -> usize;
        fn CFBooleanGetTypeID() -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFNumberGetTypeID() -> usize;
        fn CFDataGetTypeID() -> usize;
        fn CFDataGetLength(data: *const c_void) -> CFIndex;
        fn CFDataGetBytePtr(data: *const c_void) -> *const u8;
        fn CFSetGetCount(the_set: *const c_void) -> CFIndex;
        fn CFSetGetValues(the_set: *const c_void, values: *mut *const c_void);
        fn CFRelease(cf: *const c_void);
        static kCFTypeDictionaryKeyCallBacks: u8;
        static kCFTypeDictionaryValueCallBacks: u8;
        static kCFTypeArrayCallBacks: u8;
        fn CFDictionaryCreateMutable(
            alloc: *const c_void,
            capacity: CFIndex,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> *mut c_void;
        fn CFDictionarySetValue(dict: *mut c_void, key: *const c_void, value: *const c_void);
        fn CFNumberCreate(alloc: *const c_void, the_type: i32, value_ptr: *const c_void) -> *const c_void;
        fn CFArrayCreate(
            alloc: *const c_void,
            values: *const *const c_void,
            num_values: CFIndex,
            callbacks: *const c_void,
        ) -> *const c_void;
    }

    #[link(name = "IOKit", kind = "framework")]
    unsafe extern "C" {
        fn IOHIDManagerCreate(allocator: *const c_void, options: u32) -> *mut c_void;
        fn IOHIDManagerSetDeviceMatching(manager: *mut c_void, matching: *const c_void);
        fn IOHIDManagerSetDeviceMatchingMultiple(manager: *mut c_void, multiple: *const c_void);
        fn IOHIDManagerUnscheduleFromRunLoop(
            manager: *mut c_void,
            run_loop: *mut c_void,
            run_loop_mode: *const c_void,
        );
        fn IOHIDManagerCopyDevices(manager: *mut c_void) -> *const c_void;
        fn IOHIDManagerRegisterDeviceMatchingCallback(
            manager: *mut c_void,
            callback: extern "C" fn(*mut c_void, IOReturn, *mut c_void, *mut c_void),
            context: *mut c_void,
        );
        fn IOHIDManagerRegisterDeviceRemovalCallback(
            manager: *mut c_void,
            callback: extern "C" fn(*mut c_void, IOReturn, *mut c_void, *mut c_void),
            context: *mut c_void,
        );
        fn IOHIDManagerRegisterInputValueCallback(
            manager: *mut c_void,
            callback: extern "C" fn(*mut c_void, IOReturn, *mut c_void, *mut c_void),
            context: *mut c_void,
        );
        fn IOHIDManagerScheduleWithRunLoop(
            manager: *mut c_void,
            run_loop: *mut c_void,
            run_loop_mode: *const c_void,
        );
        fn IOHIDManagerOpen(manager: *mut c_void, options: u32) -> IOReturn;
        fn IOHIDManagerClose(manager: *mut c_void, options: u32) -> IOReturn;

        fn IOHIDValueGetElement(value: *mut c_void) -> *mut c_void;
        fn IOHIDValueGetIntegerValue(value: *mut c_void) -> CFIndex;
        fn IOHIDValueGetBytePtr(value: *mut c_void) -> *const u8;
        fn IOHIDValueGetLength(value: *mut c_void) -> CFIndex;
        fn IOHIDElementGetDevice(element: *mut c_void) -> *mut c_void;
        fn IOHIDElementGetReportID(element: *mut c_void) -> u32;
        fn IOHIDElementGetUsagePage(element: *mut c_void) -> u32;
        fn IOHIDElementGetUsage(element: *mut c_void) -> u32;
        fn IOHIDDeviceGetProperty(device: *mut c_void, key: *const c_void) -> *const c_void;
    }

    struct PropKeys {
        vid: *const c_void,
        pid: *const c_void,
        vid_source: *const c_void,
        serial: *const c_void,
        device_address: *const c_void,
        transport: *const c_void,
        product: *const c_void,
        built_in: *const c_void,
        primary_page: *const c_void,
        primary_usage: *const c_void,
    }

    impl PropKeys {
        unsafe fn new() -> Self {
            unsafe {
                Self {
                    vid: cf_str(b"VendorID"),
                    pid: cf_str(b"ProductID"),
                    vid_source: cf_str(b"VendorIDSource"),
                    serial: cf_str(b"SerialNumber"),
                    device_address: cf_str(b"DeviceAddress"),
                    transport: cf_str(b"Transport"),
                    product: cf_str(b"Product"),
                    built_in: cf_str(b"Built-In"),
                    primary_page: cf_str(b"PrimaryUsagePage"),
                    primary_usage: cf_str(b"PrimaryUsage"),
                }
            }
        }
    }

    impl Drop for PropKeys {
        fn drop(&mut self) {
            unsafe {
                for p in [
                    self.vid,
                    self.pid,
                    self.vid_source,
                    self.serial,
                    self.device_address,
                    self.transport,
                    self.product,
                    self.built_in,
                    self.primary_page,
                    self.primary_usage,
                ] {
                    if !p.is_null() {
                        CFRelease(p);
                    }
                }
            }
        }
    }

    unsafe fn cf_str(bytes: &[u8]) -> *const c_void {
        unsafe {
            CFStringCreateWithBytes(
                ptr::null(),
                bytes.as_ptr(),
                bytes.len() as CFIndex,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        }
    }

    unsafe fn device_u32_prop(device: *mut c_void, key: *const c_void) -> Option<u32> {
        unsafe {
            let num = IOHIDDeviceGetProperty(device, key);
            if num.is_null() || CFGetTypeID(num) != CFNumberGetTypeID() {
                return None;
            }
            let mut val: i32 = 0;
            if CFNumberGetValue(num, K_CF_NUMBER_SINT32_TYPE, (&mut val as *mut i32).cast()) != 0
                && val >= 0
            {
                Some(val as u32)
            } else {
                None
            }
        }
    }

    unsafe fn device_u16_prop(device: *mut c_void, key: *const c_void) -> Option<u16> {
        unsafe { device_u32_prop(device, key) }
            .and_then(|v| (v <= 0xFFFF).then_some(v as u16))
    }

    unsafe fn device_bool_prop(device: *mut c_void, key: *const c_void) -> bool {
        unsafe {
            let val = IOHIDDeviceGetProperty(device, key);
            if val.is_null() {
                return false;
            }
            let tid = CFGetTypeID(val);
            if tid == CFBooleanGetTypeID() {
                CFBooleanGetValue(val) != 0
            } else if tid == CFNumberGetTypeID() {
                let mut n: i32 = 0;
                CFNumberGetValue(val, K_CF_NUMBER_SINT32_TYPE, (&mut n as *mut i32).cast()) != 0
                    && n != 0
            } else {
                false
            }
        }
    }

    unsafe fn device_string_prop(device: *mut c_void, key: *const c_void) -> Option<String> {
        unsafe {
            let val = IOHIDDeviceGetProperty(device, key);
            if val.is_null() || CFGetTypeID(val) != CFStringGetTypeID() {
                return None;
            }
            let mut buf = [0u8; 512];
            if CFStringGetCString(
                val,
                buf.as_mut_ptr(),
                buf.len() as CFIndex,
                K_CF_STRING_ENCODING_UTF8,
            ) == 0
            {
                return None;
            }
            let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            let s = String::from_utf8_lossy(&buf[..end]).trim().to_string();
            (!s.is_empty()).then_some(s)
        }
    }

    fn classify_transport(raw: Option<&str>) -> Option<&'static str> {
        let lower = raw?.trim().to_ascii_lowercase();
        if lower == "usb" {
            Some("USB")
        } else if lower.starts_with("bluetooth") {
            Some("蓝牙")
        } else {
            None
        }
    }

    pub fn enumerate_hid_devices() -> Vec<DetectedDevice> {
        unsafe {
            let manager = IOHIDManagerCreate(ptr::null(), 0);
            if manager.is_null() {
                return Vec::new();
            }
            IOHIDManagerSetDeviceMatching(manager, ptr::null());
            let set = IOHIDManagerCopyDevices(manager);
            if set.is_null() {
                CFRelease(manager);
                return Vec::new();
            }
            let keys = PropKeys::new();
            let count = CFSetGetCount(set).max(0) as usize;
            let mut raw_devs = vec![ptr::null::<c_void>(); count];
            if count > 0 {
                CFSetGetValues(set, raw_devs.as_mut_ptr());
            }

            let mut dedup: BTreeMap<(&'static str, u16, u16), DetectedDevice> = BTreeMap::new();
            for dev_const in raw_devs {
                let dev = dev_const as *mut c_void;
                if dev.is_null() || device_bool_prop(dev, keys.built_in) {
                    continue;
                }
                let raw_transport = device_string_prop(dev, keys.transport);
                let Some(transport) = classify_transport(raw_transport.as_deref()) else {
                    continue;
                };
                let vid = device_u16_prop(dev, keys.vid).unwrap_or(0);
                let pid = device_u16_prop(dev, keys.pid).unwrap_or(0);
                if vid == 0 && pid == 0 {
                    continue;
                }
                let is_0416 = (vid, pid) == RECEIVER_0416_0602;
                let page = device_u32_prop(dev, keys.primary_page).unwrap_or(0);
                let usage = device_u32_prop(dev, keys.primary_usage).unwrap_or(0);
                // Keep Keyboard (1/6), Keypad (1/7), Consumer (12/*), or known 0416:0602 receiver
                let is_remote_like = is_0416
                    || (page == 1 && matches!(usage, 6 | 7))
                    || page == 12
                    || page == 7;
                if !is_remote_like {
                    continue;
                }
                let product = device_string_prop(dev, keys.product);
                let name = if is_0416 {
                    "专用 USB 接收器 (0416:0602)".to_string()
                } else if let Some(p) = product {
                    p
                } else if transport == "蓝牙" {
                    format!("蓝牙遥控器 ({vid:04X}:{pid:04X})")
                } else {
                    format!("USB 遥控器 ({vid:04X}:{pid:04X})")
                };
                let vendor_id_source = device_u32_prop(dev, keys.vid_source)
                    .and_then(|v| matches!(v, 1 | 2).then_some(v as u8));
                let prefix = if transport == "蓝牙" { "bt" } else { "usb" };
                dedup.entry((transport, vid, pid)).or_insert(DetectedDevice {
                    id: format!("{prefix}:{vid:04x}:{pid:04x}"),
                    name,
                    transport: transport.to_string(),
                    vendor: vid,
                    product: pid,
                    vendor_id_source,
                    voice_protocol: is_0416.then(|| "usb-0416-0602".to_string()),
                    exclusive_ready: is_0416,
                    needs_takeover: false,
                    instance_id: None,
                });
            }

            CFRelease(set);
            CFRelease(manager);
            dedup.into_values().collect()
        }
    }

    unsafe fn device_data_prop(device: *mut c_void, key: *const c_void) -> Option<Vec<u8>> {
        unsafe {
            let val = IOHIDDeviceGetProperty(device, key);
            if val.is_null() || CFGetTypeID(val) != CFDataGetTypeID() {
                return None;
            }
            let len = CFDataGetLength(val);
            let ptr = CFDataGetBytePtr(val);
            if len <= 0 || ptr.is_null() || len > 64 * 1024 {
                return None;
            }
            Some(std::slice::from_raw_parts(ptr, len as usize).to_vec())
        }
    }

    pub fn enumerate_unlisted_devices() -> Vec<UnlistedDevice> {
        use remotehub_core::hid_reports::HidReports;
        use std::collections::{BTreeMap, BTreeSet};
        const KEY_PAGES: [u32; 2] = [7, 12];
        unsafe {
            let manager = IOHIDManagerCreate(ptr::null(), 0);
            if manager.is_null() {
                return Vec::new();
            }
            IOHIDManagerSetDeviceMatching(manager, ptr::null());
            let set = IOHIDManagerCopyDevices(manager);
            if set.is_null() {
                CFRelease(manager);
                return Vec::new();
            }
            let keys = PropKeys::new();
            let descriptor_key = cf_str(b"ReportDescriptor");
            let count = CFSetGetCount(set).max(0) as usize;
            let mut raw_devs = vec![ptr::null::<c_void>(); count];
            if count > 0 {
                CFSetGetValues(set, raw_devs.as_mut_ptr());
            }
            let mut listed: BTreeSet<(&'static str, u16, u16)> = BTreeSet::new();
            // (transport, vid, pid) -> (name, collections, pages)
            let mut skipped: BTreeMap<(&'static str, u16, u16), (String, BTreeSet<(u32, u32)>, BTreeSet<u32>)> =
                BTreeMap::new();
            for dev_const in raw_devs {
                let dev = dev_const as *mut c_void;
                if dev.is_null() || device_bool_prop(dev, keys.built_in) {
                    continue;
                }
                let Some(transport) = classify_transport(device_string_prop(dev, keys.transport).as_deref())
                else {
                    continue;
                };
                let vid = device_u16_prop(dev, keys.vid).unwrap_or(0);
                let pid = device_u16_prop(dev, keys.pid).unwrap_or(0);
                if (vid, pid) == (0, 0) || (vid, pid) == RECEIVER_0416_0602 || vid == APPLE_VENDOR_ID {
                    continue;
                }
                let Some(parser) = device_data_prop(dev, descriptor_key)
                    .and_then(|bytes| HidReports::parse(&bytes).ok())
                else {
                    continue;
                };
                let key = (transport, vid, pid);
                if parser.input_pages.iter().any(|p| KEY_PAGES.contains(p)) {
                    listed.insert(key);
                    continue;
                }
                let name = device_string_prop(dev, keys.product).unwrap_or_else(|| "HID 设备".to_string());
                let entry = skipped
                    .entry(key)
                    .or_insert_with(|| (name, BTreeSet::new(), BTreeSet::new()));
                entry.1.extend(parser.collections.iter().copied());
                entry.2.extend(parser.input_pages.iter().copied());
            }
            if !descriptor_key.is_null() {
                CFRelease(descriptor_key);
            }
            CFRelease(set);
            CFRelease(manager);
            skipped
                .into_iter()
                .map(|((transport, vendor, product), (name, collections, pages))| UnlistedDevice {
                    name,
                    transport: transport.to_string(),
                    vendor,
                    product,
                    collections: collections.into_iter().collect(),
                    pages: pages.into_iter().collect(),
                    listed: listed.contains(&(transport, vendor, product)),
                    rejected_by_system: false,
                })
                .collect()
        }
    }

    #[derive(Clone)]
    struct MacHidDeviceInfo {
        vid: u16,
        pid: u16,
        transport: ConnectionTransport,
        unit_key: Option<String>,
        vendor_id_source: Option<u8>,
    }

    unsafe fn read_mac_device_info(dev: *mut c_void, keys: &PropKeys) -> Option<MacHidDeviceInfo> {
        unsafe {
            let raw_t = device_string_prop(dev, keys.transport);
            let transport = match classify_transport(raw_t.as_deref())? {
                "蓝牙" => ConnectionTransport::Bluetooth,
                "USB" => ConnectionTransport::Usb,
                _ => return None,
            };
            let vid = device_u16_prop(dev, keys.vid)?;
            let pid = device_u16_prop(dev, keys.pid)?;
            let serial = device_string_prop(dev, keys.serial)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    device_string_prop(dev, keys.device_address).filter(|s| !s.trim().is_empty())
                });
            let unit_key = serial.map(|s| remotehub_core::model::Connection::sha256_unit_key(s.trim()));
            let vendor_id_source = device_u32_prop(dev, keys.vid_source)
                .and_then(|v| matches!(v, 1 | 2).then_some(v as u8));
            Some(MacHidDeviceInfo {
                vid,
                pid,
                transport,
                unit_key,
                vendor_id_source,
            })
        }
    }

    struct CallbackCtx {
        accepted_connections: Arc<Mutex<Vec<Connection>>>,
        learn_filter: Arc<Mutex<LearnFilter>>,
        connected_devices: Mutex<BTreeMap<usize, MacHidDeviceInfo>>,
        held_keys: Mutex<BTreeMap<usize, std::collections::BTreeSet<String>>>,
        last_ready: AtomicBool,
        on_event: Arc<dyn Fn(SourceEvent) + Send + Sync>,
        keys: PropKeys,
    }

    impl CallbackCtx {
        fn accepts_device(&self, info: &MacHidDeviceInfo) -> bool {
            self.accepted_connections.lock().is_ok_and(|conns| {
                conns.iter().any(|c| {
                    c.accepts_hid_device(
                        info.transport,
                        info.vid,
                        info.pid,
                        info.unit_key.as_deref(),
                        info.vendor_id_source,
                    )
                })
            })
        }

        /// Prune held-key ownership for any physical device no longer accepted by `conns` and
        /// emit `CancelKeys` ONLY for triggers not still held by any surviving accepted device (R9-05).
        fn prune_unaccepted_held_keys(&self, conns: &[Connection]) {
            let devs_snapshot = self
                .connected_devices
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            let mut to_cancel = Vec::new();
            if let Ok(mut held_map) = self.held_keys.lock() {
                let unaccepted_devs: Vec<usize> = held_map
                    .keys()
                    .copied()
                    .filter(|dev_id| {
                        !devs_snapshot.get(dev_id).is_some_and(|info| {
                            conns.iter().any(|c| {
                                c.accepts_hid_device(
                                    info.transport,
                                    info.vid,
                                    info.pid,
                                    info.unit_key.as_deref(),
                                    info.vendor_id_source,
                                )
                            })
                        })
                    })
                    .collect();
                if !unaccepted_devs.is_empty() {
                    let mut dropped_triggers = std::collections::BTreeSet::new();
                    for dev_id in unaccepted_devs {
                        if let Some(keys) = held_map.remove(&dev_id) {
                            dropped_triggers.extend(keys);
                        }
                    }
                    for trig in dropped_triggers {
                        let still_held = held_map.values().any(|keys| keys.contains(&trig));
                        if !still_held {
                            to_cancel.push(trig);
                        }
                    }
                }
            }
            if !to_cancel.is_empty() {
                (self.on_event)(SourceEvent::CancelKeys(to_cancel));
            }
        }

        /// Forget every opened device (manager torn down) and release any held logical keys.
        fn forget_all_devices(&self) {
            let mut triggers = std::collections::BTreeSet::new();
            if let Ok(mut held) = self.held_keys.lock() {
                for (_, keys) in std::mem::take(&mut *held) {
                    triggers.extend(keys);
                }
            }
            if let Ok(mut devs) = self.connected_devices.lock() {
                devs.clear();
            }
            if !triggers.is_empty() {
                (self.on_event)(SourceEvent::CancelKeys(triggers.into_iter().collect()));
            }
        }

        fn emit_presence_status(&self, force: bool) {
            let conns = self
                .accepted_connections
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            self.prune_unaccepted_held_keys(&conns);
            let ready = self.connected_devices.lock().is_ok_and(|devs| {
                devs.values().any(|info| {
                    conns.iter().any(|c| {
                        c.accepts_hid_device(
                            info.transport,
                            info.vid,
                            info.pid,
                            info.unit_key.as_deref(),
                            info.vendor_id_source,
                        )
                    })
                })
            });
            let prev = self.last_ready.swap(ready, Ordering::SeqCst);
            if !force && prev == ready {
                return;
            }
            if ready {
                (self.on_event)(SourceEvent::StatusChanged(SourceStatus {
                    source_id: "macos:iohid".to_string(),
                    transport: TransportKind::OsHid,
                    keys: ChannelHealth::Ready,
                    voice: ChannelHealth::NotApplicable,
                    exclusive_keys: false,
                }));
            } else if prev || force {
                (self.on_event)(SourceEvent::StatusChanged(SourceStatus {
                    source_id: "macos:iohid".to_string(),
                    transport: TransportKind::OsHid,
                    keys: ChannelHealth::Unavailable {
                        code: HealthCode::WaitingForDevice,
                        hint: "等待已配置的 USB 或蓝牙遥控器连接。".to_string(),
                    },
                    voice: ChannelHealth::NotApplicable,
                    exclusive_keys: false,
                }));
            }
        }
    }

    extern "C" fn device_matching_cb(
        context: *mut c_void,
        _result: IOReturn,
        _sender: *mut c_void,
        device: *mut c_void,
    ) {
        if context.is_null() || device.is_null() {
            return;
        }
        unsafe {
            let ctx = &*(context as *const CallbackCtx);
            if device_bool_prop(device, ctx.keys.built_in) {
                return;
            }
            if learning(ctx) {
                learn_diag(&format!(
                    "matched {:04X}:{:04X} transport={:?} info={}",
                    device_u16_prop(device, ctx.keys.vid).unwrap_or(0),
                    device_u16_prop(device, ctx.keys.pid).unwrap_or(0),
                    device_string_prop(device, ctx.keys.transport),
                    read_mac_device_info(device, &ctx.keys).is_some()
                ));
            }
            if let Some(info) = read_mac_device_info(device, &ctx.keys) {
                if let Ok(mut map) = ctx.connected_devices.lock() {
                    map.insert(device as usize, info);
                }
                ctx.emit_presence_status(false);
            }
        }
    }

    extern "C" fn device_removal_cb(
        context: *mut c_void,
        _result: IOReturn,
        _sender: *mut c_void,
        device: *mut c_void,
    ) {
        if context.is_null() || device.is_null() {
            return;
        }
        unsafe {
            let ctx = &*(context as *const CallbackCtx);
            let dev_key = device as usize;
            if learning(ctx) {
                learn_diag(&format!(
                    "removed {:04X}:{:04X}",
                    device_u16_prop(device, ctx.keys.vid).unwrap_or(0),
                    device_u16_prop(device, ctx.keys.pid).unwrap_or(0)
                ));
            }
            // Cancel pending gestures and release held outputs ONLY for triggers not still actively
            // held by another accepted physical device (R5-18, R7-14)!
            let held_triggers: Vec<String> = ctx
                .held_keys
                .lock()
                .ok()
                .and_then(|mut map| {
                    let removed = map.remove(&dev_key)?;
                    Some(
                        removed
                            .into_iter()
                            .filter(|t| !map.values().any(|other| other.contains(t)))
                            .collect(),
                    )
                })
                .unwrap_or_default();
            if !held_triggers.is_empty() {
                (ctx.on_event)(SourceEvent::CancelKeys(held_triggers));
            }
            let removed = ctx
                .connected_devices
                .lock()
                .ok()
                .and_then(|mut map| map.remove(&dev_key));
            if removed.is_some() {
                ctx.emit_presence_status(false);
            }
        }
    }

    extern "C" fn input_value_cb(
        context: *mut c_void,
        _result: IOReturn,
        _sender: *mut c_void,
        value: *mut c_void,
    ) {
        if context.is_null() || value.is_null() {
            return;
        }
        unsafe {
            let ctx = &*(context as *const CallbackCtx);
            let elem = IOHIDValueGetElement(value);
            if elem.is_null() {
                return;
            }
            let page = IOHIDElementGetUsagePage(elem);
            let usage = IOHIDElementGetUsage(elem);
            if learning(ctx) {
                let dev = IOHIDElementGetDevice(elem);
                learn_diag(&format!(
                    "value {:04X}:{:04X} report={} page={page} usage={usage} int={} len={} key={}",
                    if dev.is_null() { 0 } else { device_u16_prop(dev, ctx.keys.vid).unwrap_or(0) },
                    if dev.is_null() { 0 } else { device_u16_prop(dev, ctx.keys.pid).unwrap_or(0) },
                    IOHIDElementGetReportID(elem),
                    IOHIDValueGetIntegerValue(value),
                    IOHIDValueGetLength(value),
                    is_key_usage(page, usage)
                ));
            }
            if !is_key_usage(page, usage) {
                return;
            }
            let dev = IOHIDElementGetDevice(elem);
            if dev.is_null() || device_bool_prop(dev, ctx.keys.built_in) {
                return;
            }
            let Some(info) = read_mac_device_info(dev, &ctx.keys) else {
                return;
            };
            let vid = info.vid;
            let pid = info.pid;

            let learn = ctx
                .learn_filter
                .lock()
                .map(|g| *g)
                .unwrap_or_default();
            let accepted = if learn.active {
                match learn.target_pair {
                    Some(target) => target == (vid, pid),
                    None => vid != APPLE_VENDOR_ID,
                }
            } else {
                ctx.accepts_device(&info)
            };
            if !accepted {
                if !learn.active {
                    let conns = ctx
                        .accepted_connections
                        .lock()
                        .map(|g| g.clone())
                        .unwrap_or_default();
                    ctx.prune_unaccepted_held_keys(&conns);
                }
                return;
            }

            if !learn.active {
                if let Ok(mut map) = ctx.connected_devices.lock() {
                    map.insert(dev as usize, info.clone());
                }
                ctx.emit_presence_status(false);
            }

            let down = IOHIDValueGetIntegerValue(value) != 0;
            let report_id_raw = IOHIDElementGetReportID(elem);
            let report_id =
                (report_id_raw > 0 && report_id_raw <= 255).then_some(report_id_raw as u8);
            let raw_len = IOHIDValueGetLength(value).clamp(0, 64) as usize;
            let raw_ptr = IOHIDValueGetBytePtr(value);
            let raw_hex = if !raw_ptr.is_null() && raw_len > 0 {
                let bytes = std::slice::from_raw_parts(raw_ptr, raw_len);
                RawKeyPacket::bytes_to_hex(bytes)
            } else {
                String::new()
            };
            let hid_transport = match info.transport {
                ConnectionTransport::Bluetooth => "os_hid_ble",
                ConnectionTransport::Usb => "os_hid_usb",
            };
            let trigger = format!("hid:{page}:{usage}");
            let mut should_emit = true;
            if let Ok(mut held_map) = ctx.held_keys.lock() {
                if down {
                    held_map.entry(dev as usize).or_default().insert(trigger.clone());
                } else {
                    let was_held = held_map
                        .get_mut(&(dev as usize))
                        .is_some_and(|set| set.remove(&trigger));
                    // Emit logical key-up ONLY when the last physical accepted device holding
                    // `trigger` releases it (R8-08)!
                    let still_held_elsewhere = held_map
                        .iter()
                        .any(|(&other_dev, keys)| other_dev != (dev as usize) && keys.contains(&trigger));
                    // A zero value for a usage that was never pressed is not a release: a
                    // `620A:0407` air mouse repeats AC Pan (`hid:12:568`) = 0 in every motion
                    // report (~15 ms), and those "releases" pushed real presses out of the add
                    // dialog.
                    if still_held_elsewhere || !was_held {
                        should_emit = false;
                    }
                }
            }
            if !should_emit {
                return;
            }
            let raw_packet = RawKeyPacket {
                source: "captured".to_string(),
                transport: hid_transport.to_string(),
                vendor: vid,
                product: pid,
                interface: None,
                report_id,
                usage_page: Some(page),
                usage: Some(usage),
                press_hex: if down { raw_hex.clone() } else { String::new() },
                release_hex: if down { String::new() } else { raw_hex },
            };
            (ctx.on_event)(SourceEvent::Key {
                trigger,
                down,
                raw_packet: Some(raw_packet),
            });
        }
    }

    unsafe fn pair_matching_array(pairs: &std::collections::BTreeSet<(u16, u16)>) -> *const c_void {
        unsafe {
            let vid_key = cf_str(b"VendorID");
            let pid_key = cf_str(b"ProductID");
            let mut dicts: Vec<*const c_void> = Vec::with_capacity(pairs.len());
            for &(vid, pid) in pairs {
                let dict = CFDictionaryCreateMutable(
                    ptr::null(),
                    2,
                    (&raw const kCFTypeDictionaryKeyCallBacks).cast(),
                    (&raw const kCFTypeDictionaryValueCallBacks).cast(),
                );
                if dict.is_null() {
                    continue;
                }
                for (key, value) in [(vid_key, vid as i32), (pid_key, pid as i32)] {
                    let num = CFNumberCreate(
                        ptr::null(),
                        K_CF_NUMBER_SINT32_TYPE,
                        (&value as *const i32).cast(),
                    );
                    if !num.is_null() {
                        CFDictionarySetValue(dict, key, num);
                        CFRelease(num);
                    }
                }
                dicts.push(dict as *const c_void);
            }
            let array = CFArrayCreate(
                ptr::null(),
                dicts.as_ptr(),
                dicts.len() as CFIndex,
                (&raw const kCFTypeArrayCallBacks).cast(),
            );
            for d in dicts {
                CFRelease(d);
            }
            CFRelease(vid_key);
            CFRelease(pid_key);
            array
        }
    }

    /// Open an `IOHIDManager` restricted to exactly `pairs`; returns null when nothing opened.
    unsafe fn open_manager(
        pairs: &std::collections::BTreeSet<(u16, u16)>,
        ctx_ptr: *mut CallbackCtx,
    ) -> *mut c_void {
        unsafe {
            let manager = IOHIDManagerCreate(ptr::null(), 0);
            if manager.is_null() {
                return ptr::null_mut();
            }
            let matching = pair_matching_array(pairs);
            if matching.is_null() {
                CFRelease(manager);
                return ptr::null_mut();
            }
            IOHIDManagerSetDeviceMatchingMultiple(manager, matching);
            CFRelease(matching);
            IOHIDManagerRegisterDeviceMatchingCallback(manager, device_matching_cb, ctx_ptr.cast());
            IOHIDManagerRegisterDeviceRemovalCallback(manager, device_removal_cb, ctx_ptr.cast());
            IOHIDManagerRegisterInputValueCallback(manager, input_value_cb, ctx_ptr.cast());
            IOHIDManagerScheduleWithRunLoop(manager, CFRunLoopGetCurrent(), kCFRunLoopDefaultMode);
            let opened = IOHIDManagerOpen(manager, 0);
            if (*ctx_ptr).learn_filter.lock().is_ok_and(|g| g.active) {
                let list: Vec<String> = pairs.iter().map(|(v, p)| format!("{v:04X}:{p:04X}")).collect();
                learn_diag(&format!("open [{}] -> 0x{:08X}", list.join(" "), opened as u32));
            }
            if opened != 0 {
                close_manager(manager);
                return ptr::null_mut();
            }
            manager
        }
    }

    unsafe fn close_manager(manager: *mut c_void) {
        unsafe {
            let _ = IOHIDManagerClose(manager, 0);
            IOHIDManagerUnscheduleFromRunLoop(manager, CFRunLoopGetCurrent(), kCFRunLoopDefaultMode);
            CFRelease(manager);
        }
    }

    /// Returned by `CFRunLoopRunInMode` when the mode has no sources or timers.
    const K_CF_RUN_LOOP_RUN_FINISHED: i32 = 1;

    /// Service this thread's run loop for up to `seconds`.
    ///
    /// With no HID manager scheduled (nothing to share-read, e.g. only the helper-owned
    /// receiver and dongle-direct BLE remotes are in use) the mode is empty and
    /// `CFRunLoopRunInMode` returns at once, which turned the reader loop into a busy spin
    /// (~60% CPU on the main Mac). Sleep instead so every pass still takes `seconds`.
    pub(super) fn pump_run_loop(seconds: f64) {
        let result = unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, seconds, 0) };
        if result == K_CF_RUN_LOOP_RUN_FINISHED {
            std::thread::sleep(std::time::Duration::from_secs_f64(seconds));
        }
    }

    pub fn run_iohid_loop(
        stop: Arc<AtomicBool>,
        accepted_connections: Arc<Mutex<Vec<Connection>>>,
        learn_filter: Arc<Mutex<LearnFilter>>,
        pairs_dirty: Arc<AtomicBool>,
        on_event: Arc<dyn Fn(SourceEvent) + Send + Sync>,
    ) {
        use std::collections::BTreeSet;
        use std::time::{Duration, Instant};

        const LEARN_ANY_RESCAN: Duration = Duration::from_secs(2);
        const OPEN_FAILURE_RETRY: Duration = Duration::from_secs(10);

        let ctx = Box::new(CallbackCtx {
            accepted_connections: Arc::clone(&accepted_connections),
            learn_filter: Arc::clone(&learn_filter),
            connected_devices: Mutex::new(BTreeMap::new()),
            held_keys: Mutex::new(BTreeMap::new()),
            last_ready: AtomicBool::new(false),
            on_event,
            keys: unsafe { PropKeys::new() },
        });
        let ctx_ptr = Box::into_raw(ctx);

        let mut manager: *mut c_void = ptr::null_mut();
        let mut open_pairs: BTreeSet<(u16, u16)> = BTreeSet::new();
        let mut learn_any_pairs: Vec<(u16, u16)> = Vec::new();
        let mut next_learn_scan = Instant::now();
        let mut reopen_at: Option<Instant> = None;

        while !stop.load(Ordering::Relaxed) {
            let now = Instant::now();
            let learn = learn_filter.lock().map(|g| *g).unwrap_or_default();
            let learn_any = learn.active && learn.target_pair.is_none();
            let dirty = pairs_dirty.swap(false, Ordering::SeqCst);
            let mut rescanned = false;
            if learn_any && (dirty || now >= next_learn_scan) {
                // Read-only enumeration (no open); only the found pairs are opened below.
                learn_any_pairs = enumerate_hid_devices()
                    .into_iter()
                    .map(|d| (d.vendor, d.product))
                    .collect();
                next_learn_scan = now + LEARN_ANY_RESCAN;
                rescanned = true;
            } else if !learn_any && !learn_any_pairs.is_empty() {
                learn_any_pairs.clear();
            }
            let retry_due = reopen_at.is_some_and(|t| now >= t);
            if dirty || rescanned || retry_due {
                let conns = accepted_connections.lock().map(|g| g.clone()).unwrap_or_default();
                let desired = shared_reader_pairs(&conns, learn, &learn_any_pairs);
                if desired != open_pairs || retry_due {
                    unsafe {
                        if !manager.is_null() {
                            close_manager(manager);
                            manager = ptr::null_mut();
                            (*ctx_ptr).forget_all_devices();
                        }
                        reopen_at = None;
                        if !desired.is_empty() {
                            manager = open_manager(&desired, ctx_ptr);
                            if manager.is_null() {
                                reopen_at = Some(now + OPEN_FAILURE_RETRY);
                            }
                        }
                    }
                    open_pairs = desired;
                }
                if dirty || retry_due {
                    unsafe { (*ctx_ptr).emit_presence_status(true) };
                }
            }
            pump_run_loop(0.1);
        }
        unsafe {
            if !manager.is_null() {
                close_manager(manager);
                (*ctx_ptr).forget_all_devices();
            }
            drop(Box::from_raw(ctx_ptr));
        }
    }

    #[cfg(test)]
    mod run_loop_tests {
        use super::pump_run_loop;
        use std::time::{Duration, Instant};

        #[test]
        fn empty_run_loop_still_waits_instead_of_spinning() {
            // A fresh thread has no run-loop sources, like the reader with no manager open.
            std::thread::spawn(|| {
                let started = Instant::now();
                for _ in 0..3 {
                    pump_run_loop(0.05);
                }
                assert!(
                    started.elapsed() >= Duration::from_millis(140),
                    "three empty passes returned after {:?}",
                    started.elapsed()
                );
            })
            .join()
            .unwrap();
        }
    }
}

#[cfg(test)]
mod pair_selection_tests {
    use super::*;

    fn conn(transport: ConnectionTransport, vendor: u16, product: u16) -> Connection {
        Connection {
            transport,
            vendor,
            product,
            units: Vec::new(),
            vendor_id_source: None,
        }
    }

    #[test]
    fn array_element_values_are_not_keys() {
        // Arrow/OK in a keyboard array and volume in a consumer array (620A:0407).
        for (page, usage) in [(7, 0x52), (7, 0x51), (7, 0x50), (7, 0x4F), (7, 0x28), (12, 0xE9), (12, 0xEA)] {
            assert!(is_key_usage(page, usage), "hid:{page}:{usage} must stay a key");
        }
        // The array elements themselves, rollover/error codes and other pages are dropped.
        for (page, usage) in [(7, u32::MAX), (12, u32::MAX), (9, u32::MAX), (7, 1), (7, 0), (1, 0x30)] {
            assert!(!is_key_usage(page, usage), "hid:{page}:{usage} must be ignored");
        }
    }

    #[test]
    fn never_opens_the_helper_owned_receiver() {
        let conns = vec![
            conn(ConnectionTransport::Usb, 0x0416, 0x0602),
            conn(ConnectionTransport::Bluetooth, 0x620A, 0x0407),
        ];
        let pairs = shared_reader_pairs(&conns, LearnFilter::default(), &[]);
        assert_eq!(pairs.into_iter().collect::<Vec<_>>(), vec![(0x620A, 0x0407)]);
        let learn_receiver = LearnFilter {
            active: true,
            target_pair: Some((0x0416, 0x0602)),
        };
        assert!(shared_reader_pairs(&conns, learn_receiver, &[]).is_empty());
    }

    #[test]
    fn only_receiver_configured_opens_nothing() {
        let conns = vec![conn(ConnectionTransport::Usb, 0x0416, 0x0602)];
        assert!(shared_reader_pairs(&conns, LearnFilter::default(), &[]).is_empty());
        assert!(shared_reader_pairs(&[], LearnFilter::default(), &[]).is_empty());
    }

    #[test]
    fn learn_any_uses_enumerated_external_pairs_only() {
        let learn_any = LearnFilter {
            active: true,
            target_pair: None,
        };
        let found = [(0x05AC, 0x0001), (0x0416, 0x0602), (0x620A, 0x0407), (0, 0)];
        let pairs = shared_reader_pairs(&[], learn_any, &found);
        assert_eq!(pairs.into_iter().collect::<Vec<_>>(), vec![(0x620A, 0x0407)]);
    }

    #[test]
    fn learn_target_overrides_connections() {
        let conns = vec![conn(ConnectionTransport::Bluetooth, 0x620A, 0x0407)];
        let learn = LearnFilter {
            active: true,
            target_pair: Some((0x1234, 0x5678)),
        };
        let pairs = shared_reader_pairs(&conns, learn, &[]);
        assert_eq!(pairs.into_iter().collect::<Vec<_>>(), vec![(0x1234, 0x5678)]);
    }
}
