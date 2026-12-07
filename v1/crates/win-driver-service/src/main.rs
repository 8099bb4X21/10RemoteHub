//! `10RemoteHubDriverService`: lightweight Windows helper installed by `10RemoteHub-Setup.exe`.
//!
//! Invoked with:
//! - `--install-takeover [--instance ID] [--vid HEX --pid HEX] [--out PATH]` to bind ONLY the
//!   explicitly targeted physical USB device's interfaces (`MI_03`/`MI_04` for `0416:0602`, or the
//!   targeted Bluetooth dongle / receiver) with Microsoft's official `winusb.inf`, verifying
//!   `DeviceInterfaceGUIDs`, keyboard safety, and truthful exit codes & JSON receipts.
//! - `--uninstall-restore [--instance ID | --vid HEX --pid HEX | --all-managed] [--out PATH]` to
//!   cleanly restore ONLY the targeted device(s) (or all `10RemoteHubManaged=1` devices during
//!   NSIS uninstallation) back to stock Windows inbox drivers and positively verify restoration.
//! - `--install-vbcable [--vbcable-zip PATH] [--best-effort] [--out PATH]` to verify SHA-256 and
//!   install the bundled official VB-CABLE virtual microphone pack (AS IS, donationware by
//!   VB-Audio Software, `www.vb-cable.com`) while snapshotting and protecting the user's original
//!   default Windows playback (speaker) and recording (microphone) endpoints.
//! - `--smoke` for offline build verification without touching hardware.

use clap::Parser;
use remotehub_hal_windows::{LEGACY_SHARED_INTERFACE_GUID, MANAGED_REGISTRY_TAG, interface_guid_for};
use serde_json::{Value, json};
#[cfg(any(target_os = "windows", test))]
use sha2::{Digest, Sha256};
#[cfg(any(target_os = "windows", test))]
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

/// Official VB-Audio free standard VB-CABLE driver pack bundled AS IS (Donationware).
pub const VBCABLE_PACK_FILENAME: &str = "VBCABLE_Driver_Pack45.zip";
pub const VBCABLE_PACK_SHA256: &str =
    "b950e39f01af1d04ea623c8f6d8eb9b6ea5c477c637295fabf20631c85116bfb";
pub const VBCABLE_ATTRIBUTION: &str =
    "VB-CABLE Virtual Audio Device by VB-Audio Software (www.vb-cable.com). VB-CABLE is a donationware, all participations are welcome.";

#[derive(Parser, Debug)]
#[command(name = "10RemoteHubDriverService", version)]
struct Args {
    /// Offline packaging smoke test (does not touch drivers or hardware)
    #[arg(long)]
    smoke: bool,
    /// Install-time or interactive takeover invoked while elevated
    #[arg(long)]
    install_takeover: bool,
    /// Uninstall-time or interactive driver restoration
    #[arg(long)]
    uninstall_restore: bool,
    /// Install bundled official VB-CABLE virtual microphone while preserving system default audio devices
    #[arg(long)]
    install_vbcable: bool,
    /// Optional explicit path to the official VBCABLE_Driver_Pack45.zip archive
    #[arg(long)]
    vbcable_zip: Option<PathBuf>,
    /// Specific Windows USB device instance ID (e.g. `USB\VID_0416&PID_0602\...`)
    #[arg(long)]
    instance: Option<String>,
    /// Optional target USB Vendor ID in hex (e.g. 0416 or 0BDA)
    #[arg(long)]
    vid: Option<String>,
    /// Optional target USB Product ID in hex (e.g. 0602 or B761)
    #[arg(long)]
    pid: Option<String>,
    /// Bind one specific interface of the target (e.g. `2` for `MI_02`, the keyboard collection).
    /// Without it, `0416:0602` keeps its MI_03+MI_04 rule and other devices keep the MI_00 rule.
    #[arg(long)]
    interface: Option<u8>,
    /// Explicitly restore every `10RemoteHubManaged=1` device (NSIS uninstaller only)
    #[arg(long)]
    all_managed: bool,
    /// Optional path to write structured JSON result for elevated UAC caller
    #[arg(long)]
    out: Option<PathBuf>,
    /// Optional confirmation handshake file (`keep` / `revert`); if omitted or unanswered within confirm_seconds, auto-rollback!
    #[arg(long)]
    confirm_file: Option<PathBuf>,
    /// Timeout in seconds for unattended takeover auto-rollback confirmation (V0.3.2 parity: 20s)
    #[arg(long, default_value_t = 20)]
    confirm_seconds: u64,
    /// Optional stage file written with `awaiting_confirm:<seconds>` once switched and waiting for user confirmation
    #[arg(long)]
    stage_file: Option<PathBuf>,
    /// Non-interactive installer/uninstaller hook mode (succeeds gracefully when no hardware attached)
    #[arg(long)]
    best_effort: bool,
    /// Output JSON summary
    #[arg(long)]
    json: bool,
    /// Install and start the 补键组件 service (BthPort ETW key recovery); needs elevation
    #[arg(long)]
    install_keytap: bool,
    /// Stop and remove the 补键组件 service and its BthPort settings; needs elevation
    #[arg(long)]
    uninstall_keytap: bool,
    /// Run as the 补键组件 service (started by the Service Control Manager)
    #[arg(long)]
    keytap_service: bool,
}

#[cfg(any(target_os = "windows", test))]
fn sha256_hex_bytes(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

#[cfg(any(target_os = "windows", test))]
fn sha256_hex_file(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("无法读取安装包文件：{e}"))?;
    Ok(sha256_hex_bytes(&bytes))
}

/// Resolve bundled `VBCABLE_Driver_Pack45.zip` path from explicit flag or next to the helper exe.
fn resolve_vbcable_zip_path(explicit: Option<&Path>, exe_dir: Option<&Path>) -> PathBuf {
    if let Some(p) = explicit {
        return p.to_path_buf();
    }
    if let Some(dir) = exe_dir {
        let primary = dir.join("vbcable").join(VBCABLE_PACK_FILENAME);
        if primary.is_file() {
            return primary;
        }
        let fallback = dir.join("resources").join("vbcable").join(VBCABLE_PACK_FILENAME);
        if fallback.is_file() {
            return fallback;
        }
        return primary;
    }
    PathBuf::from("vbcable").join(VBCABLE_PACK_FILENAME)
}

#[cfg(target_os = "windows")]
struct TempDirGuard(PathBuf);

#[cfg(target_os = "windows")]
impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "windows")]
fn create_vbcable_extract_dir(zip_path: &Path) -> Result<TempDirGuard, String> {
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let folder_name = format!("tmp-vbcable-{}-{stamp}", std::process::id());
    if let Some(parent) = zip_path.parent() {
        let candidate = parent.join(&folder_name);
        if std::fs::create_dir(&candidate).is_ok() {
            return Ok(TempDirGuard(candidate));
        }
    }
    let candidate = std::env::temp_dir().join(format!("10rh-{folder_name}"));
    std::fs::create_dir(&candidate)
        .map_err(|e| format!("无法创建虚拟麦克风临时解压目录：{e}"))?;
    Ok(TempDirGuard(candidate))
}

#[cfg(target_os = "windows")]
fn extract_zip_archive(zip_path: &Path, dest_dir: &Path) -> Result<(), String> {
    use std::process::Command;

    let win_dir = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".to_string());
    let tar_exe = PathBuf::from(&win_dir).join("System32").join("tar.exe");
    if tar_exe.is_file() {
        if let Ok(out) = Command::new(&tar_exe)
            .arg("-xf")
            .arg(zip_path)
            .arg("-C")
            .arg(dest_dir)
            .output()
        {
            if out.status.success() && dest_dir.join("VBCABLE_Setup_x64.exe").is_file() {
                return Ok(());
            }
        }
    }

    let ps_out = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "Expand-Archive -LiteralPath $env:RH_VBCABLE_ZIP -DestinationPath $env:RH_VBCABLE_DST -Force",
        ])
        .env("RH_VBCABLE_ZIP", zip_path)
        .env("RH_VBCABLE_DST", dest_dir)
        .output()
        .map_err(|e| format!("无法解压内置虚拟麦克风压缩包：{e}"))?;
    if !ps_out.status.success() {
        let stderr = String::from_utf8_lossy(&ps_out.stderr).trim().to_string();
        return Err(format!("解压内置虚拟麦克风压缩包失败：{stderr}"));
    }
    if !dest_dir.join("VBCABLE_Setup_x64.exe").is_file() {
        return Err("解压后未找到 VBCABLE_Setup_x64.exe 安装程序。".to_string());
    }
    Ok(())
}

fn emit_result(out: &Option<PathBuf>, payload: &Value) {
    let text = serde_json::to_string_pretty(payload).unwrap();
    if let Some(path) = out {
        let _ = std::fs::write(path, &text);
    }
    println!("{text}");
}

#[cfg(target_os = "windows")]
fn parse_hex_u16(raw: Option<&str>) -> Option<u16> {
    let s = raw?.trim().trim_start_matches("0x").trim_start_matches("0X");
    u16::from_str_radix(s, 16).ok()
}

