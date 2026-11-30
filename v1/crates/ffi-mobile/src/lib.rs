//! Mobile FFI facade (`remotehub-ffi`) exposing `remotehub-core` to Android (Kotlin/JNI)
//! and iOS (Swift/XCFramework) through flat, UniFFI-compatible data structures.
//!
//! Android non-Root feeds USB OTG interrupt reports and `BluetoothGatt` notifications here
//! and receives decoded key triggers + 16 kHz PCM16LE voice audio directly for ASR/IME commit.
//! iOS `CoreBluetooth` feeds BLE `FIBER0D` / `ATV Voice` notifications here and receives
//! 16 kHz PCM16LE audio for `SFSpeechRecognizer` / Shortcuts (`AppIntents`).

use remotehub_core::hid_reports::HidReports;
use remotehub_core::model::RemoteLibrary;
use remotehub_core::nine_key::{Composition, InputMode, PinyinDictionary};
use remotehub_core::protocols::{
    AtvVoiceSession, Fiber0dSession, GenericBleSession, ReportEvents, Usb0416VoiceSession,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Mutex;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum FfiError {
    #[error("{0}")]
    Core(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FfiKeyEvent {
    pub trigger: String,
    pub down: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FfiFrameOutput {
    pub keys: Vec<FfiKeyEvent>,
    /// `Some(true)` = voice recording started; `Some(false)` = ended; `None` = unchanged.
    pub voice_edge: Option<bool>,
    /// Outbound command frames the mobile transport should write back (USB OUT or BLE GATT write).
    pub outbound_commands: Vec<Vec<u8>>,
    /// Decoded mono 16 kHz 16-bit signed little-endian PCM bytes ready for ASR.
    pub pcm_16k: Vec<u8>,
    pub warnings: Vec<String>,
}

impl From<ReportEvents> for FfiFrameOutput {
    fn from(ev: ReportEvents) -> Self {
        Self {
            keys: ev
                .keys
                .into_iter()
                .map(|(trigger, down)| FfiKeyEvent { trigger, down })
                .collect(),
            voice_edge: ev.voice,
            outbound_commands: ev.commands,
            pcm_16k: ev.pcm_16k,
            warnings: ev.warnings,
        }
    }
}

/// Thread-safe mobile session wrapping USB OTG (`0416:0602` + HID key interfaces),
/// BLE (`FIBER0D`, `ATV Voice`, generic `0x1812`), and config migration/validation.
pub struct MobileCoreSession {
    inner: Mutex<MobileSessionInner>,
}

struct MobileSessionInner {
    usb_voice: Usb0416VoiceSession,
    usb_key_parsers: HashMap<u8, HidReports>,
    fiber0d: Option<Fiber0dSession>,
    atv: AtvVoiceSession,
    generic_ble: Option<GenericBleSession>,
    pinyin_dict: Option<PinyinDictionary>,
}

impl Default for MobileCoreSession {
    fn default() -> Self {
        Self::new()
    }
}

impl MobileCoreSession {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(MobileSessionInner {
                usb_voice: Usb0416VoiceSession::new(),
                usb_key_parsers: HashMap::new(),
                fiber0d: None,
                atv: AtvVoiceSession::new(true),
                generic_ble: None,
                pinyin_dict: None,
            }),
        }
    }

    /// Register a USB OTG HID key interface report descriptor (e.g. interface 1 or 4).
    pub fn register_usb_hid_descriptor(
        &self,
        interface_num: u8,
        descriptor: &[u8],
    ) -> Result<(), FfiError> {
        let parser = HidReports::parse(descriptor).map_err(|e| FfiError::Core(e.to_string()))?;
        let mut guard = self.inner.lock().unwrap();
        guard.usb_key_parsers.insert(interface_num, parser);
        Ok(())
    }

    /// Decode a USB OTG interrupt IN report from a registered key interface.
    pub fn feed_usb_key_report(
        &self,
        interface_num: u8,
        packet: &[u8],
    ) -> Result<Vec<FfiKeyEvent>, FfiError> {
        let mut guard = self.inner.lock().unwrap();
        let Some(parser) = guard.usb_key_parsers.get_mut(&interface_num) else {
            return Ok(Vec::new());
        };
        let events = parser
            .decode(packet)
            .map_err(|e| FfiError::Core(e.to_string()))?;
        Ok(events
            .into_iter()
            .map(|(trigger, down)| FfiKeyEvent { trigger, down })
            .collect())
    }

    /// Initial handshake frame to write to USB `0416:0602` OUT endpoint `0x05` after claiming MI_03.
    pub fn usb_0416_ready_frame(&self) -> Vec<u8> {
        Usb0416VoiceSession::ready_handshake_frame()
    }

    /// Feed one 64-byte USB `0416:0602` voice endpoint (`0x84`) report.
    pub fn feed_usb_0416_voice(&self, packet: &[u8], now_ms: u64) -> FfiFrameOutput {
        let mut guard = self.inner.lock().unwrap();
        guard.usb_voice.feed_report(packet, now_ms).into()
    }

    /// Request start/stop on USB `0416:0602` voice session.
    pub fn usb_0416_set_voice(&self, active: bool, now_ms: u64) -> FfiFrameOutput {
        let mut guard = self.inner.lock().unwrap();
        if active {
            guard.usb_voice.request_start(now_ms).into()
        } else {
            guard.usb_voice.request_stop(now_ms).into()
        }
    }

    /// Periodic 50 ms tick for USB `0416:0602` keepalive & timeout supervision.
    pub fn tick_usb_0416(&self, now_ms: u64) -> FfiFrameOutput {
        let mut guard = self.inner.lock().unwrap();
        guard.usb_voice.tick(now_ms).into()
    }

    /// Attach a verified BLE `FIBER0D` peer after reading firmware revision & report map.
    pub fn init_ble_fiber0d(
        &self,
        firmware: &str,
        report_map: &[u8],
        use_remote_mic: bool,
    ) -> Result<(), FfiError> {
        let session = Fiber0dSession::new(firmware, report_map, use_remote_mic)
            .map_err(|e| FfiError::Core(e.to_string()))?;
        let mut guard = self.inner.lock().unwrap();
        guard.fiber0d = Some(session);
        Ok(())
    }

    /// Feed one BLE `FIBER0D` GATT notification (`report` ID + payload bytes).
    pub fn feed_ble_fiber0d(&self, report: u8, data: &[u8]) -> FfiFrameOutput {
        let mut guard = self.inner.lock().unwrap();
        match guard.fiber0d.as_mut() {
            Some(s) => s.feed(report, data).into(),
            None => FfiFrameOutput::default(),
        }
    }

    /// Feed BLE `ATV Voice` (`AB5E0001`) control notification (`AB5E0004`).
    pub fn feed_ble_atv_ctl(&self, data: &[u8]) -> FfiFrameOutput {
        let mut guard = self.inner.lock().unwrap();
        guard.atv.on_ctl(data).into()
    }

    /// Feed BLE `ATV Voice` (`AB5E0001`) audio notification (`AB5E0003`).
    pub fn feed_ble_atv_rx(&self, data: &[u8]) -> FfiFrameOutput {
        let mut guard = self.inner.lock().unwrap();
        guard.atv.on_rx(data).into()
    }

    /// Initial `GET_CAPS` command to write to `ATV Voice` TX characteristic (`AB5E0002`).
    pub fn ble_atv_caps_command(&self) -> Vec<u8> {
        AtvVoiceSession::caps_command()
    }

    /// Attach a generic BLE `0x1812` HID remote report map.
    pub fn init_ble_generic(&self, report_map: &[u8]) -> Result<(), FfiError> {
        let session =
            GenericBleSession::new(report_map).map_err(|e| FfiError::Core(e.to_string()))?;
        let mut guard = self.inner.lock().unwrap();
        guard.generic_ble = Some(session);
        Ok(())
    }

    /// Feed one generic BLE `0x1812` input notification.
    pub fn feed_ble_generic(&self, report: u8, data: &[u8]) -> FfiFrameOutput {
        let mut guard = self.inner.lock().unwrap();
        match guard.generic_ble.as_mut() {
            Some(s) => s.feed(report, data).into(),
            None => FfiFrameOutput::default(),
        }
    }

    /// Load tab-delimited nine-key Pinyin dictionary text into memory.
    pub fn load_pinyin_dictionary(&self, content: &str) -> Result<(), FfiError> {
        let dict =
            PinyinDictionary::parse(content).map_err(|e| FfiError::Core(e.to_string()))?;
        let mut guard = self.inner.lock().unwrap();
        guard.pinyin_dict = Some(dict);
        Ok(())
    }

    /// Query nine-key Pinyin candidate words for a digit sequence (e.g. `"64426"` -> `["你好", ...]`).
    pub fn lookup_nine_key(&self, digits: &str) -> Vec<String> {
        let guard = self.inner.lock().unwrap();
        let Some(dict) = guard.pinyin_dict.as_ref() else {
            return Vec::new();
        };
        let mut comp = Composition::new(Some(dict));
        comp.mode = InputMode::Pinyin;
        comp.update(digits.to_string());
        comp.candidates.into_iter().map(|c| c.text).collect()
    }

    /// Validate and normalize any v0.2.0 / v0.3.x / v1.0 `remotes.json` into canonical Schema v2 JSON.
    pub fn migrate_config_json(&self, raw_json: &str) -> Result<String, FfiError> {
        let lib =
            RemoteLibrary::from_json_str(raw_json).map_err(|e| FfiError::Core(e.to_string()))?;
        lib.to_json_pretty(None)
            .map_err(|e| FfiError::Core(e.to_string()))
    }
}
