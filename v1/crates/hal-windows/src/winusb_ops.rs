//! Six-step official `winusb.inf` takeover and full uninstall restoration state machine.
//!
//! Fixes every root cause encountered in v0.3.1 (issues #1–#8):
//! 1. Pre-write `DeviceInterfaceGUIDs` (a GUID derived from the interface instance ID, see
//!    [`interface_guid_for`]) and `10RemoteHubManaged=1` BEFORE calling `DiInstallDevice`, so
//!    WinUSB registers the GUID on first start.
//! 2. Install Microsoft's inbox `winusb.inf` (100% Microsoft-signed, works with Secure Boot).
//! 3. Post-write verify `DeviceInterfaceGUIDs` in case PnP reset the device key.
//! 4. Verify active GUID interface via `CM_Get_Device_Interface_List`.
//! 5. Restart the child interface (and composite parent if still inactive) automatically.
//! 6. Verify openability, reporting truthful `ChannelHealth` (never faking a green light!).
//! 7. On uninstall, restore every device tagged `10RemoteHubManaged=1` back to inbox HID/BTHUSB.

use remotehub_core::source::{ChannelHealth, HealthCode, SourceStatus, TransportKind};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Shared interface GUID written by 1.0 alphas up to alpha.34. It is a common default that other
/// USB tools also register, and on Windows 11 (seen on 25H2, 2026-11-28) WinUSB then refuses to
/// start on the interface (problem 31, STATUS_DEVICE_CONFIGURATION_ERROR). Only still recognised
/// so interfaces switched by those alphas are restored cleanly; new takeovers use
/// [`interface_guid_for`].
pub const LEGACY_SHARED_INTERFACE_GUID: &str = "{DEE824EF-729B-4A0E-9C14-B7117D33A817}";

/// UUIDv5 namespace 0.3.x used for per-interface GUIDs (`desktop/remotehub/win_usb_driver.py`).
const INTERFACE_GUID_NAMESPACE: uuid::Uuid = uuid::uuid!("7f3b5f4c-9b14-4d6f-9c2c-1052454d4f54");