/// Matches `remotehub_ble_hci_direct::is_known_external_bt_dongle` strictly: ONLY verified
/// standalone external USB Bluetooth HCI dongle VID:PID pairs (NEVER vendor-wide wildcards that
/// match Wi-Fi adapters like `2357:010C`, and NEVER built-in PCIe/M.2 combo modules).
#[cfg(any(target_os = "windows", test))]
fn is_known_bt_dongle(vid: u16, pid: u16) -> bool {
    match vid {
        0x0BDA => matches!(pid, 0x8771 | 0xB761 | 0x8761 | 0xA725 | 0xA729 | 0xB851 | 0x877B),
        0x0A12 => pid == 0x0001,
        0x2357 => pid == 0x0604,
        0x2B89 => matches!(pid, 0x8761 | 0x8771 | 0x8821),
        0x33FA => pid == 0x0001,
        0x0B05 => matches!(pid, 0x17CB | 0x190E),
        0x0A5C => matches!(pid, 0x21E8 | 0x21E6),
        _ => false,
    }
}

#[cfg(any(target_os = "windows", test))]
type TakeoverSelection = (Vec<String>, Option<(u16, u16)>);

#[cfg(any(target_os = "windows", test))]
struct RestoreQuery<'a> {
    requested_instance: Option<&'a str>,
    vid: Option<u16>,
    pid: Option<u16>,
    all_managed: bool,
    best_effort: bool,
}

#[cfg(any(target_os = "windows", test))]
fn extract_vid_pid_from_instance(inst: &str) -> Option<(u16, u16)> {
    let up = inst.to_ascii_uppercase();
    let v_idx = up.find("VID_")?;
    let p_idx = up.find("PID_")?;
    let v = u16::from_str_radix(up.get(v_idx + 4..v_idx + 8)?, 16).ok()?;
    let p = u16::from_str_radix(up.get(p_idx + 4..p_idx + 8)?, 16).ok()?;
    Some((v, p))
}

/// Pure, cross-platform target resolution for `--install-takeover` so per-instance scoping,
/// composite parent matching, and multi-device ambiguity refusal are unit-tested on every OS.
#[cfg(any(target_os = "windows", test))]
fn select_takeover_targets<F>(
    present_usb: &[String],
    requested_instance: Option<&str>,
    vid: Option<u16>,
    pid: Option<u16>,
    requested_interface: Option<u8>,
    best_effort: bool,
    parent_of: F,
) -> Result<TakeoverSelection, String>
where
    F: Fn(&str) -> Option<String>,
{
    if let Some(raw_inst) = requested_instance.map(str::trim).filter(|s| !s.is_empty()) {
        let up_req = raw_inst.to_ascii_uppercase();
        let pair = extract_vid_pid_from_instance(raw_inst).or_else(|| vid.zip(pid));
        let is_0416 = pair == Some((0x0416, 0x0602));
        if is_0416 {
            let target_parent = if up_req.contains("&MI_") {
                parent_of(raw_inst).unwrap_or_else(|| raw_inst.to_string())
            } else {
                raw_inst.to_string()
            };
            let target_parent_up = target_parent.to_ascii_uppercase();
            let scoped: Vec<String> = present_usb
                .iter()
                .filter(|id| {
                    let up = id.to_ascii_uppercase();
                    (up.contains("MI_03") || up.contains("MI_04"))
                        && (up == up_req
                            || parent_of(id)
                                .is_some_and(|p| p.to_ascii_uppercase() == target_parent_up))
                })
                .cloned()
                .collect();
            return Ok((scoped, pair));
        }

        // Exact match on a single non-0416 device instance (or its MI_00 child if parent given).
        let exact: Vec<String> = present_usb
            .iter()
            .filter(|id| id.eq_ignore_ascii_case(raw_inst))
            .cloned()
            .collect();
        if !exact.is_empty() {
            // If caller passed a composite parent that has MI_00 child, prefer MI_00 child.
            let mi00_children: Vec<String> = present_usb
                .iter()
                .filter(|id| {
                    id.to_ascii_uppercase().contains("&MI_00")
                        && parent_of(id).is_some_and(|p| p.eq_ignore_ascii_case(raw_inst))
                })
                .cloned()
                .collect();
            return Ok((if mi00_children.is_empty() { exact } else { mi00_children }, pair));
        }
        return Ok((Vec::new(), pair));
    }

    let Some((v, p)) = vid.zip(pid).filter(|&(v, p)| v != 0 || p != 0) else {
        if !best_effort {
            return Err("未指定目标 USB 设备，请在界面中选择具体遥控器或外接设备后再切换。".to_string());
        }
        return select_takeover_targets(present_usb, None, Some(0x0416), Some(0x0602), None, true, parent_of);
    };

    let filter = format!("VID_{v:04X}&PID_{p:04X}");
    let is_0416 = (v, p) == (0x0416, 0x0602);
    let matches: Vec<String> = present_usb
        .iter()
        .filter(|id| id.to_ascii_uppercase().contains(&filter))
        .cloned()
        .collect();

    let candidates: Vec<String> = if let Some(iface) = requested_interface {
        // Explicit interface (used for exclusive keyboard reading: `--interface 2` → MI_02).
        let needle = format!("&MI_{iface:02X}");
        matches
            .into_iter()
            .filter(|id| id.to_ascii_uppercase().contains(&needle))
            .collect()
    } else if is_0416 {
        matches
            .into_iter()
            .filter(|id| {
                let up = id.to_ascii_uppercase();
                up.contains("MI_03") || up.contains("MI_04")
            })
            .collect()
    } else {
        let has_mi = matches
            .iter()
            .any(|id| id.to_ascii_uppercase().contains("&MI_"));
        if has_mi {
            matches
                .into_iter()
                .filter(|id| id.to_ascii_uppercase().contains("&MI_00"))
                .collect()
        } else {
            matches
        }
    };

    // Guard against silently taking over multiple plugged-in devices of the same VID/PID!
    let mut distinct_parents = BTreeSet::new();
    for inst in &candidates {
        let key = if inst.to_ascii_uppercase().contains("&MI_") {
            parent_of(inst).unwrap_or_else(|| inst.clone())
        } else {
            inst.clone()
        };
        distinct_parents.insert(key.to_ascii_uppercase());
    }
    if distinct_parents.len() > 1 {
        if best_effort {
            // Never silently take over multiple physical devices during unattended NSIS install!
            return Ok((Vec::new(), Some((v, p))));
        }
        return Err(format!(
            "检测到 {} 只同型号设备（{v:04X}:{p:04X}），为避免误操作请指定具体设备实例后再切换。",
            distinct_parents.len()
        ));
    }
    Ok((candidates, Some((v, p))))
}

/// Pure, cross-platform target resolution for `--uninstall-restore`:
/// refuses unscoped interactive restore unless `--instance`, `--vid/--pid`, or `--all-managed` is given!
#[cfg(any(target_os = "windows", test))]
fn select_restore_targets<F>(
    managed: &[String],
    present_winusb: &[String],
    query: &RestoreQuery<'_>,
    parent_of: F,
) -> Result<Vec<String>, String>
where
    F: Fn(&str) -> Option<String>,
{
    let mut pool: Vec<String> = managed.to_vec();
    for inst in present_winusb {
        if !pool.iter().any(|x| x.eq_ignore_ascii_case(inst)) {
            pool.push(inst.clone());
        }
    }

    if let Some(raw_inst) = query.requested_instance.map(str::trim).filter(|s| !s.is_empty()) {
        let target_parent = if raw_inst.to_ascii_uppercase().contains("&MI_") {
            parent_of(raw_inst).unwrap_or_else(|| raw_inst.to_string())
        } else {
            raw_inst.to_string()
        };
        let target_parent_up = target_parent.to_ascii_uppercase();
        let scoped: Vec<String> = pool
            .into_iter()
            .filter(|id| {
                id.eq_ignore_ascii_case(raw_inst)
                    || parent_of(id).is_some_and(|p| p.to_ascii_uppercase() == target_parent_up)
            })
            .collect();
        return Ok(scoped);
    }

    if let Some((v, p)) = query.vid.zip(query.pid).filter(|&(v, p)| v != 0 || p != 0) {
        let flt = format!("VID_{v:04X}&PID_{p:04X}");
        let scoped: Vec<String> = pool
            .into_iter()
            .filter(|id| id.to_ascii_uppercase().contains(&flt))
            .collect();
        let mut distinct_parents = BTreeSet::new();
        for inst in &scoped {
            let key = if inst.to_ascii_uppercase().contains("&MI_") {
                parent_of(inst).unwrap_or_else(|| inst.clone())
            } else {
                inst.clone()
            };
            distinct_parents.insert(key.to_ascii_uppercase());
        }
        if distinct_parents.len() > 1 && !query.all_managed && !query.best_effort {
            return Err(format!(
                "检测到 {} 只同型号已接管设备（{v:04X}:{p:04X}），请指定具体设备实例后再恢复。",
                distinct_parents.len()
            ));
        }
        return Ok(scoped);
    }

    if query.all_managed {
        return Ok(managed.to_vec());
    }

    Err("未指定要恢复的设备（缺少 --instance、--vid/--pid 或 --all-managed），已拒绝无范围恢复。".to_string())
}

