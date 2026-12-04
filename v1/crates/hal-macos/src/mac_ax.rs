//! Native macOS Accessibility (`AXUIElement`) chat-input auto-focus, hover control picker,
//! and direct `AXPress`/`AXFocused` runner (ported from 0.3.2 `mac_chat_focus.py` & `ax_actions.py`).

use remotehub_core::model::{UiElementOp, UiElementSpec};
use remotehub_runtime::{AppMenuEntry, PickedUiElement, RunningAppInfo};

pub const CHAT_IDS: &[&str] = &[
    "prompt-textarea",
    "chat-input",
    "chat-input-textarea",
    "composer-input",
    "message-input",
];

pub const CHAT_HINTS: &[&str] = &[
    "ask anything",
    "ask codex",
    "how can i help",
    "message chatgpt",
    "message claude",
    "reply to claude",
    "message deepseek",
    "输入消息",
    "请输入消息",
    "发消息",
    "发送消息",
    "输入问题",
    "随便问",
    "和 kimi 聊聊",
    "向 deepseek 发送消息",
    "向 kimi 提问",
    "向豆包提问",
];

/// Returns true when an accessibility element's identifier or placeholder matches known chat composers.
pub fn matches_chat_metadata(ident: &str, placeholder: &str) -> bool {
    let id_low = ident.trim().to_ascii_lowercase();
    if !id_low.is_empty() && CHAT_IDS.iter().any(|&c| id_low == c || id_low.contains(c)) {
        return true;
    }
    let ph_low = placeholder.trim().to_ascii_lowercase();
    if !ph_low.is_empty() && CHAT_HINTS.iter().any(|&h| ph_low.contains(h)) {
        return true;
    }
    false
}

/// Collapse control characters and whitespace WITHOUT truncating, used for stable menu/control identity.
pub fn normalize_full_label(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|&c| !matches!(c, '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{FEFF}'))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Normalize full menu item title without truncating at 60 chars (R1-29) so distinct long menu titles
/// never collapse onto the same persisted path.
pub fn normalize_menu_title_full(raw: &str) -> String {
    normalize_full_label(raw).replace("...", "…")
}

pub fn sanitize_control_label(raw: &str) -> String {
    normalize_full_label(raw).chars().take(60).collect()
}

pub fn mac_focus_chat_input() -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    {
        native::focus_chat_input()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Ok(false)
    }
}

pub fn mac_pick_ui_element() -> Result<PickedUiElement, String> {
    #[cfg(target_os = "macos")]
    {
        native::pick_ui_element()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err("仅支持 macOS".to_string())
    }
}

pub fn mac_probe_ui_element(
    target_app: Option<&str>,
    op: UiElementOp,
) -> Result<Option<PickedUiElement>, String> {
    #[cfg(target_os = "macos")]
    {
        native::probe_ui_element(target_app, op)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (target_app, op);
        Err("仅支持 macOS".to_string())
    }
}

pub fn mac_list_running_apps() -> Vec<RunningAppInfo> {
    #[cfg(target_os = "macos")]
    {
        native::list_running_apps()
    }
    #[cfg(not(target_os = "macos"))]
    {
        Vec::new()
    }
}

pub fn mac_list_app_menus(application: &str) -> Result<Vec<AppMenuEntry>, String> {
    #[cfg(target_os = "macos")]
    {
        native::list_app_menus(application)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = application;
        Err("仅支持 macOS".to_string())
    }
}

pub fn mac_run_app_menu(application: &str, path: &[String]) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        native::run_app_menu(application, path)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (application, path);
        Err("仅支持 macOS".to_string())
    }
}

pub fn mac_run_ui_element(
    application: &str,
    op: UiElementOp,
    spec: &UiElementSpec,
) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        native::run_ui_element(application, op, spec)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = (application, op, spec);
        Err("仅支持 macOS".to_string())
    }
}

#[cfg(target_os = "macos")]
pub(crate) mod native {
    use super::*;
    use remotehub_core::protocols::sha256_hex;
    use std::collections::VecDeque;
    use std::ffi::{CStr, c_char, c_void};
    use std::ptr;
    use std::time::{Duration, Instant};

    type CFIndex = isize;
    type AXError = i32;

    const K_CF_STRING_ENCODING_UTF8: u32 = 0x0800_0100;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CGPoint {
        x: f64,
        y: f64,
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: *const c_void;
        fn CFStringCreateWithBytes(
            alloc: *const c_void,
            bytes: *const u8,
            num_bytes: CFIndex,
            encoding: u32,
            is_external: u8,
        ) -> *const c_void;
        fn CFStringGetCString(
            s: *const c_void,
            buf: *mut u8,
            buf_size: CFIndex,
            encoding: u32,
        ) -> u8;
        fn CFGetTypeID(cf: *const c_void) -> usize;
        fn CFStringGetTypeID() -> usize;
        fn CFBooleanGetTypeID() -> usize;
        fn CFBooleanGetValue(b: *const c_void) -> u8;
        fn CFArrayGetTypeID() -> usize;
        fn CFArrayGetCount(arr: *const c_void) -> CFIndex;
        fn CFArrayGetValueAtIndex(arr: *const c_void, idx: CFIndex) -> *const c_void;
        fn CFRetain(cf: *const c_void) -> *const c_void;
        fn CFRelease(cf: *const c_void);
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventCreate(source: *const c_void) -> *mut c_void;
        fn CGEventGetLocation(event: *const c_void) -> CGPoint;
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXIsProcessTrusted() -> u8;
        fn AXUIElementCreateSystemWide() -> *mut c_void;
        fn AXUIElementCreateApplication(pid: i32) -> *mut c_void;
        fn AXUIElementSetMessagingTimeout(element: *mut c_void, timeout_in_seconds: f32) -> AXError;
        fn AXUIElementCopyAttributeValue(
            element: *mut c_void,
            attribute: *const c_void,
            value: *mut *const c_void,
        ) -> AXError;
        fn AXUIElementIsAttributeSettable(
            element: *mut c_void,
            attribute: *const c_void,
            settable: *mut u8,
        ) -> AXError;
        fn AXUIElementSetAttributeValue(
            element: *mut c_void,
            attribute: *const c_void,
            value: *const c_void,
        ) -> AXError;
        fn AXUIElementCopyActionNames(
            element: *mut c_void,
            names: *mut *const c_void,
        ) -> AXError;
        fn AXUIElementPerformAction(element: *mut c_void, action: *const c_void) -> AXError;
        fn AXUIElementCopyElementAtPosition(
            application: *mut c_void,
            x: f32,
            y: f32,
            element: *mut *mut c_void,
        ) -> AXError;
        fn AXUIElementGetPid(element: *mut c_void, pid: *mut i32) -> AXError;
    }

