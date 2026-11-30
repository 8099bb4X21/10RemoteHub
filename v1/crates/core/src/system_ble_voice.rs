//! Remote-microphone voice over the computer's own Bluetooth, for remotes the OS keeps connected
//! and that carry voice on the ATV Voice GATT service (`AB5E0001`).
//!
//! The OS owns such a remote's HID service, so its keys keep arriving through the system HID
//! path. The voice service is not HID, so the app may open it next to the system (macOS
//! CoreBluetooth, Windows WinRT GATT). Each platform's transport only moves bytes; [`AtvLink`]
//! drives the shared `AtvVoiceSession` exactly as the dongle collector does.

use crate::protocols::{AtvVoiceSession, ReportEvents};
use crate::source::{ChannelHealth, HealthCode, SourceEvent, SourceStatus, TransportKind};
use std::path::PathBuf;

/// Stream ids kept (and saved) to close a stream a remote keeps sending after the app that
/// opened it went away: Google's remote ends a stream only on MIC_CLOSE with its exact id.
const KEPT_STREAM_IDS: usize = 4;
/// Audio that belongs to no take is answered with MIC_CLOSE at most this often ...
const STALE_CLOSE_INTERVAL_MS: u64 = 3_000;
/// ... this many times per episode ...
const STALE_CLOSE_ATTEMPTS: u8 = 3;
/// ... and not while the packets still in flight behind an AUDIO_STOP arrive.
const STALE_AFTER_STOP_MS: u64 = 1_000;

/// Source id of the built-in Bluetooth voice link (the dongle uses `ble:dongle` / `ble:<address>`).
pub const SYSTEM_BLE_SOURCE_ID: &str = "ble:system";

/// What the voice link tells the desktop runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum SystemBleVoiceEvent {
    Source(SourceEvent),
    /// Device Information PnP ID of the connected remote, to match it to a saved remote.
    Pnp { vendor: u16, product: u16 },
    /// Identifier of the connected remote (`None` once it is gone): the macOS CoreBluetooth UUID
    /// or the Windows Bluetooth address. The 补键组件 follows the remote by it.
    Peripheral(Option<String>),
    /// The voice key was pressed (the remote announced a stream or a search). Lets an add flow
    /// confirm a remote whose keys the OS never delivers.
    VoiceKey,
    /// Something the user must act on (Bluetooth permission, Bluetooth off).
    Notice(String),
}

/// Writes to the remote plus events for the runtime, produced by one [`AtvLink`] step.
#[derive(Debug, Default, PartialEq)]
pub struct LinkStep {
    pub writes: Vec<Vec<u8>>,
    pub events: Vec<SystemBleVoiceEvent>,
    /// The connected remote is not the wanted one: the transport drops it and tries another.
    pub skip_peer: bool,
}

/// Platform-neutral driver of one ATV Voice link: native transport events in, writes and runtime
/// events out.
pub struct AtvLink {
    voice: AtvVoiceSession,
    toggle_mode: bool,
    use_remote_mic: bool,
    connected: bool,
    last_state: Option<u8>,
    pnp: Option<(u16, u16)>,
    last_ctl: Option<u8>,
    /// VID:PID of the remote in use (or under test); several remotes with the voice service can
    /// be connected at once.
    wanted: Option<(u16, u16)>,
    /// Where the recent stream ids are kept across app runs (`None`: memory only).
    state_file: Option<PathBuf>,
    recent_ids: Vec<u8>,
    /// Between the remote's AUDIO_START and AUDIO_STOP (a press, whatever the take does).
    remote_streaming: bool,
    last_stop_ms: Option<u64>,
    stale_closes: u8,
    last_stale_close_ms: Option<u64>,
    now_ms: u64,
    /// Device Information model number says the ADPCM nibbles come low first (`ARN9`).
    low_nibble_first: bool,
}

impl Default for AtvLink {
    fn default() -> Self {
        Self::new()
    }
}

