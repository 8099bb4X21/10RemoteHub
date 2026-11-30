//! Strictly allowlisted, privacy-safe structured diagnostic events.
//!
//! Never records keystrokes, PCM audio, clipboard text, or OS user paths.

use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CollectorStage {
    NoDevice,
    VoiceClaimed,
    VoiceClaimFailed,
    KeyClaimed,
    KeyClaimFailed,
    KeysOnlyReady,
    Ready,
    ClaimFailed,
    VoiceReadStopped,
    KeyReadStopped,
    CommandFailed,
    SessionError,
    Retry,
    GaveUp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorReason {
    CollectorNotReady,
    VirtualMicMissing,
    VoiceBusy,
    VoiceNotConnected,
    DriverInterfaceInactive,
    PermissionMissing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum DiagnosticEvent {
    AppStarted {
        version: String,
        platform: String,
    },
    Collector {
        stage: CollectorStage,
        #[serde(skip_serializing_if = "Option::is_none")]
        interface: Option<u8>,
        #[serde(skip_serializing_if = "Option::is_none")]
        errno: Option<i32>,
    },
    VoiceSession {
        active: bool,
        frames: u32,
        gaps: u32,
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        decode_drops: u32,
        #[serde(default, skip_serializing_if = "is_zero_u32")]
        output_drops: u32,
    },
    Error {
        reason: ErrorReason,
    },
}

fn is_zero_u32(v: &u32) -> bool {
    *v == 0
}

/// Bounded in-memory ring buffer for recent diagnostic events.
#[derive(Debug, Clone)]
pub struct DiagnosticRing {
    capacity: usize,
    entries: VecDeque<DiagnosticEvent>,
}

impl DiagnosticRing {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(16),
            entries: VecDeque::new(),
        }
    }

    pub fn push(&mut self, event: DiagnosticEvent) {
        if self.entries.len() == self.capacity {
            self.entries.pop_front();
        }
        self.entries.push_back(event);
    }

    pub fn snapshot(&self) -> Vec<DiagnosticEvent> {
        self.entries.iter().cloned().collect()
    }
}
