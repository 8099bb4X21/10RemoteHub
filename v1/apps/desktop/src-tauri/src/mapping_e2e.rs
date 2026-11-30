//! Opt-in desktop mapping test input. This module is excluded from regular builds.

use super::{AppHandle, LiveRuntime, emit_notifications};
use remotehub_core::model::{Action, MicSource, UiElementOp};
use remotehub_core::source::SourceEvent;
use remotehub_runtime::{CliIpcResponse, RuntimeEngine, UiNotification};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tauri::Manager;

const MARKER: &str = ".mapping-e2e";
const MARKER_CONTENT: &str = "10RemoteHub mapping e2e\n";
const REMOTE: &str = "mapping-e2e";
fn is_test_trigger(trigger: &str) -> bool {
    trigger
        .strip_prefix("ev:")
        .and_then(|code| code.parse::<u16>().ok())
        .is_some_and(|code| (65000..=65099).contains(&code))
}
const LEASE: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(super) struct TestSession(Mutex<Session>);

#[derive(Default)]
struct Session {
    lease: Option<(String, u32, Instant)>,
    stop_reason: Option<&'static str>,
    events: VecDeque<UiNotification>,
}

impl Session {
    fn record(&mut self, notes: &[UiNotification]) {
        for note in notes {
            if self.events.len() == 32 {
                self.events.pop_front();
            }
            self.events.push_back(note.clone());
        }
    }

    fn invalid(&self, dir: &Path, foreground: Option<&str>) -> Option<&'static str> {
        let (expected, pid, deadline) = self.lease.as_ref()?;
        if !enabled(dir) {
            return Some("marker_removed");
        }
        if Instant::now() >= *deadline {
            return Some("lease_expired");
        }
        (foreground != Some(expected.as_str()) || foreground_pid() != Some(*pid))
            .then_some("foreground_changed")
    }
}

fn enabled(dir: &Path) -> bool {
    let marker = dir.join(MARKER);
    std::fs::symlink_metadata(&marker)
        .is_ok_and(|m| m.is_file() && m.len() == MARKER_CONTENT.len() as u64)
        && std::fs::read(marker).is_ok_and(|data| data == MARKER_CONTENT.as_bytes())
}

pub(super) fn check_config_dir(dir: Option<PathBuf>, default: &Path) -> Result<PathBuf, String> {
    let dir = dir
        .ok_or("映射测试要求显式传入 --config-dir")?
        .canonicalize()
        .map_err(|e| format!("无法读取映射测试目录：{e}"))?;
    if default
        .canonicalize()
        .is_ok_and(|path| dir.starts_with(path))
        || !enabled(&dir)
    {
        return Err("映射测试要求独立配置目录和有效的 .mapping-e2e 文件".into());
    }
    for file in ["remotes.json", "chat-focus.json"] {
        if std::fs::symlink_metadata(dir.join(file)).is_ok_and(|m| !m.is_file()) {
            return Err(format!("映射测试不接受链接或特殊配置文件：{file}"));
        }
    }
    Ok(dir)
}

fn safe_action(action: &Action) -> bool {
    match action {
        Action::Common { target } => target != "lock_screen",
        Action::Grid { cells, .. } => cells.iter().all(|c| safe_action(&c.action)),
        Action::Macro { steps, .. } => steps.iter().all(|s| safe_action(&s.action)),
        _ => true,
    }
}

fn test_library(eng: &RuntimeEngine) -> bool {
    eng.load_error.is_none()
        && eng.chat_focus_load_error.is_none()
        && !eng.chat_focus.enabled
        && eng.chat_focus.apps.is_empty()
        && eng.library.remotes.len() == 1
        && eng.library.active_remote().is_some_and(|remote| {
            remote.id == REMOTE
                && remote.voice_protocol.is_none()
                && remote.voice.mic_source != MicSource::Remote
                && !remote.voice.auto_focus
                && remote
                    .connections
                    .iter()
                    .all(|c| (c.vendor, c.product) == (65535, 65535))
                && remote.profiles.iter().all(|profile| {
                    profile.buttons.iter().all(|button| {
                        is_test_trigger(&button.trigger)
                            && button.extra_triggers.is_empty()
                            && [&button.action, &button.double_action, &button.long_action]
                                .into_iter()
                                .all(safe_action)
                    }) && profile.app_layers.iter().all(|layer| {
                        layer
                            .overrides
                            .values()
                            .flat_map(|slots| slots.values())
                            .all(safe_action)
                    })
                })
        })
}