impl AtvLink {
    pub fn new() -> Self {
        Self {
            voice: AtvVoiceSession::new(false),
            toggle_mode: false,
            use_remote_mic: false,
            connected: false,
            last_state: None,
            pnp: None,
            last_ctl: None,
            wanted: None,
            state_file: None,
            recent_ids: Vec::new(),
            remote_streaming: false,
            last_stop_ms: None,
            stale_closes: 0,
            last_stale_close_ms: None,
            now_ms: 0,
            low_nibble_first: false,
        }
    }

    /// A link that keeps its recent stream ids in `path`, so a stream the remote kept sending
    /// after the app quit (or crashed) is closed when the app connects again.
    pub fn with_state_file(path: PathBuf) -> Self {
        let mut link = Self::new();
        link.recent_ids = std::fs::read_to_string(&path)
            .unwrap_or_default()
            .split_whitespace()
            .filter_map(|h| u8::from_str_radix(h, 16).ok())
            .collect();
        let excess = link.recent_ids.len().saturating_sub(KEPT_STREAM_IDS);
        link.recent_ids.drain(..excess);
        link.state_file = Some(path);
        link
    }

    fn remember_stream(&mut self, id: u8) {
        if self.recent_ids.last() == Some(&id) {
            return;
        }
        self.recent_ids.retain(|&i| i != id);
        self.recent_ids.push(id);
        let excess = self.recent_ids.len().saturating_sub(KEPT_STREAM_IDS);
        self.recent_ids.drain(..excess);
        if let Some(path) = &self.state_file {
            let text: Vec<String> = self.recent_ids.iter().map(|i| format!("{i:02x}")).collect();
            if let Some(dir) = path.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(path, text.join(" "));
        }
    }

    /// MIC_CLOSE for every recent stream id, when audio arrives that no take or press explains.
    fn stale_close(&mut self) -> Vec<Vec<u8>> {
        let now = self.now_ms;
        let recent_stop = self.last_stop_ms.is_some_and(|t| now.saturating_sub(t) < STALE_AFTER_STOP_MS);
        let too_soon = self
            .last_stale_close_ms
            .is_some_and(|t| now.saturating_sub(t) < STALE_CLOSE_INTERVAL_MS);
        if self.recent_ids.is_empty() || self.stale_closes >= STALE_CLOSE_ATTEMPTS || recent_stop || too_soon {
            return Vec::new();
        }
        self.stale_closes += 1;
        self.last_stale_close_ms = Some(now);
        self.recent_ids.iter().map(|&i| AtvVoiceSession::close_command(i)).collect()
    }

    /// Which remote to keep; a connected one with another PnP ID is skipped.
    pub fn set_wanted(&mut self, wanted: Option<(u16, u16)>) -> LinkStep {
        self.wanted = wanted;
        let skip_peer = self.connected && self.pnp.is_some_and(|p| wanted.is_some_and(|w| w != p));
        LinkStep {
            skip_peer,
            ..LinkStep::default()
        }
    }

    pub fn is_connected(&self) -> bool {
        self.connected
    }

    /// A take is decoding the remote's audio (for the transport's audio log).
    pub fn taking(&self) -> bool {
        self.voice.active
    }

    fn status(voice: ChannelHealth) -> SystemBleVoiceEvent {
        let keys = if voice.is_ready() {
            ChannelHealth::NotApplicable
        } else {
            // Keys of this remote come from IOHID; a waiting voice link must not mask them.
            ChannelHealth::Unavailable {
                code: HealthCode::WaitingForDevice,
                hint: String::new(),
            }
        };
        SystemBleVoiceEvent::Source(SourceEvent::StatusChanged(SourceStatus {
            source_id: SYSTEM_BLE_SOURCE_ID.to_string(),
            transport: TransportKind::OsHid,
            keys,
            voice,
            exclusive_keys: false,
        }))
    }

    fn report(&self, ev: ReportEvents) -> LinkStep {
        let mut events = Vec::new();
        if ev.dropped_frames > 0 {
            events.push(SystemBleVoiceEvent::Source(SourceEvent::VoiceDropped(ev.dropped_frames)));
        }
        for edge in ev.voice_edges() {
            events.push(SystemBleVoiceEvent::Source(if edge {
                SourceEvent::VoiceStart
            } else {
                SourceEvent::VoiceEnd
            }));
        }
        if !ev.pcm_16k.is_empty() {
            events.push(SystemBleVoiceEvent::Source(SourceEvent::VoicePcm16k(ev.pcm_16k)));
        }
        LinkStep {
            writes: if self.connected { ev.commands } else { Vec::new() },
            events,
            skip_peer: false,
        }
    }