#[cfg(any(target_os = "windows", test))]
struct BatchTakeoverReport {
    outcomes: Vec<Value>,
    ok_count: usize,
    fail_count: usize,
    need_replug_any: bool,
    newly_succeeded: Vec<String>,
    rolled_back: Vec<String>,
    failed_rollbacks: Vec<String>,
}

/// Take over all target interfaces for one device; if a multi-interface takeover fails partially,
/// automatically roll back every already-switched interface so the device is never left half-broken.
/// Any interface whose rollback fails retains its `10RemoteHubManaged=1` tag and is reported in `failed_rollbacks`.
#[cfg(any(target_os = "windows", test))]
fn takeover_batch_with_rollback(
    backend: &mut dyn remotehub_hal_windows::WinUsbBackend,
    targets: &[String],
) -> BatchTakeoverReport {
    let mut outcomes = Vec::new();
    let mut succeeded = Vec::new();
    let mut newly_succeeded = Vec::new();
    let mut ok_count = 0usize;
    let mut fail_count = 0usize;
    let mut need_replug_any = false;
    let prior_managed = match backend.list_managed_instances_checked() {
        Ok(list) => list,
        Err(err) => {
            for inst in targets {
                outcomes.push(json!({
                    "ok": false,
                    "instance": inst,
                    "error": format!("无法确认既有驱动管理状态，已中止修改：{err}"),
                }));
            }
            return BatchTakeoverReport {
                outcomes,
                ok_count: 0,
                fail_count: targets.len().max(1),
                need_replug_any: false,
                newly_succeeded: Vec::new(),
                rolled_back: Vec::new(),
                failed_rollbacks: Vec::new(),
            };
        }
    };
    for inst in targets {
        let was_prior = prior_managed.iter().any(|m| m.eq_ignore_ascii_case(inst));
        match remotehub_hal_windows::takeover_interface(backend, inst) {
            Ok(o) => {
                ok_count += 1;
                succeeded.push(inst.clone());
                if !was_prior {
                    newly_succeeded.push(inst.clone());
                }
                if o.need_replug || !o.guid_active || !o.verified_open {
                    need_replug_any = true;
                }
                outcomes.push(json!({"ok": true, "outcome": o}));
            }
            Err(e) => {
                fail_count += 1;
                outcomes.push(json!({"ok": false, "instance": inst, "error": e.to_string()}));
            }
        }
    }
    let mut rolled_back = Vec::new();
    let mut failed_rollbacks = Vec::new();
    if fail_count > 0 {
        // Undo ONLY interfaces newly switched by THIS batch; NEVER undo a previously working & managed
        // interface (e.g. MI_03) when a sibling retry (e.g. MI_04) fails!
        for inst in &newly_succeeded {
            if backend
                .restore_inbox_driver(inst)
                .and_then(|()| backend.mark_managed(inst, false))
                .is_ok()
            {
                rolled_back.push(inst.clone());
            } else {
                failed_rollbacks.push(inst.clone());
            }
        }
        // Retry rollback ONLY for newly-managed failing interfaces that still bear `10RemoteHubManaged=1`
        // (e.g., Step 3 failed after WinUSB switched and inline restore also failed).
        if let Ok(still_managed) = backend.list_managed_instances_checked() {
            for inst in targets {
                let was_prior = prior_managed.iter().any(|m| m.eq_ignore_ascii_case(inst));
                if !succeeded.contains(inst)
                    && !was_prior
                    && still_managed.iter().any(|m| m.eq_ignore_ascii_case(inst))
                {
                    if backend
                        .restore_inbox_driver(inst)
                        .and_then(|()| backend.mark_managed(inst, false))
                        .is_ok()
                    {
                        rolled_back.push(inst.clone());
                    } else {
                        failed_rollbacks.push(inst.clone());
                    }
                }
            }
        }
    }
    BatchTakeoverReport {
        outcomes,
        ok_count,
        fail_count,
        need_replug_any,
        newly_succeeded,
        rolled_back,
        failed_rollbacks,
    }
}

#[cfg(any(target_os = "windows", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ConfirmationOutcome {
    Confirmed,
    Reverted,
    TimedOut,
}

/// V0.3.2 safety-net parity (`win_usb_driver.py:786-845`):
/// After switching a USB receiver to WinUSB, wait up to `confirm_seconds` (the app passes 30 s) for the
/// desktop UI to write `keep` into `confirm_file`. If the user clicks revert OR does not confirm
/// in time (e.g. keyboard/mouse was affected), automatically restore EVERY switched interface!
/// Returns `(outcome, rolled_back, failed_rollbacks)`; failed interfaces keep `10RemoteHubManaged=1`.
#[cfg(any(target_os = "windows", test))]
fn await_takeover_confirmation<F>(
    backend: &mut dyn remotehub_hal_windows::WinUsbBackend,
    targets: &[String],
    confirm_file: &Path,
    stage_file: Option<&Path>,
    confirm_seconds: u64,
    mut sleep_ms: F,
) -> (ConfirmationOutcome, Vec<String>, Vec<String>)
where
    F: FnMut(u64),
{
    if let Some(sf) = stage_file {
        let _ = std::fs::write(sf, format!("awaiting_confirm:{confirm_seconds}"));
    }
    let steps = (confirm_seconds.saturating_mul(4)).max(1);
    let mut answer = String::new();
    for _ in 0..steps {
        if let Ok(raw) = std::fs::read_to_string(confirm_file) {
            let trimmed = raw.trim().to_ascii_lowercase();
            if trimmed == "keep" || trimmed == "revert" {
                answer = trimmed;
                break;
            }
        }
        sleep_ms(250);
    }
    if answer == "keep" {
        return (ConfirmationOutcome::Confirmed, Vec::new(), Vec::new());
    }
    let mut rolled_back = Vec::new();
    let mut failed_rollbacks = Vec::new();
    for inst in targets {
        if backend
            .restore_inbox_driver(inst)
            .and_then(|()| backend.mark_managed(inst, false))
            .is_ok()
        {
            rolled_back.push(inst.clone());
        } else {
            failed_rollbacks.push(inst.clone());
        }
    }
    let outcome = if answer == "revert" {
        ConfirmationOutcome::Reverted
    } else {
        ConfirmationOutcome::TimedOut
    };
    (outcome, rolled_back, failed_rollbacks)
}

#[cfg(any(target_os = "windows", test))]
fn format_confirmation_rollback_message(
    outcome: ConfirmationOutcome,
    confirm_seconds: u64,
    rolled_back: &[String],
    failed_rollbacks: &[String],
) -> String {
    if failed_rollbacks.is_empty() {
        if outcome == ConfirmationOutcome::Reverted {
            "已按你的选择恢复系统默认驱动。".to_string()
        } else {
            format!("{confirm_seconds} 秒内未确认，为保护键盘与系统已自动恢复默认驱动。")
        }
    } else {
        let prefix = if outcome == ConfirmationOutcome::Reverted {
            "恢复系统默认驱动未完全成功"
        } else {
            "超时自动回滚默认驱动未完全成功"
        };
        format!(
            "{prefix}（已恢复 {} 项，失败 {} 项），已保留管理标记；请拔插设备后在设置或卸载时重试恢复。",
            rolled_back.len(),
            failed_rollbacks.len()
        )
    }
}