    #[link(name = "AppKit", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
        fn objc_msgSend();
    }

    struct CfRef(*mut c_void);
    impl CfRef {
        fn from_owned(ptr: *mut c_void) -> Option<Self> {
            (!ptr.is_null()).then_some(Self(ptr))
        }
        fn retain(ptr: *const c_void) -> Option<Self> {
            if ptr.is_null() {
                None
            } else {
                unsafe { Some(Self(CFRetain(ptr) as *mut c_void)) }
            }
        }
        fn as_ptr(&self) -> *mut c_void {
            self.0
        }
    }
    impl Drop for CfRef {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    fn cf_str(s: &str) -> CfRef {
        let p = unsafe {
            CFStringCreateWithBytes(
                ptr::null(),
                s.as_ptr(),
                s.len() as CFIndex,
                K_CF_STRING_ENCODING_UTF8,
                0,
            )
        };
        CfRef(p as *mut c_void)
    }

    fn cf_to_string(val: *const c_void) -> Option<String> {
        unsafe {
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
            let len = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
            Some(String::from_utf8_lossy(&buf[..len]).to_string())
        }
    }

    fn ax_copy(elem: *mut c_void, attr: &str) -> Option<CfRef> {
        let key = cf_str(attr);
        let mut out: *const c_void = ptr::null();
        let rc = unsafe { AXUIElementCopyAttributeValue(elem, key.as_ptr(), &mut out) };
        if rc == 0 && !out.is_null() {
            CfRef::from_owned(out as *mut c_void)
        } else {
            None
        }
    }

    fn ax_string(elem: *mut c_void, attr: &str) -> String {
        ax_copy(elem, attr)
            .and_then(|v| cf_to_string(v.as_ptr()))
            .unwrap_or_default()
    }

    fn ax_bool(elem: *mut c_void, attr: &str) -> Option<bool> {
        let v = ax_copy(elem, attr)?;
        unsafe {
            if CFGetTypeID(v.as_ptr()) == CFBooleanGetTypeID() {
                Some(CFBooleanGetValue(v.as_ptr()) != 0)
            } else {
                None
            }
        }
    }

    fn ax_settable(elem: *mut c_void, attr: &str) -> bool {
        let key = cf_str(attr);
        let mut settable: u8 = 0;
        unsafe { AXUIElementIsAttributeSettable(elem, key.as_ptr(), &mut settable) == 0 && settable != 0 }
    }

    fn ax_children_checked(elem: *mut c_void) -> (Vec<CfRef>, bool) {
        let Some(arr) = ax_copy(elem, "AXChildren") else {
            return (Vec::new(), false);
        };
        unsafe {
            if CFGetTypeID(arr.as_ptr()) != CFArrayGetTypeID() {
                return (Vec::new(), false);
            }
            let total = CFArrayGetCount(arr.as_ptr()).max(0) as usize;
            let truncated = total > 128;
            let n = total.min(128);
            let mut out = Vec::with_capacity(n);
            for i in 0..n {
                let item = CFArrayGetValueAtIndex(arr.as_ptr(), i as CFIndex);
                if let Some(r) = CfRef::retain(item) {
                    out.push(r);
                }
            }
            (out, truncated)
        }
    }

    fn ax_children(elem: *mut c_void) -> Vec<CfRef> {
        ax_children_checked(elem).0
    }

    fn ax_has_press(elem: *mut c_void) -> bool {
        let mut arr: *const c_void = ptr::null();
        if unsafe { AXUIElementCopyActionNames(elem, &mut arr) } != 0 || arr.is_null() {
            return false;
        }
        let guard = CfRef(arr as *mut c_void);
        unsafe {
            if CFGetTypeID(guard.as_ptr()) != CFArrayGetTypeID() {
                return false;
            }
            let n = CFArrayGetCount(guard.as_ptr()).clamp(0, 32);
            for i in 0..n {
                let item = CFArrayGetValueAtIndex(guard.as_ptr(), i);
                if cf_to_string(item).as_deref() == Some("AXPress") {
                    return true;
                }
            }
        }
        false
    }

    fn frontmost_pid_and_bundle() -> Option<(i32, String)> {
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let ws_cls = objc_getClass(c"NSWorkspace".as_ptr());
            if ws_cls.is_null() {
                objc_autoreleasePoolPop(pool);
                return None;
            }
            type MsgPtr0 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
            type MsgPid = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;
            type MsgUtf8 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *const c_char;
            let send_ptr0: MsgPtr0 = std::mem::transmute(objc_msgSend as *const ());
            let send_pid: MsgPid = std::mem::transmute(objc_msgSend as *const ());
            let send_utf8: MsgUtf8 = std::mem::transmute(objc_msgSend as *const ());

            let ws = send_ptr0(ws_cls, sel_registerName(c"sharedWorkspace".as_ptr()));
            let app = if ws.is_null() {
                ptr::null_mut()
            } else {
                send_ptr0(ws, sel_registerName(c"frontmostApplication".as_ptr()))
            };
            let res = if app.is_null() {
                None
            } else {
                let pid = send_pid(app, sel_registerName(c"processIdentifier".as_ptr()));
                let bid_obj = send_ptr0(app, sel_registerName(c"bundleIdentifier".as_ptr()));
                let bundle = if bid_obj.is_null() {
                    String::new()
                } else {
                    let cstr = send_utf8(bid_obj, sel_registerName(c"UTF8String".as_ptr()));
                    if cstr.is_null() {
                        String::new()
                    } else {
                        CStr::from_ptr(cstr).to_string_lossy().trim().to_string()
                    }
                };
                (pid > 0).then_some((pid, bundle))
            };
            objc_autoreleasePoolPop(pool);
            res
        }
    }

    fn bundle_and_name_for_pid(pid: i32) -> (String, String) {
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let cls = objc_getClass(c"NSRunningApplication".as_ptr());
            if cls.is_null() {
                objc_autoreleasePoolPop(pool);
                return (String::new(), String::new());
            }
            type MsgByPid = unsafe extern "C" fn(*mut c_void, *mut c_void, i32) -> *mut c_void;
            type MsgPtr0 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
            type MsgUtf8 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *const c_char;
            let send_by_pid: MsgByPid = std::mem::transmute(objc_msgSend as *const ());
            let send_ptr0: MsgPtr0 = std::mem::transmute(objc_msgSend as *const ());
            let send_utf8: MsgUtf8 = std::mem::transmute(objc_msgSend as *const ());

            let read_nsstr = |obj: *mut c_void| -> String {
                if obj.is_null() {
                    return String::new();
                }
                let cstr = send_utf8(obj, sel_registerName(c"UTF8String".as_ptr()));
                if cstr.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr(cstr).to_string_lossy().trim().to_string()
                }
            };

            let app = send_by_pid(
                cls,
                sel_registerName(c"runningApplicationWithProcessIdentifier:".as_ptr()),
                pid,
            );
            let out = if app.is_null() {
                (String::new(), String::new())
            } else {
                let bid = read_nsstr(send_ptr0(app, sel_registerName(c"bundleIdentifier".as_ptr())));
                let name = read_nsstr(send_ptr0(app, sel_registerName(c"localizedName".as_ptr())));
                (bid, name)
            };
            objc_autoreleasePoolPop(pool);
            out
        }
    }

    pub fn list_running_apps() -> Vec<RunningAppInfo> {
        unsafe {
            let pool = objc_autoreleasePoolPush();
            let ws_cls = objc_getClass(c"NSWorkspace".as_ptr());
            if ws_cls.is_null() {
                objc_autoreleasePoolPop(pool);
                return Vec::new();
            }
            type MsgPtr0 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void;
            type MsgUsize0 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> usize;
            type MsgIdx = unsafe extern "C" fn(*mut c_void, *mut c_void, usize) -> *mut c_void;
            type MsgIsize0 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> isize;
            type MsgPid = unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32;
            type MsgUtf8 = unsafe extern "C" fn(*mut c_void, *mut c_void) -> *const c_char;
            let send_ptr0: MsgPtr0 = std::mem::transmute(objc_msgSend as *const ());
            let send_usize0: MsgUsize0 = std::mem::transmute(objc_msgSend as *const ());
            let send_idx: MsgIdx = std::mem::transmute(objc_msgSend as *const ());
            let send_isize0: MsgIsize0 = std::mem::transmute(objc_msgSend as *const ());
            let send_pid: MsgPid = std::mem::transmute(objc_msgSend as *const ());
            let send_utf8: MsgUtf8 = std::mem::transmute(objc_msgSend as *const ());

            let read_nsstr = |obj: *mut c_void| -> String {
                if obj.is_null() {
                    return String::new();
                }
                let cstr = send_utf8(obj, sel_registerName(c"UTF8String".as_ptr()));
                if cstr.is_null() {
                    String::new()
                } else {
                    CStr::from_ptr(cstr).to_string_lossy().trim().to_string()
                }
            };

            let ws = send_ptr0(ws_cls, sel_registerName(c"sharedWorkspace".as_ptr()));
            let arr = if ws.is_null() {
                ptr::null_mut()
            } else {
                send_ptr0(ws, sel_registerName(c"runningApplications".as_ptr()))
            };
            let mut by_bundle: std::collections::BTreeMap<String, RunningAppInfo> =
                std::collections::BTreeMap::new();
            if !arr.is_null() {
                let count = send_usize0(arr, sel_registerName(c"count".as_ptr()));
                let sel_at = sel_registerName(c"objectAtIndex:".as_ptr());
                let sel_policy = sel_registerName(c"activationPolicy".as_ptr());
                let sel_bid = sel_registerName(c"bundleIdentifier".as_ptr());
                let sel_name = sel_registerName(c"localizedName".as_ptr());
                let sel_pid = sel_registerName(c"processIdentifier".as_ptr());
                let self_pid = std::process::id() as i32;

                for i in 0..count {
                    let app = send_idx(arr, sel_at, i);
                    if app.is_null() {
                        continue;
                    }
                    // NSApplicationActivationPolicyRegular == 0 (normal dock/windowed user apps)
                    if send_isize0(app, sel_policy) != 0 {
                        continue;
                    }
                    let pid = send_pid(app, sel_pid);
                    if pid <= 0 || pid == self_pid {
                        continue;
                    }
                    let bid = read_nsstr(send_ptr0(app, sel_bid));
                    if bid.is_empty() || bid.eq_ignore_ascii_case("org.remotehub.desktop") {
                        continue;
                    }
                    let name = read_nsstr(send_ptr0(app, sel_name));
                    let display = if name.is_empty() { bid.clone() } else { name };
                    by_bundle.entry(bid.clone()).or_insert(RunningAppInfo {
                        app_id: bid,
                        name: display,
                        pid: pid as u32,
                    });
                }
            }
            objc_autoreleasePoolPop(pool);
            let mut list: Vec<RunningAppInfo> = by_bundle.into_values().collect();
            list.sort_by_key(|a| a.name.to_lowercase());
            list
        }
    }

    fn pid_for_bundle_id(bundle_id: &str) -> Option<i32> {
        let wanted = bundle_id.trim();
        if wanted.is_empty() {
            return None;
        }
        list_running_apps()
            .into_iter()
            .find(|a| a.app_id.eq_ignore_ascii_case(wanted))
            .map(|a| a.pid as i32)
    }

    fn normalize_menu_title(s: &str) -> String {
        normalize_menu_title_full(s)
    }

    fn ax_i64(elem: *mut c_void, attr: &str) -> Option<i64> {
        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFNumberGetTypeID() -> usize;
            fn CFNumberGetValue(number: *const c_void, the_type: i32, value_ptr: *mut c_void) -> u8;
        }
        let v = ax_copy(elem, attr)?;
        unsafe {
            if CFGetTypeID(v.as_ptr()) != CFNumberGetTypeID() {
                return None;
            }
            let mut val: i64 = 0;
            // kCFNumberSInt64Type = 4
            if CFNumberGetValue(v.as_ptr(), 4, (&mut val as *mut i64).cast()) != 0 {
                Some(val)
            } else {
                None
            }
        }
    }

    fn format_menu_shortcut(elem: *mut c_void) -> String {
        let ch = ax_string(elem, "AXMenuItemCmdChar").trim().to_string();
        if ch.is_empty() {
            return String::new();
        }
        let mods = ax_i64(elem, "AXMenuItemCmdModifiers").unwrap_or(0);
        let mut s = String::new();
        if (mods & 4) != 0 {
            s.push('⌃');
        }
        if (mods & 2) != 0 {
            s.push('⌥');
        }
        if (mods & 1) != 0 {
            s.push('⇧');
        }
        if (mods & 8) == 0 {
            s.push('⌘');
        }
        s.push_str(&ch);
        s
    }

    fn collect_menu_entries(
        menu_elem: *mut c_void,
        prefix: &mut Vec<String>,
        out: &mut Vec<AppMenuEntry>,
        depth: usize,
        deadline: Instant,
    ) {
        if depth >= remotehub_core::model::MAX_MENU_PATH_DEPTH
            || out.len() >= 450
            || Instant::now() >= deadline
        {
            return;
        }
        for item in ax_children(menu_elem) {
            if out.len() >= 450 || Instant::now() >= deadline {
                break;
            }
            if ax_bool(item.as_ptr(), "AXEnabled") == Some(false) {
                continue;
            }
            let title = normalize_menu_title(&ax_string(item.as_ptr(), "AXTitle"));
            if title.is_empty() {
                continue;
            }
            let children = ax_children(item.as_ptr());
            let submenu = children
                .into_iter()
                .find(|c| ax_string(c.as_ptr(), "AXRole") == "AXMenu");
            prefix.push(title);
            if let Some(sub) = submenu {
                let sub_children = ax_children(sub.as_ptr());
                if !sub_children.is_empty() {
                    collect_menu_entries(sub.as_ptr(), prefix, out, depth + 1, deadline);
                }
            } else if prefix.len() >= 2 {
                let shortcut = format_menu_shortcut(item.as_ptr());
                let display = prefix
                    .iter()
                    .map(|seg| sanitize_control_label(seg))
                    .collect::<Vec<_>>()
                    .join(" → ");
                out.push(AppMenuEntry {
                    display,
                    path: prefix.clone(),
                    shortcut,
                });
            }
            prefix.pop();
        }
    }

    pub fn list_app_menus(application: &str) -> Result<Vec<AppMenuEntry>, String> {
        if unsafe { AXIsProcessTrusted() } == 0 {
            return Err("请先在系统设置 → 辅助功能中授权 10RemoteHub，才能读取应用菜单栏。".to_string());
        }
        let pid = if !application.trim().is_empty() {
            pid_for_bundle_id(application)
                .ok_or_else(|| "目标应用当前未运行，请先打开该应用再点刷新。".to_string())?
        } else {
            frontmost_pid_and_bundle()
                .map(|(p, _)| p)
                .ok_or_else(|| "当前没有可用的目标应用窗口。".to_string())?
        };
        let Some(app_elem) = CfRef::from_owned(unsafe { AXUIElementCreateApplication(pid) }) else {
            return Err("无法访问目标应用菜单栏。".to_string());
        };
        unsafe {
            AXUIElementSetMessagingTimeout(app_elem.as_ptr(), 0.25);
        }
        let Some(menubar) = ax_copy(app_elem.as_ptr(), "AXMenuBar") else {
            return Err("无法读取该应用的顶部菜单栏（请确认已授权辅助功能权限且应用已打开）。".to_string());
        };

        let mut entries = Vec::new();
        let deadline = Instant::now() + Duration::from_millis(1800);
        let top_items = ax_children(menubar.as_ptr());
        for (idx, top) in top_items.into_iter().enumerate() {
            if entries.len() >= 450 || Instant::now() >= deadline {
                break;
            }
            let title = normalize_menu_title(&ax_string(top.as_ptr(), "AXTitle"));
            if title.is_empty() || (idx == 0 && (title == "Apple" || title == "\u{F8FF}")) {
                continue;
            }
            let submenu = ax_children(top.as_ptr())
                .into_iter()
                .find(|c| ax_string(c.as_ptr(), "AXRole") == "AXMenu");
            if let Some(sub) = submenu {
                let mut prefix = vec![title];
                collect_menu_entries(sub.as_ptr(), &mut prefix, &mut entries, 1, deadline);
            }
        }
        Ok(entries)
    }

    pub fn run_app_menu(application: &str, path: &[String]) -> Result<(), String> {
        if unsafe { AXIsProcessTrusted() } == 0 {
            return Err("请在系统设置 → 辅助功能中授权 10RemoteHub".to_string());
        }
        if path.len() < 2 {
            return Err("应用菜单路径至少需要两级".to_string());
        }
        let Some((pid, front_bundle)) = frontmost_pid_and_bundle() else {
            return Err("当前没有可用的前台应用窗口".to_string());
        };
        if !application.trim().is_empty()
            && !front_bundle.eq_ignore_ascii_case(application.trim())
        {
            return Err("请先切回目标应用窗口后再执行该菜单命令".to_string());
        }
        let Some(app_elem) = CfRef::from_owned(unsafe { AXUIElementCreateApplication(pid) }) else {
            return Err("无法访问前台应用".to_string());
        };
        unsafe {
            AXUIElementSetMessagingTimeout(app_elem.as_ptr(), 0.2);
        }
        let Some(menubar) = ax_copy(app_elem.as_ptr(), "AXMenuBar") else {
            return Err("当前应用没有可读取的顶部菜单栏".to_string());
        };

        // Match top-level menu bar item
        let top_wanted = normalize_menu_title(&path[0]).to_ascii_lowercase();
        let top_item = ax_children(menubar.as_ptr()).into_iter().find(|it| {
            normalize_menu_title(&ax_string(it.as_ptr(), "AXTitle")).to_ascii_lowercase()
                == top_wanted
        });
        let Some(mut current_item) = top_item else {
            return Err(format!("当前应用未找到菜单「{}」", path[0]));
        };

        // Descend through arbitrary submenu levels
        for segment in &path[1..] {
            let wanted = normalize_menu_title(segment).to_ascii_lowercase();
            let submenu = ax_children(current_item.as_ptr())
                .into_iter()
                .find(|c| ax_string(c.as_ptr(), "AXRole") == "AXMenu");
            let Some(sub) = submenu else {
                return Err(format!("菜单中未找到子菜单项「{segment}」"));
            };
            let found = ax_children(sub.as_ptr()).into_iter().find(|it| {
                normalize_menu_title(&ax_string(it.as_ptr(), "AXTitle")).to_ascii_lowercase()
                    == wanted
            });
            let Some(next_item) = found else {
                return Err(format!("未找到菜单命令「{}」", path.join(" → ")));
            };
            current_item = next_item;
        }

        if ax_bool(current_item.as_ptr(), "AXEnabled") == Some(false) {
            return Err(format!("菜单命令「{}」当前为不可用状态", path.join(" → ")));
        }
        let press = cf_str("AXPress");
        let rc = unsafe { AXUIElementPerformAction(current_item.as_ptr(), press.as_ptr()) };
        if rc != 0 {
            return Err(format!("无法执行菜单命令「{}」", path.join(" → ")));
        }
        Ok(())
    }

    fn enable_enhanced_ui(app_elem: *mut c_void) {
        let attr = cf_str("AXEnhancedUserInterface");
        if ax_bool(app_elem, "AXEnhancedUserInterface") != Some(true)
            && ax_settable(app_elem, "AXEnhancedUserInterface")
        {
            unsafe {
                let _ = AXUIElementSetAttributeValue(app_elem, attr.as_ptr(), kCFBooleanTrue);
            }
        }
    }

    fn is_modal_window(win: *mut c_void) -> bool {
        if ax_bool(win, "AXModal") == Some(true) {
            return true;
        }
        let sub = ax_string(win, "AXSubrole");
        if matches!(sub.as_str(), "AXDialog" | "AXSystemDialog") {
            return true;
        }
        if let Some(sheets) = ax_copy(win, "AXSheets") {
            unsafe {
                if CFGetTypeID(sheets.as_ptr()) == CFArrayGetTypeID()
                    && CFArrayGetCount(sheets.as_ptr()) > 0
                {
                    return true;
                }
            }
        }
        false
    }

    fn control_label_full(elem: *mut c_void, role: &str) -> String {
        if matches!(
            role,
            "AXTextArea" | "AXTextField" | "AXSearchField" | "AXComboBox" | "AXWebArea"
        ) {
            return normalize_full_label(&ax_string(elem, "AXPlaceholderValue"));
        }
        for attr in ["AXTitle", "AXDescription", "AXHelp"] {
            let val = normalize_full_label(&ax_string(elem, attr));
            if !val.is_empty() {
                return val;
            }
        }
        for child in ax_children(elem).into_iter().take(4) {
            if ax_string(child.as_ptr(), "AXRole") == "AXStaticText" {
                let t = normalize_full_label(&ax_string(child.as_ptr(), "AXTitle"));
                if !t.is_empty() {
                    return t;
                }
                let v = normalize_full_label(&ax_string(child.as_ptr(), "AXValue"));
                if !v.is_empty() {
                    return v;
                }
            }
        }
        String::new()
    }

    fn ax_equal(a: *const c_void, b: *const c_void) -> bool {
        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFEqual(cf1: *const c_void, cf2: *const c_void) -> u8;
        }
        if a.is_null() || b.is_null() {
            return false;
        }
        unsafe { CFEqual(a, b) != 0 }
    }

    /// 0-based index among siblings sharing identical `(role, subrole, ident, full_label)` so
    /// duplicate sibling buttons/fields are uniquely distinguishable and never mis-clicked.
    fn sibling_occurrence_index(
        elem: *mut c_void,
        role: &str,
        sub: &str,
        ident: &str,
        full_label: &str,
    ) -> usize {
        let Some(parent) = ax_copy(elem, "AXParent") else {
            return 0;
        };
        let mut ordinal = 0usize;
        for sib in ax_children(parent.as_ptr()) {
            if ax_equal(sib.as_ptr(), elem) {
                return ordinal;
            }
            let r = ax_string(sib.as_ptr(), "AXRole");
            if r == role
                && ax_string(sib.as_ptr(), "AXSubrole") == sub
                && ax_string(sib.as_ptr(), "AXIdentifier") == ident
                && control_label_full(sib.as_ptr(), &r) == full_label
            {
                ordinal += 1;
            }
        }
        ordinal
    }

    fn control_signature(elem: *mut c_void, role: &str, full_label: &str) -> String {
        let mut chain = Vec::new();
        let ident = ax_string(elem, "AXIdentifier");
        let sub = ax_string(elem, "AXSubrole");
        let sib_idx = sibling_occurrence_index(elem, role, &sub, &ident, full_label);
        chain.push(format!("{role}|{sub}|{ident}|{full_label}#{sib_idx}"));
        let mut cur = ax_copy(elem, "AXParent");
        for _ in 0..12 {
            let Some(node) = cur else { break };
            let r = ax_string(node.as_ptr(), "AXRole");
            let id = ax_string(node.as_ptr(), "AXIdentifier");
            chain.push(format!("{r}|{id}"));
            if r == "AXWindow" || r == "AXApplication" {
                break;
            }
            cur = ax_copy(node.as_ptr(), "AXParent");
        }
        sha256_hex(chain.join(">").as_bytes())
    }

    /// Legacy v1-alpha signature (without sibling index) kept only as a fallback when unambiguous.
    fn legacy_control_signature(elem: *mut c_void, role: &str, label: &str) -> String {
        let mut chain = Vec::new();
        let ident = ax_string(elem, "AXIdentifier");
        let sub = ax_string(elem, "AXSubrole");
        chain.push(format!("{role}|{sub}|{ident}|{label}"));
        let mut cur = ax_copy(elem, "AXParent");
        for _ in 0..12 {
            let Some(node) = cur else { break };
            let r = ax_string(node.as_ptr(), "AXRole");
            let id = ax_string(node.as_ptr(), "AXIdentifier");
            chain.push(format!("{r}|{id}"));
            if r == "AXWindow" || r == "AXApplication" {
                break;
            }
            cur = ax_copy(node.as_ptr(), "AXParent");
        }
        sha256_hex(chain.join(">").as_bytes())
    }

    pub fn focus_chat_input() -> Result<bool, String> {
        if unsafe { AXIsProcessTrusted() } == 0 {
            return Err("请在系统设置 → 辅助功能中授权 10RemoteHub".to_string());
        }
        let Some((pid, _bundle)) = frontmost_pid_and_bundle() else {
            return Ok(false);
        };
        let Some(app_elem) = CfRef::from_owned(unsafe { AXUIElementCreateApplication(pid) }) else {
            return Ok(false);
        };
        unsafe {
            AXUIElementSetMessagingTimeout(app_elem.as_ptr(), 0.08);
        }
        enable_enhanced_ui(app_elem.as_ptr());

        // 1. If user is already focused in an editable field, leave focus untouched!
        if let Some(focused) = ax_copy(app_elem.as_ptr(), "AXFocusedUIElement") {
            let role = ax_string(focused.as_ptr(), "AXRole");
            if matches!(role.as_str(), "AXTextArea" | "AXTextField" | "AXComboBox") {
                return Ok(true);
            }
        }

        let Some(window) = ax_copy(app_elem.as_ptr(), "AXFocusedWindow") else {
            return Ok(false);
        };
        if is_modal_window(window.as_ptr()) {
            return Ok(false);
        }

        let mut queue = VecDeque::new();
        queue.push_back((window, 0usize));
        let mut matched_chat: Vec<CfRef> = Vec::new();
        let mut fallback_textareas: Vec<CfRef> = Vec::new();
        let deadline = Instant::now() + Duration::from_millis(450);
        let mut visited = 0usize;

        while let Some((node, depth)) = queue.pop_front() {
            if visited >= 700 || Instant::now() >= deadline {
                break;
            }
            visited += 1;
            let role = ax_string(node.as_ptr(), "AXRole");
            if matches!(
                role.as_str(),
                "AXSheet" | "AXDialog" | "AXMenu" | "AXMenuItem" | "AXMenuBar"
            ) {
                continue;
            }
            if role == "AXTextArea" {
                if ax_bool(node.as_ptr(), "AXHidden") != Some(true)
                    && ax_bool(node.as_ptr(), "AXEnabled") != Some(false)
                    && ax_settable(node.as_ptr(), "AXFocused")
                {
                    let ident = ax_string(node.as_ptr(), "AXIdentifier");
                    let ph = ax_string(node.as_ptr(), "AXPlaceholderValue");
                    if matches_chat_metadata(&ident, &ph) {
                        matched_chat.push(node);
                    } else if fallback_textareas.len() < 3 {
                        fallback_textareas.push(node);
                    }
                }
                continue;
            }
            if matches!(role.as_str(), "AXStaticText" | "AXImage" | "AXScrollBar") || depth >= 48 {
                continue;
            }
            for child in ax_children(node.as_ptr()) {
                queue.push_back((child, depth + 1));
            }
        }

        let target = if matched_chat.len() == 1 {
            matched_chat.pop()
        } else if matched_chat.is_empty() && fallback_textareas.len() == 1 {
            fallback_textareas.pop()
        } else {
            None
        };

        if let Some(el) = target {
            let key = cf_str("AXFocused");
            let rc = unsafe {
                AXUIElementSetAttributeValue(el.as_ptr(), key.as_ptr(), kCFBooleanTrue)
            };
            return Ok(rc == 0);
        }
        Ok(false)
    }

    fn find_focusable_descendant(elem: *mut c_void, depth: usize) -> Option<(CfRef, String)> {
        if depth > 4 {
            return None;
        }
        for child in ax_children(elem).into_iter().take(16) {
            let role = ax_string(child.as_ptr(), "AXRole");
            let sub = ax_string(child.as_ptr(), "AXSubrole");
            if sub == "AXSecureTextField" {
                continue;
            }
            if matches!(
                role.as_str(),
                "AXTextArea" | "AXTextField" | "AXSearchField" | "AXComboBox"
            ) && ax_settable(child.as_ptr(), "AXFocused")
            {
                return Some((child, role));
            }
            if let Some(found) = find_focusable_descendant(child.as_ptr(), depth + 1) {
                return Some(found);
            }
        }
        None
    }

    /// The deepest accessibility element under the mouse pointer (in `target_app` if given),
    /// never one of this app's own.
    fn hit_under_cursor(target_trimmed: Option<&str>) -> Result<Option<CfRef>, String> {
        let cursor = unsafe {
            let ev = CGEventCreate(ptr::null());
            if ev.is_null() {
                return Err("无法读取当前鼠标坐标".to_string());
            }
            let pt = CGEventGetLocation(ev as *const c_void);
            CFRelease(ev);
            pt
        };

        let self_pid = std::process::id() as i32;

        let hit_opt: Option<CfRef> = if let Some(bundle) = target_trimmed {
            let Some(pid) = pid_for_bundle_id(bundle) else {
                return Ok(None);
            };
            let Some(app_elem) = CfRef::from_owned(unsafe { AXUIElementCreateApplication(pid) }) else {
                return Ok(None);
            };
            unsafe {
                AXUIElementSetMessagingTimeout(app_elem.as_ptr(), 0.15);
            }
            enable_enhanced_ui(app_elem.as_ptr());
            let mut hit_raw: *mut c_void = ptr::null_mut();
            let rc = unsafe {
                AXUIElementCopyElementAtPosition(
                    app_elem.as_ptr(),
                    cursor.x as f32,
                    cursor.y as f32,
                    &mut hit_raw,
                )
            };
            (rc == 0).then(|| CfRef::from_owned(hit_raw)).flatten()
        } else {
            let Some(sys) = CfRef::from_owned(unsafe { AXUIElementCreateSystemWide() }) else {
                return Err("无法初始化 macOS 辅助功能接口".to_string());
            };
            unsafe {
                AXUIElementSetMessagingTimeout(sys.as_ptr(), 0.15);
            }
            let mut hit_raw: *mut c_void = ptr::null_mut();
            let rc = unsafe {
                AXUIElementCopyElementAtPosition(
                    sys.as_ptr(),
                    cursor.x as f32,
                    cursor.y as f32,
                    &mut hit_raw,
                )
            };
            let Some(sys_hit) = (rc == 0).then(|| CfRef::from_owned(hit_raw)).flatten() else {
                return Ok(None);
            };
            let mut pid: i32 = 0;
            let _ = unsafe { AXUIElementGetPid(sys_hit.as_ptr(), &mut pid) };
            if pid <= 0 || pid == self_pid {
                return Ok(None);
            }
            // Enable AXEnhancedUserInterface on target app (Electron/Chromium/WeChat/VS Code)
            // and re-query through the app root for accurate deep hit-testing!
            if let Some(app_elem) = CfRef::from_owned(unsafe { AXUIElementCreateApplication(pid) }) {
                unsafe {
                    AXUIElementSetMessagingTimeout(app_elem.as_ptr(), 0.15);
                }
                enable_enhanced_ui(app_elem.as_ptr());
                let mut app_hit_raw: *mut c_void = ptr::null_mut();
                let rc2 = unsafe {
                    AXUIElementCopyElementAtPosition(
                        app_elem.as_ptr(),
                        cursor.x as f32,
                        cursor.y as f32,
                        &mut app_hit_raw,
                    )
                };
                if rc2 == 0 {
                    if let Some(deep) = CfRef::from_owned(app_hit_raw) {
                        Some(deep)
                    } else {
                        Some(sys_hit)
                    }
                } else {
                    Some(sys_hit)
                }
            } else {
                Some(sys_hit)
            }
        };

        Ok(hit_opt)
    }

    pub fn probe_ui_element(
        target_app: Option<&str>,
        op: UiElementOp,
    ) -> Result<Option<PickedUiElement>, String> {
        if unsafe { AXIsProcessTrusted() } == 0 {
            return Err("请先在系统设置 → 辅助功能中授权 10RemoteHub，再拾取界面控件。".to_string());
        }
        let self_pid = std::process::id() as i32;
        let target_trimmed = target_app.map(str::trim).filter(|s| !s.is_empty());
        let hit_opt = hit_under_cursor(target_trimmed)?;
        let Some(hit) = hit_opt else {
            return Ok(None);
        };

        let mut cur = Some(hit);
        let mut chosen: Option<(CfRef, String)> = None;
        for _ in 0..16 {
            let Some(node) = cur else { break };
            let role = ax_string(node.as_ptr(), "AXRole");
            let sub = ax_string(node.as_ptr(), "AXSubrole");
            if sub == "AXSecureTextField" {
                return Err("出于安全保护，不支持拾取密码输入框".to_string());
            }
            match op {
                UiElementOp::Focus => {
                    if matches!(
                        role.as_str(),
                        "AXTextArea"
                            | "AXTextField"
                            | "AXSearchField"
                            | "AXComboBox"
                            | "AXWebArea"
                            | "AXOutline"
                            | "AXTable"
                            | "AXList"
                    ) && ax_settable(node.as_ptr(), "AXFocused")
                    {
                        chosen = Some((node, role));
                        break;
                    }
                    if role == "AXScrollArea" {
                        if let Some(inner) = find_focusable_descendant(node.as_ptr(), 0) {
                            chosen = Some(inner);
                            break;
                        }
                        if ax_settable(node.as_ptr(), "AXFocused") {
                            chosen = Some((node, role));
                            break;
                        }
                    }
                }
                UiElementOp::Press => {
                    if matches!(
                        role.as_str(),
                        "AXButton"
                            | "AXCheckBox"
                            | "AXRadioButton"
                            | "AXPopUpButton"
                            | "AXTab"
                            | "AXToggleButton"
                            | "AXDisclosureTriangle"
                            | "AXMenuButton"
                            | "AXLink"
                            | "AXMenuItem"
                    ) || ax_has_press(node.as_ptr())
                    {
                        chosen = Some((node, role));
                        break;
                    }
                }
            }
            if role == "AXWindow" || role == "AXApplication" {
                break;
            }
            cur = ax_copy(node.as_ptr(), "AXParent");
        }

        let Some((el, role)) = chosen else {
            return Ok(None);
        };
        let mut pid: i32 = 0;
        let _ = unsafe { AXUIElementGetPid(el.as_ptr(), &mut pid) };
        if pid == self_pid {
            return Ok(None);
        }
        let (app, app_name) = if pid > 0 {
            bundle_and_name_for_pid(pid)
        } else {
            (String::new(), String::new())
        };
        if let Some(wanted) = target_trimmed {
            if !app.is_empty() && !app.eq_ignore_ascii_case(wanted) {
                return Ok(None);
            }
        }
        let full_label = control_label_full(el.as_ptr(), &role);
        let label = sanitize_control_label(&full_label);
        let signature = control_signature(el.as_ptr(), &role, &full_label);
        let fallback_label = match op {
            UiElementOp::Focus => "输入框 / 区域",
            UiElementOp::Press => "界面按钮",
        };
        Ok(Some(PickedUiElement {
            application: app,
            spec: UiElementSpec {
                app_name,
                role,
                label: if label.is_empty() {
                    fallback_label.to_string()
                } else {
                    label
                },
                signature,
            },
        }))
    }

    pub fn pick_ui_element() -> Result<PickedUiElement, String> {
        probe_ui_element(None, UiElementOp::Press)?.ok_or_else(|| {
            "当前鼠标位置没有可拾取的界面控件，请把鼠标移到目标按钮上再试".to_string()
        })
    }

    pub fn run_ui_element(
        application: &str,
        op: UiElementOp,
        spec: &UiElementSpec,
    ) -> Result<(), String> {
        if unsafe { AXIsProcessTrusted() } == 0 {
            return Err("请在系统设置 → 辅助功能中授权 10RemoteHub".to_string());
        }
        let Some((pid, bundle)) = frontmost_pid_and_bundle() else {
            return Err("当前没有可用的前台应用窗口".to_string());
        };
        if !application.trim().is_empty()
            && !bundle.eq_ignore_ascii_case(application.trim())
        {
            return Err("请先切回目标应用窗口后再触发该控件动作".to_string());
        }
        let Some(app_elem) = CfRef::from_owned(unsafe { AXUIElementCreateApplication(pid) }) else {
            return Err("无法访问目标应用".to_string());
        };
        unsafe {
            AXUIElementSetMessagingTimeout(app_elem.as_ptr(), 0.1);
        }
        enable_enhanced_ui(app_elem.as_ptr());
        let Some(window) = ax_copy(app_elem.as_ptr(), "AXFocusedWindow") else {
            return Err("目标应用当前没有活动窗口".to_string());
        };

        let target = find_spec_in_window(window, spec)?;

        match op {
            UiElementOp::Press => {
                let act = cf_str("AXPress");
                let rc = unsafe { AXUIElementPerformAction(target.as_ptr(), act.as_ptr()) };
                if rc != 0 {
                    return Err(format!("无法点击控件「{}」（可能已禁用）", spec.label));
                }
            }
            UiElementOp::Focus => {
                let key = cf_str("AXFocused");
                let rc = unsafe {
                    AXUIElementSetAttributeValue(target.as_ptr(), key.as_ptr(), kCFBooleanTrue)
                };
                if rc != 0 {
                    return Err(format!("无法聚焦控件「{}」", spec.label));
                }
            }
        }
        Ok(())
    }

    /// The one control in `window` matching a learned `spec` (exact signature, then the legacy
    /// signature, then role + label), or why it cannot be used.
    fn find_spec_in_window(window: CfRef, spec: &UiElementSpec) -> Result<CfRef, String> {
        let mut queue = VecDeque::new();
        queue.push_back((window, 0usize));
        let mut exact_matches: Vec<CfRef> = Vec::new();
        let mut legacy_matches: Vec<CfRef> = Vec::new();
        let mut fallback_matches: Vec<CfRef> = Vec::new();
        let deadline = Instant::now() + Duration::from_millis(600);
        let mut visited = 0usize;
        let mut search_truncated = false;

        while let Some((node, depth)) = queue.pop_front() {
            if visited >= 900 || Instant::now() >= deadline {
                search_truncated = true;
                break;
            }
            visited += 1;
            let role = ax_string(node.as_ptr(), "AXRole");
            let full_lbl = control_label_full(node.as_ptr(), &role);
            let lbl = sanitize_control_label(&full_lbl);
            let role_ok = spec.role.is_empty() || role == spec.role;
            let lbl_ok = !spec.label.is_empty() && lbl == spec.label;

            if !spec.signature.is_empty() && role_ok {
                if control_signature(node.as_ptr(), &role, &full_lbl) == spec.signature {
                    if let Some(r) = CfRef::retain(node.as_ptr()) {
                        exact_matches.push(r);
                    }
                } else if legacy_control_signature(node.as_ptr(), &role, &lbl) == spec.signature {
                    if let Some(r) = CfRef::retain(node.as_ptr()) {
                        legacy_matches.push(r);
                    }
                }
            } else if role_ok && lbl_ok && fallback_matches.len() < 2 {
                if let Some(r) = CfRef::retain(node.as_ptr()) {
                    fallback_matches.push(r);
                }
            }
            if matches!(role.as_str(), "AXStaticText" | "AXImage" | "AXScrollBar") {
                continue;
            }
            if depth >= 48 {
                search_truncated = true;
                continue;
            }
            let (children, truncated) = ax_children_checked(node.as_ptr());
            if truncated {
                search_truncated = true;
            }
            for child in children {
                queue.push_back((child, depth + 1));
            }
        }

        let target = if exact_matches.len() == 1 {
            exact_matches.pop().unwrap()
        } else if exact_matches.len() > 1 {
            return Err(format!(
                "当前窗口存在多个完全相同的控件「{}」，为避免误点已中止，请重新拾取",
                spec.label
            ));
        } else if legacy_matches.len() == 1 && !search_truncated {
            legacy_matches.pop().unwrap()
        } else if legacy_matches.len() == 1 && search_truncated {
            return Err(format!(
                "当前窗口控件数量较多且未完整遍历，无法确认旧版控件「{}」是否唯一，请重新拾取以记录精确位置",
                spec.label
            ));
        } else if legacy_matches.len() > 1 {
            return Err(format!(
                "当前窗口存在多个同名控件「{}」，为避免误点已中止，请重新拾取以记录精确位置",
                spec.label
            ));
        } else if fallback_matches.len() == 1 && !search_truncated {
            fallback_matches.pop().unwrap()
        } else if !fallback_matches.is_empty() {
            return Err(format!(
                "当前窗口存在多个同名控件或未完整遍历「{}」，为避免误点已中止，请重新拾取",
                spec.label
            ));
        } else {
            return Err(format!("当前窗口中未找到控件「{}」", spec.label));
        };
        Ok(target)
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn AXValueGetValue(value: *const c_void, the_type: u32, value_ptr: *mut c_void) -> u8;
        fn AXUIElementCopyParameterizedAttributeValue(
            element: *mut c_void,
            parameterized_attribute: *const c_void,
            parameter: *const c_void,
            result: *mut *const c_void,
        ) -> AXError;
    }

    const K_AX_VALUE_CG_POINT: u32 = 1;
    const K_AX_VALUE_CG_SIZE: u32 = 2;
    const K_AX_VALUE_CG_RECT: u32 = 3;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CGSizeRepr {
        w: f64,
        h: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CGRectRepr {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    }

    fn valid_rect(r: [f64; 4]) -> Option<[f64; 4]> {
        (r.iter().all(|v| v.is_finite()) && r[2] > 0.0 && r[3] > 0.0).then_some(r)
    }

    fn ax_frame(elem: *mut c_void) -> Option<[f64; 4]> {
        let pos = ax_copy(elem, "AXPosition")?;
        let size = ax_copy(elem, "AXSize")?;
        let mut p = CGPoint { x: 0.0, y: 0.0 };
        let mut sz = CGSizeRepr::default();
        let ok = unsafe {
            AXValueGetValue(pos.as_ptr(), K_AX_VALUE_CG_POINT, (&mut p as *mut CGPoint).cast()) != 0
                && AXValueGetValue(size.as_ptr(), K_AX_VALUE_CG_SIZE, (&mut sz as *mut CGSizeRepr).cast())
                    != 0
        };
        if ok { valid_rect([p.x, p.y, sz.w, sz.h]) } else { None }
    }

    pub fn focused_input_debug() -> String {
        let trusted = unsafe { AXIsProcessTrusted() } != 0;
        let Some((pid, bundle)) = frontmost_pid_and_bundle() else {
            return format!("front=? trusted={trusted}");
        };
        let mut out = format!("front={bundle} pid={pid} trusted={trusted}");
        if !trusted {
            return out;
        }
        let Some(app) = CfRef::from_owned(unsafe { AXUIElementCreateApplication(pid) }) else {
            return out;
        };
        unsafe { AXUIElementSetMessagingTimeout(app.as_ptr(), 0.12) };
        match ax_copy(app.as_ptr(), "AXFocusedUIElement") {
            Some(elem) => out.push_str(&format!(
                " role={} subrole={}",
                ax_string(elem.as_ptr(), "AXRole"),
                ax_string(elem.as_ptr(), "AXSubrole")
            )),
            None => out.push_str(" focused=none"),
        }
        out
    }

    /// Focused text field, caret and window frames of the frontmost app (v0.3.1
    /// `input_anchor._mac_anchor`). Secure fields expose only the window.
    pub fn focused_input_anchor() -> remotehub_runtime::InputAnchor {
        let mut out = remotehub_runtime::InputAnchor::default();
        if unsafe { AXIsProcessTrusted() } == 0 {
            return out;
        }
        let Some((pid, _)) = frontmost_pid_and_bundle() else {
            return out;
        };
        let Some(app) = CfRef::from_owned(unsafe { AXUIElementCreateApplication(pid) }) else {
            return out;
        };
        unsafe { AXUIElementSetMessagingTimeout(app.as_ptr(), 0.12) };
        if let Some(win) = ax_copy(app.as_ptr(), "AXFocusedWindow") {
            out.window = ax_frame(win.as_ptr());
        }
        let Some(elem) = ax_copy(app.as_ptr(), "AXFocusedUIElement") else {
            return out;
        };
        let role = ax_string(elem.as_ptr(), "AXRole");
        if !matches!(role.as_str(), "AXTextField" | "AXTextArea" | "AXComboBox")
            || ax_string(elem.as_ptr(), "AXSubrole") == "AXSecureTextField"
        {
            return out;
        }
        out.field = ax_frame(elem.as_ptr());
        if let Some(range) = ax_copy(elem.as_ptr(), "AXSelectedTextRange") {
            let attr = cf_str("AXBoundsForRange");
            let mut value: *const c_void = ptr::null();
            let rc = unsafe {
                AXUIElementCopyParameterizedAttributeValue(
                    elem.as_ptr(),
                    attr.as_ptr(),
                    range.as_ptr(),
                    &mut value,
                )
            };
            if rc == 0 {
                if let Some(v) = CfRef::from_owned(value as *mut c_void) {
                    let mut r = CGRectRepr::default();
                    if unsafe {
                        AXValueGetValue(v.as_ptr(), K_AX_VALUE_CG_RECT, (&mut r as *mut CGRectRepr).cast())
                    } != 0
                    {
                        out.caret = valid_rect([r.x, r.y, r.w.max(1.0), r.h]);
                    }
                }
            }
        }
        out
    }

    // ---- Chat focus worker support (`mac_chat_focus.rs`) -------------------------------------

    impl Clone for CfRef {
        fn clone(&self) -> Self {
            CfRef::retain(self.0).unwrap_or(CfRef(ptr::null_mut()))
        }
    }

    /// An accessibility element compared by identity (`CFEqual`).
    #[derive(Clone)]
    pub(crate) struct AxEl(CfRef);

    impl PartialEq for AxEl {
        fn eq(&self, other: &Self) -> bool {
            ax_equal(self.0.as_ptr(), other.0.as_ptr())
        }
    }

    #[link(name = "CoreGraphics", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceCounterForEventType(state_id: i32, event_type: u32) -> u32;
        fn CGWarpMouseCursorPosition(point: CGPoint) -> i32;
        fn CGEventCreateScrollWheelEvent(
            source: *const c_void,
            units: u32,
            wheel_count: u32,
            wheel1: i32,
        ) -> *mut c_void;
        fn CGEventSetLocation(event: *mut c_void, location: CGPoint);
        fn CGEventPost(tap: u32, event: *mut c_void);
    }

    pub(crate) fn ax_trusted() -> bool {
        unsafe { AXIsProcessTrusted() != 0 }
    }

    pub(crate) fn frontmost_app() -> Option<(i32, String)> {
        frontmost_pid_and_bundle()
    }

    pub(crate) fn app_element(pid: i32) -> Option<AxEl> {
        let app = CfRef::from_owned(unsafe { AXUIElementCreateApplication(pid) })?;
        unsafe {
            AXUIElementSetMessagingTimeout(app.as_ptr(), 0.08);
        }
        Some(AxEl(app))
    }

    pub(crate) fn prepare_app(app: &AxEl) {
        enable_enhanced_ui(app.0.as_ptr());
    }

    pub(crate) fn el_attr(el: &AxEl, attr: &str) -> Option<AxEl> {
        ax_copy(el.0.as_ptr(), attr).map(AxEl)
    }

    pub(crate) fn el_modal(window: &AxEl) -> bool {
        is_modal_window(window.0.as_ptr())
    }

    pub(crate) fn el_role(el: &AxEl) -> Option<String> {
        Some(ax_string(el.0.as_ptr(), "AXRole")).filter(|r| !r.is_empty())
    }

    pub(crate) fn el_subrole(el: &AxEl) -> String {
        ax_string(el.0.as_ptr(), "AXSubrole")
    }

    pub(crate) fn el_has_focus(el: &AxEl) -> bool {
        ax_bool(el.0.as_ptr(), "AXFocused") == Some(true)
    }

    pub(crate) fn el_frame(el: &AxEl) -> Option<[f64; 4]> {
        ax_frame(el.0.as_ptr())
    }

    /// `el` is `ancestor` or lies inside it.
    pub(crate) fn el_within(el: &AxEl, ancestor: &AxEl) -> bool {
        let mut cur = Some(el.clone());
        for _ in 0..64 {
            let Some(node) = cur else { return false };
            if &node == ancestor {
                return true;
            }
            cur = el_attr(&node, "AXParent");
        }
        false
    }

    fn visible_in(el: *mut c_void, window: *mut c_void) -> bool {
        if ax_bool(el, "AXHidden") == Some(true) {
            return false;
        }
        let (Some([x, y, w, h]), Some([wx, wy, ww, wh])) = (ax_frame(el), ax_frame(window)) else {
            return false;
        };
        x >= wx - 1.0 && y >= wy - 1.0 && x + w <= wx + ww + 1.0 && y + h <= wy + wh + 1.0
    }

    /// Still an enabled, focusable control inside `window` (never a password field) — v0.3.1
    /// `restore` checks. Not "fully on screen": web composers often report frames a little
    /// outside their window.
    pub(crate) fn el_usable(el: &AxEl, window: &AxEl) -> Result<(), String> {
        let p = el.0.as_ptr();
        if ax_string(p, "AXSubrole") == "AXSecureTextField" {
            return Err("password field".into());
        }
        if ax_bool(p, "AXEnabled") == Some(false) {
            return Err("disabled".into());
        }
        if !ax_settable(p, "AXFocused") {
            return Err("focus not settable".into());
        }
        if !el_within(el, window) {
            return Err("not inside the front window".into());
        }
        Ok(())
    }

    /// Ancestor chain of an edit field up to its window — role, subrole and identifier of each
    /// level, never text (v0.3.1 locator idea). Survives placeholder changes ("Ask anything"
    /// becoming something else after a reply) that broke label-based signatures.
    fn composer_chain(el: *mut c_void) -> Vec<String> {
        let mut chain = Vec::new();
        let mut cur = CfRef::retain(el);
        for _ in 0..64 {
            let Some(node) = cur else { break };
            let role = ax_string(node.as_ptr(), "AXRole");
            chain.push(format!(
                "{role}|{}|{}",
                ax_string(node.as_ptr(), "AXSubrole"),
                ax_string(node.as_ptr(), "AXIdentifier")
            ));
            if role == "AXWindow" {
                break;
            }
            cur = ax_copy(node.as_ptr(), "AXParent");
        }
        chain
    }

    fn composer_self_desc(el: *mut c_void) -> String {
        format!(
            "{}|{}|{}",
            ax_string(el, "AXRole"),
            ax_string(el, "AXSubrole"),
            ax_string(el, "AXIdentifier")
        )
    }

    fn composer_structure(el: *mut c_void) -> String {
        let chain = composer_chain(el);
        let self_desc = composer_self_desc(el);
        let ident = ax_string(el, "AXIdentifier");
        remotehub_runtime::chat_focus_engine::build_composer_signature(&chain, &self_desc, &ident)
    }

    const COMPOSER_SIG_PREFIX: &str = remotehub_runtime::chat_focus_engine::COMPOSER_SIG_PREFIX;
    const INPUT_ROLES: &[&str] = &["AXTextArea", "AXTextField", "AXComboBox", "AXSearchField"];

    /// Edit fields of `window` (bounded walk).
    fn edit_fields(window: &AxEl) -> Vec<CfRef> {
        let mut out = Vec::new();
        let mut queue = VecDeque::new();
        queue.push_back((window.0.clone(), 0usize));
        let deadline = Instant::now() + Duration::from_millis(600);
        let mut visited = 0usize;
        while let Some((node, depth)) = queue.pop_front() {
            if visited >= 1500 || Instant::now() >= deadline {
                break;
            }
            visited += 1;
            let role = ax_string(node.as_ptr(), "AXRole");
            if INPUT_ROLES.contains(&role.as_str()) {
                out.push(node);
                continue;
            }
            if matches!(role.as_str(), "AXStaticText" | "AXImage" | "AXScrollBar" | "AXButton") || depth >= 64 {
                continue;
            }
            for child in ax_children(node.as_ptr()) {
                queue.push_back((child, depth + 1));
            }
        }
        out
    }

    pub(crate) fn el_focus(el: &AxEl) -> bool {
        let key = cf_str("AXFocused");
        unsafe { AXUIElementSetAttributeValue(el.0.as_ptr(), key.as_ptr(), kCFBooleanTrue) == 0 }
    }

    /// The one chat composer of `window` recognised by its id or placeholder (v0.3.1
    /// `discover`). Several candidates, or a search cut short, prove nothing: `None`.
    pub(crate) fn discover_composer(window: &AxEl) -> Option<AxEl> {
        if is_modal_window(window.0.as_ptr()) {
            return None;
        }
        let mut queue = VecDeque::new();
        queue.push_back((window.0.clone(), 0usize));
        let mut found: Option<CfRef> = None;
        let deadline = Instant::now() + Duration::from_millis(600);
        let mut visited = 0usize;
        while let Some((node, depth)) = queue.pop_front() {
            if visited >= 900 || Instant::now() >= deadline {
                return None;
            }
            visited += 1;
            let role = ax_string(node.as_ptr(), "AXRole");
            if matches!(role.as_str(), "AXSheet" | "AXDialog" | "AXMenu" | "AXMenuItem") {
                return None;
            }
            if matches!(role.as_str(), "AXTextArea" | "AXTextField") {
                let ident = ax_string(node.as_ptr(), "AXIdentifier");
                let ph = ax_string(node.as_ptr(), "AXPlaceholderValue");
                if matches_chat_metadata(&ident, &ph)
                    && el_usable(&AxEl(node.clone()), window).is_ok()
                    && visible_in(node.as_ptr(), window.0.as_ptr())
                {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(node);
                }
                continue;
            }
            if matches!(role.as_str(), "AXStaticText" | "AXImage" | "AXScrollBar" | "AXMenuBar") || depth >= 64 {
                continue;
            }
            let (children, truncated) = ax_children_checked(node.as_ptr());
            if truncated {
                return None;
            }
            for child in children {
                queue.push_back((child, depth + 1));
            }
        }
        found.map(AxEl)
    }

    /// The learned control in `window`. A composer learned by structure (`struct:`) resolves
    /// through the multi-tier cascade (full chain -> identifier -> local 3-level tail -> self ->
    /// unambiguous visible composer); anything else uses the shared control matcher.
    pub(crate) fn resolve_spec(window: &AxEl, spec: &UiElementSpec) -> Result<AxEl, String> {
        if !spec.signature.starts_with(COMPOSER_SIG_PREFIX) {
            return find_spec_in_window(window.0.clone(), spec).map(AxEl);
        }
        let fields = edit_fields(window);
        let candidates: Vec<remotehub_runtime::chat_focus_engine::ComposerCandidate> = fields
            .iter()
            .map(|f| {
                let p = f.as_ptr();
                let chain = composer_chain(p);
                let self_desc = composer_self_desc(p);
                let ident = ax_string(p, "AXIdentifier");
                let ph = ax_string(p, "AXPlaceholderValue");
                let role = ax_string(p, "AXRole");
                let usable_visible =
                    el_usable(&AxEl(f.clone()), window).is_ok() && visible_in(p, window.0.as_ptr());
                let known_chat = usable_visible && matches_chat_metadata(&ident, &ph);
                remotehub_runtime::chat_focus_engine::composer_candidate_from_chain(
                    &chain,
                    &self_desc,
                    &ident,
                    role,
                    usable_visible,
                    known_chat,
                )
            })
            .collect();
        let idx = remotehub_runtime::chat_focus_engine::select_composer(
            &spec.signature,
            &spec.role,
            &candidates,
        )?;
        Ok(AxEl(fields.into_iter().nth(idx).unwrap()))
    }

    /// One line per edit field: role, id, placeholder length, flags and structure hash prefix.
    pub(crate) fn describe_inputs(window: &AxEl) -> String {
        let fields = edit_fields(window);
        let parts: Vec<String> = fields
            .iter()
            .take(8)
            .map(|f| {
                let p = f.as_ptr();
                let sig = composer_structure(p);
                let short_sig = sig
                    .strip_prefix(COMPOSER_SIG_PREFIX)
                    .and_then(|s| s.get(..8))
                    .unwrap_or(&sig);
                format!(
                    "[{} id={} ph_len={} settable={} enabled={} shown={} sig={}]",
                    ax_string(p, "AXRole"),
                    ax_string(p, "AXIdentifier"),
                    ax_string(p, "AXPlaceholderValue").chars().count(),
                    ax_settable(p, "AXFocused"),
                    ax_bool(p, "AXEnabled") != Some(false),
                    visible_in(p, window.0.as_ptr()),
                    short_sig,
                )
            })
            .collect();
        format!("{}{}", fields.len(), parts.concat())
    }

    /// 「学习输入框」 hover probe: the edit field under the pointer, saved by structure.
    pub fn probe_composer(target_app: Option<&str>) -> Result<Option<PickedUiElement>, String> {
        if !ax_trusted() {
            return Err("请先在系统设置 → 辅助功能中授权 10RemoteHub，再学习输入框。".to_string());
        }
        let target_trimmed = target_app.map(str::trim).filter(|s| !s.is_empty());
        let Some(hit) = hit_under_cursor(target_trimmed)? else {
            return Ok(None);
        };
        let mut cur = Some(hit);
        let mut chosen: Option<(CfRef, String)> = None;
        for _ in 0..16 {
            let Some(node) = cur else { break };
            let role = ax_string(node.as_ptr(), "AXRole");
            if ax_string(node.as_ptr(), "AXSubrole") == "AXSecureTextField" {
                return Err("出于安全保护，不支持学习密码输入框".to_string());
            }
            if INPUT_ROLES.contains(&role.as_str()) && ax_settable(node.as_ptr(), "AXFocused") {
                chosen = Some((node, role));
                break;
            }
            if matches!(role.as_str(), "AXWindow" | "AXApplication") {
                break;
            }
            cur = ax_copy(node.as_ptr(), "AXParent");
        }
        let Some((el, role)) = chosen else {
            return Ok(None);
        };
        let mut pid: i32 = 0;
        let _ = unsafe { AXUIElementGetPid(el.as_ptr(), &mut pid) };
        let (app, app_name) = if pid > 0 { bundle_and_name_for_pid(pid) } else { (String::new(), String::new()) };
        if let Some(wanted) = target_trimmed {
            if !app.is_empty() && !app.eq_ignore_ascii_case(wanted) {
                return Ok(None);
            }
        }
        Ok(Some(PickedUiElement {
            application: app,
            spec: UiElementSpec {
                app_name,
                role,
                label: "聊天输入框".to_string(),
                signature: composer_structure(el.as_ptr()),
            },
        }))
    }

    /// Key presses, clicks and scrolls seen by the session so far (v0.3.1 `input_stamp`).
    pub(crate) fn input_stamp() -> Vec<u64> {
        // kCGEventSourceStateCombinedSessionState; key down, left/right/other mouse down, scroll.
        [10u32, 1, 3, 25, 22]
            .iter()
            .map(|&t| u64::from(unsafe { CGEventSourceCounterForEventType(0, t) }))
            .collect()
    }

    /// Scroll areas of `window` that are on screen, with their frames.
    pub(crate) fn scroll_areas(window: &AxEl) -> Vec<(AxEl, [f64; 4])> {
        let mut out = Vec::new();
        let mut queue = VecDeque::new();
        queue.push_back((window.0.clone(), 0usize));
        let deadline = Instant::now() + Duration::from_millis(500);
        let mut visited = 0usize;
        while let Some((node, depth)) = queue.pop_front() {
            if visited >= 900 || Instant::now() >= deadline {
                break;
            }
            visited += 1;
            let role = ax_string(node.as_ptr(), "AXRole");
            if role == "AXScrollArea" && visible_in(node.as_ptr(), window.0.as_ptr()) {
                if let Some(f) = ax_frame(node.as_ptr()) {
                    out.push((AxEl(node.clone()), f));
                }
            }
            if matches!(role.as_str(), "AXStaticText" | "AXImage" | "AXScrollBar" | "AXButton") || depth >= 48 {
                continue;
            }
            for child in ax_children(node.as_ptr()) {
                queue.push_back((child, depth + 1));
            }
        }
        out
    }

    /// Scroll whatever is under screen point `(x, y)` by `pixels` (positive = towards older
    /// messages). Scroll events go to the view under the pointer, so the pointer visits the point
    /// for the event and comes straight back; keyboard focus is never touched.
    pub(crate) fn scroll_at(x: f64, y: f64, pixels: i32) -> Result<(), String> {
        unsafe {
            let probe = CGEventCreate(ptr::null());
            if probe.is_null() {
                return Err("无法读取当前鼠标坐标".to_string());
            }
            let home = CGEventGetLocation(probe as *const c_void);
            CFRelease(probe);
            let at = CGPoint { x, y };
            // kCGScrollEventUnitPixel = 0
            let ev = CGEventCreateScrollWheelEvent(ptr::null(), 0, 1, pixels);
            if ev.is_null() {
                return Err("无法发送滚动事件".to_string());
            }
            CGWarpMouseCursorPosition(at);
            CGEventSetLocation(ev, at);
            CGEventPost(0, ev);
            CFRelease(ev);
            std::thread::sleep(Duration::from_millis(40));
            CGWarpMouseCursorPosition(home);
        }
        Ok(())
    }

    /// 「学习聊天记录区域」 hover probe: the message area under the pointer — its scroll area if it
    /// has one, else the first sizeable container around the pointer.
    pub fn probe_history_area(target_app: Option<&str>) -> Result<Option<PickedUiElement>, String> {
        if !ax_trusted() {
            return Err("请先在系统设置 → 辅助功能中授权 10RemoteHub，再学习聊天记录区域。".to_string());
        }
        let target_trimmed = target_app.map(str::trim).filter(|s| !s.is_empty());
        let Some(hit) = hit_under_cursor(target_trimmed)? else {
            return Ok(None);
        };
        let mut cur = Some(hit);
        let mut container: Option<(CfRef, String)> = None;
        let mut scroll: Option<(CfRef, String)> = None;
        for _ in 0..24 {
            let Some(node) = cur else { break };
            let role = ax_string(node.as_ptr(), "AXRole");
            if matches!(role.as_str(), "AXWindow" | "AXApplication") {
                break;
            }
            if matches!(role.as_str(), "AXTextArea" | "AXTextField") && ax_settable(node.as_ptr(), "AXFocused") {
                // That is the composer, not the history.
                return Ok(None);
            }
            let tall = ax_frame(node.as_ptr()).is_some_and(|[_, _, w, h]| h >= 150.0 && w >= 150.0);
            if role == "AXScrollArea" && tall {
                scroll = Some((node.clone(), role.clone()));
                break;
            }
            if container.is_none()
                && tall
                && matches!(
                    role.as_str(),
                    "AXGroup" | "AXList" | "AXTable" | "AXOutline" | "AXWebArea" | "AXLayoutArea"
                )
            {
                container = Some((node.clone(), role.clone()));
            }
            cur = ax_copy(node.as_ptr(), "AXParent");
        }
        let Some((el, role)) = scroll.or(container) else {
            return Ok(None);
        };
        let mut pid: i32 = 0;
        let _ = unsafe { AXUIElementGetPid(el.as_ptr(), &mut pid) };
        let (app, app_name) = if pid > 0 { bundle_and_name_for_pid(pid) } else { (String::new(), String::new()) };
        if let Some(wanted) = target_trimmed {
            if !app.is_empty() && !app.eq_ignore_ascii_case(wanted) {
                return Ok(None);
            }
        }
        let full_label = control_label_full(el.as_ptr(), &role);
        Ok(Some(PickedUiElement {
            application: app,
            spec: UiElementSpec {
                app_name,
                role: role.clone(),
                label: "聊天记录区域".to_string(),
                signature: control_signature(el.as_ptr(), &role, &full_label),
            },
        }))
    }
}