    /// Bluetooth state from the native side: 0 off, 1 unauthorized, 2 unsupported, 3 searching.
    pub fn on_state(&mut self, state: u8) -> LinkStep {
        let repeated = self.last_state == Some(state);
        self.last_state = Some(state);
        let mut step = if self.connected { self.on_gone() } else { LinkStep::default() };
        let (code, hint, notice) = match state {
            0 => (
                HealthCode::WaitingForDevice,
                "电脑蓝牙已关闭，遥控器麦克风暂不可用。",
                Some("电脑蓝牙已关闭：遥控器麦克风需要打开蓝牙。"),
            ),
            1 => (
                HealthCode::PermissionMissing,
                "没有蓝牙权限，遥控器麦克风不可用。",
                Some("遥控器麦克风需要蓝牙权限：请在「系统设置 → 隐私与安全性 → 蓝牙」里允许 10RemoteHub。"),
            ),
            2 => (HealthCode::VoiceChannelUnavailable, "这台电脑不支持蓝牙低功耗。", None),
            _ => (
                HealthCode::WaitingForDevice,
                "等待遥控器连上电脑蓝牙。",
                None,
            ),
        };
        if repeated {
            return step;
        }
        step.events.push(Self::status(ChannelHealth::Unavailable {
            code,
            hint: hint.to_string(),
        }));
        if let Some(n) = notice {
            step.events.push(SystemBleVoiceEvent::Notice(n.to_string()));
        }
        step
    }

    /// Audio and control notifications are on (`ready` is `<identifier>\t<name>`): ask for the
    /// remote's capabilities.
    pub fn on_ready(&mut self, ready: &str) -> LinkStep {
        self.voice = AtvVoiceSession::new(self.use_remote_mic);
        self.voice.set_toggle_mode(self.toggle_mode);
        self.voice.low_nibble_first = self.low_nibble_first;
        self.connected = true;
        self.last_state = None;
        self.remote_streaming = false;
        self.last_stop_ms = None;
        self.stale_closes = 0;
        self.last_stale_close_ms = None;
        let peripheral = ready.split('\t').next().map(str::trim).filter(|s| !s.is_empty());
        let mut events = vec![Self::status(ChannelHealth::Ready)];
        if let Some(id) = peripheral {
            events.push(SystemBleVoiceEvent::Peripheral(Some(id.to_ascii_uppercase())));
        }
        LinkStep {
            writes: vec![AtvVoiceSession::caps_command()],
            events,
            skip_peer: false,
        }
    }

    /// Ask the open link's capabilities again, so a 补键组件 that started after the link opened
    /// sees the query it binds the connection on. The answer only refreshes version, codecs and
    /// frame size; nothing is sent while voice is streaming.
    pub fn requery_caps(&self) -> LinkStep {
        LinkStep {
            writes: if self.connected && !self.voice.active {
                vec![AtvVoiceSession::caps_command()]
            } else {
                Vec::new()
            },
            ..LinkStep::default()
        }
    }

    pub fn on_gone(&mut self) -> LinkStep {
        if !self.connected {
            return LinkStep::default();
        }
        let ev = self.voice.disconnect();
        self.connected = false;
        self.pnp = None;
        self.last_ctl = None;
        self.remote_streaming = false;
        self.low_nibble_first = false;
        let mut step = self.report(ReportEvents {
            voice: ev.voice.filter(|v| !v),
            ..Default::default()
        });
        step.events.push(Self::status(ChannelHealth::Unavailable {
            code: HealthCode::WaitingForDevice,
            hint: "等待遥控器连上电脑蓝牙。".to_string(),
        }));
        step.events.push(SystemBleVoiceEvent::Peripheral(None));
        step
    }

