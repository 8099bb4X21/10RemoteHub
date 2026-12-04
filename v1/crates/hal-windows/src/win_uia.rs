//! Native Windows UI Automation (COM `IUIAutomation`) & Win32 `HMENU` adapter:
//! - Chat-input auto-focus (`win_focus_chat_input`)
//! - Live cursor hover control picker (`win_pick_ui_element`)
//! - UI control invoker/focuser (`win_run_ui_element`)
//! - Classic Win32 HMENU & modern UIA MenuBar runner (`win_run_app_menu`)
//!
//! Ported directly from 0.3.2 `win_uia.py` using zero external COM crates.

use remotehub_core::model::{UiElementOp, UiElementSpec};
use remotehub_runtime::{AppMenuEntry, PickedUiElement, RunningAppInfo};

pub const WIN_CHAT_IDS: &[&str] = &[
    "prompt-textarea",
    "chat-input",
    "chat-input-textarea",
    "composer-input",
    "message-input",
];

pub const WIN_CHAT_HINTS: &[&str] = &[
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

pub fn matches_win_chat_metadata(auto_id: &str, name: &str, help: &str) -> bool {
    let id_low = auto_id.trim().to_ascii_lowercase();
    if !id_low.is_empty() && WIN_CHAT_IDS.iter().any(|&c| id_low == c || id_low.contains(c)) {
        return true;
    }
    for s in [name, help] {
        let low = s.trim().to_ascii_lowercase();
        if !low.is_empty() && WIN_CHAT_HINTS.iter().any(|&h| low.contains(h)) {
            return true;
        }
    }
    false
}

/// Strip Win32 `&` mnemonic prefix and shortcut tab suffix (`&Save\tCtrl+S` -> `Save`).
pub fn strip_win32_menu_label(raw: &str) -> String {
    let before_tab = raw.split('\t').next().unwrap_or(raw);
    let mut out = String::with_capacity(before_tab.len());
    let mut chars = before_tab.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '&' {
            if chars.peek() == Some(&'&') {
                chars.next();
                out.push('&');
            }
            continue;
        }
        out.push(c);
    }
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .replace("...", "…")
}

pub fn uia_control_type_to_role(ctrl_type: i32) -> &'static str {
    match ctrl_type {
        50000 | 50005 => "AXButton",
        50002 => "AXCheckBox",
        50003 => "AXComboBox",
        50004 | 50016 => "AXTextField",
        50006 => "AXImage",
        50008 => "AXList",
        50009 => "AXMenu",
        50010 => "AXMenuBar",
        50011 => "AXMenuItem",
        50012 | 50015 | 50027 => "AXValueIndicator",
        50013 => "AXRadioButton",
        50014 => "AXScrollBar",
        50019 => "AXTab",
        50020 => "AXStaticText",
        50023 => "AXOutline",
        50028 | 50036 => "AXTable",
        50030 => "AXTextArea",
        50031 => "AXMenuButton",
        50032 => "AXWindow",
        50033 => "AXScrollArea",
        _ => "AXGroup",
    }
}

/// Canonical full UIA label shared identically by probe and replay (R1-14):
/// uses trimmed `Name`, falling back to `HelpText` only when `Name` is empty, WITHOUT truncating!
pub fn canonical_uia_label(name: &str, help: &str) -> String {
    let clean = |s: &str| {
        s.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
    };
    let n = clean(name);
    if !n.is_empty() {
        return n;
    }
    clean(help)
}

/// Pure offline decision helper verifying offline pnputil + ConfigMgr checks cleanly.
pub fn uia_display_label(full_label: &str, fallback: &str) -> String {
    if full_label.is_empty() {
        fallback.to_string()
    } else {
        full_label.chars().take(60).collect()
    }
}

pub fn win_focus_chat_input() -> Result<bool, String> {
    #[cfg(target_os = "windows")]
    {
        native::focus_chat_input()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Ok(false)
    }
}

pub fn win_pick_ui_element() -> Result<PickedUiElement, String> {
    #[cfg(target_os = "windows")]
    {
        native::pick_ui_element()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Err("仅支持 Windows".to_string())
    }
}

pub fn win_probe_ui_element(
    target_app: Option<&str>,
    op: UiElementOp,
) -> Result<Option<PickedUiElement>, String> {
    #[cfg(target_os = "windows")]
    {
        native::probe_ui_element(target_app, op)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (target_app, op);
        Err("仅支持 Windows".to_string())
    }
}

pub fn win_list_running_apps() -> Vec<RunningAppInfo> {
    #[cfg(target_os = "windows")]
    {
        native::list_running_apps()
    }
    #[cfg(not(target_os = "windows"))]
    {
        Vec::new()
    }
}

pub fn win_list_app_menus(application: &str) -> Result<Vec<AppMenuEntry>, String> {
    #[cfg(target_os = "windows")]
    {
        native::list_app_menus(application)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = application;
        Err("仅支持 Windows".to_string())
    }
}

pub fn win_pick_path_dialog(kind: &str) -> Result<Option<String>, String> {
    #[cfg(target_os = "windows")]
    {
        native::pick_path_dialog(kind)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = kind;
        Err("仅支持 Windows".to_string())
    }
}

pub fn win_run_ui_element(
    application: &str,
    op: UiElementOp,
    spec: &UiElementSpec,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        native::run_ui_element(application, op, spec)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (application, op, spec);
        Err("仅支持 Windows".to_string())
    }
}

pub fn win_run_app_menu(application: &str, path: &[String]) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        native::run_app_menu(application, path)
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (application, path);
        Err("仅支持 Windows".to_string())
    }
}

