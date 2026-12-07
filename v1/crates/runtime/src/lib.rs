//! `remotehub-runtime`: complete cross-platform desktop execution engine for 10RemoteHub 1.0.

pub mod chat_focus_engine;
pub mod cli_ipc;
pub mod engine;
pub mod overlays;
pub mod platform;
pub mod usb_0416;
pub mod usb_hid_keyboard;
pub mod voice_session;

pub use cli_ipc::{
    CliIpcRequest, CliIpcResponse, CliIpcServer, send_live_request, send_live_request_checked,
};
pub use engine::{RuntimeEngine, UiNotification};
pub use overlays::{CheatSheetEntry, HudGridCell, HudSnapshot, OverlayEffect, OverlayManager};
pub use platform::{
    AppMenuEntry, AudioOutputDeviceInfo, ChatFocusAppEntry, ChatFocusConfig, ChatFocusStatusEntry,
    DetectedDevice,
    InputAnchor,
    LaunchableAppInfo,
    LearnTarget, PermissionsSnapshot, PickedUiElement, PlatformBackend, RunningAppInfo,
    UnlistedDevice, WindowOp,
    normalize_imported_library_with_chat_focus, parse_persisted_chat_focus_json,
    parse_persisted_chat_focus_value, VirtualMicCheck,
};
pub use usb_0416::{Usb0416Collector, Usb0416VoiceHandle, scan_usb_devices_readonly, set_usb0416_paused};
pub use voice_session::{
    MAX_RECORD_MS, PcmTakeSummary, VoiceEvent, VoiceOwner, VoiceSession, WAV_TEST_MAX_SECONDS,
    apply_gain_db, decode_wav_to_pcm16k, pcm_level_percent,
};