    pub fn on_ctl(&mut self, data: &[u8]) -> LinkStep {
        let opcode = data.first().copied();
        match opcode {
            Some(0x04) => {
                self.remote_streaming = true;
                self.stale_closes = 0;
                if self.voice.version.0 >= 1 && data.len() >= 4 {
                    self.remember_stream(data[3]);
                }
            }
            Some(0x00) => {
                self.remote_streaming = false;
                self.last_stop_ms = Some(self.now_ms);
            }
            _ => {}
        }
        let ev = self.voice.on_ctl(data);
        let mut step = self.report(ev);
        // AUDIO_START (`04`) or START_SEARCH (`08`) mean the voice key; Google's remote sends
        // `08` right after its own `04` for the same press.
        if opcode == Some(0x04) || (opcode == Some(0x08) && self.last_ctl != Some(0x04)) {
            step.events.push(SystemBleVoiceEvent::VoiceKey);
        }
        self.last_ctl = opcode;
        step
    }

    /// Device Information PnP ID read from the remote.
    pub fn on_pnp(&mut self, data: &[u8]) -> LinkStep {
        self.pnp = parse_pnp_id(data);
        if let (Some(p), Some(w)) = (self.pnp, self.wanted) {
            if p != w {
                return LinkStep {
                    skip_peer: true,
                    ..LinkStep::default()
                };
            }
        }
        self.pnp_step()
    }

    fn pnp_step(&self) -> LinkStep {
        LinkStep {
            skip_peer: false,
            writes: Vec::new(),
            events: self
                .pnp
                .map(|(vendor, product)| SystemBleVoiceEvent::Pnp { vendor, product })
                .into_iter()
                .collect(),
        }
    }

    /// Voice settings of the remote in use changed (or were saved): apply them and repeat the
    /// PnP ID, so a remote saved while its link was already up still gets matched.
    pub fn set_modes(&mut self, toggle: bool, use_remote_mic: bool) -> LinkStep {
        self.set_toggle_mode(toggle);
        let mut step = self.set_use_remote_mic(use_remote_mic);
        step.events.extend(self.pnp_step().events);
        step
    }

    /// Device Information model number (`2A24`) read from the remote.
    pub fn on_model(&mut self, data: &[u8]) -> LinkStep {
        let model = String::from_utf8_lossy(data).trim().to_ascii_uppercase();
        // `ARN9` firmware packs its ADPCM nibbles low first (remote-mic-app hardware notes).
        self.low_nibble_first = model.contains("ARN9");
        self.voice.low_nibble_first = self.low_nibble_first;
        LinkStep::default()
    }

    pub fn on_audio(&mut self, data: &[u8]) -> LinkStep {
        let ev = self.voice.on_rx(data);
        let mut step = self.report(ev);
        if self.connected && !self.voice.active && !self.remote_streaming {
            // A stream nobody is using: left open by an earlier run, or a close the remote
            // ignored. It keeps the remote's microphone on and disturbs its key reports.
            step.writes.extend(self.stale_close());
        }
        step
    }

    /// The runtime opens (host-started utterance) or closes the remote's microphone.
    pub fn set_voice_active(&mut self, active: bool) -> LinkStep {
        if !self.connected {
            return LinkStep::default();
        }
        let ev = if active {
            self.voice.on_ctl(&[0x08])
        } else {
            self.voice.stop_voice()
        };
        self.report(ev)
    }

    pub fn set_toggle_mode(&mut self, toggle: bool) {
        self.toggle_mode = toggle;
        self.voice.set_toggle_mode(toggle);
    }

    pub fn set_use_remote_mic(&mut self, enabled: bool) -> LinkStep {
        self.use_remote_mic = enabled;
        let ev = self.voice.set_use_remote_mic(enabled);
        self.report(ev)
    }

    /// Periodic timer (every ~50 ms while connected): latched MIC_OPEN, MIC_EXTEND.
    pub fn tick(&mut self, now_ms: u64) -> LinkStep {
        self.now_ms = now_ms;
        if !self.connected {
            return LinkStep::default();
        }
        let ev = self.voice.tick(now_ms);
        self.report(ev)
    }

