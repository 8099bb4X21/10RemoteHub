//! Unified `InputSource` contract and decoupled key/voice channel health model.
//!
//! Eliminates the v0.3.x five-layer reader nesting and guarantees that:
//! - Home-screen key status always reflects real key-channel health (no fake green lights).
//! - Voice channel failures never block or tear down key reading.

use crate::diagnostics::CollectorStage;
use crate::model::RawKeyPacket;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Canonical trigger code string, e.g. `hid:7:40` (Enter) or `hid:12:233` (Volume Up).
pub type TriggerCode = String;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TransportKind {
    UsbDirect,
    OsHid,
    BleDirect,
    AndroidOtg,
    MobileBleGatt,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthCode {
    Ok,
    WaitingForDevice,
    DriverInterfaceInactive,
    DriverTakeoverRequired,
    PermissionMissing,
    VirtualMicMissing,
    VoiceChannelUnavailable,
    RtkFirmwareMissing,
    DeviceBusy,
    IoError,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum ChannelHealth {
    Ready,
    Degraded { code: HealthCode, hint: String },
    Unavailable { code: HealthCode, hint: String },
    NotApplicable,
}

impl ChannelHealth {
    pub fn is_ready(&self) -> bool {
        matches!(self, Self::Ready)
    }

    pub fn is_usable(&self) -> bool {
        matches!(self, Self::Ready | Self::Degraded { .. })
    }
}

/// Truthful status snapshot for one active input source.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceStatus {
    pub source_id: String,
    pub transport: TransportKind,
    pub keys: ChannelHealth,
    pub voice: ChannelHealth,
    pub exclusive_keys: bool,
}

impl SourceStatus {
    /// Whether the home page may display a healthy key-ready indicator.
    pub fn keys_ready(&self) -> bool {
        self.keys.is_usable()
    }

    /// Whether remote microphone audio is actively ready.
    pub fn voice_ready(&self) -> bool {
        self.voice.is_ready()
    }
}

/// Events emitted by any `InputSource` implementation toward the core engine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SourceEvent {
    Key {
        trigger: TriggerCode,
        down: bool,
        raw_packet: Option<RawKeyPacket>,
    },
    VoiceStart,
    VoicePcm16k(Vec<u8>),
    /// Non-zero count of decoded/fragment voice frames dropped before audio output.
    VoiceDropped(u32),
    VoiceEnd,
    StatusChanged(SourceStatus),
    /// Battery level (0–100 %) of the remote behind this source, read at connect and whenever
    /// the remote reports a change (BLE Battery Service 0x180F / 0x2A19).
    Battery(u8),
    /// Structured, privacy-safe hardware collector stage/interface/errno diagnostic event.
    CollectorDiagnostic {
        stage: CollectorStage,
        interface: Option<u8>,
        errno: Option<i32>,
    },
    /// Device-scoped cancellation when a physical HID device is unplugged: cancels pending gestures
    /// and releases OS-held modifiers/mouse/repeat for these triggers WITHOUT firing mapped single clicks (R5-18).
    CancelKeys(Vec<TriggerCode>),
    Disconnected,
}

#[derive(Debug, Error)]
pub enum SourceError {
    #[error("device not found")]
    NotFound,
    #[error("permission denied: {0}")]
    PermissionDenied(String),
    #[error("interface unavailable ({code:?}): {detail}")]
    InterfaceUnavailable { code: HealthCode, detail: String },
    #[error("I/O error: {0}")]
    Io(String),
}

pub type EventCallback = Box<dyn Fn(SourceEvent) + Send + Sync>;

/// Unified hardware-agnostic input source implemented by each platform HAL.
pub trait InputSource: Send + Sync {
    fn status(&self) -> SourceStatus;
    fn start(&mut self, on_event: EventCallback) -> Result<(), SourceError>;
    fn stop(&mut self);
    fn sync_suppressed_keys(&mut self, triggers: &[TriggerCode]) -> Result<(), SourceError>;
    fn set_voice_active(&mut self, active: bool) -> Result<(), SourceError>;
}