fn main() -> ExitCode {
    let args = Args::parse();
    if args.smoke {
        let payload = json!({
            "ok": true,
            "service": "10RemoteHubDriverService",
            "version": env!("CARGO_PKG_VERSION"),
            "winusb_guid": "per-interface (UUIDv5 of the instance ID, same as 0.3.x)",
            "managed_tag": MANAGED_REGISTRY_TAG,
            "vbcable_pack": VBCABLE_PACK_FILENAME,
            "vbcable_sha256": VBCABLE_PACK_SHA256,
            "vbcable_attribution": VBCABLE_ATTRIBUTION,
            "mode": "smoke",
        });
        emit_result(&args.out, &payload);
        return ExitCode::SUCCESS;
    }

    if args.keytap_service {
        #[cfg(target_os = "windows")]
        return match remotehub_hal_windows::run_keytap_service() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                ExitCode::from(1)
            }
        };
        #[cfg(not(target_os = "windows"))]
        return ExitCode::from(2);
    }

    if args.install_keytap || args.uninstall_keytap {
        #[cfg(target_os = "windows")]
        {
            let action = if args.install_keytap { "install_keytap" } else { "uninstall_keytap" };
            let result = if args.install_keytap {
                std::env::current_exe()
                    .map_err(|e| e.to_string())
                    .and_then(|exe| remotehub_hal_windows::install_keytap(&exe))
                    .map(|restart| json!({ "ok": true, "action": action, "restart_required": restart }))
            } else {
                remotehub_hal_windows::uninstall_keytap()
                    .map(|()| json!({ "ok": true, "action": action, "restart_required": false }))
            };
            let (payload, code) = match result {
                // 3: installed, Windows must restart before BthPort logs key payloads.
                Ok(p) if p["restart_required"] == true => (p, ExitCode::from(3)),
                Ok(p) => (p, ExitCode::SUCCESS),
                Err(e) if args.best_effort => (json!({ "ok": false, "action": action, "message": e }), ExitCode::SUCCESS),
                Err(e) => (json!({ "ok": false, "action": action, "message": e }), ExitCode::from(1)),
            };
            emit_result(&args.out, &payload);
            return code;
        }
        #[cfg(not(target_os = "windows"))]
        return ExitCode::from(2);
    }

    if args.install_vbcable {
        #[cfg(target_os = "windows")]
        {
            use std::process::Command;
            use std::time::{Duration, Instant};

            if remotehub_hal_windows::is_vbcable_installed() {
                let payload = json!({
                    "ok": true,
                    "action": "install_vbcable",
                    "already_installed": true,
                    "installed_live": true,
                    "need_reboot": false,
                    "restored_defaults_count": 0,
                    "attribution": VBCABLE_ATTRIBUTION,
                    "message": "虚拟麦克风（VB-CABLE，来自 www.vb-cable.com 捐赠软件）已安装就绪，无需重复安装。",
                });
                emit_result(&args.out, &payload);
                return ExitCode::SUCCESS;
            }

            let exe_dir = std::env::current_exe()
                .ok()
                .and_then(|p| p.parent().map(Path::to_path_buf));
            let zip_path = resolve_vbcable_zip_path(args.vbcable_zip.as_deref(), exe_dir.as_deref());
            if !zip_path.is_file() {
                let payload = json!({
                    "ok": false,
                    "action": "install_vbcable",
                    "already_installed": false,
                    "installed_live": false,
                    "need_reboot": false,
                    "attribution": VBCABLE_ATTRIBUTION,
                    "message": "未找到内置的虚拟麦克风安装包，请重新运行官方安装程序或访问 www.vb-cable.com 下载。",
                });
                emit_result(&args.out, &payload);
                return ExitCode::from(2);
            }

            match sha256_hex_file(&zip_path) {
                Ok(actual) if actual.eq_ignore_ascii_case(VBCABLE_PACK_SHA256) => {}
                Ok(actual) => {
                    let payload = json!({
                        "ok": false,
                        "action": "install_vbcable",
                        "attribution": VBCABLE_ATTRIBUTION,
                        "expected_sha256": VBCABLE_PACK_SHA256,
                        "actual_sha256": actual,
                        "message": "内置虚拟麦克风安装包完整性校验未通过，已停止安装以保证系统安全。",
                    });
                    emit_result(&args.out, &payload);
                    return ExitCode::from(2);
                }
                Err(err) => {
                    let payload = json!({
                        "ok": false,
                        "action": "install_vbcable",
                        "attribution": VBCABLE_ATTRIBUTION,
                        "message": err,
                    });
                    emit_result(&args.out, &payload);
                    return ExitCode::from(2);
                }
            }

            let extract_guard = match create_vbcable_extract_dir(&zip_path) {
                Ok(g) => g,
                Err(err) => {
                    let payload = json!({
                        "ok": false,
                        "action": "install_vbcable",
                        "attribution": VBCABLE_ATTRIBUTION,
                        "message": err,
                    });
                    emit_result(&args.out, &payload);
                    return ExitCode::from(2);
                }
            };

            if let Err(err) = extract_zip_archive(&zip_path, &extract_guard.0) {
                let payload = json!({
                    "ok": false,
                    "action": "install_vbcable",
                    "attribution": VBCABLE_ATTRIBUTION,
                    "message": err,
                });
                emit_result(&args.out, &payload);
                return ExitCode::from(2);
            }

            // Snapshot original non-VB-CABLE default speakers & microphone BEFORE driver install.
            let audio_snap = remotehub_hal_windows::snapshot_default_audio_endpoints();
            let setup_exe = extract_guard.0.join("VBCABLE_Setup_x64.exe");

            let mut child = match Command::new(&setup_exe)
                .args(["-i", "-h"])
                .current_dir(&extract_guard.0)
                .spawn()
            {
                Ok(c) => c,
                Err(e) => {
                    let payload = json!({
                        "ok": false,
                        "action": "install_vbcable",
                        "attribution": VBCABLE_ATTRIBUTION,
                        "message": format!("无法启动 VB-CABLE 安装程序：{e}"),
                    });
                    emit_result(&args.out, &payload);
                    return ExitCode::from(2);
                }
            };

            let deadline = Instant::now() + Duration::from_secs(90);
            let mut timed_out = false;
            let mut exit_code: Option<i32> = None;
            loop {
                match child.try_wait() {
                    Ok(Some(status)) => {
                        exit_code = status.code();
                        break;
                    }
                    Ok(None) => {
                        if Instant::now() >= deadline {
                            timed_out = true;
                            let _ = child.kill();
                            let _ = child.wait();
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                    Err(_) => break,
                }
            }

            // Protect original Windows default speakers & mic across async PnP audio endpoint arrival.
            // Determine exit code from the FINAL verified per-role state (so an intermediate failure that
            // succeeds on retry reports clean success, while any remaining unverified/failed role returns 3).
            let mut restore_attempted = 0usize;
            let mut restored_total = 0usize;
            let mut final_restore_failed = 0usize;
            let mut installed_live = false;
            let mut live_rounds = 0usize;
            for _ in 0..10 {
                let res = remotehub_hal_windows::restore_default_audio_endpoints_if_hijacked(&audio_snap);
                restore_attempted += res.attempted;
                restored_total += res.restored;
                final_restore_failed = res.failed;
                if remotehub_hal_windows::is_vbcable_installed() {
                    installed_live = true;
                    live_rounds += 1;
                    if live_rounds >= 4 && final_restore_failed == 0 {
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(500));
            }
            drop(extract_guard);

            // Standard Windows success codes: 0 (ERROR_SUCCESS), 3010 (ERROR_SUCCESS_REBOOT_REQUIRED)
            let setup_ok = !timed_out && matches!(exit_code, Some(0) | Some(3010));
            let ok = installed_live || setup_ok;
            let need_reboot = ok && !installed_live;
            let audio_note = if final_restore_failed > 0 {
                "但系统默认音频还原时有部分角色未成功或状态未知，请在 Windows 声音设置中检查默认扬声器与麦克风"
            } else {
                "并已保留你原有的系统默认扬声器与麦克风"
            };
            let message = if timed_out {
                "虚拟麦克风安装等待超时，请确认系统驱动授权弹窗后重试，或稍后在「通用设置」中再次安装。".to_string()
            } else if installed_live {
                format!("虚拟麦克风（VB-CABLE，来自 www.vb-cable.com 捐赠软件）已安装就绪，{audio_note}。")
            } else if setup_ok {
                format!("虚拟麦克风（VB-CABLE，来自 www.vb-cable.com 捐赠软件）驱动已安装完成，重启一次电脑后即可自动生效（{audio_note}）。")
            } else {
                format!(
                    "虚拟麦克风安装未完成（退出码 {}），可稍后在「通用设置」中一键重试或访问 www.vb-cable.com 手动安装。",
                    exit_code.unwrap_or(-1)
                )
            };

            let payload = json!({
                "ok": ok && final_restore_failed == 0,
                "driver_ok": ok,
                "audio_restore_ok": final_restore_failed == 0,
                "action": "install_vbcable",
                "already_installed": false,
                "installed_live": installed_live,
                "need_reboot": need_reboot,
                "setup_exit_code": exit_code,
                "timed_out": timed_out,
                "restored_defaults_attempted": restore_attempted,
                "restored_defaults_count": restored_total,
                "restored_defaults_failed": final_restore_failed,
                "attribution": VBCABLE_ATTRIBUTION,
                "message": message,
            });
            emit_result(&args.out, &payload);
            return if !ok {
                ExitCode::from(2)
            } else if final_restore_failed > 0 {
                // Distinct exit code 3: VB-CABLE installed, but final default audio role restore failed/unverified.
                ExitCode::from(3)
            } else {
                ExitCode::SUCCESS
            };
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = resolve_vbcable_zip_path(args.vbcable_zip.as_deref(), None);
            let payload = json!({
                "ok": true,
                "action": "install_vbcable",
                "platform": std::env::consts::OS,
                "attribution": VBCABLE_ATTRIBUTION,
                "message": "Bundled VB-CABLE installation runs on Windows hosts.",
            });
            emit_result(&args.out, &payload);
            return ExitCode::SUCCESS;
        }
    }

    if args.install_takeover {
        #[cfg(target_os = "windows")]
        {
            use remotehub_hal_windows::{
                LiveWindowsDriverBackend, WinUsbBackend, has_other_keyboard_device,
                is_usb_bt_hci_instance, list_present_usb_instances_checked,
            };
            let mut backend = LiveWindowsDriverBackend;
            let vid = parse_hex_u16(args.vid.as_deref());
            let pid = parse_hex_u16(args.pid.as_deref());
            let present = match list_present_usb_instances_checked("") {
                Ok(list) => list,
                Err(cr) => {
                    let payload = json!({
                        "ok": false,
                        "action": "install_takeover",
                        "message": format!("枚举 Windows USB 设备失败 (ConfigMgr 0x{cr:08X})，已中止驱动切换"),
                        "outcomes": [],
                    });
                    emit_result(&args.out, &payload);
                    return ExitCode::FAILURE;
                }
            };

            let (targets, pair) = match select_takeover_targets(
                &present,
                args.instance.as_deref(),
                vid,
                pid,
                args.interface,
                args.best_effort,
                |id| backend.parent_instance_id(id),
            ) {
                Ok(v) => v,
                Err(msg) => {
                    let payload = json!({
                        "ok": false,
                        "action": "install_takeover",
                        "message": msg,
                        "outcomes": [],
                    });
                    emit_result(&args.out, &payload);
                    return ExitCode::FAILURE;
                }
            };

            let target_label = args
                .instance
                .clone()
                .or_else(|| pair.map(|(v, p)| format!("{v:04X}:{p:04X}")))
                .unwrap_or_else(|| "unknown".to_string());

            if targets.is_empty() {
                let payload = json!({
                    "ok": args.best_effort,
                    "action": "install_takeover",
                    "target": target_label,
                    "targets_found": 0,
                    "message": format!("未检测到已插入的目标 USB 设备（{target_label}），请插入后再试。"),
                    "outcomes": [],
                });
                emit_result(&args.out, &payload);
                return if args.best_effort {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                };
            }

            // Only grant Bluetooth dongle exemptions when BOTH VID:PID matches a verified external
            // BT dongle AND every selected Windows USB target actually exposes HCI class E0/01/01 (R5-12)!
            let is_bt = pair.is_some_and(|(v, p)| is_known_bt_dongle(v, p))
                && !targets.is_empty()
                && targets.iter().all(|t| is_usb_bt_hci_instance(t));

            // Safety guard: before taking over a generic non-0416 HID USB device (not a verified BT HCI dongle),
            // verify the user still has at least one other keyboard attached!
            if let Some((v, p)) = pair {
                if (v, p) != (0x0416, 0x0602) && !is_bt && !has_other_keyboard_device(v, p) {
                    let payload = json!({
                        "ok": false,
                        "action": "install_takeover",
                        "target": target_label,
                        "message": "为防止失去电脑键盘输入，未检测到其他可用键盘时已阻止接管该 USB HID 设备。",
                        "outcomes": [],
                    });
                    emit_result(&args.out, &payload);
                    return ExitCode::FAILURE;
                }
            }

            let report = takeover_batch_with_rollback(&mut backend, &targets);
            let all_ok = report.fail_count == 0 && report.ok_count > 0;
            if all_ok && !args.best_effort && !is_bt && !report.newly_succeeded.is_empty() {
                if let Some(ref confirm_path) = args.confirm_file {
                    let secs = args.confirm_seconds.max(1);
                    let (conf, rolled, failed_rollbacks) = await_takeover_confirmation(
                        &mut backend,
                        &report.newly_succeeded,
                        confirm_path,
                        args.stage_file.as_deref(),
                        secs,
                        |ms| std::thread::sleep(std::time::Duration::from_millis(ms)),
                    );
                    if conf != ConfirmationOutcome::Confirmed {
                        let msg = format_confirmation_rollback_message(
                            conf,
                            secs,
                            &rolled,
                            &failed_rollbacks,
                        );
                        let payload = json!({
                            "ok": false,
                            "action": "install_takeover",
                            "target": target_label,
                            "targets_found": targets.len(),
                            "rolled_back": rolled,
                            "failed_rollbacks": failed_rollbacks,
                            "confirmation": if conf == ConfirmationOutcome::Reverted { "reverted" } else { "timed_out" },
                            "message": msg,
                            "outcomes": report.outcomes,
                        });
                        emit_result(&args.out, &payload);
                        return ExitCode::FAILURE;
                    }
                } else {
                    // Interactive non-best-effort takeover MUST confirm via `--confirm-file`;
                    // omitting it MUST NOT bypass the safety rollback!
                    let mut rolled = Vec::new();
                    let mut failed_rollbacks = Vec::new();
                    for inst in &report.newly_succeeded {
                        if backend
                            .restore_inbox_driver(inst)
                            .and_then(|()| backend.mark_managed(inst, false))
                            .is_ok()
                        {
                            rolled.push(inst.clone());
                        } else {
                            failed_rollbacks.push(inst.clone());
                        }
                    }
                    let msg = if failed_rollbacks.is_empty() {
                        format!(
                            "未提供安全确认文件路径（--confirm-file），已自动回滚 {} 个已切换接口至系统默认驱动。",
                            rolled.len()
                        )
                    } else {
                        format!(
                            "未提供安全确认文件路径（--confirm-file），自动回滚时仍有 {} 个接口未恢复（已恢复 {} 项），已保留管理标记。",
                            failed_rollbacks.len(),
                            rolled.len()
                        )
                    };
                    let payload = json!({
                        "ok": false,
                        "action": "install_takeover",
                        "target": target_label,
                        "targets_found": targets.len(),
                        "rolled_back": rolled,
                        "failed_rollbacks": failed_rollbacks,
                        "confirmation": "missing_confirm_file",
                        "message": msg,
                        "outcomes": report.outcomes,
                    });
                    emit_result(&args.out, &payload);
                    return ExitCode::FAILURE;
                }
            }
            let message = if !all_ok {
                if !report.failed_rollbacks.is_empty() {
                    format!(
                        "驱动切换失败（失败 {} 项），自动回滚时仍有 {} 个接口未恢复（已恢复 {} 项），已保留管理标记；请拔插设备后在设置或卸载时重试恢复。",
                        report.fail_count,
                        report.failed_rollbacks.len(),
                        report.rolled_back.len()
                    )
                } else if !report.rolled_back.is_empty() {
                    format!(
                        "驱动切换部分失败（失败 {} 项），已自动回滚 {} 个已切换接口至系统默认驱动，请重新插拔设备后再试。",
                        report.fail_count,
                        report.rolled_back.len()
                    )
                } else {
                    format!(
                        "驱动切换未成功（成功 {} 项，失败 {} 项），请确认管理员权限并重新插拔设备后重试。",
                        report.ok_count, report.fail_count
                    )
                }
            } else if report.need_replug_any {
                format!(
                    "已为指定设备绑定官方 WinUSB（{} 个接口），但接口尚未可打开；请拔下设备重新插入一次后再点击「重新检测」。",
                    report.ok_count
                )
            } else {
                format!(
                    "已接管这个设备，并确认可以正常读取（{} 个接口均已就绪）。",
                    report.ok_count
                )
            };
            let payload = json!({
                "ok": all_ok,
                "action": "install_takeover",
                "target": target_label,
                "targets_found": targets.len(),
                "need_replug": report.need_replug_any,
                "rolled_back": report.rolled_back,
                "failed_rollbacks": report.failed_rollbacks,
                "message": message,
                "outcomes": report.outcomes,
            });
            emit_result(&args.out, &payload);
            return if all_ok {
                ExitCode::SUCCESS
            } else if args.best_effort {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            };
        }
        #[cfg(not(target_os = "windows"))]
        {
            let payload = json!({
                "ok": true,
                "action": "install_takeover",
                "platform": std::env::consts::OS,
                "message": "Live WinUSB takeover runs on Windows hosts.",
            });
            emit_result(&args.out, &payload);
            return ExitCode::SUCCESS;
        }
    }

    if args.uninstall_restore {
        #[cfg(target_os = "windows")]
        {
            use remotehub_hal_windows::{
                LiveWindowsDriverBackend, WinUsbBackend, list_present_usb_instances_checked,
            };
            let mut backend = LiveWindowsDriverBackend;
            let vid = parse_hex_u16(args.vid.as_deref());
            let pid = parse_hex_u16(args.pid.as_deref());
            let managed = match backend.list_managed_instances_checked() {
                Ok(m) => m,
                Err(err) => {
                    let payload = json!({
                        "ok": false,
                        "action": "uninstall_restore",
                        "restored": [],
                        "message": format!("无法确认已接管驱动清单，已拒绝误报恢复完成：{err}"),
                    });
                    emit_result(&args.out, &payload);
                    return ExitCode::FAILURE;
                }
            };
            let present_all = match list_present_usb_instances_checked("") {
                Ok(v) => v,
                Err(cr) => {
                    let payload = json!({
                        "ok": false,
                        "action": "uninstall_restore",
                        "restored": [],
                        "message": format!("枚举当前已连接 USB 设备失败 (ConfigMgr 0x{cr:08X})，请重试恢复。"),
                    });
                    emit_result(&args.out, &payload);
                    return ExitCode::FAILURE;
                }
            };
            let present_winusb: Vec<String> = present_all
                .into_iter()
                .filter(|inst| {
                    backend.is_guid_interface_active(inst, &interface_guid_for(inst))
                        || backend.is_guid_interface_active(inst, LEGACY_SHARED_INTERFACE_GUID)
                })
                .collect();

            let targets = match select_restore_targets(
                &managed,
                &present_winusb,
                &RestoreQuery {
                    requested_instance: args.instance.as_deref(),
                    vid,
                    pid,
                    all_managed: args.all_managed,
                    best_effort: args.best_effort,
                },
                |id| backend.parent_instance_id(id),
            ) {
                Ok(v) => v,
                Err(msg) => {
                    let payload = json!({
                        "ok": false,
                        "action": "uninstall_restore",
                        "restored": [],
                        "message": msg,
                    });
                    emit_result(&args.out, &payload);
                    return ExitCode::FAILURE;
                }
            };

            if targets.is_empty() {
                let payload = json!({
                    "ok": args.best_effort,
                    "action": "uninstall_restore",
                    "restored": [],
                    "message": "当前没有需要恢复的指定 WinUSB 设备（请确认目标设备已插入电脑）。",
                });
                emit_result(&args.out, &payload);
                return if args.best_effort {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::FAILURE
                };
            }

            let results: Vec<(String, Result<(), _>)> = targets
                .into_iter()
                .map(|inst| {
                    let r = backend
                        .restore_inbox_driver(&inst)
                        .and_then(|()| backend.mark_managed(&inst, false));
                    (inst, r)
                })
                .collect();

            let ok_count = results.iter().filter(|(_, r)| r.is_ok()).count();
            let fail_count = results.len() - ok_count;
            let rows: Vec<_> = results
                .into_iter()
                .map(|(inst, r)| {
                    json!({
                        "instance": inst,
                        "ok": r.is_ok(),
                        "error": r.err().map(|e| e.to_string()),
                    })
                })
                .collect();
            let all_ok = fail_count == 0;
            let message = if all_ok {
                format!("已恢复指定设备的 {ok_count} 个接口至系统默认驱动并验证重新上线。")
            } else {
                format!(
                    "恢复未全部完成（成功 {ok_count} 项，失败 {fail_count} 项），请拔插设备后重试。"
                )
            };
            let payload = json!({
                "ok": all_ok,
                "action": "uninstall_restore",
                "message": message,
                "restored": rows,
            });
            emit_result(&args.out, &payload);
            return if all_ok {
                ExitCode::SUCCESS
            } else if args.best_effort {
                ExitCode::from(2)
            } else {
                ExitCode::FAILURE
            };
        }
        #[cfg(not(target_os = "windows"))]
        {
            let payload = json!({
                "ok": true,
                "action": "uninstall_restore",
                "platform": std::env::consts::OS,
                "message": "Live WinUSB restore runs on Windows hosts.",
            });
            emit_result(&args.out, &payload);
            return ExitCode::SUCCESS;
        }
    }

    println!(
        "10RemoteHubDriverService v{} ready.",
        env!("CARGO_PKG_VERSION")
    );
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mock_parent(id: &str) -> Option<String> {
        if id.contains("PORTA") {
            Some("USB\\VID_0416&PID_0602\\PORTA".to_string())
        } else if id.contains("PORTB") {
            Some("USB\\VID_0416&PID_0602\\PORTB".to_string())
        } else {
            None
        }
    }

    /// 2026-12-07: exclusive keyboard reading needs ONE exact interface (`MI_02`), never the MI_00
    /// rule that the Bluetooth-dongle path uses.
    #[test]
    fn explicit_interface_selects_only_that_composite_child() {
        let present = vec![
            r"USB\VID_1915&PID_1025\6&17563275&0&4".to_string(),
            r"USB\VID_1915&PID_1025&MI_00\7&1&0&0000".to_string(),
            r"USB\VID_1915&PID_1025&MI_02\7&1&0&0002".to_string(),
            r"USB\VID_1915&PID_1025&MI_03\7&1&0&0003".to_string(),
        ];
        let (targets, pair) = select_takeover_targets(
            &present,
            None,
            Some(0x1915),
            Some(0x1025),
            Some(2),
            false,
            |_| None,
        )
        .unwrap();
        assert_eq!(pair, Some((0x1915, 0x1025)));
        assert_eq!(
            targets,
            vec![r"USB\VID_1915&PID_1025&MI_02\7&1&0&0002".to_string()]
        );
    }

    #[test]
    fn takeover_and_restore_strictly_scope_to_selected_instance_and_refuse_unscoped() {
        let present = vec![
            "USB\\VID_0416&PID_0602&MI_03\\PORTA_3".to_string(),
            "USB\\VID_0416&PID_0602&MI_04\\PORTA_4".to_string(),
            "USB\\VID_0416&PID_0602&MI_03\\PORTB_3".to_string(),
            "USB\\VID_0416&PID_0602&MI_04\\PORTB_4".to_string(),
        ];

        // 1. Unscoped interactive takeover MUST be refused
        assert!(select_takeover_targets(&present, None, None, None, None, false, mock_parent).is_err());

        // 2. Two plugged-in 0416:0602 devices without --instance MUST be refused interactively
        assert!(
            select_takeover_targets(&present, None, Some(0x0416), Some(0x0602), None, false, mock_parent)
                .is_err()
        );

        // 3. Explicit --instance for PORTA targets ONLY PORTA's MI_03 and MI_04 (never PORTB!)
        let (scoped, pair) = select_takeover_targets(
            &present,
            Some("USB\\VID_0416&PID_0602\\PORTA"),
            Some(0x0416),
            Some(0x0602),
            None,
            false,
            mock_parent,
        )
        .unwrap();
        assert_eq!(pair, Some((0x0416, 0x0602)));
        assert_eq!(
            scoped,
            vec![
                "USB\\VID_0416&PID_0602&MI_03\\PORTA_3".to_string(),
                "USB\\VID_0416&PID_0602&MI_04\\PORTA_4".to_string(),
            ]
        );

        // 4. Unscoped interactive restore (without --instance / --vid / --all-managed) MUST be refused
        assert!(
            select_restore_targets(
                &present,
                &[],
                &RestoreQuery {
                    requested_instance: None,
                    vid: None,
                    pid: None,
                    all_managed: false,
                    best_effort: false,
                },
                mock_parent,
            )
            .is_err()
        );

        // 5. Explicit --instance restore touches ONLY PORTA (never PORTB!)
        let restored = select_restore_targets(
            &present,
            &[],
            &RestoreQuery {
                requested_instance: Some("USB\\VID_0416&PID_0602\\PORTA"),
                vid: None,
                pid: None,
                all_managed: false,
                best_effort: false,
            },
            mock_parent,
        )
        .unwrap();
        assert_eq!(
            restored,
            vec![
                "USB\\VID_0416&PID_0602&MI_03\\PORTA_3".to_string(),
                "USB\\VID_0416&PID_0602&MI_04\\PORTA_4".to_string(),
            ]
        );

        // 6. Explicit --all-managed restores all managed devices (for NSIS uninstall)
        let all = select_restore_targets(
            &present,
            &[],
            &RestoreQuery {
                requested_instance: None,
                vid: None,
                pid: None,
                all_managed: true,
                best_effort: true,
            },
            mock_parent,
        )
        .unwrap();
        assert_eq!(all.len(), 4);

        // 7. Known Bluetooth dongles are recognized distinctly from generic HID receivers
        assert!(is_known_bt_dongle(0x0BDA, 0xB761));
        assert!(is_known_bt_dongle(0x0BDA, 0x8771));
        assert!(!is_known_bt_dongle(0x0416, 0x0602));
    }

    #[test]
    fn partial_multi_interface_takeover_failure_rolls_back_completed_interfaces() {
        use remotehub_hal_windows::{WinUsbBackend, WinUsbError};
        use std::collections::BTreeSet;

        #[derive(Default)]
        struct PartialFailBackend {
            managed: BTreeSet<String>,
            restored: Vec<String>,
        }
        impl WinUsbBackend for PartialFailBackend {
            fn write_interface_guid(&mut self, _: &str, _: &str) -> Result<(), WinUsbError> { Ok(()) }
            fn mark_managed(&mut self, id: &str, m: bool) -> Result<(), WinUsbError> {
                if m { self.managed.insert(id.into()); } else { self.managed.remove(id); }
                Ok(())
            }
            fn install_inbox_winusb(&mut self, id: &str) -> Result<bool, WinUsbError> {
                if id.contains("MI_04") {
                    return Err(WinUsbError::InstallFailed { code: 5, detail: "access denied".into() });
                }
                Ok(false)
            }
            fn is_guid_interface_active(&self, _: &str, _: &str) -> bool { true }
            fn restart_devnode(&mut self, _: &str) -> Result<(), WinUsbError> { Ok(()) }
            fn parent_instance_id(&self, _: &str) -> Option<String> { None }
            fn verify_usb_open(&self, _: &str) -> bool { true }
            fn list_managed_instances(&self) -> Vec<String> { self.managed.iter().cloned().collect() }
            fn restore_inbox_driver(&mut self, id: &str) -> Result<(), WinUsbError> {
                self.restored.push(id.into());
                Ok(())
            }
        }

        let mut backend = PartialFailBackend::default();
        let targets = vec![
            "USB\\VID_0416&PID_0602&MI_03\\PORTA_3".to_string(),
            "USB\\VID_0416&PID_0602&MI_04\\PORTA_4".to_string(),
        ];
        let report = takeover_batch_with_rollback(&mut backend, &targets);
        assert_eq!(report.ok_count, 1);
        assert_eq!(report.fail_count, 1);
        assert_eq!(report.outcomes.len(), 2);
        assert!(!report.need_replug_any);
        assert_eq!(report.rolled_back, vec!["USB\\VID_0416&PID_0602&MI_03\\PORTA_3".to_string()]);
        assert_eq!(backend.restored, vec!["USB\\VID_0416&PID_0602&MI_03\\PORTA_3".to_string()]);
        assert!(!backend.managed.contains("USB\\VID_0416&PID_0602&MI_03\\PORTA_3"));
    }

    #[test]
    fn vbcable_zip_resolution_and_sha256_integrity_check() {
        assert_eq!(VBCABLE_PACK_SHA256.len(), 64);
        assert!(VBCABLE_ATTRIBUTION.contains("www.vb-cable.com"));
        assert_eq!(
            sha256_hex_bytes(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let dir = std::env::temp_dir().join(format!("10rh-vbcable-test-{}", std::process::id()));
        let vbc_dir = dir.join("vbcable");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&vbc_dir).unwrap();
        let zip_file = vbc_dir.join(VBCABLE_PACK_FILENAME);
        std::fs::write(&zip_file, b"abc").unwrap();

        assert_eq!(resolve_vbcable_zip_path(None, Some(&dir)), zip_file);
        assert_eq!(
            sha256_hex_file(&zip_file).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let explicit = PathBuf::from("/custom/pack.zip");
        assert_eq!(resolve_vbcable_zip_path(Some(&explicit), Some(&dir)), explicit);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn step3_failure_on_second_interface_rolls_back_both_and_best_effort_skips_multi_device() {
        use remotehub_hal_windows::{WinUsbBackend, WinUsbError};
        use std::collections::BTreeSet;

        // 1. Best-effort installer mode MUST NOT silently take over 2 physical 0416:0602 receivers!
        let present = vec![
            "USB\\VID_0416&PID_0602&MI_03\\PORTA_3".to_string(),
            "USB\\VID_0416&PID_0602&MI_04\\PORTA_4".to_string(),
            "USB\\VID_0416&PID_0602&MI_03\\PORTB_3".to_string(),
            "USB\\VID_0416&PID_0602&MI_04\\PORTB_4".to_string(),
        ];
        let (be_targets, _) = select_takeover_targets(
            &present,
            None,
            Some(0x0416),
            Some(0x0602),
            None,
            true,
            mock_parent,
        )
        .unwrap();
        assert!(be_targets.is_empty());

        // 2. Second interface fails AFTER install_inbox_winusb (during Step 3 write_interface_guid):
        //    BOTH MI_03 and MI_04 MUST be restored and unmanaged!
        #[derive(Default)]
        struct Step3FailSecondBackend {
            managed: BTreeSet<String>,
            on_winusb: BTreeSet<String>,
            restored: Vec<String>,
        }
        impl WinUsbBackend for Step3FailSecondBackend {
            fn write_interface_guid(&mut self, id: &str, _: &str) -> Result<(), WinUsbError> {
                // Succeed on Step 1; fail on Step 3 AFTER MI_04 has already been switched to WinUSB!
                if id.contains("MI_04") && self.on_winusb.contains(id) {
                    return Err(WinUsbError::InstallFailed {
                        code: 5,
                        detail: "post-install guid write denied".into(),
                    });
                }
                Ok(())
            }
            fn mark_managed(&mut self, id: &str, m: bool) -> Result<(), WinUsbError> {
                if m {
                    self.managed.insert(id.into());
                } else {
                    self.managed.remove(id);
                }
                Ok(())
            }
            fn install_inbox_winusb(&mut self, id: &str) -> Result<bool, WinUsbError> {
                self.on_winusb.insert(id.into());
                Ok(false)
            }
            fn is_guid_interface_active(&self, _: &str, _: &str) -> bool {
                true
            }
            fn restart_devnode(&mut self, _: &str) -> Result<(), WinUsbError> {
                Ok(())
            }
            fn parent_instance_id(&self, _: &str) -> Option<String> {
                None
            }
            fn verify_usb_open(&self, _: &str) -> bool {
                true
            }
            fn list_managed_instances(&self) -> Vec<String> {
                self.managed.iter().cloned().collect()
            }
            fn restore_inbox_driver(&mut self, id: &str) -> Result<(), WinUsbError> {
                self.on_winusb.remove(id);
                self.restored.push(id.into());
                Ok(())
            }
        }

        let mut backend = Step3FailSecondBackend::default();
        let targets = vec![
            "USB\\VID_0416&PID_0602&MI_03\\PORTA_3".to_string(),
            "USB\\VID_0416&PID_0602&MI_04\\PORTA_4".to_string(),
        ];
        let report = takeover_batch_with_rollback(&mut backend, &targets);
        assert_eq!(report.fail_count, 1);
        assert!(backend.on_winusb.is_empty(), "neither interface may remain on WinUSB");
        assert!(backend.managed.is_empty(), "neither interface may remain managed");
        assert!(backend.restored.contains(&targets[0]));
        assert!(backend.restored.contains(&targets[1]));

        // 3. 20-second unattended confirmation safety-net: Keep / Revert / Timeout auto-rollback!
        let dir = std::env::temp_dir().join(format!("10rh-confirm-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cf = dir.join("confirm.txt");
        let sf = dir.join("stage.txt");

        // 3a. Timeout without user answer -> auto-rollback every interface!
        let mut b_timeout = Step3FailSecondBackend::default();
        for t in &targets {
            b_timeout.on_winusb.insert(t.clone());
            b_timeout.managed.insert(t.clone());
        }
        let (out_to, rolled_to, failed_to) =
            await_takeover_confirmation(&mut b_timeout, &targets, &cf, Some(&sf), 2, |_| {});
        assert_eq!(out_to, ConfirmationOutcome::TimedOut);
        assert_eq!(rolled_to, targets);
        assert!(failed_to.is_empty());
        assert!(b_timeout.on_winusb.is_empty());
        assert!(b_timeout.managed.is_empty());
        assert_eq!(std::fs::read_to_string(&sf).unwrap(), "awaiting_confirm:2");

        // 3b. Explicit "revert" -> rolls back every interface!
        let mut b_rev = Step3FailSecondBackend::default();
        for t in &targets {
            b_rev.on_winusb.insert(t.clone());
            b_rev.managed.insert(t.clone());
        }
        std::fs::write(&cf, "revert").unwrap();
        let (out_rev, rolled_rev, failed_rev) =
            await_takeover_confirmation(&mut b_rev, &targets, &cf, None, 20, |_| {});
        assert_eq!(out_rev, ConfirmationOutcome::Reverted);
        assert_eq!(rolled_rev, targets);
        assert!(failed_rev.is_empty());
        assert!(b_rev.on_winusb.is_empty());

        // 3c. Explicit "keep" -> keeps WinUSB intact (0 rollbacks)!
        let mut b_keep = Step3FailSecondBackend::default();
        for t in &targets {
            b_keep.on_winusb.insert(t.clone());
            b_keep.managed.insert(t.clone());
        }
        std::fs::write(&cf, "keep").unwrap();
        let (out_keep, rolled_keep, failed_keep) =
            await_takeover_confirmation(&mut b_keep, &targets, &cf, None, 20, |_| {});
        assert_eq!(out_keep, ConfirmationOutcome::Confirmed);
        assert!(rolled_keep.is_empty());
        assert!(failed_keep.is_empty());
        assert_eq!(b_keep.on_winusb.len(), 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_rollback_preserves_managed_tag_and_reports_truthful_message() {
        use remotehub_hal_windows::{WinUsbBackend, WinUsbError};
        use std::collections::BTreeSet;

        #[derive(Default)]
        struct RestoreFailsSecondBackend {
            bound: BTreeSet<String>,
            managed: BTreeSet<String>,
            fail_restore_second: bool,
        }

        impl WinUsbBackend for RestoreFailsSecondBackend {
            fn write_interface_guid(&mut self, id: &str, _: &str) -> Result<(), WinUsbError> {
                if id == "second" && self.bound.contains(id) {
                    return Err(WinUsbError::InstallFailed {
                        code: 5,
                        detail: "mock post-install GUID write failure".into(),
                    });
                }
                Ok(())
            }
            fn mark_managed(&mut self, id: &str, enabled: bool) -> Result<(), WinUsbError> {
                if enabled {
                    self.managed.insert(id.into());
                } else {
                    self.managed.remove(id);
                }
                Ok(())
            }
            fn install_inbox_winusb(&mut self, id: &str) -> Result<bool, WinUsbError> {
                self.bound.insert(id.into());
                Ok(false)
            }
            fn is_guid_interface_active(&self, id: &str, _: &str) -> bool {
                self.bound.contains(id)
            }
            fn restart_devnode(&mut self, _: &str) -> Result<(), WinUsbError> {
                Ok(())
            }
            fn parent_instance_id(&self, _: &str) -> Option<String> {
                None
            }
            fn verify_usb_open(&self, id: &str) -> bool {
                self.bound.contains(id)
            }
            fn list_managed_instances(&self) -> Vec<String> {
                self.managed.iter().cloned().collect()
            }
            fn restore_inbox_driver(&mut self, id: &str) -> Result<(), WinUsbError> {
                if id == "second" && self.fail_restore_second {
                    return Err(WinUsbError::RestoreFailed(
                        "simulated rollback failure".into(),
                    ));
                }
                self.bound.remove(id);
                Ok(())
            }
        }

        let mut backend = RestoreFailsSecondBackend {
            fail_restore_second: true,
            ..Default::default()
        };
        let report = takeover_batch_with_rollback(&mut backend, &["first".into(), "second".into()]);
        assert_eq!(report.fail_count, 1);
        assert_eq!(report.rolled_back, vec!["first".to_string()]);
        assert_eq!(report.failed_rollbacks, vec!["second".to_string()]);
        assert_eq!(backend.bound, BTreeSet::from(["second".to_string()]));
        // Critical P0 regression guard: failed rollback MUST keep `second` managed so retry/uninstall finds it!
        assert_eq!(backend.managed, BTreeSet::from(["second".to_string()]));

        // Subsequent uninstall restore can now find and recover `second` once hardware responds.
        backend.fail_restore_second = false;
        let restored = remotehub_hal_windows::restore_all_managed(&mut backend);
        assert_eq!(restored.len(), 1);
        assert!(restored[0].1.is_ok());
        assert!(backend.bound.is_empty());
        assert!(backend.managed.is_empty());

        // Timeout confirmation where restore fails MUST report failure truthfully (never "已自动恢复默认驱动")
        let dir = std::env::temp_dir().join(format!("10rh-confirm-fail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cf = dir.join("confirm.txt");
        let mut b_fail = RestoreFailsSecondBackend {
            bound: BTreeSet::from(["second".to_string()]),
            managed: BTreeSet::from(["second".to_string()]),
            fail_restore_second: true,
        };
        let (out, rolled, failed) =
            await_takeover_confirmation(&mut b_fail, &["second".into()], &cf, None, 1, |_| {});
        assert_eq!(out, ConfirmationOutcome::TimedOut);
        assert!(rolled.is_empty());
        assert_eq!(failed, vec!["second".to_string()]);
        assert_eq!(b_fail.managed, BTreeSet::from(["second".to_string()]));
        let msg = format_confirmation_rollback_message(out, 1, &rolled, &failed);
        assert!(msg.contains("未完全成功") && msg.contains("失败 1 项"), "{msg}");
        assert!(!msg.contains("已自动恢复默认驱动"), "{msg}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn batch_retry_preserves_previously_managed_mi03_when_mi04_fails() {
        use remotehub_hal_windows::{WinUsbBackend, WinUsbError};
        use std::collections::BTreeSet;

        struct PriorMi03FailMi04 {
            managed: BTreeSet<String>,
            restored: Vec<String>,
        }
        impl WinUsbBackend for PriorMi03FailMi04 {
            fn write_interface_guid(&mut self, _: &str, _: &str) -> Result<(), WinUsbError> {
                Ok(())
            }
            fn mark_managed(&mut self, id: &str, enabled: bool) -> Result<(), WinUsbError> {
                if enabled {
                    self.managed.insert(id.into());
                } else {
                    self.managed.remove(id);
                }
                Ok(())
            }
            fn install_inbox_winusb(&mut self, id: &str) -> Result<bool, WinUsbError> {
                if id == "MI_04" {
                    return Err(WinUsbError::InstallFailed {
                        code: 5,
                        detail: "MI_04 step2 fail".into(),
                    });
                }
                Ok(false)
            }
            fn is_guid_interface_active(&self, id: &str, _: &str) -> bool {
                id == "MI_03"
            }
            fn restart_devnode(&mut self, _: &str) -> Result<(), WinUsbError> {
                Ok(())
            }
            fn parent_instance_id(&self, _: &str) -> Option<String> {
                None
            }
            fn verify_usb_open(&self, id: &str) -> bool {
                id == "MI_03"
            }
            fn list_managed_instances(&self) -> Vec<String> {
                self.managed.iter().cloned().collect()
            }
            fn restore_inbox_driver(&mut self, id: &str) -> Result<(), WinUsbError> {
                self.restored.push(id.into());
                Ok(())
            }
        }

        let mut b = PriorMi03FailMi04 {
            managed: BTreeSet::from(["MI_03".to_string()]),
            restored: Vec::new(),
        };
        let report = takeover_batch_with_rollback(&mut b, &["MI_03".into(), "MI_04".into()]);
        assert_eq!(report.fail_count, 1);
        assert!(b.restored.is_empty(), "previously working MI_03 must NOT be undone when MI_04 fails!");
        assert!(b.managed.contains("MI_03"), "MI_03 must keep its managed tag");
        assert!(!b.managed.contains("MI_04"), "newly failing MI_04 must not remain tagged");

        // R3-14: When prior-managed MI_03 and newly-switched MI_04 BOTH succeed, confirmation timeout
        // using `&report.newly_succeeded` MUST revert ONLY MI_04 and leave working MI_03 intact!
        struct PriorMi03NewMi04Ok {
            managed: BTreeSet<String>,
            restored: Vec<String>,
        }
        impl WinUsbBackend for PriorMi03NewMi04Ok {
            fn write_interface_guid(&mut self, _: &str, _: &str) -> Result<(), WinUsbError> {
                Ok(())
            }
            fn mark_managed(&mut self, id: &str, enabled: bool) -> Result<(), WinUsbError> {
                if enabled {
                    self.managed.insert(id.into());
                } else {
                    self.managed.remove(id);
                }
                Ok(())
            }
            fn install_inbox_winusb(&mut self, _: &str) -> Result<bool, WinUsbError> {
                Ok(false)
            }
            fn is_guid_interface_active(&self, _: &str, _: &str) -> bool {
                true
            }
            fn restart_devnode(&mut self, _: &str) -> Result<(), WinUsbError> {
                Ok(())
            }
            fn parent_instance_id(&self, _: &str) -> Option<String> {
                None
            }
            fn verify_usb_open(&self, _: &str) -> bool {
                true
            }
            fn list_managed_instances(&self) -> Vec<String> {
                self.managed.iter().cloned().collect()
            }
            fn restore_inbox_driver(&mut self, id: &str) -> Result<(), WinUsbError> {
                self.restored.push(id.into());
                Ok(())
            }
        }
        let mut b2 = PriorMi03NewMi04Ok {
            managed: BTreeSet::from(["MI_03".to_string()]),
            restored: Vec::new(),
        };
        let rep2 = takeover_batch_with_rollback(&mut b2, &["MI_03".into(), "MI_04".into()]);
        assert_eq!(rep2.fail_count, 0);
        assert_eq!(rep2.newly_succeeded, vec!["MI_04".to_string()]);
        let dir = std::env::temp_dir().join(format!("r3-conf-only-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cf = dir.join("confirm.txt");
        let (out, rolled, failed) =
            await_takeover_confirmation(&mut b2, &rep2.newly_succeeded, &cf, None, 1, |_| {});
        assert_eq!(out, ConfirmationOutcome::TimedOut);
        assert!(failed.is_empty());
        assert_eq!(rolled, vec!["MI_04".to_string()]);
        assert_eq!(b2.restored, vec!["MI_04".to_string()]);
        assert!(b2.managed.contains("MI_03"), "prior MI_03 must stay intact after confirmation timeout");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn known_bt_dongle_excludes_integrated_radios() {
        assert!(!is_known_bt_dongle(0x8087, 0x0033));
        assert!(!is_known_bt_dongle(0x0CF3, 0xE300));
        assert!(!is_known_bt_dongle(0x0BDA, 0xB85B));
        assert!(!is_known_bt_dongle(0x0BDA, 0xC820));
        // R5-12: TP-Link Wi-Fi adapter (2357:010C) must NOT be treated as a Bluetooth dongle!
        assert!(!is_known_bt_dongle(0x2357, 0x010C));
        assert!(is_known_bt_dongle(0x2357, 0x0604));
        assert!(is_known_bt_dongle(0x0BDA, 0x8771));
        assert!(is_known_bt_dongle(0x0BDA, 0xB761));
        assert!(is_known_bt_dongle(0x0A12, 0x0001));
        assert!(remotehub_hal_windows::has_bt_hci_compatible_id(&[
            "USB\\Class_E0&SubClass_01&Prot_01".to_string()
        ]));
        assert!(!remotehub_hal_windows::has_bt_hci_compatible_id(&[
            "USB\\Class_FF&SubClass_FF&Prot_FF".to_string()
        ]));
    }
}