fn reset(
    session: &mut Session,
    eng: &mut RuntimeEngine,
    rt: &LiveRuntime,
    reason: &'static str,
) -> Vec<UiNotification> {
    session.lease = None;
    session.stop_reason = Some(reason);
    let (_, notes) = eng.set_paused(true, rt.platform.as_ref());
    session.record(&notes);
    notes
}

pub(super) fn start_tick(app: &AppHandle) {
    let app = app.clone();
    std::thread::Builder::new()
        .name("remotehub-mapping-e2e".into())
        .spawn(move || {
            let rt = app.state::<LiveRuntime>();
            let session = app.state::<TestSession>();
            while !rt.stop_flag.load(Ordering::Relaxed) {
                let notes = {
                    let mut session = session.0.lock().unwrap();
                    if session.lease.is_none() {
                        Vec::new()
                    } else {
                        let mut eng = rt.engine.lock().unwrap();
                        let fg = rt.platform.foreground_app_id();
                        if let Some(reason) = session.invalid(&eng.config_dir, fg.as_deref()) {
                            reset(&mut session, &mut eng, &rt, reason)
                        } else if !test_library(&eng) {
                            reset(&mut session, &mut eng, &rt, "invalid_test_library")
                        } else {
                            eng.update_foreground_app_with_platform(fg, rt.platform.as_ref());
                            let now = rt.epoch.elapsed().as_millis() as u64;
                            let (_, notes) = eng.tick(now, rt.platform.as_ref());
                            session.record(&notes);
                            notes
                        }
                    }
                };
                emit_notifications(&app, notes);
                std::thread::sleep(Duration::from_millis(40));
            }
        })
        .expect("mapping e2e tick thread");
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Key {
    trigger: String,
    down: bool,
}

pub(super) fn handles(cmd: &str) -> bool {
    matches!(
        cmd,
        "mapping_begin"
            | "mapping_state"
            | "mapping_reset"
            | "mapping_quit"
            | "simulate_key"
            | "mapping_pick_control"
    )
}

fn error(reason: &str) -> CliIpcResponse {
    CliIpcResponse {
        ok: false,
        payload: json!({"error": reason}),
    }
}

pub(super) fn dispatch(app: &AppHandle, cmd: &str, payload: Value) -> CliIpcResponse {
    let Some(session) = app.try_state::<TestSession>() else {
        return error("mapping_e2e_disabled");
    };
    let rt = app.state::<LiveRuntime>();
    let mut session = session.0.lock().unwrap();
    let mut eng = rt.engine.lock().unwrap();
    if !enabled(&eng.config_dir) {
        return error("mapping_e2e_disabled");
    }
    let foreground = rt.platform.foreground_app_id();
    let mut notes = Vec::new();
    let mut quit = false;
    let mut response = match cmd {
        "mapping_state" => json!({
            "foreground_app": foreground,
            "active_profile": eng.library.active_remote().map(|r| &r.active_profile_id),
            "hud": eng.hud_snapshot(),
            "events": session.events,
            "stop_reason": session.stop_reason,
        }),
        "mapping_reset" | "mapping_quit" => {
            notes = reset(&mut session, &mut eng, &rt, "reset");
            quit = cmd == "mapping_quit";
            json!({})
        }
        "mapping_begin" => {
            if session.lease.is_some() {
                return error("reset_required");
            }
            let Some(expected) = payload.get("foreground_app").and_then(Value::as_str) else {
                return error("foreground_app_required");
            };
            let Some(pid) = payload
                .get("foreground_pid")
                .and_then(Value::as_u64)
                .and_then(|pid| u32::try_from(pid).ok())
                .filter(|&pid| pid > 0)
            else {
                return error("foreground_pid_required");
            };
            if expected.is_empty()
                || foreground.as_deref() != Some(expected)
                || foreground_pid() != Some(pid)
            {
                return error("foreground_changed");
            }
            if !test_library(&eng) {
                return error("invalid_test_library");
            }
            eng.set_paused(false, rt.platform.as_ref());
            session.events.clear();
            session.stop_reason = None;
            session.lease = Some((expected.to_string(), pid, Instant::now() + LEASE));
            json!({})
        }
        "mapping_pick_control" => {
            // Read the real accessibility fingerprint inside the dedicated Mac probe window.
            // The same lease that authorizes its test keys binds the request to that process.
            let probe_app = "org.remotehub.mapping-e2e-probe";
            if foreground.as_deref() != Some(probe_app)
                || session.lease.is_none()
                || session
                    .invalid(&eng.config_dir, foreground.as_deref())
                    .is_some()
            {
                return error("probe_not_foreground");
            }
            let Ok(op) = serde_json::from_value::<UiElementOp>(
                payload.get("op").cloned().unwrap_or_default(),
            ) else {
                return error("invalid_control_operation");
            };
            match rt.platform.probe_ui_element(Some(probe_app), op) {
                Ok(picked) => json!({ "picked": picked }),
                Err(reason) => return error(&reason),
            }
        }
        "simulate_key" => {
            if session.lease.is_none() || !test_library(&eng) {
                return error("invalid_or_inactive_test_session");
            }
            if let Some(reason) = session.invalid(&eng.config_dir, foreground.as_deref()) {
                notes = reset(&mut session, &mut eng, &rt, reason);
                drop(eng);
                drop(session);
                emit_notifications(app, notes);
                return error(reason);
            }
            let Ok(Key { trigger, down }) = serde_json::from_value(payload) else {
                return error("invalid_key");
            };
            if !is_test_trigger(&trigger)
                || !eng
                    .library
                    .active_remote()
                    .and_then(|r| r.active_profile())
                    .is_some_and(|p| p.buttons.iter().any(|b| b.matches_trigger(&trigger)))
            {
                return error("unknown_test_trigger");
            }
            eng.update_foreground_app_with_platform(foreground, rt.platform.as_ref());
            let now = rt.epoch.elapsed().as_millis() as u64;
            let (_, updates) = eng.handle_source_event(
                SourceEvent::Key {
                    trigger,
                    down,
                    raw_packet: None,
                },
                now,
                rt.platform.as_ref(),
            );
            session.record(&updates);
            notes = updates;
            json!({"accepted": true})
        }
        _ => return error("unknown_command"),
    };
    drop(eng);
    drop(session);
    emit_notifications(app, notes);
    if cmd == "mapping_state" {
        response["hud_visible"] = json!(
            app.get_webview_window("hud")
                .and_then(|w| w.is_visible().ok())
        );
    }
    if quit {
        let app_handle = app.clone();
        let _ = app.run_on_main_thread(move || app_handle.exit(0));
    }
    CliIpcResponse {
        ok: true,
        payload: response,
    }
}

#[cfg(target_os = "windows")]
fn foreground_pid() -> Option<u32> {
    use std::ffi::c_void;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetForegroundWindow() -> *mut c_void;
        fn GetWindowThreadProcessId(window: *mut c_void, pid: *mut u32) -> u32;
    }
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return None;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        (pid != 0).then_some(pid)
    }
}

