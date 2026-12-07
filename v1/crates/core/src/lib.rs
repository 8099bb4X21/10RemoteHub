//! `remotehub-core`: Platform-independent engine for 10RemoteHub 1.0.
//!
//! Shared identically across desktop (macOS, Windows, Linux) and mobile (Android, iOS).

pub mod diagnostics;
pub mod gestures;
pub mod hid_reports;
pub mod model;
pub mod nine_key;
pub mod photo;
pub mod protocols;
pub mod recovered_keys;
pub mod source;
pub mod system_ble_voice;
pub mod trace;
pub mod updater;

pub use diagnostics::{CollectorStage, DiagnosticEvent, DiagnosticRing, ErrorReason};
pub use gestures::{GestureEvent, HoldTracker, KeyGesture};
pub use hid_reports::{HidError, HidReports};
pub use model::{
    Action, AppLayer, BACKUP_FORMAT_V1, Button, Connection, ImportSummary, ImportedConfigPayload,
    Profile, RawKeyPacket, Remote, RemoteBackupBundle, RemoteLibrary, parse_import_json,
};
pub use nine_key::{Candidate, Composition, InputMode, PinyinDictionary};
pub use photo::{Homography, PhotoError, Point2, rectified_size, rectify_rgba8};
pub use protocols::{
    AtvVoiceSession, Fiber0dSession, GenericBleSession, ProtocolError, ReportEvents,
    Usb0416VoiceSession, VoiceProtocolId,
};
pub use source::{ChannelHealth, HealthCode, InputSource, SourceError, SourceEvent, SourceStatus, TransportKind};
pub use updater::{
    DEFAULT_RELEASES_PAGE_URL, DEFAULT_UPDATE_FEED_URL, ReleaseInfo, SemVer, UpdateError,
    UpdatePreferences, current_platform_target, is_newer_version, parse_release_manifest,
    parse_sha256sums_for_asset,
};
