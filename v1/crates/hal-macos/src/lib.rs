//! macOS HAL (`remotehub-hal-macos`): full native `PlatformBackend`, `CGEvent`, `CGSGetSymbolicHotKeyValue`,
//! CoreAudio `RemoteHubAudio.driver` bridge, `hidutil` RAII suppression, and Shortcuts runner.

pub mod audio_bridge;
pub mod ble_voice;
pub mod btle_log;
pub mod helper_ipc;
pub mod hidutil;
pub mod iohid_reader;
pub mod mac_ax;
pub mod mac_backend;
pub mod mac_chat_focus;
pub mod mac_keys;
pub mod shortcuts;

pub use audio_bridge::{FEED_DEVICE_NAME, MIC_DEVICE_NAME, MIC_DEVICE_UID, MacAudioBridge};
#[cfg(target_os = "macos")]
pub use ble_voice::{MacBleVoice, MacBleVoiceHandle};
pub use ble_voice::{SYSTEM_BLE_SOURCE_ID, SystemBleVoiceEvent};
#[cfg(target_os = "macos")]
pub use btle_log::{BtleLogKeys, BtleLogKeysHandle};
pub use btle_log::{
    BLUETOOTH_LOGGING_PROFILE_ID, BtleLogKeyEvent, BtleLogTarget, bluetooth_logging_profile_installed,
};
pub use helper_ipc::{
    DEFAULT_AUDIO_PLUGIN_PATH, HELPER_INSTALL_DIR, HELPER_LAUNCHD_PLIST, HELPER_PROTOCOL_VERSION,
    HELPER_SOCKET_PATH, HelperEvent, HelperRequest, MacHelperCollector, MacHelperVoiceHandle,
    mac_helper_installed, virtual_mic_plugin_installed,
};
pub use hidutil::{
    HID_NO_EVENT, HidUtilError, SuppressionGuard, apply_hidutil_suppression, build_matching_filter,
    build_suppression_payload, trigger_to_mac_usage,
};
pub use iohid_reader::{
    LearnFilter, MacHidSharedReader, enumerate_mac_hid_devices, enumerate_mac_unlisted_devices,
};
pub use mac_backend::MacPlatformBackend;
pub use mac_keys::{
    cg_send_media, mac_frontmost_bundle_id, mac_modifier_flag, mac_symbolic_hotkey_id, mac_vk_code,
};
pub use shortcuts::{ShortcutError, launch_mac_shortcut, validate_shortcut_name};

#[cfg(test)]
mod tests {
    use super::*;
    use remotehub_runtime::PlatformBackend;