#[cfg(target_os = "macos")]
fn foreground_pid() -> Option<u32> {
    use std::ffi::{c_char, c_void};
    #[link(name = "objc")]
    unsafe extern "C" {
        fn objc_getClass(name: *const c_char) -> *mut c_void;
        fn sel_registerName(name: *const c_char) -> *mut c_void;
        fn objc_msgSend();
        fn objc_autoreleasePoolPush() -> *mut c_void;
        fn objc_autoreleasePoolPop(pool: *mut c_void);
    }
    // NSWorkspace and NSRunningApplication methods have no explicit arguments.
    unsafe {
        let pool = objc_autoreleasePoolPush();
        let object: unsafe extern "C" fn(*mut c_void, *mut c_void) -> *mut c_void =
            std::mem::transmute(objc_msgSend as *const ());
        let pid: unsafe extern "C" fn(*mut c_void, *mut c_void) -> i32 =
            std::mem::transmute(objc_msgSend as *const ());
        let workspace = object(
            objc_getClass(c"NSWorkspace".as_ptr()),
            sel_registerName(c"sharedWorkspace".as_ptr()),
        );
        let foreground = object(
            workspace,
            sel_registerName(c"frontmostApplication".as_ptr()),
        );
        let process_id = pid(foreground, sel_registerName(c"processIdentifier".as_ptr()));
        objc_autoreleasePoolPop(pool);
        (process_id > 0).then_some(process_id as u32)
    }
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn foreground_pid() -> Option<u32> {
    None
}