#[cfg(target_os = "windows")]
pub(crate) mod native {
    use super::*;
    use remotehub_core::model::MAX_MENU_PATH_DEPTH;
    use remotehub_core::protocols::sha256_hex;
    use std::collections::VecDeque;
    use std::ffi::{OsStr, c_void};
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HWND as WinHwnd, POINT as WinPoint, S_FALSE, S_OK};
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, CUIAutomation8, ExpandCollapseState_Expanded, IUIAutomation,
        IUIAutomationElement, IUIAutomationExpandCollapsePattern, IUIAutomationInvokePattern,
        IUIAutomationLegacyIAccessiblePattern, IUIAutomationSelectionItemPattern,
        IUIAutomationTogglePattern, IUIAutomationTreeWalker, IUIAutomationValuePattern,
        UIA_ExpandCollapsePatternId, UIA_InvokePatternId, UIA_LegacyIAccessiblePatternId,
        UIA_SelectionItemPatternId, UIA_TogglePatternId, UIA_ValuePatternId,
    };
    use windows_sys::Win32::Foundation::{BOOL, CloseHandle, HWND, LPARAM, POINT};
    use windows_sys::Win32::System::Threading::{
        OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumChildWindows, EnumWindows, GetClassNameW, GetCursorPos, GetForegroundWindow, GetMenu,
        GetMenuItemCount, GetMenuItemID, GetMenuState, GetMenuStringW, GetSubMenu, GetWindowTextW,
        GetWindowThreadProcessId, HMENU, IsIconic, IsWindowVisible, MF_BYPOSITION, MF_DISABLED,
        MF_GRAYED, MF_SEPARATOR, PostMessageW, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_COMMAND,
    };

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    struct ComScope(bool);
    impl ComScope {
        fn enter() -> Self {
            // Try MTA first; tolerate STA already active (RPC_E_CHANGED_MODE) without unbalanced uninit.
            let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            Self(hr == S_OK || hr == S_FALSE)
        }
    }
    impl Drop for ComScope {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    struct UiaClient {
        uia: IUIAutomation,
        walker: IUIAutomationTreeWalker,
    }

    impl UiaClient {
        fn create() -> Result<Self, String> {
            let uia: IUIAutomation = unsafe {
                CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
                    .or_else(|_| CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER))
            }
            .map_err(|_| "无法初始化 Windows UI Automation 服务".to_string())?;
            let walker = unsafe { uia.ControlViewWalker() }
                .map_err(|_| "无法创建 UI Automation 遍历器".to_string())?;
            Ok(Self { uia, walker })
        }

        fn element_from_hwnd(&self, hwnd: HWND) -> Option<IUIAutomationElement> {
            unsafe { self.uia.ElementFromHandle(WinHwnd(hwnd)) }.ok()
        }

        fn element_from_point(&self, pt: POINT) -> Option<IUIAutomationElement> {
            unsafe { self.uia.ElementFromPoint(WinPoint { x: pt.x, y: pt.y }) }.ok()
        }

        fn focused_element(&self) -> Option<IUIAutomationElement> {
            unsafe { self.uia.GetFocusedElement() }.ok()
        }

        fn parent(&self, el: &IUIAutomationElement) -> Option<IUIAutomationElement> {
            unsafe { self.walker.GetParentElement(el) }.ok()
        }

        fn children_checked(&self, el: &IUIAutomationElement) -> (Vec<IUIAutomationElement>, bool) {
            let mut out = Vec::new();
            let Ok(mut cur) = (unsafe { self.walker.GetFirstChildElement(el) }) else {
                return (out, false);
            };
            let mut truncated = false;
            while out.len() < 128 {
                let next = unsafe { self.walker.GetNextSiblingElement(&cur) }.ok();
                out.push(cur);
                match next {
                    Some(n) => {
                        if out.len() == 128 {
                            truncated = true;
                            break;
                        }
                        cur = n;
                    }
                    None => break,
                }
            }
            (out, truncated)
        }

        fn children(&self, el: &IUIAutomationElement) -> Vec<IUIAutomationElement> {
            self.children_checked(el).0
        }

        fn same_element(&self, a: &IUIAutomationElement, b: &IUIAutomationElement) -> bool {
            unsafe { self.uia.CompareElements(a, b) }
                .map(|b| b.as_bool())
                .unwrap_or(false)
        }
    }

    fn el_ctrl_type(el: &IUIAutomationElement) -> i32 {
        unsafe { el.CurrentControlType() }.map(|c| c.0).unwrap_or(0)
    }

    fn el_pid(el: &IUIAutomationElement) -> u32 {
        unsafe { el.CurrentProcessId() }.unwrap_or(0).max(0) as u32
    }

    fn el_name(el: &IUIAutomationElement) -> String {
        unsafe { el.CurrentName() }.map(|s| s.to_string()).unwrap_or_default()
    }

    fn el_auto_id(el: &IUIAutomationElement) -> String {
        unsafe { el.CurrentAutomationId() }.map(|s| s.to_string()).unwrap_or_default()
    }

    fn el_class(el: &IUIAutomationElement) -> String {
        unsafe { el.CurrentClassName() }.map(|s| s.to_string()).unwrap_or_default()
    }

    fn el_help(el: &IUIAutomationElement) -> String {
        unsafe { el.CurrentHelpText() }.map(|s| s.to_string()).unwrap_or_default()
    }

    fn el_aria_role(el: &IUIAutomationElement) -> String {
        // Typed Microsoft SDK `IUIAutomationElement::CurrentAriaRole` (guaranteed slot 45 BSTR,
        // NEVER hand-indexed slot 41 `CurrentIsRequiredForForm` BOOL!).
        unsafe { el.CurrentAriaRole() }.map(|s| s.to_string()).unwrap_or_default()
    }

    fn el_is_password(el: &IUIAutomationElement) -> bool {
        unsafe { el.CurrentIsPassword() }.map(|b| b.as_bool()).unwrap_or(false)
    }

    fn el_is_enabled(el: &IUIAutomationElement) -> bool {
        unsafe { el.CurrentIsEnabled() }.map(|b| b.as_bool()).unwrap_or(true)
    }

    fn el_is_focusable(el: &IUIAutomationElement) -> bool {
        unsafe { el.CurrentIsKeyboardFocusable() }.map(|b| b.as_bool()).unwrap_or(false)
    }

    fn el_is_offscreen(el: &IUIAutomationElement) -> bool {
        unsafe { el.CurrentIsOffscreen() }.map(|b| b.as_bool()).unwrap_or(false)
    }

    fn el_set_focus(el: &IUIAutomationElement) -> bool {
        unsafe { el.SetFocus() }.is_ok()
    }

    fn el_press(el: &IUIAutomationElement) -> bool {
        if let Ok(inv) = unsafe { el.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId) } {
            if unsafe { inv.Invoke() }.is_ok() {
                return true;
            }
        }
        if let Ok(tog) = unsafe { el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId) } {
            if unsafe { tog.Toggle() }.is_ok() {
                return true;
            }
        }
        if let Ok(sel) = unsafe { el.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(UIA_SelectionItemPatternId) } {
            if unsafe { sel.Select() }.is_ok() {
                return true;
            }
        }
        if let Ok(leg) = unsafe { el.GetCurrentPatternAs::<IUIAutomationLegacyIAccessiblePattern>(UIA_LegacyIAccessiblePatternId) } {
            if unsafe { leg.DoDefaultAction() }.is_ok() {
                return true;
            }
        }
        if let Ok(exp) = unsafe { el.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(UIA_ExpandCollapsePatternId) } {
            let expanded = unsafe { exp.CurrentExpandCollapseState() }
                .map(|st| st == ExpandCollapseState_Expanded)
                .unwrap_or(false);
            let res = if expanded {
                unsafe { exp.Collapse() }
            } else {
                unsafe { exp.Expand() }
            };
            if res.is_ok() {
                return true;
            }
        }
        false
    }

    fn el_is_editable(el: &IUIAutomationElement, ctrl_type: i32) -> bool {
        if el_is_password(el) {
            return false;
        }
        if ctrl_type == 50004 {
            // Edit
            if let Ok(vp) = unsafe { el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) } {
                if unsafe { vp.CurrentIsReadOnly() }.map(|b| b.as_bool()).unwrap_or(false) {
                    return false;
                }
            }
            return true;
        }
        if ctrl_type == 50030 || ctrl_type == 50026 {
            if el_class(el) == "TermControl" {
                return true;
            }
            let aria = el_aria_role(el).trim().to_ascii_lowercase();
            if matches!(aria.as_str(), "textbox" | "searchbox" | "combobox") {
                return true;
            }
            if let Ok(vp) = unsafe { el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) } {
                return unsafe { vp.CurrentIsReadOnly() }.map(|b| !b.as_bool()).unwrap_or(false);
            }
        }
        false
    }

    fn exe_id_for_pid(pid: u32) -> String {
        if pid == 0 {
            return String::new();
        }
        unsafe {
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return String::new();
            }
            let mut buf = vec![0u16; 512];
            let mut sz = buf.len() as u32;
            let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut sz);
            CloseHandle(h);
            if ok == 0 || sz == 0 {
                return String::new();
            }
            let full = String::from_utf16_lossy(&buf[..sz as usize]);
            std::path::Path::new(&full)
                .file_name()
                .map(|n| format!("exe:{}", n.to_string_lossy().to_ascii_lowercase()))
                .unwrap_or_default()
        }
    }

    fn el_canonical_label(el: &IUIAutomationElement) -> String {
        canonical_uia_label(&el_name(el), &el_help(el))
    }

    /// 0-based index among siblings with identical `(role, aid, canonical_full_label)` so duplicate
    /// siblings are uniquely identified and never mis-clicked.
    fn el_sibling_ordinal(
        client: &UiaClient,
        el: &IUIAutomationElement,
        role: &str,
        aid: &str,
        full_label: &str,
    ) -> usize {
        let Some(parent) = client.parent(el) else {
            return 0;
        };
        let mut ordinal = 0usize;
        for sib in client.children(&parent) {
            if client.same_element(&sib, el) {
                return ordinal;
            }
            let s_role = uia_control_type_to_role(el_ctrl_type(&sib));
            if s_role == role && el_auto_id(&sib) == aid && el_canonical_label(&sib) == full_label {
                ordinal += 1;
            }
        }
        ordinal
    }

    fn el_signature(
        client: &UiaClient,
        el: &IUIAutomationElement,
        role: &str,
        full_label: &str,
    ) -> String {
        let mut parts = Vec::new();
        let aid = el_auto_id(el);
        let sib_idx = el_sibling_ordinal(client, el, role, &aid, full_label);
        parts.push(format!("{role}|{aid}|{full_label}#{sib_idx}"));
        let mut cur = client.parent(el);
        for _ in 0..10 {
            let Some(node) = cur else { break };
            let ct = el_ctrl_type(&node);
            let r = uia_control_type_to_role(ct);
            let id = el_auto_id(&node);
            parts.push(format!("{r}|{id}"));
            if ct == 50032 {
                break;
            }
            cur = client.parent(&node);
        }
        sha256_hex(parts.join(">").as_bytes())
    }

    fn el_legacy_signature(
        client: &UiaClient,
        el: &IUIAutomationElement,
        role: &str,
        label: &str,
    ) -> String {
        let mut parts = Vec::new();
        let aid = el_auto_id(el);
        parts.push(format!("{role}|{aid}|{label}"));
        let mut cur = client.parent(el);
        for _ in 0..10 {
            let Some(node) = cur else { break };
            let ct = el_ctrl_type(&node);
            let r = uia_control_type_to_role(ct);
            let id = el_auto_id(&node);
            parts.push(format!("{r}|{id}"));
            if ct == 50032 {
                break;
            }
            cur = client.parent(&node);
        }
        sha256_hex(parts.join(">").as_bytes())
    }

    fn send_wm_getobject(hwnd: HWND) {
        let mut res: usize = 0;
        unsafe {
            let _ = SendMessageTimeoutW(hwnd, 0x003D, 0, -4, SMTO_ABORTIFHUNG, 100, &mut res);
        }
    }

    fn wake_chromium_uia(hwnd: HWND) {
        send_wm_getobject(hwnd);
        // Electron / Chromium apps often host web content in a child Chrome_RenderWidgetHostHWND;
        // sending WM_GETOBJECT directly to it nudges lazy accessibility tree construction.
        unsafe extern "system" fn wake_child(child: HWND, _lparam: LPARAM) -> BOOL {
            let mut buf = [0u16; 64];
            let n = unsafe { GetClassNameW(child, buf.as_mut_ptr(), buf.len() as i32) };
            if n > 0 {
                let class = String::from_utf16_lossy(&buf[..n as usize]);
                if class == "Chrome_RenderWidgetHostHWND" || class.starts_with("Chrome_WidgetWin_") {
                    send_wm_getobject(child);
                }
            }
            1
        }
        unsafe {
            let _ = EnumChildWindows(hwnd, Some(wake_child), 0);
        }
    }

    pub fn focus_chat_input() -> Result<bool, String> {
        let _com = ComScope::enter();
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() || unsafe { IsIconic(hwnd) } != 0 {
            return Ok(false);
        }
        wake_chromium_uia(hwnd);
        let client = UiaClient::create()?;

        // 1. Leave focus untouched if an editable control already has keyboard focus
        if let Some(focused) = client.focused_element() {
            let ct = el_ctrl_type(&focused);
            if el_is_editable(&focused, ct) {
                return Ok(true);
            }
        }

        let Some(win) = client.element_from_hwnd(hwnd) else {
            return Ok(false);
        };
        if el_class(&win) == "#32770" {
            return Ok(false); // skip modal Win32 dialog
        }

        let mut queue = VecDeque::new();
        queue.push_back((win, 0usize));
        let mut matched_chat: Vec<IUIAutomationElement> = Vec::new();
        let mut fallback_edits: Vec<IUIAutomationElement> = Vec::new();
        let deadline = Instant::now() + Duration::from_millis(600);
        let mut visited = 0usize;

        while let Some((node, depth)) = queue.pop_front() {
            if visited >= 1200 || Instant::now() >= deadline {
                break;
            }
            visited += 1;
            let ct = el_ctrl_type(&node);
            if matches!(ct, 50009 | 50010 | 50011 | 50014) {
                continue;
            }
            if el_is_editable(&node, ct)
                && el_is_enabled(&node)
                && el_is_focusable(&node)
                && !el_is_offscreen(&node)
            {
                let aid = el_auto_id(&node);
                let name = el_name(&node);
                let help = el_help(&node);
                if matches_win_chat_metadata(&aid, &name, &help) {
                    matched_chat.push(node);
                } else if fallback_edits.len() < 3 {
                    fallback_edits.push(node);
                }
                continue;
            }
            if depth >= 40 {
                continue;
            }
            for child in client.children(&node) {
                queue.push_back((child, depth + 1));
            }
        }

        let target = if matched_chat.len() == 1 {
            matched_chat.pop()
        } else if matched_chat.is_empty() && fallback_edits.len() == 1 {
            fallback_edits.pop()
        } else {
            None
        };
        Ok(target.is_some_and(|el| el_set_focus(&el)))
    }

    pub fn list_running_apps() -> Vec<RunningAppInfo> {
        let mut by_exe: std::collections::BTreeMap<String, RunningAppInfo> =
            std::collections::BTreeMap::new();
        let self_pid = std::process::id();
        unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            if unsafe { IsWindowVisible(hwnd) } == 0 {
                return 1;
            }
            let mut title_buf = [0u16; 256];
            let len = unsafe { GetWindowTextW(hwnd, title_buf.as_mut_ptr(), 256) };
            if len <= 0 {
                return 1;
            }
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            if pid == 0 {
                return 1;
            }
            let exe_id = exe_id_for_pid(pid);
            if exe_id.is_empty() || exe_id.eq_ignore_ascii_case("exe:10remotehub.exe") {
                return 1;
            }
            let raw_name = exe_id
                .strip_prefix("exe:")
                .unwrap_or(&exe_id)
                .trim_end_matches(".exe")
                .to_string();
            let title = String::from_utf16_lossy(&title_buf[..len as usize]);
            let display = if !raw_name.is_empty() { raw_name } else { title };
            let state = unsafe {
                &mut *(lparam as *mut (u32, std::collections::BTreeMap<String, RunningAppInfo>))
            };
            if pid == state.0 {
                return 1;
            }
            state.1.entry(exe_id.clone()).or_insert(RunningAppInfo {
                app_id: exe_id,
                name: display,
                pid,
            });
            1
        }
        let mut state = (self_pid, by_exe);
        unsafe {
            let _ = EnumWindows(Some(enum_cb), (&mut state as *mut _) as LPARAM);
        }
        by_exe = state.1;
        let mut out: Vec<RunningAppInfo> = by_exe.into_values().collect();
        out.sort_by_key(|a| a.name.to_lowercase());
        out
    }

    fn hwnd_for_exe_id(target_exe: &str) -> Option<HWND> {
        let wanted = target_exe.trim().to_ascii_lowercase();
        if wanted.is_empty() {
            let fg = unsafe { GetForegroundWindow() };
            return (!fg.is_null()).then_some(fg);
        }
        let mut found: (String, HWND) = (wanted, ptr::null_mut());
        unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
            if unsafe { IsWindowVisible(hwnd) } == 0 {
                return 1;
            }
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            let state = unsafe { &mut *(lparam as *mut (String, HWND)) };
            if pid > 0 && exe_id_for_pid(pid).eq_ignore_ascii_case(&state.0) {
                state.1 = hwnd;
                return 0;
            }
            1
        }
        unsafe {
            let _ = EnumWindows(Some(cb), (&mut found as *mut _) as LPARAM);
        }
        (!found.1.is_null()).then_some(found.1)
    }

    fn collect_win32_menus(
        hmenu: HMENU,
        prefix: &mut Vec<String>,
        out: &mut Vec<AppMenuEntry>,
        depth: usize,
    ) {
        if depth >= MAX_MENU_PATH_DEPTH || out.len() >= 450 || hmenu.is_null() {
            return;
        }
        let count = unsafe { GetMenuItemCount(hmenu) };
        if count <= 0 {
            return;
        }
        for idx in 0..(count as u32) {
            if out.len() >= 450 {
                break;
            }
            let state = unsafe { GetMenuState(hmenu, idx, MF_BYPOSITION) };
            if state == u32::MAX || (state & (MF_SEPARATOR | MF_GRAYED | MF_DISABLED)) != 0 {
                continue;
            }
            let mut buf = [0u16; 256];
            let chars = unsafe { GetMenuStringW(hmenu, idx, buf.as_mut_ptr(), 256, MF_BYPOSITION) };
            if chars <= 0 {
                continue;
            }
            let raw = String::from_utf16_lossy(&buf[..chars as usize]);
            let shortcut = raw.split('\t').nth(1).unwrap_or("").trim().to_string();
            let title = strip_win32_menu_label(&raw);
            if title.is_empty() {
                continue;
            }
            let sub = unsafe { GetSubMenu(hmenu, idx as i32) };
            prefix.push(title);
            if !sub.is_null() {
                collect_win32_menus(sub, prefix, out, depth + 1);
            } else if prefix.len() >= 2 {
                out.push(AppMenuEntry {
                    display: prefix.join(" → "),
                    path: prefix.clone(),
                    shortcut,
                });
            }
            prefix.pop();
        }
    }

    fn uia_menu_children(client: &UiaClient, container: &IUIAutomationElement) -> Vec<IUIAutomationElement> {
        let mut items = Vec::new();
        for c in client.children(container) {
            let ct = el_ctrl_type(&c);
            if ct == 50009 {
                // Unwrap intermediate UIA Menu container to reach nested MenuItems
                for sub in client.children(&c) {
                    items.push(sub);
                }
            } else {
                items.push(c);
            }
        }
        items
    }

    fn collect_uia_menus(
        client: &UiaClient,
        container: &IUIAutomationElement,
        prefix: &mut Vec<String>,
        out: &mut Vec<AppMenuEntry>,
        depth: usize,
        deadline: Instant,
    ) {
        if depth >= MAX_MENU_PATH_DEPTH || out.len() >= 450 || Instant::now() >= deadline {
            return;
        }
        for item in uia_menu_children(client, container) {
            if out.len() >= 450 || Instant::now() >= deadline {
                break;
            }
            if !el_is_enabled(&item) {
                continue;
            }
            let ct = el_ctrl_type(&item);
            if !matches!(ct, 50011 | 50031 | 50000) && depth > 0 {
                continue;
            }
            let title = strip_win32_menu_label(&el_name(&item));
            if title.is_empty() {
                continue;
            }
            let mut sub_children = uia_menu_children(client, &item);
            let mut expanded_here = None;
            if sub_children.is_empty() && depth + 1 < MAX_MENU_PATH_DEPTH {
                if let Ok(exp) = unsafe {
                    item.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                        UIA_ExpandCollapsePatternId,
                    )
                } {
                    let already = unsafe { exp.CurrentExpandCollapseState() }
                        .map(|s| s == ExpandCollapseState_Expanded)
                        .unwrap_or(false);
                    if !already && unsafe { exp.Expand() }.is_ok() {
                        std::thread::sleep(Duration::from_millis(25));
                        sub_children = uia_menu_children(client, &item);
                        expanded_here = Some(exp);
                    }
                }
            }
            prefix.push(title);
            if !sub_children.is_empty() {
                collect_uia_menus(client, &item, prefix, out, depth + 1, deadline);
            } else if prefix.len() >= 2 {
                out.push(AppMenuEntry {
                    display: prefix.join(" → "),
                    path: prefix.clone(),
                    shortcut: String::new(),
                });
            }
            prefix.pop();
            if let Some(exp) = expanded_here {
                let _ = unsafe { exp.Collapse() };
            }
        }
    }

    pub fn list_app_menus(application: &str) -> Result<Vec<AppMenuEntry>, String> {
        let Some(hwnd) = hwnd_for_exe_id(application) else {
            return Err("未找到正在运行的目标应用窗口，请先打开该应用再点刷新。".to_string());
        };
        let mut out = Vec::new();
        let hmenu = unsafe { GetMenu(hwnd) };
        if !hmenu.is_null() {
            let mut prefix = Vec::new();
            collect_win32_menus(hmenu, &mut prefix, &mut out, 0);
        }
        if !out.is_empty() {
            return Ok(out);
        }
        let _com = ComScope::enter();
        let client = UiaClient::create()?;
        let Some(win) = client.element_from_hwnd(hwnd) else {
            return Err(
                "无法读取目标应用窗口菜单栏（若为管理员窗口，请以管理员身份运行 10RemoteHub）。"
                    .to_string(),
            );
        };
        let mut queue = VecDeque::new();
        queue.push_back((win, 0usize));
        let mut menubar = None;
        let mut visited = 0usize;
        while let Some((node, depth)) = queue.pop_front() {
            if visited >= 180 {
                break;
            }
            visited += 1;
            if el_ctrl_type(&node) == 50010 && el_auto_id(&node) != "SystemMenuBar" {
                menubar = Some(node);
                break;
            }
            if depth < 3 {
                for c in client.children(&node) {
                    queue.push_back((c, depth + 1));
                }
            }
        }
        if let Some(mb) = menubar {
            let mut prefix = Vec::new();
            let deadline = Instant::now() + Duration::from_millis(1800);
            collect_uia_menus(&client, &mb, &mut prefix, &mut out, 0, deadline);
        }
        Ok(out)
    }

    pub fn probe_ui_element(
        target_app: Option<&str>,
        op: UiElementOp,
    ) -> Result<Option<PickedUiElement>, String> {
        let _com = ComScope::enter();
        let mut pt = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut pt) } == 0 {
            return Err("无法读取当前鼠标坐标".to_string());
        }
        let client = UiaClient::create()?;
        let Some(hit) = client.element_from_point(pt) else {
            return Ok(None);
        };
        let self_pid = std::process::id();
        let mut cur = Some(hit);
        let mut chosen: Option<(IUIAutomationElement, &'static str)> = None;
        for _ in 0..12 {
            let Some(node) = cur else { break };
            if el_is_password(&node) {
                return Err("出于安全保护，不支持拾取密码输入框".to_string());
            }
            let ct = el_ctrl_type(&node);
            let role = uia_control_type_to_role(ct);
            let matched = match op {
                UiElementOp::Focus => {
                    el_is_editable(&node, ct)
                        || matches!(role, "AXTextArea" | "AXTextField" | "AXComboBox" | "AXList")
                }
                UiElementOp::Press => {
                    matches!(
                        role,
                        "AXButton"
                            | "AXCheckBox"
                            | "AXRadioButton"
                            | "AXPopUpButton"
                            | "AXTab"
                            | "AXMenuButton"
                            | "AXMenuItem"
                    ) || unsafe {
                        node.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    }
                    .is_ok()
                        || unsafe {
                            node.GetCurrentPatternAs::<IUIAutomationTogglePattern>(
                                UIA_TogglePatternId,
                            )
                        }
                        .is_ok()
                        || unsafe {
                            node.GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                                UIA_SelectionItemPatternId,
                            )
                        }
                        .is_ok()
                }
            };
            if matched {
                chosen = Some((node, role));
                break;
            }
            if ct == 50032 {
                break;
            }
            cur = client.parent(&node);
        }
        let Some((el, role)) = chosen else {
            return Ok(None);
        };
        let pid = el_pid(&el);
        if pid == self_pid {
            return Ok(None);
        }
        let app = exe_id_for_pid(pid);
        if let Some(wanted) = target_app.map(str::trim).filter(|s| !s.is_empty()) {
            if !app.is_empty() && !app.eq_ignore_ascii_case(wanted) {
                return Ok(None);
            }
        }
        let app_name = app
            .strip_prefix("exe:")
            .unwrap_or(&app)
            .trim_end_matches(".exe")
            .to_string();
        let full_label = el_canonical_label(&el);
        let fallback = if op == UiElementOp::Focus {
            "输入框 / 区域"
        } else {
            "界面按钮"
        };
        let label = uia_display_label(&full_label, fallback);
        let signature = el_signature(&client, &el, role, &full_label);
        Ok(Some(PickedUiElement {
            application: app,
            spec: UiElementSpec {
                app_name,
                role: role.to_string(),
                label,
                signature,
            },
        }))
    }

    pub fn pick_path_dialog(kind: &str) -> Result<Option<String>, String> {
        #[repr(C)]
        struct OpenFileNameW {
            l_struct_size: u32,
            hwnd_owner: HWND,
            h_instance: *mut c_void,
            lpstr_filter: *const u16,
            lpstr_custom_filter: *mut u16,
            n_max_cust_filter: u32,
            n_filter_index: u32,
            lpstr_file: *mut u16,
            n_max_file: u32,
            lpstr_file_title: *mut u16,
            n_max_file_title: u32,
            lpstr_initial_dir: *const u16,
            lpstr_title: *const u16,
            flags: u32,
            n_file_offset: u16,
            n_file_extension: u16,
            lpstr_def_ext: *const u16,
            l_cust_data: isize,
            lpfn_hook: *const c_void,
            lp_template_name: *const u16,
            pv_reserved: *mut c_void,
            dw_reserved: u32,
            flags_ex: u32,
        }
        #[link(name = "comdlg32")]
        unsafe extern "system" {
            fn GetOpenFileNameW(lpofn: *mut OpenFileNameW) -> i32;
        }
        let filter: Vec<u16> = if kind == "app" {
            "应用程序 (*.exe;*.lnk)\0*.exe;*.lnk\0所有文件 (*.*)\0*.*\0\0"
                .encode_utf16()
                .collect()
        } else {
            "所有文件 (*.*)\0*.*\0\0".encode_utf16().collect()
        };
        let title = to_wide(if kind == "app" {
            "选择应用程序"
        } else {
            "选择要打开的文件"
        });
        let mut file_buf = vec![0u16; 1024];
        let mut ofn = OpenFileNameW {
            l_struct_size: std::mem::size_of::<OpenFileNameW>() as u32,
            hwnd_owner: ptr::null_mut(),
            h_instance: ptr::null_mut(),
            lpstr_filter: filter.as_ptr(),
            lpstr_custom_filter: ptr::null_mut(),
            n_max_cust_filter: 0,
            n_filter_index: 1,
            lpstr_file: file_buf.as_mut_ptr(),
            n_max_file: file_buf.len() as u32,
            lpstr_file_title: ptr::null_mut(),
            n_max_file_title: 0,
            lpstr_initial_dir: ptr::null(),
            lpstr_title: title.as_ptr(),
            // OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR
            // + OFN_NODEREFERENCELINKS (0x0010_0000) for app picker so `.lnk` shortcuts are returned cleanly.
            flags: 0x0000_1000
                | 0x0000_0800
                | 0x0000_0008
                | if kind == "app" { 0x0010_0000 } else { 0 },
            n_file_offset: 0,
            n_file_extension: 0,
            lpstr_def_ext: ptr::null(),
            l_cust_data: 0,
            lpfn_hook: ptr::null(),
            lp_template_name: ptr::null(),
            pv_reserved: ptr::null_mut(),
            dw_reserved: 0,
            flags_ex: 0,
        };
        let ok = unsafe { GetOpenFileNameW(&mut ofn) };
        if ok == 0 {
            return Ok(None);
        }
        let len = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
        let path = String::from_utf16_lossy(&file_buf[..len]).trim().to_string();
        if path.is_empty() {
            Ok(None)
        } else {
            Ok(Some(path))
        }
    }

    pub fn pick_ui_element() -> Result<PickedUiElement, String> {
        probe_ui_element(None, UiElementOp::Press)?.ok_or_else(|| {
            "当前鼠标位置没有可拾取的控件，请把鼠标移到目标按钮上再试".to_string()
        })
    }

    /// The one control of `win` matching a picked `spec` (signature first, then label), or why not.
    fn find_spec_in_window(
        client: &UiaClient,
        win: IUIAutomationElement,
        spec: &UiElementSpec,
    ) -> Result<IUIAutomationElement, String> {
        let mut queue = VecDeque::new();
        queue.push_back((win, 0usize));
        let mut exact_matches: Vec<IUIAutomationElement> = Vec::new();
        let mut legacy_matches: Vec<IUIAutomationElement> = Vec::new();
        let mut fallback_matches: Vec<IUIAutomationElement> = Vec::new();
        let deadline = Instant::now() + Duration::from_millis(800);
        let mut visited = 0usize;
        let mut search_truncated = false;

        while let Some((node, depth)) = queue.pop_front() {
            if visited >= 1400 || Instant::now() >= deadline {
                search_truncated = true;
                break;
            }
            visited += 1;
            let ct = el_ctrl_type(&node);
            let role = uia_control_type_to_role(ct);
            let full_lbl = el_canonical_label(&node);
            let disp_lbl = uia_display_label(&full_lbl, "");
            let role_ok = spec.role.is_empty() || role == spec.role;
            let lbl_ok = !spec.label.is_empty() && (disp_lbl == spec.label || full_lbl == spec.label);

            if !spec.signature.is_empty() && role_ok {
                if el_signature(&client, &node, role, &full_lbl) == spec.signature {
                    exact_matches.push(node.clone());
                } else if el_legacy_signature(&client, &node, role, &disp_lbl) == spec.signature {
                    legacy_matches.push(node.clone());
                }
            } else if role_ok && lbl_ok && fallback_matches.len() < 2 {
                fallback_matches.push(node.clone());
            }
            if depth >= 40 {
                search_truncated = true;
                continue;
            }
            let (children, truncated) = client.children_checked(&node);
            if truncated {
                search_truncated = true;
            }
            for child in children {
                queue.push_back((child, depth + 1));
            }
        }

        if exact_matches.len() == 1 {
            Ok(exact_matches.pop().unwrap())
        } else if exact_matches.len() > 1 {
            Err(format!(
                "当前窗口存在多个完全相同的控件「{}」，为避免误点已中止，请重新拾取",
                spec.label
            ))
        } else if legacy_matches.len() == 1 && !search_truncated {
            Ok(legacy_matches.pop().unwrap())
        } else if legacy_matches.len() == 1 && search_truncated {
            Err(format!(
                "当前窗口控件数量较多且未完整遍历，无法确认旧版控件「{}」是否唯一，请重新拾取以记录精确位置",
                spec.label
            ))
        } else if legacy_matches.len() > 1 {
            Err(format!(
                "当前窗口存在多个同名控件「{}」，为避免误点已中止，请重新拾取以记录精确位置",
                spec.label
            ))
        } else if fallback_matches.len() == 1 && !search_truncated {
            Ok(fallback_matches.pop().unwrap())
        } else if !fallback_matches.is_empty() {
            Err(format!(
                "当前窗口存在多个同名控件或未完整遍历「{}」，为避免误点已中止，请重新拾取",
                spec.label
            ))
        } else {
            Err(format!("当前窗口中未找到控件「{}」", spec.label))
        }
    }

    pub fn run_ui_element(
        application: &str,
        op: UiElementOp,
        spec: &UiElementSpec,
    ) -> Result<(), String> {
        let _com = ComScope::enter();
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() {
            return Err("当前没有可用的前台窗口".to_string());
        }
        if !application.trim().is_empty() {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            let cur_app = exe_id_for_pid(pid);
            if !cur_app.eq_ignore_ascii_case(application.trim()) {
                return Err("请先切回目标应用窗口后再触发该控件动作".to_string());
            }
        }
        wake_chromium_uia(hwnd);
        let client = UiaClient::create()?;
        let Some(win) = client.element_from_hwnd(hwnd) else {
            return Err(
                "无法读取前台窗口控件树（若目标为管理员窗口，请以管理员身份运行本程序）"
                    .to_string(),
            );
        };

        let target = find_spec_in_window(&client, win, spec)?;

        let ok = match op {
            UiElementOp::Press => el_press(&target),
            UiElementOp::Focus => el_set_focus(&target),
        };
        if !ok {
            return Err(format!(
                "无法执行控件「{}」（可能已禁用或被权限隔离）",
                spec.label
            ));
        }
        Ok(())
    }

    fn walk_win32_menu(hmenu: HMENU, path: &[String]) -> Option<u32> {
        if path.is_empty() || hmenu.is_null() {
            return None;
        }
        let target = strip_win32_menu_label(&path[0]).to_ascii_lowercase();
        let count = unsafe { GetMenuItemCount(hmenu) };
        if count <= 0 {
            return None;
        }
        for idx in 0..(count as u32) {
            let state = unsafe { GetMenuState(hmenu, idx, MF_BYPOSITION) };
            if state == u32::MAX || (state & MF_SEPARATOR) != 0 {
                continue;
            }
            let mut buf = [0u16; 256];
            let chars = unsafe { GetMenuStringW(hmenu, idx, buf.as_mut_ptr(), 256, MF_BYPOSITION) };
            if chars <= 0 {
                continue;
            }
            let title = strip_win32_menu_label(&String::from_utf16_lossy(&buf[..chars as usize]))
                .to_ascii_lowercase();
            if title != target {
                continue;
            }
            if (state & (MF_GRAYED | MF_DISABLED)) != 0 {
                return None;
            }
            if path.len() == 1 {
                let cmd_id = unsafe { GetMenuItemID(hmenu, idx as i32) };
                return (cmd_id != 0 && cmd_id != u32::MAX).then_some(cmd_id);
            }
            let sub = unsafe { GetSubMenu(hmenu, idx as i32) };
            if !sub.is_null() {
                return walk_win32_menu(sub, &path[1..]);
            }
        }
        None
    }

    pub fn run_app_menu(application: &str, path: &[String]) -> Result<(), String> {
        if path.is_empty() {
            return Err("菜单路径不能为空".to_string());
        }
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() {
            return Err("当前没有可用的前台窗口".to_string());
        }
        if !application.trim().is_empty() {
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            let cur_app = exe_id_for_pid(pid);
            if !cur_app.eq_ignore_ascii_case(application.trim()) {
                return Err("请先切回目标应用窗口后再调用菜单命令".to_string());
            }
        }

        // 1. Classic Win32 HMENU (instant zero-flicker WM_COMMAND)
        let hmenu = unsafe { GetMenu(hwnd) };
        if !hmenu.is_null() {
            if let Some(cmd_id) = walk_win32_menu(hmenu, path) {
                let ok = unsafe { PostMessageW(hwnd, WM_COMMAND, cmd_id as usize, 0) } != 0;
                if ok {
                    return Ok(());
                }
            }
        }

        // 2. Modern UIA MenuBar fallback (WPF / WinUI 3 / Qt / Electron) supporting arbitrary depth
        let _com = ComScope::enter();
        let client = UiaClient::create()?;
        let Some(win) = client.element_from_hwnd(hwnd) else {
            return Err("无法读取目标窗口菜单栏".to_string());
        };
        let mut queue = VecDeque::new();
        queue.push_back((win, 0usize));
        let mut menubar = None;
        let mut visited = 0usize;
        while let Some((node, depth)) = queue.pop_front() {
            if visited >= 180 {
                break;
            }
            visited += 1;
            if el_ctrl_type(&node) == 50010 && el_auto_id(&node) != "SystemMenuBar" {
                menubar = Some(node);
                break;
            }
            if depth < 3 {
                for c in client.children(&node) {
                    queue.push_back((c, depth + 1));
                }
            }
        }
        let Some(mut cur_container) = menubar else {
            return Err(format!("当前窗口未找到菜单「{}」", path.join(" / ")));
        };

        for (step_idx, step_name) in path.iter().enumerate() {
            let wanted = strip_win32_menu_label(step_name).to_ascii_lowercase();
            let mut found = None;
            for child in uia_menu_children(&client, &cur_container) {
                let t = strip_win32_menu_label(&el_name(&child)).to_ascii_lowercase();
                if t == wanted {
                    found = Some(child);
                    break;
                }
            }
            let Some(item) = found else {
                return Err(format!("未找到菜单项「{step_name}」"));
            };
            if step_idx + 1 == path.len() {
                if el_press(&item) {
                    return Ok(());
                }
                return Err(format!("无法触发菜单项「{step_name}」"));
            }
            if let Ok(exp) = unsafe {
                item.GetCurrentPatternAs::<IUIAutomationExpandCollapsePattern>(
                    UIA_ExpandCollapsePatternId,
                )
            } {
                let _ = unsafe { exp.Expand() };
                std::thread::sleep(Duration::from_millis(35));
            }
            cur_container = item;
        }
        Err("菜单命令未能执行".to_string())
    }

    /// UI Automation side of chat focus (`win_chat_focus.rs`): the [`FocusBackend`] of the shared
    /// `chat_focus_engine`, the 「学习输入框」 / 「学习聊天记录区域」 probes and history scrolling.
    /// Every call runs on the chat-focus worker thread (MTA). Logs carry structure, never text.
    pub(crate) mod chat {
        use super::*;
        use remotehub_runtime::chat_focus_engine::{
            COMPOSER_SIG_PREFIX, ComposerCandidate, FocusBackend, build_composer_signature,
            composer_candidate_from_chain, select_composer,
        };
        use std::collections::HashMap;
        use windows::Win32::System::Ole::{
            SafeArrayDestroy, SafeArrayGetElement, SafeArrayGetLBound, SafeArrayGetUBound,
        };
        use windows::Win32::UI::Accessibility::{
            IUIAutomationScrollPattern, ScrollAmount_LargeDecrement, ScrollAmount_LargeIncrement,
            ScrollAmount_NoAmount, UIA_ScrollPatternId,
        };
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, IsWindowEnabled, LASTINPUTINFO};

        const WM_MOUSEWHEEL: u32 = 0x020A;

        /// A UIA element compared by its runtime id (COM pointers differ per fetch).
        #[derive(Clone)]
        pub(crate) struct UiaEl {
            pub(crate) el: IUIAutomationElement,
            rid: Vec<i32>,
        }

        impl PartialEq for UiaEl {
            fn eq(&self, other: &Self) -> bool {
                !self.rid.is_empty() && self.rid == other.rid
            }
        }

        fn runtime_id(el: &IUIAutomationElement) -> Vec<i32> {
            let mut out = Vec::new();
            unsafe {
                let Ok(sa) = el.GetRuntimeId() else { return out };
                if sa.is_null() {
                    return out;
                }
                let lb = SafeArrayGetLBound(sa, 1).unwrap_or(0);
                let ub = SafeArrayGetUBound(sa, 1).unwrap_or(-1);
                for i in lb..=ub {
                    let mut v = 0i32;
                    if SafeArrayGetElement(sa, &i, (&mut v as *mut i32).cast()).is_ok() {
                        out.push(v);
                    }
                }
                let _ = SafeArrayDestroy(sa);
            }
            out
        }

        fn wrap(el: IUIAutomationElement) -> UiaEl {
            let rid = runtime_id(&el);
            UiaEl { el, rid }
        }

        fn foreground() -> Option<(HWND, String)> {
            let hwnd = unsafe { GetForegroundWindow() };
            if hwnd.is_null() || unsafe { IsIconic(hwnd) } != 0 {
                return None;
            }
            let mut pid = 0u32;
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
            let app = exe_id_for_pid(pid);
            (!app.is_empty()).then_some((hwnd, app))
        }

        fn rect(el: &IUIAutomationElement) -> Option<[f64; 4]> {
            let r = unsafe { el.CurrentBoundingRectangle() }.ok()?;
            let (w, h) = (f64::from(r.right - r.left), f64::from(r.bottom - r.top));
            (w > 0.0 && h > 0.0).then_some([f64::from(r.left), f64::from(r.top), w, h])
        }

        fn is_dialog(el: &IUIAutomationElement) -> bool {
            el_class(el) == "#32770"
        }

        /// Role in the engine's (macOS) vocabulary. Only real edit targets count as edit
        /// fields: a focused web document is not one.
        fn engine_role(el: &IUIAutomationElement) -> String {
            let ct = el_ctrl_type(el);
            if el_is_editable(el, ct) {
                return if ct == 50004 { "AXTextField" } else { "AXTextArea" }.to_string();
            }
            match ct {
                50030 => "AXWebArea".to_string(),
                50032 if is_dialog(el) => "AXDialog".to_string(),
                _ => uia_control_type_to_role(ct).to_string(),
            }
        }

        fn is_edit_field(el: &IUIAutomationElement) -> bool {
            el_is_editable(el, el_ctrl_type(el)) || el_is_password(el)
        }

        /// Ancestor chain of an edit field up to its window: roles, classes and automation ids,
        /// never text (placeholders change with the conversation).
        fn composer_chain(client: &UiaClient, el: &IUIAutomationElement) -> Vec<String> {
            let mut chain = Vec::new();
            let mut cur = Some(el.clone());
            for _ in 0..64 {
                let Some(node) = cur else { break };
                let ct = el_ctrl_type(&node);
                chain.push(format!("{}|{}|{}", uia_control_type_to_role(ct), el_class(&node), el_auto_id(&node)));
                if ct == 50032 {
                    break;
                }
                cur = client.parent(&node);
            }
            chain
        }

        fn composer_self_desc(el: &IUIAutomationElement) -> String {
            let ct = el_ctrl_type(el);
            format!(
                "{}|{}|{}|{}",
                uia_control_type_to_role(ct),
                el_class(el),
                el_auto_id(el),
                el_aria_role(el).trim().to_ascii_lowercase()
            )
        }

        /// Multi-tier structural + semantic signature for 「学习输入框」 (`struct:<full16>:<near16>:<self16>[:id=<id16>]`).
        fn composer_structure(client: &UiaClient, el: &IUIAutomationElement) -> String {
            let chain = composer_chain(client, el);
            let self_desc = composer_self_desc(el);
            let auto_id = el_auto_id(el);
            build_composer_signature(&chain, &self_desc, &auto_id)
        }

        fn composer_candidate(client: &UiaClient, el: &IUIAutomationElement) -> ComposerCandidate {
            let chain = composer_chain(client, el);
            let self_desc = composer_self_desc(el);
            let auto_id = el_auto_id(el);
            let role = engine_role(el);
            let usable_visible = !el_is_password(el)
                && el_is_editable(el, el_ctrl_type(el))
                && el_is_enabled(el)
                && el_is_focusable(el)
                && shown(el);
            let known_chat =
                usable_visible && matches_win_chat_metadata(&auto_id, &el_name(el), &el_help(el));
            composer_candidate_from_chain(&chain, &self_desc, &auto_id, role, usable_visible, known_chat)
        }

        /// Edit fields of `window` (bounded BFS skipping leaf UIA types that cannot host inputs).
        fn edit_fields(client: &UiaClient, window: &IUIAutomationElement) -> Vec<IUIAutomationElement> {
            let mut out = Vec::new();
            let mut queue = VecDeque::new();
            queue.push_back((window.clone(), 0usize));
            let deadline = Instant::now() + Duration::from_millis(500);
            let mut visited = 0usize;
            while let Some((node, depth)) = queue.pop_front() {
                if visited >= 2500 || Instant::now() >= deadline {
                    break;
                }
                visited += 1;
                let ct = el_ctrl_type(&node);
                // Skip leaf / chrome types (Button, CheckBox, Hyperlink, Image, Menu*, Radio,
                // ScrollBar, Text, Thumb, Separator) so large Electron message lists don't blow
                // the BFS budget before reaching the composer.
                if matches!(
                    ct,
                    50000 | 50002 | 50005 | 50006 | 50009 | 50010 | 50011 | 50013 | 50014 | 50020 | 50027 | 50038
                ) {
                    continue;
                }
                if is_edit_field(&node) {
                    out.push(node);
                    continue;
                }
                if depth >= 64 {
                    continue;
                }
                for child in client.children(&node) {
                    queue.push_back((child, depth + 1));
                }
            }
            out
        }

        fn shown(el: &IUIAutomationElement) -> bool {
            !el_is_offscreen(el) && rect(el).is_some()
        }

        /// [`FocusBackend`] over Windows UI Automation (v0.3.1 `WinUIAFocusBackend`).
        pub(crate) struct UiaBackend {
            client: UiaClient,
            /// Pids asked to expose their Chromium accessibility tree: `(last_wake, saw_inputs)`.
            prepared: HashMap<u32, (Instant, bool)>,
            /// Recent `edit_fields` scan cached so `describe_inputs` never walks the UIA tree twice.
            last_scan: Option<(Vec<i32>, Instant, Vec<IUIAutomationElement>)>,
        }

        impl UiaBackend {
            pub(crate) fn create() -> Result<Self, String> {
                Ok(Self {
                    client: UiaClient::create()?,
                    prepared: HashMap::new(),
                    last_scan: None,
                })
            }

            fn window_hwnd(&self, app: &str) -> Option<HWND> {
                foreground().filter(|(_, a)| a.eq_ignore_ascii_case(app)).map(|(h, _)| h)
            }

            fn scan_edit_fields(&mut self, window: &UiaEl) -> Vec<IUIAutomationElement> {
                let fields = edit_fields(&self.client, &window.el);
                if !fields.is_empty() {
                    let pid = el_pid(&window.el);
                    if let Some(entry) = self.prepared.get_mut(&pid) {
                        entry.1 = true;
                    }
                }
                self.last_scan = Some((window.rid.clone(), Instant::now(), fields.clone()));
                fields
            }
        }

        impl FocusBackend for UiaBackend {
            type El = UiaEl;

            fn frontmost(&mut self) -> Option<String> {
                foreground().map(|(_, a)| a)
            }

            fn prepare(&mut self, app: &str) {
                if let Some(hwnd) = self.window_hwnd(app) {
                    let mut pid = 0u32;
                    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
                    let now = Instant::now();
                    let need_wake = match self.prepared.get(&pid) {
                        None => true,
                        Some((last, saw_inputs)) => {
                            !*saw_inputs && now.saturating_duration_since(*last) >= Duration::from_millis(1200)
                        }
                    };
                    if need_wake {
                        self.prepared.insert(pid, (now, false));
                        wake_chromium_uia(hwnd);
                    }
                }
            }

            fn window(&mut self, app: &str) -> Option<UiaEl> {
                let hwnd = self.window_hwnd(app)?;
                self.client.element_from_hwnd(hwnd).map(wrap)
            }

            fn modal(&mut self, window: &UiaEl) -> bool {
                if is_dialog(&window.el) {
                    return true;
                }
                // An owner window is disabled while its modal dialog is up.
                let hwnd = unsafe { window.el.CurrentNativeWindowHandle() }.map(|h| h.0).unwrap_or(ptr::null_mut());
                !hwnd.is_null() && unsafe { IsWindowEnabled(hwnd as HWND) } == 0
            }

            fn focused(&mut self, app: &str) -> Option<UiaEl> {
                let el = self.client.focused_element()?;
                exe_id_for_pid(el_pid(&el)).eq_ignore_ascii_case(app).then(|| wrap(el))
            }

            fn role(&mut self, el: &UiaEl) -> Option<String> {
                // A dead element answers nothing.
                unsafe { el.el.CurrentControlType() }.ok()?;
                Some(engine_role(&el.el))
            }

            fn subrole(&mut self, el: &UiaEl) -> String {
                if el_is_password(&el.el) {
                    "AXSecureTextField".to_string()
                } else if is_dialog(&el.el) {
                    "AXDialog".to_string()
                } else {
                    String::new()
                }
            }

            fn parent(&mut self, el: &UiaEl) -> Option<UiaEl> {
                self.client.parent(&el.el).map(wrap)
            }

            fn usable(&mut self, el: &UiaEl, window: &UiaEl) -> Result<(), String> {
                let e = &el.el;
                if unsafe { e.CurrentControlType() }.is_err() {
                    return Err("gone".into());
                }
                if el_is_password(e) {
                    return Err("password".into());
                }
                if !el_is_editable(e, el_ctrl_type(e)) {
                    return Err("not_editable".into());
                }
                if !el_is_enabled(e) {
                    return Err("disabled".into());
                }
                if !el_is_focusable(e) {
                    return Err("not_focusable".into());
                }
                if !shown(e) {
                    return Err("offscreen".into());
                }
                if el_pid(e) != el_pid(&window.el) {
                    return Err("other_window".into());
                }
                Ok(())
            }

            fn discover(&mut self, window: &UiaEl) -> Option<UiaEl> {
                let mut chat: Vec<IUIAutomationElement> = self
                    .scan_edit_fields(window)
                    .into_iter()
                    .filter(|f| {
                        !el_is_password(f)
                            && el_is_enabled(f)
                            && shown(f)
                            && matches_win_chat_metadata(&el_auto_id(f), &el_name(f), &el_help(f))
                    })
                    .collect();
                (chat.len() == 1).then(|| wrap(chat.remove(0)))
            }

            fn resolve(&mut self, window: &UiaEl, spec: &UiElementSpec) -> Result<UiaEl, String> {
                if !spec.signature.starts_with(COMPOSER_SIG_PREFIX) {
                    return find_spec_in_window(&self.client, window.el.clone(), spec).map(wrap);
                }
                let fields = self.scan_edit_fields(window);
                let candidates: Vec<ComposerCandidate> = fields
                    .iter()
                    .map(|f| composer_candidate(&self.client, f))
                    .collect();
                let idx = select_composer(&spec.signature, &spec.role, &candidates)?;
                Ok(wrap(fields.into_iter().nth(idx).unwrap()))
            }

            fn describe_inputs(&mut self, window: &UiaEl) -> String {
                let fields = match &self.last_scan {
                    Some((rid, at, cached))
                        if !window.rid.is_empty()
                            && rid == &window.rid
                            && at.elapsed() < Duration::from_secs(2) =>
                    {
                        cached.clone()
                    }
                    _ => self.scan_edit_fields(window),
                };
                fields
                    .iter()
                    .take(8)
                    .map(|f| {
                        let sig = composer_structure(&self.client, f);
                        let short_sig = sig
                            .strip_prefix(COMPOSER_SIG_PREFIX)
                            .and_then(|s| s.get(..8))
                            .unwrap_or(&sig);
                        format!(
                            "[{} class={} id={} name_len={} enabled={} focusable={} shown={} password={} sig={}]",
                            uia_control_type_to_role(el_ctrl_type(f)),
                            el_class(f),
                            el_auto_id(f),
                            el_name(f).chars().count(),
                            el_is_enabled(f),
                            el_is_focusable(f),
                            shown(f),
                            el_is_password(f),
                            short_sig
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            }

            fn focus(&mut self, el: &UiaEl) -> bool {
                el_set_focus(&el.el)
            }

            fn is_focused(&mut self, app: &str, el: &UiaEl) -> bool {
                self.focused(app).is_some_and(|f| &f == el)
                    && unsafe { el.el.CurrentHasKeyboardFocus() }.map(|b| b.as_bool()).unwrap_or(false)
            }

            fn input_stamp(&mut self) -> Vec<u64> {
                // v0.3.1 `WinUIAFocusBackend`: the tick of the last keyboard / mouse input.
                let mut info = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
                if unsafe { GetLastInputInfo(&mut info) } != 0 {
                    vec![u64::from(info.dwTime)]
                } else {
                    Vec::new()
                }
            }
        }

        fn picked(el: &IUIAutomationElement, role: &str, label: &str, signature: String, target_app: Option<&str>) -> Option<PickedUiElement> {
            let pid = el_pid(el);
            if pid == std::process::id() {
                return None;
            }
            let app = exe_id_for_pid(pid);
            if let Some(wanted) = target_app.map(str::trim).filter(|s| !s.is_empty()) {
                if !app.is_empty() && !app.eq_ignore_ascii_case(wanted) {
                    return None;
                }
            }
            let app_name = app.strip_prefix("exe:").unwrap_or(&app).trim_end_matches(".exe").to_string();
            Some(PickedUiElement {
                application: app,
                spec: UiElementSpec { app_name, role: role.to_string(), label: label.to_string(), signature },
            })
        }

        fn hit_under_cursor(client: &UiaClient) -> Result<Option<IUIAutomationElement>, String> {
            let mut pt = POINT { x: 0, y: 0 };
            if unsafe { GetCursorPos(&mut pt) } == 0 {
                return Err("无法读取当前鼠标坐标".to_string());
            }
            Ok(client.element_from_point(pt))
        }

        /// 「学习输入框」 hover probe: the edit field under the pointer, saved by structure.
        pub(crate) fn probe_composer(target_app: Option<&str>) -> Result<Option<PickedUiElement>, String> {
            let _com = ComScope::enter();
            let client = UiaClient::create()?;
            let mut cur = hit_under_cursor(&client)?;
            for _ in 0..16 {
                let Some(node) = cur else { break };
                if el_is_password(&node) {
                    return Err("出于安全保护，不支持学习密码输入框".to_string());
                }
                let ct = el_ctrl_type(&node);
                if el_is_editable(&node, ct) && el_is_focusable(&node) {
                    let role = engine_role(&node);
                    let sig = composer_structure(&client, &node);
                    return Ok(picked(&node, &role, "聊天输入框", sig, target_app));
                }
                if ct == 50032 {
                    break;
                }
                cur = client.parent(&node);
            }
            Ok(None)
        }

        fn vertically_scrollable(el: &IUIAutomationElement) -> Option<IUIAutomationScrollPattern> {
            let p = unsafe { el.GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId) }.ok()?;
            unsafe { p.CurrentVerticallyScrollable() }.ok()?.as_bool().then_some(p)
        }

        fn tall(el: &IUIAutomationElement) -> bool {
            rect(el).is_some_and(|[_, _, w, h]| w >= 150.0 && h >= 150.0)
        }

        /// 「学习聊天记录区域」 hover probe: the scrollable message area under the pointer, else
        /// the first sizeable list / document / pane around it.
        pub(crate) fn probe_history_area(target_app: Option<&str>) -> Result<Option<PickedUiElement>, String> {
            let _com = ComScope::enter();
            let client = UiaClient::create()?;
            let mut cur = hit_under_cursor(&client)?;
            let mut container: Option<IUIAutomationElement> = None;
            let mut scroll: Option<IUIAutomationElement> = None;
            for _ in 0..24 {
                let Some(node) = cur else { break };
                let ct = el_ctrl_type(&node);
                if ct == 50032 {
                    break;
                }
                if el_is_editable(&node, ct) {
                    // That is the composer, not the history.
                    return Ok(None);
                }
                if tall(&node) {
                    if vertically_scrollable(&node).is_some() {
                        scroll = Some(node);
                        break;
                    }
                    if container.is_none() && matches!(ct, 50008 | 50028 | 50030 | 50033 | 50036 | 50023) {
                        container = Some(node.clone());
                    }
                }
                cur = client.parent(&node);
            }
            let Some(el) = scroll.or(container) else {
                return Ok(None);
            };
            let role = uia_control_type_to_role(el_ctrl_type(&el));
            let full_label = el_canonical_label(&el);
            let sig = el_signature(&client, &el, role, &full_label);
            Ok(picked(&el, role, "聊天记录区域", sig, target_app))
        }

        /// Scroll areas of `window` that are on screen and scroll vertically.
        fn scroll_areas(client: &UiaClient, window: &IUIAutomationElement) -> Vec<(IUIAutomationElement, [f64; 4])> {
            let mut out = Vec::new();
            let mut queue = VecDeque::new();
            queue.push_back((window.clone(), 0usize));
            let deadline = Instant::now() + Duration::from_millis(500);
            let mut visited = 0usize;
            while let Some((node, depth)) = queue.pop_front() {
                if visited >= 900 || Instant::now() >= deadline {
                    break;
                }
                visited += 1;
                let ct = el_ctrl_type(&node);
                if depth > 0 && !el_is_offscreen(&node) && vertically_scrollable(&node).is_some() {
                    if let Some(f) = rect(&node) {
                        out.push((node.clone(), f));
                    }
                }
                if matches!(ct, 50020 | 50006 | 50014 | 50000) || depth >= 48 {
                    continue;
                }
                for child in client.children(&node) {
                    queue.push_back((child, depth + 1));
                }
            }
            out
        }

        fn contains(outer: [f64; 4], inner: [f64; 4]) -> bool {
            inner[0] >= outer[0]
                && inner[1] >= outer[1]
                && inner[0] + inner[2] <= outer[0] + outer[2]
                && inner[1] + inner[3] <= outer[1] + outer[3]
        }

        /// One page of message history in `app`, keyboard focus untouched (mirrors macOS
        /// `scroll_history`). Where, best first: the learned history area; the largest scroll area
        /// not holding the composer; the space above the composer. How: the area's UIA scroll
        /// pattern, else a wheel message posted to the window at that spot (the pointer stays put),
        /// else the plain page key. Returns the log line.
        pub(crate) fn scroll_history(
            backend: &mut UiaBackend,
            app: &str,
            history: Option<&UiElementSpec>,
            composer_spec: Option<&UiElementSpec>,
            known_composer: Option<&UiaEl>,
            up: bool,
        ) -> String {
            let page_key = || {
                let key = if up { "pageup" } else { "pagedown" };
                let _ = crate::win_keys::win_tap_keys(&[key.to_string()]);
            };
            let Some(hwnd) = backend.window_hwnd(app) else {
                page_key();
                return format!("scroll app={app} method=page_key reason=not_front");
            };
            let client = &backend.client;
            let Some(window) = client.element_from_hwnd(hwnd) else {
                page_key();
                return format!("scroll app={app} method=page_key reason=no_window");
            };
            let Some(win) = rect(&window) else {
                page_key();
                return format!("scroll app={app} method=page_key reason=no_window_frame");
            };
            let composer = known_composer
                .map(|c| c.el.clone())
                .or_else(|| composer_spec.and_then(|s| backend.resolve(&wrap(window.clone()), s).ok().map(|e| e.el)));
            let client = &backend.client;
            let composer_rect = composer.as_ref().and_then(rect);
            let mut target: Option<(Option<IUIAutomationElement>, [f64; 4], &str)> = None;
            if let Some(spec) = history {
                if let Ok(el) = find_spec_in_window(client, window.clone(), spec) {
                    if let Some(f) = rect(&el) {
                        target = Some((Some(el), f, "learned"));
                    }
                }
            }
            if target.is_none() {
                let best = scroll_areas(client, &window)
                    .into_iter()
                    .filter(|(_, f)| f[2] >= 150.0 && f[3] >= 150.0 && composer_rect.is_none_or(|c| !contains(*f, c)))
                    .max_by(|a, b| (a.1[2] * a.1[3]).total_cmp(&(b.1[2] * b.1[3])));
                if let Some((el, f)) = best {
                    target = Some((Some(el), f, "scroll_area"));
                }
            }
            if target.is_none() {
                if let Some([cx, cy, cw, _]) = composer_rect {
                    let top = win[1] + 60.0;
                    if cy - top >= 120.0 {
                        target = Some((None, [cx, top, cw, cy - top], "above_composer"));
                    }
                }
            }
            let learned_gone = history.is_some() && target.as_ref().is_none_or(|t| t.2 != "learned");
            let Some((el, [x, y, w, h], method)) = target else {
                page_key();
                return format!("scroll app={app} method=page_key reason=no_area learned_missing={learned_gone}");
            };
            if let Some(p) = el.as_ref().and_then(vertically_scrollable) {
                let amount = if up { ScrollAmount_LargeDecrement } else { ScrollAmount_LargeIncrement };
                if unsafe { p.Scroll(ScrollAmount_NoAmount, amount) }.is_ok() {
                    return format!("scroll app={app} method={method}+pattern up={up} learned_missing={learned_gone}");
                }
            }
            // WM_MOUSEWHEEL: wheel delta in the high word of wParam, screen point in lParam.
            let notches: i32 = ((h * 0.8 / 40.0).clamp(2.0, 15.0)) as i32;
            let delta = 120 * notches * if up { 1 } else { -1 };
            let (px, py) = ((x + w / 2.0) as i32, (y + h / 2.0) as i32);
            let wparam = ((delta as u32 & 0xFFFF) << 16) as usize;
            let lparam = (((py as u32 & 0xFFFF) << 16) | (px as u32 & 0xFFFF)) as isize;
            if unsafe { PostMessageW(hwnd, WM_MOUSEWHEEL, wparam, lparam) } != 0 {
                format!("scroll app={app} method={method}+wheel up={up} notches={notches} learned_missing={learned_gone}")
            } else {
                page_key();
                format!("scroll app={app} method=page_key reason=post_failed learned_missing={learned_gone}")
            }
        }
    }
}