    /// Ends the link when the app stops using it (another remote selected).
    pub fn shutdown(&mut self) -> LinkStep {
        // Close the stream of a take in progress first: the remote would keep it running.
        let mut step = if self.connected && self.voice.active {
            let ev = self.voice.stop_voice();
            self.report(ev)
        } else {
            LinkStep::default()
        };
        let gone = self.on_gone();
        step.events.extend(gone.events);
        self.last_state = None;
        step.events.push(SystemBleVoiceEvent::Source(SourceEvent::StatusChanged(SourceStatus {
            source_id: SYSTEM_BLE_SOURCE_ID.to_string(),
            transport: TransportKind::OsHid,
            keys: ChannelHealth::Unavailable {
                code: HealthCode::WaitingForDevice,
                hint: String::new(),
            },
            voice: ChannelHealth::NotApplicable,
            exclusive_keys: false,
        })));
        step
    }
}

/// Parse a Device Information PnP ID value (`source, vendor LE, product LE, version LE`).
pub fn parse_pnp_id(data: &[u8]) -> Option<(u16, u16)> {
    (data.len() >= 7 && matches!(data[0], 1 | 2)).then(|| {
        (
            u16::from_le_bytes([data[1], data[2]]),
            u16::from_le_bytes([data[3], data[4]]),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn writes(step: &LinkStep) -> Vec<Vec<u8>> {
        step.writes.clone()
    }

    fn sources(step: &LinkStep) -> Vec<&SourceEvent> {
        step.events
            .iter()
            .filter_map(|e| match e {
                SystemBleVoiceEvent::Source(s) => Some(s),
                _ => None,
            })
            .collect()
    }

    fn voice_ready(step: &LinkStep) -> Option<bool> {
        sources(step).iter().find_map(|s| match s {
            SourceEvent::StatusChanged(st) => Some(st.voice_ready()),
            _ => None,
        })
    }

    #[test]
    fn ready_link_asks_caps_and_reports_voice_ready_without_claiming_keys() {
        let mut link = AtvLink::new();
        let step = link.on_ready("AAAA-1\tremote");
        assert_eq!(writes(&step), vec![vec![0x0A, 0x01, 0x00, 0x00, 0x03, 0x03]]);
        let SourceEvent::StatusChanged(st) = sources(&step)[0] else {
            panic!("status expected");
        };
        assert!(st.voice_ready());
        assert!(!st.keys_ready());
        assert_eq!(st.source_id, SYSTEM_BLE_SOURCE_ID);
    }

    #[test]
    fn caps_are_asked_again_only_on_an_idle_open_link() {
        let mut link = AtvLink::new();
        assert!(link.requery_caps().writes.is_empty());
        let _ = link.set_use_remote_mic(true);
        let _ = link.on_ready("AAAA-1\tremote");
        assert_eq!(writes(&link.requery_caps()), vec![AtvVoiceSession::caps_command()]);
        let _ = link.on_ctl(&[0x04, 0x03, 0x02, 0x07]);
        assert!(link.requery_caps().writes.is_empty());
    }

    #[test]
    fn remote_voice_key_streams_audio_and_ends_on_audio_stop() {
        let mut link = AtvLink::new();
        let _ = link.set_use_remote_mic(true);
        let _ = link.on_ready("AAAA-1\tremote");
        let _ = link.on_ctl(&[0x0B, 0x01, 0x00, 0x02, 0x03, 0x00, 0xA0, 0x00, 0x00]);
        let start = link.on_ctl(&[0x04, 0x03, 0x02, 0x07]);
        assert!(matches!(sources(&start)[..], [SourceEvent::VoiceStart]));
        // Google's remote follows its own AUDIO_START with START_SEARCH: same press, no reopen.
        assert!(link.on_ctl(&[0x08]).writes.is_empty());
        let audio = link.on_audio(&[0x11; 160]);
        assert!(sources(&audio)
            .iter()
            .any(|s| matches!(s, SourceEvent::VoicePcm16k(p) if !p.is_empty())));
        let stop = link.on_ctl(&[0x00]);
        assert!(sources(&stop).iter().any(|s| matches!(s, SourceEvent::VoiceEnd)));
    }

    #[test]
    fn host_stop_closes_the_stream_by_id_and_extend_keeps_it_open() {
        let mut link = AtvLink::new();
        let _ = link.set_use_remote_mic(true);
        let _ = link.on_ready("AAAA-1\tremote");
        let _ = link.on_ctl(&[0x0B, 0x01, 0x00, 0x02, 0x03, 0x00, 0xA0, 0x00, 0x00]);
        let _ = link.on_ctl(&[0x04, 0x03, 0x02, 0x07]);
        let _ = link.tick(0);
        let extend = link.tick(10_000);
        assert_eq!(writes(&extend), vec![vec![0x0E, 0x07]]);
        let stop = link.set_voice_active(false);
        assert_eq!(writes(&stop), vec![vec![0x0D, 0x07]]);
    }

    #[test]
    fn voice_key_is_ignored_while_remote_mic_is_off() {
        let mut link = AtvLink::new();
        let _ = link.on_ready("AAAA-1\tremote");
        let start = link.on_ctl(&[0x04, 0x03, 0x02, 0x07]);
        assert!(sources(&start).is_empty());
    }

    #[test]
    fn disconnect_mid_stream_ends_the_utterance_and_waits_again() {
        let mut link = AtvLink::new();
        let _ = link.set_use_remote_mic(true);
        let _ = link.on_ready("AAAA-1\tremote");
        let _ = link.on_ctl(&[0x04, 0x03, 0x02, 0x07]);
        let gone = link.on_gone();
        assert!(matches!(sources(&gone)[0], SourceEvent::VoiceEnd));
        assert_eq!(voice_ready(&gone), Some(false));
        assert!(gone.writes.is_empty());
        assert!(link.set_voice_active(true).writes.is_empty());
    }

    #[test]
    fn permission_denied_is_reported_once_with_a_notice() {
        let mut link = AtvLink::new();
        let first = link.on_state(1);
        assert!(first.events.iter().any(|e| matches!(e, SystemBleVoiceEvent::Notice(_))));
        assert!(link.on_state(1).events.is_empty());
        // Searching while no remote is connected is quiet after its first status.
        assert_eq!(link.on_state(3).events.len(), 1);
        assert!(link.on_state(3).events.is_empty());
    }

    #[test]
    fn voice_key_is_reported_once_per_press_even_with_remote_mic_off() {
        let mut link = AtvLink::new();
        let _ = link.on_ready("AAAA-1\tremote");
        let keys = |step: &LinkStep| step.events.iter().filter(|e| **e == SystemBleVoiceEvent::VoiceKey).count();
        assert_eq!(keys(&link.on_ctl(&[0x04, 0x03, 0x02, 0x07])), 1);
        assert_eq!(keys(&link.on_ctl(&[0x08])), 0);
        assert_eq!(keys(&link.on_ctl(&[0x00])), 0);
        // A remote that only asks for a search still counts.
        assert_eq!(keys(&link.on_ctl(&[0x08])), 1);
    }

    #[test]
    fn pnp_is_repeated_on_settings_sync_until_the_link_goes() {
        let mut link = AtvLink::new();
        let _ = link.on_ready("AAAA-1\tremote");
        let pnp = SystemBleVoiceEvent::Pnp { vendor: 0x18D1, product: 0x9450 };
        assert_eq!(link.on_pnp(&[0x02, 0xD1, 0x18, 0x50, 0x94, 0x1B, 0x01]).events, vec![pnp.clone()]);
        assert!(link.set_modes(false, true).events.contains(&pnp));
        let _ = link.on_gone();
        assert!(!link.set_modes(false, true).events.contains(&pnp));
    }

    #[test]
    fn another_remote_with_the_voice_service_is_skipped() {
        let mut link = AtvLink::new();
        link.set_wanted(Some((0x18D1, 0x9450)));
        let _ = link.on_ready("AAAA-1\tother");
        let step = link.on_pnp(&[0x01, 0x0A, 0x62, 0x07, 0x04, 0x00, 0x00]);
        assert!(step.skip_peer);
        assert!(step.events.is_empty());
        let _ = link.on_gone();
        let _ = link.on_ready("BBBB-2\twanted");
        let step = link.on_pnp(&[0x02, 0xD1, 0x18, 0x50, 0x94, 0x1B, 0x01]);
        assert!(!step.skip_peer);
        assert!(step.events.contains(&SystemBleVoiceEvent::Pnp { vendor: 0x18D1, product: 0x9450 }));
        // Switching to another remote drops the current link.
        assert!(link.set_wanted(Some((0x620A, 0x0407))).skip_peer);
    }

    fn temp_state(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("rh-atv-{name}-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn a_stream_left_running_by_an_earlier_run_is_closed_by_its_saved_id() {
        let path = temp_state("stale");
        {
            let mut first = AtvLink::with_state_file(path.clone());
            let _ = first.set_use_remote_mic(true);
            let _ = first.on_ready("AAAA-1\tremote");
            let _ = first.on_ctl(&[0x04, 0x03, 0x02, 0x50]);
            // The app quits mid-take without a clean shutdown.
        }
        let mut next = AtvLink::with_state_file(path.clone());
        let _ = next.tick(10_000);
        let _ = next.on_ready("AAAA-1\tremote");
        // Audio right after connecting, with no press and no take: close it by the saved id.
        assert_eq!(writes(&next.on_audio(&[0x11; 128])), vec![vec![0x0D, 0x50]]);
        // Not again on every packet ...
        assert!(writes(&next.on_audio(&[0x11; 128])).is_empty());
        // ... but again a while later if the remote kept going.
        let _ = next.tick(13_000);
        assert_eq!(writes(&next.on_audio(&[0x11; 128])), vec![vec![0x0D, 0x50]]);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn audio_during_a_press_or_right_after_its_stop_is_not_stale() {
        let mut link = AtvLink::with_state_file(temp_state("press"));
        let _ = link.on_ready("AAAA-1\tremote");
        let _ = link.tick(1_000);
        // Remote mic off: the press streams anyway; that is the user's press, not a stale stream.
        let _ = link.on_ctl(&[0x04, 0x03, 0x02, 0x51]);
        assert!(writes(&link.on_audio(&[0x11; 128])).is_empty());
        let _ = link.on_ctl(&[0x00, 0x02]);
        let _ = link.tick(1_300);
        assert!(writes(&link.on_audio(&[0x11; 128])).is_empty(), "packets still in flight");
        let _ = link.tick(2_500);
        assert_eq!(writes(&link.on_audio(&[0x11; 128])), vec![vec![0x0D, 0x51]]);
    }

    #[test]
    fn shutdown_mid_take_closes_the_stream_before_the_link_goes() {
        let mut link = AtvLink::new();
        let _ = link.set_use_remote_mic(true);
        let _ = link.on_ready("AAAA-1\tremote");
        let _ = link.on_ctl(&[0x04, 0x03, 0x02, 0x52]);
        let step = link.shutdown();
        assert_eq!(writes(&step), vec![vec![0x0D, 0x52]]);
        assert!(sources(&step).iter().any(|s| matches!(s, SourceEvent::VoiceEnd)));
        assert!(!link.is_connected());
    }

    #[test]
    fn arn9_model_number_switches_the_nibble_order() {
        let mut link = AtvLink::new();
        let _ = link.set_use_remote_mic(true);
        let _ = link.on_model(b"ARN9-B ");
        let _ = link.on_ready("AAAA-1\tremote");
        assert!(link.voice.low_nibble_first);
        let _ = link.on_gone();
        let _ = link.on_ready("BBBB-2\tremote");
        assert!(!link.voice.low_nibble_first, "the next remote reads its own model");
    }

    #[test]
    fn pnp_id_gives_vendor_and_product() {
        assert_eq!(
            parse_pnp_id(&[0x02, 0xD1, 0x18, 0x50, 0x94, 0x1B, 0x01]),
            Some((0x18D1, 0x9450))
        );
        assert_eq!(parse_pnp_id(&[0x00, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(parse_pnp_id(&[0x02, 0xD1]), None);
    }
}