/// The `DeviceInterfaceGUIDs` value for one interface: UUIDv5 of the upper-cased instance ID, the
/// same value 0.3.x wrote. Unique per interface, so WinUSB never collides with another device's
/// registration, and stable, so a later restore or re-takeover finds the same GUID.
pub fn interface_guid_for(instance_id: &str) -> String {
    let id = instance_id.trim().to_ascii_uppercase();
    format!(
        "{{{}}}",
        uuid::Uuid::new_v5(&INTERFACE_GUID_NAMESPACE, id.as_bytes())
            .hyphenated()
            .to_string()
            .to_ascii_uppercase()
    )
}
pub const MANAGED_REGISTRY_TAG: &str = "10RemoteHubManaged";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum WinUsbError {
    #[error("device instance not found: {0}")]
    DeviceNotFound(String),
    #[error("driver installation failed (win32={code}): {detail}")]
    InstallFailed { code: u32, detail: String },
    #[error("WinUSB GUID interface remained inactive after restart; replug required")]
    InterfaceInactiveNeedReplug,
    #[error("restore failed: {0}")]
    RestoreFailed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeoverOutcome {
    pub instance_id: String,
    pub guid_active: bool,
    pub restarted_child: bool,
    pub restarted_parent: bool,
    pub need_replug: bool,
    pub verified_open: bool,
}

/// Abstract OS backend so the entire 6-step takeover and uninstall-restore logic
/// is exhaustively unit-tested on every OS and invoked via SetupAPI/cfgmgr32 on Windows.
pub trait WinUsbBackend {
    fn write_interface_guid(&mut self, instance_id: &str, guid: &str) -> Result<(), WinUsbError>;
    fn mark_managed(&mut self, instance_id: &str, managed: bool) -> Result<(), WinUsbError>;
    fn install_inbox_winusb(&mut self, instance_id: &str) -> Result<bool /* need_reboot */, WinUsbError>;
    fn is_guid_interface_active(&self, instance_id: &str, guid: &str) -> bool;
    fn restart_devnode(&mut self, instance_id: &str) -> Result<(), WinUsbError>;
    fn parent_instance_id(&self, instance_id: &str) -> Option<String>;
    fn verify_usb_open(&self, instance_id: &str) -> bool;
    fn list_managed_instances(&self) -> Vec<String>;
    /// Fallible ownership inventory query so ConfigMgr/registry failures are NEVER mistaken for an empty set.
    fn list_managed_instances_checked(&self) -> Result<Vec<String>, WinUsbError> {
        Ok(self.list_managed_instances())
    }
    fn restore_inbox_driver(&mut self, instance_id: &str) -> Result<(), WinUsbError>;
}

/// Execute the 6-step verified WinUSB takeover loop for one USB interface instance.
///
/// Rolls back this interface automatically if any step fails after marking it managed
/// or installing WinUSB, so a partial failure never leaves a half-switched/orphaned device.
pub fn takeover_interface(
    backend: &mut dyn WinUsbBackend,
    instance_id: &str,
) -> Result<TakeoverOutcome, WinUsbError> {
    // Remember whether this interface was ALREADY managed before this takeover attempt!
    // If Step 2 fails before driver replacement on an already-managed WinUSB interface
    // Query prior ownership BEFORE modifying any driver state: if the managed inventory cannot be
    // queried, abort immediately so we neither modify the driver nor corrupt ownership tags!
    let prior_managed_list = backend.list_managed_instances_checked()?;
    let was_already_managed = prior_managed_list
        .iter()
        .any(|m| m.eq_ignore_ascii_case(instance_id));

    let guid = interface_guid_for(instance_id);

    // Step 1: Pre-write GUID and tag ownership before DiInstallDevice
    backend.write_interface_guid(instance_id, &guid)?;
    backend.mark_managed(instance_id, true)?;

    // Step 2: Install Microsoft inbox winusb.inf
    let need_reboot = match backend.install_inbox_winusb(instance_id) {
        Ok(r) => r,
        Err(err) => {
            if !was_already_managed {
                let _ = backend.mark_managed(instance_id, false);
            }
            return Err(err);
        }
    };

    // Step 3: Post-write verify GUID (PnP sometimes recreates the Device Parameters key)
    if let Err(err) = backend.write_interface_guid(instance_id, &guid) {
        // Protect previously-managed working interfaces; only roll back newly switched interfaces,
        // and only clear `10RemoteHubManaged=1` when inbox driver restoration actually succeeded.
        if !was_already_managed && backend.restore_inbox_driver(instance_id).is_ok() {
            let _ = backend.mark_managed(instance_id, false);
        }
        return Err(err);
    }

    // Step 4 & 5: Verify active GUID interface; restart child and composite parent if needed
    let mut restarted_child = false;
    let mut restarted_parent = false;
    let mut active = backend.is_guid_interface_active(instance_id, &guid);

    if !active {
        let _ = backend.restart_devnode(instance_id);
        restarted_child = true;
        active = backend.is_guid_interface_active(instance_id, &guid);
    }

    if !active {
        if let Some(parent) = backend.parent_instance_id(instance_id) {
            let _ = backend.restart_devnode(&parent);
            restarted_parent = true;
            active = backend.is_guid_interface_active(instance_id, &guid);
        }
    }

    // Step 6: Verify actual USB openability
    let verified_open = active && backend.verify_usb_open(instance_id);
    let need_replug = need_reboot || !active;

    Ok(TakeoverOutcome {
        instance_id: instance_id.to_string(),
        guid_active: active,
        restarted_child,
        restarted_parent,
        need_replug,
        verified_open,
    })
}

/// Restore every USB interface tagged with `10RemoteHubManaged=1` during uninstallation.
pub fn restore_all_managed(backend: &mut dyn WinUsbBackend) -> Vec<(String, Result<(), WinUsbError>)> {
    let instances = backend.list_managed_instances();
    let mut results = Vec::with_capacity(instances.len());
    for inst in instances {
        let res = backend
            .restore_inbox_driver(&inst)
            .and_then(|()| backend.mark_managed(&inst, false));
        results.push((inst, res));
    }
    results
}

/// Per-instance driver restore outcome list.
pub type RestoreOutcomeList = Vec<(String, Result<(), WinUsbError>)>;

/// Fallible variant that refuses to report empty success if querying managed instances failed.
pub fn restore_all_managed_checked(
    backend: &mut dyn WinUsbBackend,
) -> Result<RestoreOutcomeList, WinUsbError> {
    let instances = backend.list_managed_instances_checked()?;
    let mut results = Vec::with_capacity(instances.len());
    for inst in instances {
        let res = backend
            .restore_inbox_driver(&inst)
            .and_then(|()| backend.mark_managed(&inst, false));
        results.push((inst, res));
    }
    Ok(results)
}

/// Build truthful decoupled `SourceStatus` for a Windows `0416:0602` receiver:
/// - If `MI_04` is on WinUSB but collector hasn't opened it, keys are NEVER falsely reported Ready!
/// - If `MI_03` voice failed while `MI_04` keys succeeded, keys stay Ready and voice shows Unavailable!
pub fn evaluate_0416_windows_health(
    mi04_on_winusb: bool,
    collector_keys_claimed: bool,
    raw_input_ready: bool,
    collector_voice_claimed: bool,
    virtual_mic_ready: bool,
) -> SourceStatus {
    let keys = if mi04_on_winusb {
        if collector_keys_claimed {
            ChannelHealth::Ready
        } else {
            ChannelHealth::Unavailable {
                code: HealthCode::DriverInterfaceInactive,
                hint: "请拔下接收器重新插一次，再点「重新检测」。".to_string(),
            }
        }
    } else if raw_input_ready {
        ChannelHealth::Ready
    } else {
        ChannelHealth::Unavailable {
            code: HealthCode::WaitingForDevice,
            hint: "未检测到已插入的接收器。".to_string(),
        }
    };

    let voice = if !collector_voice_claimed {
        ChannelHealth::Unavailable {
            code: HealthCode::VoiceChannelUnavailable,
            hint: "遥控器麦克风通道暂未打开，按键仍可正常使用；请重新插拔接收器。".to_string(),
        }
    } else if !virtual_mic_ready {
        ChannelHealth::Unavailable {
            code: HealthCode::VirtualMicMissing,
            hint: "请在语音设置中启用虚拟麦克风，或改选「用电脑麦克风」。".to_string(),
        }
    } else {
        ChannelHealth::Ready
    };

    SourceStatus {
        source_id: "usb:0416:0602".to_string(),
        transport: TransportKind::UsbDirect,
        keys,
        voice,
        exclusive_keys: mi04_on_winusb && collector_keys_claimed,
    }
}

#[cfg(test)]
mod round1_windows_tests {
    use super::*;
    use crate::win_audio::{is_strict_vbcable_capture_name, is_strict_vbcable_render_name};

    struct FailingStep2Backend {
        managed: bool,
        restored: Vec<String>,
    }

    impl WinUsbBackend for FailingStep2Backend {
        fn write_interface_guid(&mut self, _instance_id: &str, _guid: &str) -> Result<(), WinUsbError> {
            Ok(())
        }
        fn mark_managed(&mut self, _instance_id: &str, managed: bool) -> Result<(), WinUsbError> {
            self.managed = managed;
            Ok(())
        }
        fn install_inbox_winusb(&mut self, _instance_id: &str) -> Result<bool, WinUsbError> {
            Err(WinUsbError::InstallFailed {
                code: 5,
                detail: "simulated step 2 failure".into(),
            })
        }
        fn is_guid_interface_active(&self, _instance_id: &str, _guid: &str) -> bool {
            true
        }
        fn restart_devnode(&mut self, _instance_id: &str) -> Result<(), WinUsbError> {
            Ok(())
        }
        fn parent_instance_id(&self, _instance_id: &str) -> Option<String> {
            None
        }
        fn verify_usb_open(&self, _instance_id: &str) -> bool {
            true
        }
        fn list_managed_instances(&self) -> Vec<String> {
            if self.managed {
                vec!["MI_04".into()]
            } else {
                vec![]
            }
        }
        fn restore_inbox_driver(&mut self, instance_id: &str) -> Result<(), WinUsbError> {
            self.restored.push(instance_id.to_string());
            self.managed = false;
            Ok(())
        }
    }

    #[test]
    fn interface_guid_matches_0_3_x_and_is_per_interface() {
        // Reference value from 0.3.x: uuid.uuid5(_GUID_NAMESPACE, instance_id.strip().upper()).
        let id = "USB\\VID_0416&PID_0602&MI_03\\7&25F93F51&2&0003";
        assert_eq!(interface_guid_for(id), "{8A2419BE-3691-5EFC-A430-4AE716A256EC}");
        assert_eq!(interface_guid_for(&format!("  {}  ", id.to_ascii_lowercase())), interface_guid_for(id));
        let mi04 = interface_guid_for("USB\\VID_0416&PID_0602&MI_04\\7&25F93F51&2&0004");
        assert_ne!(mi04, interface_guid_for(id));
        assert_ne!(interface_guid_for(id), LEGACY_SHARED_INTERFACE_GUID);
    }

    #[test]
    fn prior_managed_interface_keeps_tag_when_retry_step2_fails() {
        let mut prior = FailingStep2Backend {
            managed: true,
            restored: Vec::new(),
        };
        assert!(takeover_interface(&mut prior, "MI_04").is_err());
        assert!(
            prior.managed,
            "previously managed interface must preserve RemoteHubManaged tag on Step 2 retry error"
        );
        let seen = restore_all_managed(&mut prior);
        assert_eq!(seen.len(), 1);
        assert!(seen[0].1.is_ok());
        assert_eq!(prior.restored, vec!["MI_04"]);

        // Fresh (previously unmanaged) interface failing Step 2 cleans up its temporary tag
        let mut fresh = FailingStep2Backend {
            managed: false,
            restored: Vec::new(),
        };
        assert!(takeover_interface(&mut fresh, "MI_04").is_err());
        assert!(!fresh.managed);
        assert!(restore_all_managed(&mut fresh).is_empty());
    }

    #[test]
    fn vbcable_name_matcher_rejects_generic_studio_cable_devices() {
        assert!(!is_strict_vbcable_render_name("Studio Cable Input (Example Audio)"));
        assert!(!is_strict_vbcable_capture_name("Studio Cable Output (Example Audio)"));
        assert!(!is_strict_vbcable_render_name("CABLE Output (VB-Audio Virtual Cable)"));
        assert!(!is_strict_vbcable_capture_name("CABLE Input (VB-Audio Virtual Cable)"));

        assert!(is_strict_vbcable_render_name("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(is_strict_vbcable_capture_name("CABLE Output (VB-Audio Virtual Cable)"));
        // 31-char waveOutGetDevCapsW szPname truncation
        assert!(is_strict_vbcable_render_name("CABLE Input (VB-Audio Virtual C"));
        assert!(is_strict_vbcable_capture_name("CABLE Output (VB-Audio Virtual "));

        // R3-15: Explicit device matcher handles exact 31-char waveOut truncation while rejecting loose substrings!
        assert!(crate::win_audio::matches_explicit_audio_device(
            "CABLE Input (VB-Audio Virtual C",
            "CABLE Input (VB-Audio Virtual Cable)"
        ));
        assert!(crate::win_audio::matches_explicit_audio_device(
            "CABLE Input (VB-Audio Virtual Cable)",
            "CABLE Input (VB-Audio Virtual C"
        ));
        assert!(!crate::win_audio::matches_explicit_audio_device(
            "USB Mic Pro",
            "Mic"
        ));
    }

    #[test]
    fn inventory_error_preserves_tag_on_step2_fail_and_fails_restore_all_checked() {
        struct InventoryErrBackend {
            managed: bool,
        }
        impl WinUsbBackend for InventoryErrBackend {
            fn write_interface_guid(&mut self, _: &str, _: &str) -> Result<(), WinUsbError> {
                Ok(())
            }
            fn mark_managed(&mut self, _: &str, v: bool) -> Result<(), WinUsbError> {
                self.managed = v;
                Ok(())
            }
            fn install_inbox_winusb(&mut self, _: &str) -> Result<bool, WinUsbError> {
                Err(WinUsbError::InstallFailed {
                    code: 5,
                    detail: "step2 fail".into(),
                })
            }
            fn is_guid_interface_active(&self, _: &str, _: &str) -> bool {
                false
            }
            fn restart_devnode(&mut self, _: &str) -> Result<(), WinUsbError> {
                Ok(())
            }
            fn parent_instance_id(&self, _: &str) -> Option<String> {
                None
            }
            fn verify_usb_open(&self, _: &str) -> bool {
                false
            }
            fn list_managed_instances(&self) -> Vec<String> {
                Vec::new()
            }
            fn list_managed_instances_checked(&self) -> Result<Vec<String>, WinUsbError> {
                Err(WinUsbError::RestoreFailed("ConfigMgr error".into()))
            }
            fn restore_inbox_driver(&mut self, _: &str) -> Result<(), WinUsbError> {
                Ok(())
            }
        }
        let mut b = InventoryErrBackend { managed: true };
        assert!(takeover_interface(&mut b, "MI_04").is_err());
        assert!(b.managed, "unknown ownership from inventory error must preserve tag on Step 2 failure");
        assert!(restore_all_managed_checked(&mut b).is_err());
    }
}
