//! Windows HAL (`remotehub-hal-windows`): 6-step official `winusb.inf` takeover/restore,
//! decoupled key/voice health model (zero fake green lights), and Raw Input canonicalizer.

pub mod ble_voice;
pub mod hid_probe;
pub mod hid_system;
pub mod keytap;
pub mod raw_input;
pub mod vmic_state;
pub mod wasapi;
pub mod win_audio;
pub mod win_backend;
pub mod win_chat_focus;
#[cfg(target_os = "windows")]
pub mod win_fg;
pub mod win_hid_live;
pub mod win_keys;
pub mod win_uia;
pub mod win_uhid;
pub mod winusb_ops;

pub use raw_input::{
    HookVerdict, SuppressionFilter, WatchKey, canonical_win_keyboard_trigger, canonical_win_trigger,
    parse_raw_device_vid_pid, windows_scan_for_trigger, windows_scan_to_hid7,
    windows_vk_for_consumer_trigger,
};
pub use win_audio::{
    AudioDefaultsSnapshot, AudioRestoreOutcome, WinAudioBridge, apply_gain_pcm16_le,
    is_cable_capture_name, is_cable_render_name, is_strict_vbcable_capture_name,
    is_strict_vbcable_render_name, is_vbcable_installed,
    restore_default_audio_endpoints_if_hijacked, should_restore_hijacked_endpoint,
    should_save_original_endpoint, snapshot_default_audio_endpoints,
};
pub use ble_voice::{EtwTarget, SYSTEM_BLE_SOURCE_ID, SystemBleVoiceEvent};
#[cfg(target_os = "windows")]
pub use ble_voice::{WinBleVoice, WinBleVoiceHandle};
pub use keytap::{KEYTAP_SERVICE_NAME, KeyTapState};
#[cfg(target_os = "windows")]
pub use keytap::{
    EtwKeys, EtwKeysEvent, EtwKeysHandle, install_keytap, keytap_state, run_keytap_service,
    uninstall_keytap,
};
pub use win_backend::{WinPlatformBackend, has_bt_hci_compatible_id};
#[cfg(target_os = "windows")]
pub use win_backend::{
    LiveWindowsDriverBackend, is_usb_bt_hci_instance, list_present_usb_instances,
    list_present_usb_instances_checked, run_elevated_helper, usb_device_driver_state,
    usb_receiver_0416_state,
};
pub use win_hid_live::{
    WinLearnFilter, WinRawInputReader, enumerate_win_hid_devices, has_other_keyboard_device,
};
pub use win_keys::{win_media_vk, win_vk_code};
pub use winusb_ops::{
    LEGACY_SHARED_INTERFACE_GUID, MANAGED_REGISTRY_TAG, TakeoverOutcome, WinUsbBackend,
    WinUsbError, evaluate_0416_windows_health, interface_guid_for, restore_all_managed, restore_all_managed_checked,
    takeover_interface,
};

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    #[derive(Default)]
    struct MockWinUsb {
        guids: BTreeMap<String, String>,
        managed: BTreeSet<String>,
        active_after_parent_restart: bool,
        active: BTreeSet<String>,
        parent_map: BTreeMap<String, String>,
        restored: Vec<String>,
    }

    impl WinUsbBackend for MockWinUsb {
        fn write_interface_guid(&mut self, instance_id: &str, guid: &str) -> Result<(), WinUsbError> {
            self.guids.insert(instance_id.into(), guid.into());
            Ok(())
        }
        fn mark_managed(&mut self, instance_id: &str, managed: bool) -> Result<(), WinUsbError> {
            if managed {
                self.managed.insert(instance_id.into());
            } else {
                self.managed.remove(instance_id);
            }
            Ok(())
        }
        fn install_inbox_winusb(&mut self, _instance_id: &str) -> Result<bool, WinUsbError> {
            Ok(false)
        }
        fn is_guid_interface_active(&self, instance_id: &str, guid: &str) -> bool {
            self.guids.get(instance_id).map(String::as_str) == Some(guid)
                && self.active.contains(instance_id)
        }
        fn restart_devnode(&mut self, instance_id: &str) -> Result<(), WinUsbError> {
            if self.active_after_parent_restart && instance_id == "USB\\VID_0416&PID_0602\\PARENT" {
                self.active
                    .insert("USB\\VID_0416&PID_0602&MI_03\\CHILD".into());
            }
            Ok(())
        }
        fn parent_instance_id(&self, instance_id: &str) -> Option<String> {
            self.parent_map.get(instance_id).cloned()
        }
        fn verify_usb_open(&self, instance_id: &str) -> bool {
            self.active.contains(instance_id)
        }
        fn list_managed_instances(&self) -> Vec<String> {
            self.managed.iter().cloned().collect()
        }
        fn restore_inbox_driver(&mut self, instance_id: &str) -> Result<(), WinUsbError> {
            self.restored.push(instance_id.into());
            Ok(())
        }
    }

    #[test]
    fn six_step_takeover_recovers_via_parent_restart_and_restores_on_uninstall() {
        let mut mock = MockWinUsb {
            active_after_parent_restart: true,
            ..Default::default()
        };
        mock.parent_map.insert(
            "USB\\VID_0416&PID_0602&MI_03\\CHILD".into(),
            "USB\\VID_0416&PID_0602\\PARENT".into(),
        );

        let res = takeover_interface(&mut mock, "USB\\VID_0416&PID_0602&MI_03\\CHILD").unwrap();
        assert!(res.restarted_child);
        assert!(res.restarted_parent);
        assert!(res.guid_active);
        assert!(res.verified_open);
        assert!(!res.need_replug);

        let restored = restore_all_managed(&mut mock);
        assert_eq!(restored.len(), 1);
        assert!(restored[0].1.is_ok());
        assert!(mock.managed.is_empty());
    }

    #[test]
    fn health_never_fakes_green_light_when_mi04_winusb_inactive_and_decouples_voice() {
        // MI_04 is on WinUSB, collector failed to claim keys -> MUST NOT report keys_ready!
        let fake_green_guard = evaluate_0416_windows_health(true, false, true, false, true);
        assert!(!fake_green_guard.keys_ready());
        assert!(!fake_green_guard.voice_ready());

        // Keys claimed on WinUSB, voice MI_03 failed -> keys READY, voice UNAVAILABLE!
        let keys_only = evaluate_0416_windows_health(true, true, false, false, true);
        assert!(keys_only.keys_ready());
        assert!(keys_only.exclusive_keys);
        assert!(!keys_only.voice_ready());
    }

    #[test]
    fn raw_input_canonical_and_suppression() {
        assert_eq!(canonical_win_trigger(0x0D, 0x02), Some("win:13:2".into()));
        assert_eq!(canonical_win_trigger(0xFF, 0x00), None);
        let mut f = SuppressionFilter::default();
        f.set_triggers(&["win:13:2".into(), "hid:7:40".into()]);
        assert!(f.should_suppress(0x0D, 0x02));
        assert!(!f.should_suppress(0x0D, 0x00));
    }

    #[test]
    fn windows_device_path_filter_and_fail_open_correlation() {
        // USB remote
        assert_eq!(
            parse_raw_device_vid_pid(r"\\?\HID#VID_0416&PID_0602&MI_01#7&1a2b3c&0&0000#{884b96c3}"),
            Some((0x0416, 0x0602, "USB"))
        );
        // Bluetooth HID remote
        assert_eq!(
            parse_raw_device_vid_pid(
                r"\\?\HID#{00001124-0000-1000-8000-00805F9B34FB}_VID&0002620A_PID&0407#8&abcd"
            ),
            Some((0x620A, 0x0407, "蓝牙"))
        );
        // Built-in laptop PS/2 keyboard MUST return None so it never triggers remote actions
        assert_eq!(
            parse_raw_device_vid_pid(r"\\?\ACPI#PNP0303#4&12345&0#{884b96c3}"),
            None
        );

        // Scan code normalization matches 0.3.2 hid:7:* standard
        assert_eq!(canonical_win_keyboard_trigger(0x1C, 0x0D, 0), Some("hid:7:40".into()));
        assert_eq!(canonical_win_keyboard_trigger(0x48, 0x26, 2), Some("hid:7:82".into()));

        // Fail-open correlation: remote key swallowed, main PC keyboard key passed through!
        let mut sup = SuppressionFilter::default();
        sup.set_triggers(&["hid:7:40".into(), "hid:12:233".into()]);
        // Injected event (LLKHF_INJECTED = 0x10) must ALWAYS pass through
        assert_eq!(sup.classify_hook_key(0x0D, 0x1C, 0x10), None);
        // Main PC keyboard press recorded as is_remote = false -> decide returns Some(false)
        sup.record_raw_keyboard(100, 0x1C, false, true, false);
        let (wk, down) = sup.classify_hook_key(0x0D, 0x1C, 0).unwrap();
        assert_eq!(sup.decide_from_recorded(105, wk, down), Some(false));
        // Remote press recorded as is_remote = true -> decide returns Some(true)
        sup.record_raw_keyboard(200, 0x1C, false, true, true);
        assert_eq!(sup.decide_from_recorded(205, wk, down), Some(true));

        // VB-CABLE naming matcher & default audio hijack guard
        assert!(is_cable_render_name("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(!is_cable_capture_name("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(is_cable_capture_name("CABLE Output (VB-Audio Virtual Cable)"));
        assert!(should_save_original_endpoint(true, "Speakers (Built-in Audio)"));
        assert!(!should_save_original_endpoint(true, "CABLE Input (VB-Audio Virtual Cable)"));
        assert!(should_save_original_endpoint(false, "Microphone Array (Built-in Audio)"));
        assert!(!should_save_original_endpoint(false, "CABLE Output (VB-Audio Virtual Cable)"));
        assert!(should_restore_hijacked_endpoint(
            true,
            "{cable-id}",
            "CABLE Input (VB-Audio Virtual Cable)",
            "{speaker-id}"
        ));
        assert!(!should_restore_hijacked_endpoint(
            true,
            "{bt-headset-id}",
            "Headphones (Bluetooth)",
            "{speaker-id}"
        ));
        assert!(should_restore_hijacked_endpoint(
            false,
            "{cable-mic-id}",
            "CABLE Output (VB-Audio Virtual Cable)",
            "{builtin-mic-id}"
        ));

        // Strict VB-CABLE detection excludes Voicemeeter so Voicemeeter never spoofs VB-CABLE
        // or gets overwritten by default-audio restoration!
        assert!(is_strict_vbcable_render_name("CABLE Input (VB-Audio Virtual Cable)"));
        assert!(is_strict_vbcable_capture_name("CABLE Output (VB-Audio Virtual Cable)"));
        assert!(!is_strict_vbcable_render_name("VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)"));
        assert!(!is_strict_vbcable_capture_name("VoiceMeeter Output (VB-Audio VoiceMeeter VAIO)"));
        assert!(should_save_original_endpoint(
            true,
            "VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)"
        ));
        assert!(!should_restore_hijacked_endpoint(
            true,
            "{vm-id}",
            "VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)",
            "{speaker-id}"
        ));

        // Windows UIA chat focus & Win32 HMENU helpers
        assert!(win_uia::matches_win_chat_metadata("chat-input-textarea", "", ""));
        assert!(win_uia::matches_win_chat_metadata("", "发送消息", ""));
        assert_eq!(win_uia::strip_win32_menu_label("&Save...\tCtrl+S"), "Save…");
        assert_eq!(win_uia::uia_control_type_to_role(50000), "AXButton");
        assert_eq!(win_uia::uia_control_type_to_role(50030), "AXTextArea");
    }

    /// The 2026-12-07 field trace: the hook swallowed a key-up from the "still held" fallback
    /// before Raw Input could record it, so the release was lost and the key stayed dead until
    /// the app restarted. The strict pass must refuse the fallback, and forgetting the key must
    /// make the next event decidable again.
    #[test]
    fn held_fallback_waits_for_raw_input_and_can_be_forgotten() {
        let mut sup = SuppressionFilter::default();
        sup.set_triggers(&["hid:7:101".into()]);
        // Menu/Application key: scan 0x5D, extended.
        let (wk_down, down) = sup.classify_hook_key(0x5D, 0x5D, 0x01).unwrap();
        assert!(down);
        sup.record_raw_keyboard(100, 0x5D, true, true, true);
        assert_eq!(
            sup.decide_from_recorded_ex(105, wk_down, down, false),
            Some(HookVerdict::RemoteRecord)
        );

        // The release arrives after the 55 ms correlation window: no fresh record.
        let (wk_up, up) = sup.classify_hook_key(0x5D, 0x5D, 0x01 | 0x80).unwrap();
        assert!(!up);
        assert_eq!(sup.decide_from_recorded_ex(400, wk_up, up, false), None);
        assert_eq!(
            sup.decide_from_recorded_ex(400, wk_up, up, true),
            Some(HookVerdict::HeldFallback)
        );

        // Repairing the swallowed release drops the held entry; the same event is no longer a
        // reason to swallow, so the next physical press can reach Raw Input and the engine.
        sup.forget_key(wk_up);
        assert_eq!(sup.decide_from_recorded_ex(500, wk_up, up, true), None);
        // Device removal clears the same entry by trigger name.
        sup.record_raw_keyboard(600, 0x5D, true, true, true);
        sup.forget_trigger("hid:7:101");
        assert_eq!(sup.decide_from_recorded_ex(700, wk_up, up, true), None);
    }

    /// A physical key that the hook let through and that turns out to be the remote is a "leak":
    /// the foreground app acts on it too. The same pass for a real keyboard key is not a leak.
    #[test]
    fn a_passed_key_is_a_leak_only_when_the_raw_record_is_the_remote() {
        let mut sup = SuppressionFilter::default();
        sup.set_triggers(&["hid:7:80".into()]);
        let (wk, down) = sup.classify_hook_key(0x25, 0x4B, 0x01).unwrap();
        sup.note_hook_pass(100, wk, down);
        // Same arrow, but the record comes from the user's main keyboard: consumed, not a leak.
        assert!(!sup.record_raw_keyboard(105, 0x4B, true, true, false));
        // Remote arrow: the pass is matched and reported.
        sup.note_hook_pass(200, wk, down);
        assert!(sup.record_raw_keyboard(205, 0x4B, true, true, true));
        // No pass recorded -> nothing to report.
        assert!(!sup.record_raw_keyboard(300, 0x4B, true, true, true));
    }

    #[test]
    fn step3_guid_write_failure_rolls_back_failing_interface_itself() {
        #[derive(Default)]
        struct FailStep3Backend {
            managed: BTreeSet<String>,
            winusb_installed: BTreeSet<String>,
            restored: Vec<String>,
        }
        impl WinUsbBackend for FailStep3Backend {
            fn write_interface_guid(&mut self, id: &str, _: &str) -> Result<(), WinUsbError> {
                // Succeed on Step 1 (pre-write); fail on Step 3 (post-write AFTER WinUSB installed!)
                if self.winusb_installed.contains(id) {
                    return Err(WinUsbError::InstallFailed {
                        code: 5,
                        detail: format!("post-install write guid denied for {id}"),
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
                self.winusb_installed.insert(id.into());
                Ok(false)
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
                self.managed.iter().cloned().collect()
            }
            fn restore_inbox_driver(&mut self, id: &str) -> Result<(), WinUsbError> {
                self.winusb_installed.remove(id);
                self.restored.push(id.into());
                Ok(())
            }
        }

        let mut backend = FailStep3Backend::default();
        let inst = "USB\\VID_0416&PID_0602&MI_04\\PORTA_4";
        assert!(takeover_interface(&mut backend, inst).is_err());
        assert_eq!(backend.restored, vec![inst.to_string()]);
        assert!(!backend.winusb_installed.contains(inst));
        assert!(!backend.managed.contains(inst));
    }

    #[test]
    fn safe_capture_switch_refuses_unreadable_roles_and_explicit_device_matcher() {
        // Unreadable roles (None) MUST NEVER be queued for overwrite (cannot be restored!)
        let all_none = [(0u32, None), (1, None), (2, None)];
        assert!(win_audio::plan_safe_capture_switch(&all_none, "{cable-out}").is_err());

        // Mixed: role 0 readable, role 1 already target, role 2 unreadable -> switch ONLY role 0!
        let mixed = [
            (0u32, Some("{mic-orig}".to_string())),
            (1, Some("{cable-out}".to_string())),
            (2, None),
        ];
        let (to_switch, already) =
            win_audio::plan_safe_capture_switch(&mixed, "{cable-out}").unwrap();
        assert_eq!(to_switch, vec![(0u32, "{mic-orig}".to_string())]);
        assert_eq!(already, 1);

        // Explicit audio device matcher supports user-selected virtual devices
        assert!(win_audio::matches_explicit_audio_device(
            "VoiceMeeter Input (VB-Audio VoiceMeeter VAIO)",
            "VoiceMeeter Input"
        ));
        assert!(!win_audio::matches_explicit_audio_device(
            "Speakers (Built-in Audio)",
            "CABLE Input"
        ));
    }

    #[test]
    fn round6_windows_bt_vendor_id_source_and_unit_key_parity() {
        use crate::win_hid_live::parse_win_raw_device_identity;
        use remotehub_core::model::Connection;

        // R6-11: VID&00021234_PID&5678 must decode vendor_id_source = Some(2) (USB-IF)
        let bt_usb_if = r"\\?\HID#{00001812-0000-1000-8000-00805F9B34FB}_DEV_VID&00021234_PID&5678&Col01#9&123456&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(parse_raw_device_vid_pid(bt_usb_if), Some((0x1234, 0x5678, "蓝牙")));
        assert_eq!(parse_win_raw_device_identity(bt_usb_if), (None, Some(2)));

        let bt_sig = r"\\?\HID#{00001124-0000-1000-8000-00805F9B34FB}_VID&00011915_PID&0001#8&abc&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(parse_raw_device_vid_pid(bt_sig), Some((0x1915, 0x0001, "蓝牙")));
        assert_eq!(parse_win_raw_device_identity(bt_sig), (None, Some(1)));

        // R7-12: Short BT PnP form `VID&021234_PID&5678` MUST parse identically in BOTH enumeration & identity!
        let bt_short_usb = r"\\?\HID#{00001812-0000-1000-8000-00805F9B34FB}_DEV_VID&021234_PID&5678&Col01#9&123456&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(parse_raw_device_vid_pid(bt_short_usb), Some((0x1234, 0x5678, "蓝牙")));
        assert_eq!(parse_win_raw_device_identity(bt_short_usb), (None, Some(2)));

        let bt_short_sig = r"\\?\HID#{00001812-0000-1000-8000-00805F9B34FB}_DEV_VID&011915_PID&0001&Col01#9&123456&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(parse_raw_device_vid_pid(bt_short_sig), Some((0x1915, 0x0001, "蓝牙")));
        assert_eq!(parse_win_raw_device_identity(bt_short_sig), (None, Some(1)));

        // USB path with synthetic `&` PnP instance segment must NOT hash it as a physical unit_key
        let usb_pnp = r"\\?\HID#VID_0416&PID_0602&MI_01#7&2a3b4c5d&0&0000#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(parse_win_raw_device_identity(usb_pnp), (None, None));

        // USB path with genuine physical serial hashes casefolded serial matching V0.3.2
        let usb_serial = r"\\?\HID#VID_0416&PID_0602#ABC123XYZ#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(
            parse_win_raw_device_identity(usb_serial),
            (Some(Connection::sha256_unit_key("abc123xyz")), None)
        );
    }
}