pub fn mac_probe_composer(target_app: Option<&str>) -> Result<Option<PickedUiElement>, String> {
    #[cfg(target_os = "macos")]
    {
        native::probe_composer(target_app)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = target_app;
        Err("仅支持 macOS".to_string())
    }
}

pub fn mac_probe_history_area(target_app: Option<&str>) -> Result<Option<PickedUiElement>, String> {
    #[cfg(target_os = "macos")]
    {
        native::probe_history_area(target_app)
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = target_app;
        Err("仅支持 macOS".to_string())
    }
}

/// One-line description of what the caret lookup sees (frontmost app, AX trust, focused
/// element role/subrole) for the local HUD placement log. Never blocks longer than 0.12 s.
pub fn mac_focused_input_debug() -> String {
    #[cfg(target_os = "macos")]
    {
        native::focused_input_debug()
    }
    #[cfg(not(target_os = "macos"))]
    {
        String::new()
    }
}

/// See [`remotehub_runtime::InputAnchor`]; never blocks longer than the 0.12 s AX timeout.
pub fn mac_focused_input_anchor() -> remotehub_runtime::InputAnchor {
    #[cfg(target_os = "macos")]
    {
        native::focused_input_anchor()
    }
    #[cfg(not(target_os = "macos"))]
    {
        remotehub_runtime::InputAnchor::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menu_title_full_preserves_long_distinguishing_suffix() {
        let prefix = "A".repeat(60);
        let t1 = format!("{prefix}-Alpha");
        let t2 = format!("{prefix}-Beta");
        assert_eq!(sanitize_control_label(&t1), sanitize_control_label(&t2));
        assert_ne!(normalize_menu_title_full(&t1), normalize_menu_title_full(&t2));
        assert_eq!(normalize_menu_title_full("  Export\u{200b}  PDF… "), "Export PDF…");
    }
}