    #[test]
    fn hidutil_payload_maps_keyboard_and_consumer_usages() {
        assert_eq!(trigger_to_mac_usage("hid:7:40"), Some(0x7_0000_0028));
        assert_eq!(trigger_to_mac_usage("hid:12:233"), Some(0xC_0000_00E9));
        assert_eq!(trigger_to_mac_usage("hid:7:204"), Some(0x7_0000_00CC));
        assert_eq!(trigger_to_mac_usage("win:13:0"), None);

        let payload = build_suppression_payload(&[
            "hid:7:40".into(),
            "hid:12:233".into(),
            "hid:7:40".into(),
        ]);
        let arr = payload["UserKeyMapping"].as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0]["HIDKeyboardModifierMappingDst"], HID_NO_EVENT);
    }

    #[test]
    fn shortcuts_validator_blocks_control_chars() {
        assert!(validate_shortcut_name("晚安模式").is_ok());
        assert!(validate_shortcut_name("   ").is_err());
        assert!(validate_shortcut_name("bad\nname").is_err());
    }

    #[test]
    fn mac_vk_and_symbolic_hotkey_tables_cover_032_keys() {
        assert_eq!(mac_vk_code("enter"), Some(0x24));
        assert_eq!(mac_vk_code("f20"), Some(0x5A));
        assert_eq!(mac_vk_code("f21"), None);
        assert_eq!(mac_symbolic_hotkey_id("overview"), Some(32));
        assert_eq!(mac_symbolic_hotkey_id("screenshot_region"), Some(30));
    }

    #[test]
    fn helper_ipc_roundtrip_and_readonly_permissions_probe() {
        let req = HelperRequest::SetVoice { active: true };
        let line = serde_json::to_string(&req).unwrap();
        let parsed: HelperRequest = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed, req);

        let backend = MacPlatformBackend::new();
        let perms = backend.permissions_status();
        assert_eq!(perms.platform, "darwin");
    }

    #[test]
    fn native_frontmost_app_and_audio_gain_work_without_osascript() {
        let scaled = audio_bridge::apply_gain_pcm16_le(&1000i16.to_le_bytes(), 6.0);
        let sample = i16::from_le_bytes([scaled[0], scaled[1]]);
        assert!(sample > 1900 && sample < 2100);
        // Native NSWorkspace query must not panic (may return None in headless CI)
        let _ = mac_frontmost_bundle_id();
        assert!(mac_ax::matches_chat_metadata("prompt-textarea", ""));
        assert!(mac_ax::matches_chat_metadata("", "向 DeepSeek 发送消息"));
        assert!(!mac_ax::matches_chat_metadata("search", "Search files"));
        assert_eq!(helper_ipc::decode_hex("0181ff"), Some(vec![0x01, 0x81, 0xFF]));
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "Requires installed RemoteHubAudio.driver; run explicitly for live CoreAudio loopback verification"]
    fn live_macos_virtual_mic_audio_loopback() {
        use std::ffi::c_void;
        use std::ptr;
        use std::sync::{Arc, Mutex};
        use std::time::Duration;

        #[repr(C)]
        #[derive(Clone, Copy)]
        struct Asbd {
            sample_rate: f64,
            format_id: u32,
            format_flags: u32,
            bytes_per_packet: u32,
            frames_per_packet: u32,
            bytes_per_frame: u32,
            channels_per_frame: u32,
            bits_per_channel: u32,
            reserved: u32,
        }
        #[repr(C)]
        struct AqBuf {
            cap: u32,
            data: *mut u8,
            size: u32,
            user_data: *mut c_void,
            pdc: u32,
            pd: *mut c_void,
            pd_count: u32,
        }
        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFStringCreateWithBytes(
                alloc: *const c_void,
                bytes: *const u8,
                num_bytes: isize,
                encoding: u32,
                is_external: u8,
            ) -> *const c_void;
            fn CFRelease(cf: *const c_void);
        }
        #[link(name = "AudioToolbox", kind = "framework")]
        unsafe extern "C" {
            fn AudioQueueNewInput(
                in_format: *const Asbd,
                cb: extern "C" fn(*mut c_void, *mut c_void, *mut AqBuf, *const c_void, u32, *const c_void),
                user_data: *mut c_void,
                run_loop: *const c_void,
                mode: *const c_void,
                flags: u32,
                out_aq: *mut *mut c_void,
            ) -> i32;
            fn AudioQueueSetProperty(aq: *mut c_void, id: u32, data: *const c_void, sz: u32) -> i32;
            fn AudioQueueAllocateBuffer(aq: *mut c_void, sz: u32, out_buf: *mut *mut AqBuf) -> i32;
            fn AudioQueueEnqueueBuffer(aq: *mut c_void, buf: *mut AqBuf, n: u32, p: *const c_void) -> i32;
            fn AudioQueueStart(aq: *mut c_void, t: *const c_void) -> i32;
            fn AudioQueueStop(aq: *mut c_void, imm: u8) -> i32;
            fn AudioQueueDispose(aq: *mut c_void, imm: u8) -> i32;
        }
        extern "C" fn in_cb(
            ud: *mut c_void,
            aq: *mut c_void,
            buf: *mut AqBuf,
            _: *const c_void,
            _: u32,
            _: *const c_void,
        ) {
            if ud.is_null() || buf.is_null() {
                return;
            }
            unsafe {
                let rec = &*(ud as *const Mutex<Vec<i16>>);
                let sz = (*buf).size as usize;
                let bytes = std::slice::from_raw_parts((*buf).data, sz);
                if let Ok(mut v) = rec.lock() {
                    for c in bytes.chunks_exact(2) {
                        v.push(i16::from_le_bytes([c[0], c[1]]));
                    }
                }
                let _ = AudioQueueEnqueueBuffer(aq, buf, 0, ptr::null());
            }
        }

        let bridge = MacAudioBridge::new();
        assert!(bridge.is_virtual_mic_ready(), "RemoteHubAudio.driver not ready");

        // Start AudioQueue Input recording from RemoteHubAudioDevice_UID (without changing default mic)
        let captured = Arc::new(Mutex::new(Vec::<i16>::new()));
        let raw_cap = Arc::into_raw(Arc::clone(&captured));
        let asbd = Asbd {
            sample_rate: 16_000.0,
            format_id: u32::from_be_bytes(*b"lpcm"),
            format_flags: (1 << 2) | (1 << 3),
            bytes_per_packet: 2,
            frames_per_packet: 1,
            bytes_per_frame: 2,
            channels_per_frame: 1,
            bits_per_channel: 16,
            reserved: 0,
        };
        let mut in_aq: *mut c_void = ptr::null_mut();
        unsafe {
            assert_eq!(
                AudioQueueNewInput(&asbd, in_cb, raw_cap as *mut c_void, ptr::null(), ptr::null(), 0, &mut in_aq),
                0
            );
            let uid = CFStringCreateWithBytes(
                ptr::null(),
                MIC_DEVICE_UID.as_ptr(),
                MIC_DEVICE_UID.len() as isize,
                0x0800_0100,
                0,
            );
            assert_eq!(
                AudioQueueSetProperty(
                    in_aq,
                    u32::from_be_bytes(*b"aqcd"),
                    (&uid as *const *const c_void).cast(),
                    std::mem::size_of::<*const c_void>() as u32
                ),
                0
            );
            CFRelease(uid);
            for _ in 0..3 {
                let mut b: *mut AqBuf = ptr::null_mut();
                assert_eq!(AudioQueueAllocateBuffer(in_aq, 1280, &mut b), 0);
                assert_eq!(AudioQueueEnqueueBuffer(in_aq, b, 0, ptr::null()), 0);
            }
            assert_eq!(AudioQueueStart(in_aq, ptr::null()), 0);
        }

        // Feed 0.6s of 440Hz sine wave at 16kHz through MacAudioBridge (switch_default_input = false)
        bridge.start(0.0, false).expect("bridge.start failed");
        let mut pcm = Vec::with_capacity(9600 * 2);
        for i in 0..9600usize {
            let t = i as f32 / 16_000.0;
            let s = (2.0 * std::f32::consts::PI * 440.0 * t).sin() * 14000.0;
            pcm.extend_from_slice(&(s as i16).to_le_bytes());
        }
        for chunk in pcm.chunks(640) {
            bridge.feed_pcm16k(chunk).expect("feed failed");
            std::thread::sleep(Duration::from_millis(20));
        }
        std::thread::sleep(Duration::from_millis(250));
        bridge.stop();

        unsafe {
            let _ = AudioQueueStop(in_aq, 1);
            let _ = AudioQueueDispose(in_aq, 1);
            drop(Arc::from_raw(raw_cap));
        }

        let samples = captured.lock().unwrap();
        let peak = samples.iter().map(|s| s.unsigned_abs()).max().unwrap_or(0);
        let rms = if samples.is_empty() {
            0.0
        } else {
            let sum: f64 = samples.iter().map(|&s| (s as f64) * (s as f64)).sum();
            (sum / samples.len() as f64).sqrt()
        };
        println!("MACOS_AUDIO_LOOPBACK samples={} peak={} rms={:.1}", samples.len(), peak, rms);
        assert!(samples.len() > 2000, "too few recorded samples: {}", samples.len());
        assert!(peak > 1000 && rms > 500.0, "loopback audio was silent! peak={peak} rms={rms}");
    }
}
