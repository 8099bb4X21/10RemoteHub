//! Single-owner voice session lifecycle and software dB gain processing.
//!
//! Full parity with v0.3.2 `session.py` + `controller_voice.py`:
//! - Supports both Computer Mic (`MicSource::Computer`) and Remote Mic (`MicSource::Remote`)
//! - Supports `Hold` / `Toggle` / `Manual` recognition trigger chords
//! - Supports `Hold` / `Toggle` physical voice-key recording modes
//! - Enforces 60-second max duration and guarantees recognition chord release on error/cancel

use crate::platform::PlatformBackend;
use remotehub_core::diagnostics::ErrorReason;
use remotehub_core::model::{
    InputRouting, MicSource, RecordMode, TriggerMode, UiElementSpec, VoiceConfig,
};

pub const MAX_RECORD_MS: u64 = 60_000;
/// Remote-mic audio is held this long after the trigger key goes down, then played in one go:
/// the input method needs a moment after its hotkey before it records, and the first syllable
/// would otherwise be lost.
pub const REMOTE_LEAD_MS: u64 = 250;
/// Where the platform can see who records from the virtual microphone, remote-mic audio is
/// held until a recognizer does, at most this long; then it plays anyway with a notice.
pub const REMOTE_LISTEN_WAIT_MS: u64 = 2_500;
/// After a remote-mic take ends, the trigger key is released only once everything already fed
/// to the virtual microphone has played, plus this margin (v0.3.1 drained the same way).
pub const REMOTE_DRAIN_MARGIN_MS: u64 = 150;
/// 16 kHz mono PCM16: bytes per millisecond.
const PCM_BYTES_PER_MS: u64 = 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceOwner {
    ComputerMic,
    RemoteMic,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VoiceEvent {
    Started { owner: VoiceOwner },
    Level(u8),
    Stopped,
    Expired,
    Error { reason: ErrorReason, message: String },
    /// Something the user should know; the take goes on.
    Notice(String),
}

/// Compute normalized visual audio meter level (0..=100) from mono 16-bit LE PCM.
pub fn pcm_level_percent(pcm_le16: &[u8]) -> u8 {
    if pcm_le16.len() < 2 {
        return 0;
    }
    let mut sum_sq = 0.0_f64;
    let mut count = 0usize;
    for chunk in pcm_le16.chunks_exact(2) {
        let s = f64::from(i16::from_le_bytes([chunk[0], chunk[1]])) / 32768.0;
        sum_sq += s * s;
        count += 1;
    }
    if count == 0 {
        return 0;
    }
    let rms = (sum_sq / count as f64).sqrt();
    (rms * 500.0).round().clamp(0.0, 100.0) as u8
}

/// Apply software gain in dB (`0.0..=24.0`) to mono 16-bit signed LE PCM with clean saturation.
/// Longest WAV accepted by the voice-page path test (v0.3.1「选择 WAV 录音并发送到虚拟麦克风」).
pub const WAV_TEST_MAX_SECONDS: usize = 60;

/// Decode a RIFF/WAVE file (PCM 8/16/24/32-bit or IEEE float 32-bit, any rate and channel count)
/// into 16 kHz mono little-endian PCM16 for the virtual microphone.
pub fn decode_wav_to_pcm16k(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let bad = || "不是有效的 WAV 文件（需要 PCM 或 32 位浮点 WAV）".to_string();
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(bad());
    }
    let (mut fmt, mut data): (Option<&[u8]>, Option<&[u8]>) = (None, None);
    let mut i = 12usize;
    while i + 8 <= bytes.len() {
        let id = &bytes[i..i + 4];
        let len = u32::from_le_bytes([bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]]) as usize;
        let start = i + 8;
        let end = start.saturating_add(len).min(bytes.len());
        match id {
            b"fmt " => fmt = Some(&bytes[start..end]),
            b"data" => data = Some(&bytes[start..end]),
            _ => {}
        }
        i = start.saturating_add(len).saturating_add(len & 1);
    }
    let (fmt, data) = (fmt.ok_or_else(bad)?, data.ok_or_else(bad)?);
    if fmt.len() < 16 {
        return Err(bad());
    }
    let mut format = u16::from_le_bytes([fmt[0], fmt[1]]);
    let channels = u16::from_le_bytes([fmt[2], fmt[3]]).max(1) as usize;
    let rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]) as usize;
    let bits = u16::from_le_bytes([fmt[14], fmt[15]]) as usize;
    if format == 0xFFFE && fmt.len() >= 26 {
        format = u16::from_le_bytes([fmt[24], fmt[25]]); // WAVE_FORMAT_EXTENSIBLE sub-format
    }
    let bytes_per = bits / 8;
    if rate < 4000 || rate > 192_000 || bytes_per == 0 || !matches!((format, bits), (1, 8 | 16 | 24 | 32) | (3, 32)) {
        return Err(bad());
    }
    let frame = bytes_per * channels;
    let sample = |b: &[u8]| -> f32 {
        match (format, bits) {
            (1, 8) => (b[0] as f32 - 128.0) / 128.0,
            (1, 16) => i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0,
            (1, 24) => (i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8) as f32 / 8_388_608.0,
            (1, 32) => i32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32 / 2_147_483_648.0,
            _ => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
        }
    };
    let max_frames = rate * WAV_TEST_MAX_SECONDS;
    let mono: Vec<f32> = data
        .chunks_exact(frame)
        .take(max_frames)
        .map(|f| f.chunks_exact(bytes_per).map(sample).sum::<f32>() / channels as f32)
        .collect();
    if mono.is_empty() {
        return Err("WAV 文件里没有音频数据".to_string());
    }
    // Linear resample to 16 kHz.
    let out_len = ((mono.len() as u64 * 16_000) / rate as u64).max(1) as usize;
    let step = rate as f64 / 16_000.0;
    let mut out = Vec::with_capacity(out_len * 2);
    for n in 0..out_len {
        let pos = n as f64 * step;
        let i0 = pos.floor() as usize;
        let frac = (pos - i0 as f64) as f32;
        let a = mono[i0.min(mono.len() - 1)];
        let b = mono[(i0 + 1).min(mono.len() - 1)];
        let v = ((a + (b - a) * frac).clamp(-1.0, 1.0) * 32767.0) as i16;
        out.extend_from_slice(&v.to_le_bytes());
    }
    Ok(out)
}

/// Remote-mic clean-up before the gain: a first-order 100 Hz high-pass (removes the DC offset
/// some decoders leave, e.g. `18D1:9450` starts near +4000; primed on sample 0 to avoid an
/// initial step thump) and, after the gain, a soft-knee limiter capping at -1 dBFS instead of
/// brick-wall clipping. State carries across chunks of one take.
#[derive(Debug, Clone, Copy, Default)]
pub struct RemoteConditioner {
    primed: bool,
    last_x: f32,
    last_y: f32,
}

/// Highest sample the limiter lets through (-1 dBFS).
pub const REMOTE_LIMIT: i16 = 29_204;

impl RemoteConditioner {
    /// High-pass, gain and soft-knee limit one chunk of 16 kHz PCM16 LE.
    pub fn process(&mut self, pcm_le16: &[u8], gain_db: f32) -> Vec<u8> {
        let alpha = (-2.0 * std::f32::consts::PI * 100.0 / 16_000.0).exp();
        let scale = 10.0_f32.powf(gain_db.clamp(0.0, 24.0) / 20.0);
        let limit = f32::from(REMOTE_LIMIT);
        let knee = limit * 0.75;
        let headroom = limit - knee;
        let mut out = Vec::with_capacity(pcm_le16.len());
        for chunk in pcm_le16.chunks_exact(2) {
            let x = f32::from(i16::from_le_bytes([chunk[0], chunk[1]]));
            if !self.primed {
                self.primed = true;
                self.last_x = x;
                self.last_y = 0.0;
            } else {
                self.last_y = alpha * (self.last_y + x - self.last_x);
                self.last_x = x;
            }
            let boosted = self.last_y * scale;
            let mag = boosted.abs();
            let limited = if mag <= knee {
                boosted
            } else {
                boosted.signum() * (knee + headroom * ((mag - knee) / headroom).tanh())
            };
            let y = limited.round().clamp(-limit, limit) as i16;
            out.extend_from_slice(&y.to_le_bytes());
        }
        out
    }
}

pub fn apply_gain_db(pcm_le16: &[u8], gain_db: f32) -> Vec<u8> {
    if gain_db <= 0.01 || pcm_le16.len() < 2 {
        return pcm_le16.to_vec();
    }
    let scale = 10.0_f32.powf(gain_db.clamp(0.0, 24.0) / 20.0);
    let mut out = Vec::with_capacity(pcm_le16.len());
    for chunk in pcm_le16.chunks_exact(2) {
        let sample = i16::from_le_bytes([chunk[0], chunk[1]]);
        let boosted = (f32::from(sample) * scale).round().clamp(-32768.0, 32767.0) as i16;
        out.extend_from_slice(&boosted.to_le_bytes());
    }
    out
}

/// Privacy-safe numeric audio summary of one completed remote-mic take (no audio content).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PcmTakeSummary {
    pub samples: u64,
    pub raw_rms: u16,
    pub raw_dc: i32,
    pub out_rms: u16,
    pub out_peak: u16,
    pub clipped: u64,
}

#[derive(Default)]
struct PcmTakeAccumulator {
    samples: u64,
    raw_sum: i64,
    raw_sum_sq: f64,
    out_sum_sq: f64,
    out_peak: u16,
    clipped: u64,
}

impl PcmTakeAccumulator {
    fn observe(&mut self, raw_le16: &[u8], out_le16: &[u8]) {
        for (r, o) in raw_le16.chunks_exact(2).zip(out_le16.chunks_exact(2)) {
            let rv = i16::from_le_bytes([r[0], r[1]]);
            let ov = i16::from_le_bytes([o[0], o[1]]);
            self.samples += 1;
            self.raw_sum += i64::from(rv);
            self.raw_sum_sq += f64::from(rv) * f64::from(rv);
            self.out_sum_sq += f64::from(ov) * f64::from(ov);
            let abs = ov.unsigned_abs();
            if abs > self.out_peak {
                self.out_peak = abs;
            }
            if abs >= REMOTE_LIMIT as u16 {
                self.clipped += 1;
            }
        }
    }

    fn finish(self) -> Option<PcmTakeSummary> {
        if self.samples == 0 {
            return None;
        }
        let n = self.samples as f64;
        Some(PcmTakeSummary {
            samples: self.samples,
            raw_rms: (self.raw_sum_sq / n).sqrt().round().clamp(0.0, 32768.0) as u16,
            raw_dc: (self.raw_sum / self.samples as i64) as i32,
            out_rms: (self.out_sum_sq / n).sqrt().round().clamp(0.0, 32768.0) as u16,
            out_peak: self.out_peak,
            clipped: self.clipped,
        })
    }
}

pub struct VoiceSession {
    owner: Option<VoiceOwner>,
    started_at_ms: u64,
    pending_remote_start_until_ms: Option<u64>,
    pending_remote_source: Option<String>,
    suppressed_stale_source: Option<String>,
    recognition_started: bool,
    /// When set, the recognition trigger hotkey waits for a system default-input switch to settle.
    pending_trigger_at_ms: Option<u64>,
    active_trigger_keys: Vec<String>,
    active_trigger_mode: TriggerMode,
    active_gain_db: f32,
    toggled_on: bool,
    /// Remote-mic audio held until this time (see [`REMOTE_LEAD_MS`]), or until a recognizer
    /// records while `awaiting_listener` (see [`REMOTE_LISTEN_WAIT_MS`]).
    lead_until_ms: Option<u64>,
    awaiting_listener: bool,
    lead_buf: Vec<u8>,
    /// High-pass and limiter state of the current remote-mic take.
    conditioner: RemoteConditioner,
    /// Read-only PCM level stats for diagnostics (`voice.log`).
    pcm_stats: PcmTakeAccumulator,
    last_take_stats: Option<PcmTakeSummary>,
    /// First audio handed to the virtual microphone, and how much has been handed over.
    playback_start_ms: Option<u64>,
    fed_ms: u64,
    /// The take ended; the trigger key is released when this time is reached.
    drain_until_ms: Option<u64>,
}

impl Default for VoiceSession {
    fn default() -> Self {
        Self::new()
    }
}

impl VoiceSession {
    pub fn new() -> Self {
        Self {
            owner: None,
            started_at_ms: 0,
            pending_remote_start_until_ms: None,
            pending_remote_source: None,
            suppressed_stale_source: None,
            recognition_started: false,
            pending_trigger_at_ms: None,
            active_trigger_keys: Vec::new(),
            active_trigger_mode: TriggerMode::Hold,
            active_gain_db: 12.0,
            toggled_on: false,
            lead_until_ms: None,
            awaiting_listener: false,
            lead_buf: Vec::new(),
            conditioner: RemoteConditioner::default(),
            pcm_stats: PcmTakeAccumulator::default(),
            last_take_stats: None,
            playback_start_ms: None,
            fed_ms: 0,
            drain_until_ms: None,
        }
    }

    pub fn last_take_stats(&self) -> Option<PcmTakeSummary> {
        self.last_take_stats
    }

    pub fn started_at_ms(&self) -> u64 {
        self.started_at_ms
    }

    /// A remote-mic take that ended and is still playing its queued audio.
    pub fn is_draining(&self) -> bool {
        self.drain_until_ms.is_some()
    }

    /// Audio handed to the virtual microphone that has not played yet (ms).
    fn queued_ms(&self, now_ms: u64) -> u64 {
        let held = self.lead_buf.len() as u64 / PCM_BYTES_PER_MS;
        let playing = self
            .playback_start_ms
            .map_or(0, |start| self.fed_ms.saturating_sub(now_ms.saturating_sub(start)));
        held + playing
    }

    /// Hand PCM to the virtual microphone, tracking how much is queued.
    fn feed_output(
        &mut self,
        pcm: &[u8],
        now_ms: u64,
        platform: &dyn PlatformBackend,
    ) -> Result<bool, String> {
        if pcm.is_empty() {
            return Ok(true);
        }
        let start = *self.playback_start_ms.get_or_insert(now_ms);
        // Never count time the output sat idle as queued audio.
        let played = now_ms.saturating_sub(start);
        if self.fed_ms < played {
            self.fed_ms = played;
        }
        self.fed_ms += pcm.len() as u64 / PCM_BYTES_PER_MS;
        platform.audio_feed_pcm16k_tracked(pcm)
    }

    /// Whether the held lead-in may play: its time is up, or the recognizer it waits for records.
    fn lead_due(&self, now_ms: u64, platform: &dyn PlatformBackend) -> bool {
        if self.pending_trigger_at_ms.is_some() {
            return false;
        }
        let Some(until) = self.lead_until_ms else {
            return false;
        };
        if now_ms >= until {
            return true;
        }
        if !self.awaiting_listener {
            return false;
        }
        match platform.audio_recognizer_listening() {
            Some(listening) => listening,
            // The platform lost track: behave as without it.
            None => now_ms >= self.started_at_ms + REMOTE_LEAD_MS,
        }
    }

    /// Fire a deferred recognition trigger once the post-switch settle window has elapsed.
    /// Returns `false` if firing failed and the session was stopped.
    fn fire_pending_trigger(
        &mut self,
        now_ms: u64,
        platform: &dyn PlatformBackend,
        events: &mut Vec<VoiceEvent>,
    ) -> bool {
        if !self.pending_trigger_at_ms.is_some_and(|at| now_ms >= at) {
            return true;
        }
        self.pending_trigger_at_ms = None;
        let trigger_res = match self.active_trigger_mode {
            TriggerMode::Hold => platform.send_keys(&self.active_trigger_keys, true),
            TriggerMode::Toggle => platform.tap_keys(&self.active_trigger_keys),
            TriggerMode::Manual => Ok(()),
        };
        if let Err(err) = trigger_res {
            self.toggled_on = false;
            self.stop_session(platform, events);
            events.push(VoiceEvent::Error {
                reason: ErrorReason::PermissionMissing,
                message: format!("无法触发语音输入法快捷键：{err}"),
            });
            return false;
        }
        self.recognition_started = self.active_trigger_mode != TriggerMode::Manual;
        true
    }

    /// Release the held lead-in once it is due (or right away when `force`).
    fn flush_lead(
        &mut self,
        now_ms: u64,
        force: bool,
        platform: &dyn PlatformBackend,
        events: &mut Vec<VoiceEvent>,
    ) -> Result<(), String> {
        if self.lead_until_ms.is_none() || !(force || self.lead_due(now_ms, platform)) {
            return Ok(());
        }
        if self.awaiting_listener && !force && platform.audio_recognizer_listening() == Some(false) {
            events.push(VoiceEvent::Notice(
                "没检测到输入法在用虚拟麦克风录音，声音已照常送出。请确认语音快捷键能唤起输入法，且输入法的麦克风选的是「CABLE Output」。"
                    .to_string(),
            ));
        }
        self.lead_until_ms = None;
        self.awaiting_listener = false;
        let held = std::mem::take(&mut self.lead_buf);
        self.feed_output(&held, now_ms, platform).map(|_| ())
    }

    /// End a take: remote-mic takes first play out their queued audio (released in `tick`),
    /// anything else stops at once.
    fn finish_session(&mut self, now_ms: u64, platform: &dyn PlatformBackend, events: &mut Vec<VoiceEvent>) {
        if self.owner != Some(VoiceOwner::RemoteMic) || self.drain_until_ms.is_some() {
            if self.drain_until_ms.is_none() {
                self.stop_session(platform, events);
            }
            return;
        }
        if self.pending_trigger_at_ms.is_some() && !self.recognition_started {
            // Released before the post-switch trigger delay elapsed: stop cleanly without waking the IME.
            self.stop_session(platform, events);
            return;
        }
        if self.flush_lead(now_ms, true, platform, events).is_err() {
            self.stop_session(platform, events);
            return;
        }
        self.drain_until_ms = Some(now_ms + self.queued_ms(now_ms) + REMOTE_DRAIN_MARGIN_MS);
    }

    pub fn clear_stale_suppression(&mut self) {
        self.suppressed_stale_source = None;
    }

    fn source_matches_suppressed(suppressed: &str, incoming: Option<&str>) -> bool {
        let Some(inc) = incoming else {
            return true;
        };
        if suppressed == inc {
            return true;
        }
        suppressed == "ble:dongle" && inc.starts_with("ble:")
    }

    /// Consume a suppressed stale confirmation if `incoming` matches the cancelled source.
    pub fn consume_suppressed_stale_start(&mut self, incoming_source: Option<&str>) -> bool {
        let matched = self
            .suppressed_stale_source
            .as_deref()
            .is_some_and(|s| Self::source_matches_suppressed(s, incoming_source));
        if matched {
            self.suppressed_stale_source = None;
        }
        matched
    }

    pub fn is_awaiting_remote_start(&self, now_ms: u64) -> bool {
        self.pending_remote_start_until_ms
            .is_some_and(|until| now_ms <= until)
    }

    pub fn has_pending_remote_start(&self) -> bool {
        self.pending_remote_start_until_ms.is_some()
    }

    pub fn pending_remote_source(&self) -> Option<&str> {
        self.pending_remote_source.as_deref()
    }

    pub fn is_active(&self) -> bool {
        self.owner.is_some()
    }

    pub fn owner(&self) -> Option<VoiceOwner> {
        self.owner
    }

    /// Handle physical voice key edge according to `VoiceConfig` (`mic_source` & `record_mode`).
    /// `focus_before_voice`: `Some(None)` runs auto chat-input focus, `Some(Some(spec))` uses manual spec, `None` skips focus.
    /// Returns `(request_remote_stream: Option<bool>, events)`.
    #[allow(clippy::too_many_arguments)]
    pub fn on_voice_key(
        &mut self,
        down: bool,
        cfg: &VoiceConfig,
        remote_mic_supported: bool,
        remote_voice_channel_ready: bool,
        expected_source: Option<&str>,
        focus_before_voice: Option<(Option<&str>, Option<&UiElementSpec>)>,
        now_ms: u64,
        platform: &dyn PlatformBackend,
    ) -> (Option<bool>, Vec<VoiceEvent>) {
        let mut events = Vec::new();
        if cfg.mic_source == MicSource::Disabled {
            return (None, events);
        }

        let want_start = match cfg.record_mode {
            RecordMode::Hold => down,
            RecordMode::Toggle => {
                if !down {
                    return (None, events);
                }
                self.toggled_on = !self.toggled_on;
                self.toggled_on
            }
        };

        let use_remote = cfg.mic_source == MicSource::Remote && remote_mic_supported;
        if want_start {
            self.suppressed_stale_source = None;
            if self.drain_until_ms.is_some() {
                // A new press while the last take is still playing out: end that one now.
                self.stop_session(platform, &mut events);
            }
            if self.owner.is_some() {
                return (None, events);
            }
            if use_remote {
                if !remote_voice_channel_ready {
                    self.toggled_on = false;
                    events.push(VoiceEvent::Error {
                        reason: ErrorReason::CollectorNotReady,
                        message: "遥控器语音采集通道暂未就绪，请检查接收器连接或改选「用电脑麦克风」。"
                            .to_string(),
                    });
                    return (None, events);
                }
                let out_dev = (!cfg.output_device.trim().is_empty()).then_some(cfg.output_device.trim());
                if let Err(msg) = platform.is_audio_device_ready(out_dev) {
                    self.toggled_on = false;
                    events.push(VoiceEvent::Error {
                        reason: ErrorReason::VirtualMicMissing,
                        message: msg,
                    });
                    return (None, events);
                }
                // Request hardware collector to open voice stream; arm 10s admission window for `on_remote_stream_start`.
                self.pending_remote_start_until_ms = Some(now_ms.saturating_add(10_000));
                self.pending_remote_source = expected_source.map(str::to_string);
                return (Some(true), events);
            }
            if let Err((reason, message)) =
                self.start_session(VoiceOwner::ComputerMic, cfg, focus_before_voice, now_ms, platform)
            {
                self.toggled_on = false;
                events.push(VoiceEvent::Error { reason, message });
            } else {
                events.push(VoiceEvent::Started {
                    owner: VoiceOwner::ComputerMic,
                });
            }
            (None, events)
        } else {
            self.toggled_on = false;
            let had_pending = self.pending_remote_start_until_ms.take().is_some();
            let prev_src = self.pending_remote_source.take();
            let was_remote = self.owner == Some(VoiceOwner::RemoteMic);
            if had_pending {
                self.suppressed_stale_source = prev_src.or_else(|| expected_source.map(str::to_string));
            }
            if use_remote || had_pending || was_remote {
                self.finish_session(now_ms, platform, &mut events);
                return (Some(false), events);
            }
            self.stop_session(platform, &mut events);
            (None, events)
        }
    }

    /// Called when the USB/BLE collector confirms the remote microphone stream has opened.
    pub fn on_remote_stream_start(
        &mut self,
        cfg: &VoiceConfig,
        now_ms: u64,
        platform: &dyn PlatformBackend,
    ) -> Vec<VoiceEvent> {
        self.on_remote_stream_start_with_admission(cfg, now_ms, false, None, None, platform)
            .1
    }

    /// Returns `(optional_remote_stream_cmd, events)`.
    pub fn on_remote_stream_start_with_admission(
        &mut self,
        cfg: &VoiceConfig,
        now_ms: u64,
        hardware_key_direct: bool,
        incoming_source: Option<&str>,
        focus_before_voice: Option<(Option<&str>, Option<&UiElementSpec>)>,
        platform: &dyn PlatformBackend,
    ) -> (Option<bool>, Vec<VoiceEvent>) {
        let mut events = Vec::new();
        if cfg.mic_source != MicSource::Remote {
            return (None, events);
        }
        if self.consume_suppressed_stale_start(incoming_source) {
            // Reject delayed hardware confirmation from a previously cancelled/force-stopped start.
            self.pending_remote_start_until_ms = None;
            self.pending_remote_source = None;
            return (Some(false), events);
        }
        if !hardware_key_direct && !self.is_awaiting_remote_start(now_ms) {
            return (None, events);
        }
        self.pending_remote_start_until_ms = None;
        self.pending_remote_source = None;
        if self.drain_until_ms.is_some() {
            // The previous take is still playing out: end it so the new one can start.
            self.stop_session(platform, &mut events);
        }
        if self.owner.is_some() {
            return (None, events);
        }
        let out_dev = (!cfg.output_device.trim().is_empty()).then_some(cfg.output_device.trim());
        if let Err(msg) = platform.is_audio_device_ready(out_dev) {
            self.toggled_on = false;
            events.push(VoiceEvent::Error {
                reason: ErrorReason::VirtualMicMissing,
                message: msg,
            });
            return (Some(false), events);
        }
        if let Err((reason, message)) =
            self.start_session(VoiceOwner::RemoteMic, cfg, focus_before_voice, now_ms, platform)
        {
            self.toggled_on = false;
            events.push(VoiceEvent::Error { reason, message });
            return (Some(false), events);
        } else {
            events.push(VoiceEvent::Started {
                owner: VoiceOwner::RemoteMic,
            });
        }
        (None, events)
    }

    /// Feed decoded mono 16 kHz PCM from the remote microphone into the virtual mic output.
    /// Returns `(delivered, events)` where `delivered == false` means output queue dropped the frame.
    pub fn on_remote_pcm(
        &mut self,
        pcm_16k: &[u8],
        now_ms: u64,
        platform: &dyn PlatformBackend,
    ) -> (bool, Vec<VoiceEvent>) {
        let mut events = Vec::new();
        if self.owner != Some(VoiceOwner::RemoteMic) || pcm_16k.is_empty() {
            return (false, events);
        }
        if !self.fire_pending_trigger(now_ms, platform, &mut events) {
            return (false, events);
        }
        let boosted = self.conditioner.process(pcm_16k, self.active_gain_db);
        self.pcm_stats.observe(pcm_16k, &boosted);
        events.push(VoiceEvent::Level(pcm_level_percent(&boosted)));
        let fed = if self.lead_until_ms.is_some() && !self.lead_due(now_ms, platform) {
            // Lead-in: hold the first syllables until the input method records.
            self.lead_buf.extend_from_slice(&boosted);
            Ok(true)
        } else {
            self.flush_lead(now_ms, false, platform, &mut events)
                .and_then(|()| self.feed_output(&boosted, now_ms, platform))
        };
        if let (Ok(_), Some(until)) = (&fed, self.drain_until_ms) {
            // Late frames (the remote's tail) extend the playout.
            let need = now_ms + self.queued_ms(now_ms) + REMOTE_DRAIN_MARGIN_MS;
            self.drain_until_ms = Some(until.max(need));
        }
        match fed {
            Ok(delivered) => (delivered, events),
            Err(err) => {
                self.toggled_on = false;
                self.stop_session(platform, &mut events);
                events.push(VoiceEvent::Error {
                    reason: ErrorReason::VoiceNotConnected,
                    message: format!("遥控器音频写入失败：{err}"),
                });
                (false, events)
            }
        }
    }

    /// Called when the USB/BLE remote microphone stream finishes or disconnects.
    pub fn on_remote_stream_end(
        &mut self,
        now_ms: u64,
        platform: &dyn PlatformBackend,
    ) -> Vec<VoiceEvent> {
        let mut events = Vec::new();
        self.toggled_on = false;
        self.pending_remote_start_until_ms = None;
        self.pending_remote_source = None;
        self.suppressed_stale_source = None;
        if self.owner == Some(VoiceOwner::RemoteMic) {
            self.finish_session(now_ms, platform, &mut events);
        }
        events
    }

    /// Periodic tick enforcing the 60-second maximum recording window.
    pub fn tick(&mut self, now_ms: u64, platform: &dyn PlatformBackend) -> (bool, Vec<VoiceEvent>) {
        let mut events = Vec::new();
        if !self.fire_pending_trigger(now_ms, platform, &mut events) {
            return (true, events);
        }
        if self.flush_lead(now_ms, false, platform, &mut events).is_err() {
            self.stop_session(platform, &mut events);
            return (true, events);
        }
        if self.drain_until_ms.is_some_and(|until| now_ms >= until) {
            self.stop_session(platform, &mut events);
            return (false, events);
        }
        if let Some(until) = self.pending_remote_start_until_ms {
            if now_ms > until {
                self.pending_remote_start_until_ms = None;
                self.pending_remote_source = None;
                self.toggled_on = false;
            }
        }
        if let Some(owner) = self.owner {
            if now_ms.saturating_sub(self.started_at_ms) >= MAX_RECORD_MS {
                self.toggled_on = false;
                self.stop_session(platform, &mut events);
                events.push(VoiceEvent::Expired);
                return (owner == VoiceOwner::RemoteMic, events);
            }
        }
        (false, events)
    }

    /// Force-cancel active or pending voice session on disconnect, learn mode, pause, or shutdown.
    /// Returns `(need_collector_stop, events)` where `need_collector_stop == true` whenever a
    /// remote hardware voice handshake was pending OR actively streaming (R5-09).
    pub fn cancel_with_collector_stop(
        &mut self,
        platform: &dyn PlatformBackend,
    ) -> (bool, Vec<VoiceEvent>) {
        let mut events = Vec::new();
        let had_pending = self.pending_remote_start_until_ms.take().is_some();
        let prev_src = self.pending_remote_source.take();
        let was_remote = self.owner == Some(VoiceOwner::RemoteMic);
        self.toggled_on = false;
        if had_pending {
            self.suppressed_stale_source = prev_src.or_else(|| Some("ble:dongle".to_string()));
        }
        self.stop_session(platform, &mut events);
        (had_pending || was_remote, events)
    }

    /// Force-cancel active or pending voice session on disconnect, learn mode, pause, or shutdown.
    pub fn cancel(&mut self, platform: &dyn PlatformBackend) -> Vec<VoiceEvent> {
        self.cancel_with_collector_stop(platform).1
    }

    fn start_session(
        &mut self,
        owner: VoiceOwner,
        cfg: &VoiceConfig,
        focus_before_voice: Option<(Option<&str>, Option<&UiElementSpec>)>,
        now_ms: u64,
        platform: &dyn PlatformBackend,
    ) -> Result<(), (ErrorReason, String)> {
        if let Some((app_opt, spec_opt)) = focus_before_voice {
            platform.chat_focus_for_voice(app_opt, spec_opt);
        }
        if owner == VoiceOwner::RemoteMic {
            // Gain is applied once in `on_remote_pcm` (so the UI meter matches actual output);
            // pass 0.0 dB to the platform audio bridge to prevent double-gain clipping!
            let switch_default_input = cfg.input_routing != InputRouting::Fixed;
            let out_dev = (!cfg.output_device.trim().is_empty()).then_some(cfg.output_device.trim());
            platform
                .audio_start_with_device(0.0, switch_default_input, out_dev)
                .map_err(|e| (ErrorReason::VirtualMicMissing, e))?;
        }

        self.owner = Some(owner);
        self.started_at_ms = now_ms;
        self.active_trigger_keys = cfg.trigger_keys.clone();
        self.active_trigger_mode = cfg.trigger_mode;
        self.active_gain_db = cfg.gain_db;
        self.conditioner = RemoteConditioner::default();
        self.pcm_stats = PcmTakeAccumulator::default();
        self.pending_trigger_at_ms = None;

        let trigger_delay = if owner == VoiceOwner::RemoteMic && cfg.trigger_mode != TriggerMode::Manual {
            platform.audio_post_switch_trigger_delay_ms()
        } else {
            0
        };
        if trigger_delay > 0 {
            self.recognition_started = false;
            self.pending_trigger_at_ms = Some(now_ms + trigger_delay);
        } else {
            let trigger_res = match cfg.trigger_mode {
                TriggerMode::Hold => platform.send_keys(&cfg.trigger_keys, true),
                TriggerMode::Toggle => platform.tap_keys(&cfg.trigger_keys),
                TriggerMode::Manual => Ok(()),
            };
            if let Err(err) = trigger_res {
                let mut msg = format!("无法触发语音输入法快捷键：{err}");
                if owner == VoiceOwner::RemoteMic {
                    if let Err(restore_err) = platform.audio_stop_checked() {
                        msg.push_str(&format!("；同时还原默认麦克风失败：{restore_err}"));
                    }
                }
                self.owner = None;
                return Err((ErrorReason::PermissionMissing, msg));
            }
            self.recognition_started = cfg.trigger_mode != TriggerMode::Manual;
        }
        self.lead_buf.clear();
        self.playback_start_ms = None;
        self.fed_ms = 0;
        self.drain_until_ms = None;
        let will_recognize = self.recognition_started || self.pending_trigger_at_ms.is_some();
        let hold = owner == VoiceOwner::RemoteMic && will_recognize;
        self.awaiting_listener = hold && platform.audio_recognizer_listening().is_some();
        let wait = if self.awaiting_listener { REMOTE_LISTEN_WAIT_MS } else { REMOTE_LEAD_MS };
        self.lead_until_ms = hold.then(|| now_ms + trigger_delay + wait);
        Ok(())
    }

    fn stop_session(&mut self, platform: &dyn PlatformBackend, events: &mut Vec<VoiceEvent>) {
        self.pending_trigger_at_ms = None;
        self.lead_until_ms = None;
        self.awaiting_listener = false;
        self.lead_buf.clear();
        self.playback_start_ms = None;
        self.fed_ms = 0;
        self.drain_until_ms = None;
        let Some(owner) = self.owner.take() else {
            return;
        };
        if owner == VoiceOwner::RemoteMic {
            self.last_take_stats = std::mem::take(&mut self.pcm_stats).finish();
            if let Err(restore_err) = platform.audio_stop_checked() {
                events.push(VoiceEvent::Error {
                    reason: ErrorReason::VirtualMicMissing,
                    message: restore_err,
                });
            }
        }
        if self.recognition_started {
            let res = match self.active_trigger_mode {
                TriggerMode::Hold => platform.send_keys(&self.active_trigger_keys, false),
                TriggerMode::Toggle => platform.tap_keys(&self.active_trigger_keys),
                TriggerMode::Manual => Ok(()),
            };
            if let Err(err) = res {
                events.push(VoiceEvent::Error {
                    reason: ErrorReason::PermissionMissing,
                    message: format!("释放语音快捷键失败：{err}"),
                });
            }
            self.recognition_started = false;
        }
        events.push(VoiceEvent::Stopped);
    }
}

#[cfg(test)]
mod wav_decode_tests {
    use super::*;

    fn wav(format: u16, channels: u16, rate: u32, bits: u16, data: &[u8]) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(b"RIFF");
        v.extend_from_slice(&((36 + data.len()) as u32).to_le_bytes());
        v.extend_from_slice(b"WAVEfmt ");
        v.extend_from_slice(&16u32.to_le_bytes());
        v.extend_from_slice(&format.to_le_bytes());
        v.extend_from_slice(&channels.to_le_bytes());
        v.extend_from_slice(&rate.to_le_bytes());
        let block = channels * bits / 8;
        v.extend_from_slice(&(rate * block as u32).to_le_bytes());
        v.extend_from_slice(&block.to_le_bytes());
        v.extend_from_slice(&bits.to_le_bytes());
        v.extend_from_slice(b"data");
        v.extend_from_slice(&(data.len() as u32).to_le_bytes());
        v.extend_from_slice(data);
        v
    }

    #[test]
    fn passes_16k_mono_pcm16_through() {
        let samples: Vec<u8> = [1000i16, -1000, 2000, -2000].iter().flat_map(|s| s.to_le_bytes()).collect();
        let out = decode_wav_to_pcm16k(&wav(1, 1, 16_000, 16, &samples)).unwrap();
        assert_eq!(out.len(), samples.len());
        assert_eq!(i16::from_le_bytes([out[0], out[1]]), 999);
    }

    #[test]
    fn downmixes_stereo_and_resamples_48k() {
        // 48 kHz stereo, 480 frames (10 ms) -> 160 mono samples at 16 kHz.
        let data: Vec<u8> = (0..480).flat_map(|_| [8000i16, 0].iter().flat_map(|s| s.to_le_bytes()).collect::<Vec<_>>()).collect();
        let out = decode_wav_to_pcm16k(&wav(1, 2, 48_000, 16, &data)).unwrap();
        assert_eq!(out.len(), 160 * 2);
        let v = i16::from_le_bytes([out[10], out[11]]);
        assert!((3990..=4010).contains(&v), "stereo average, got {v}");
    }

    #[test]
    fn decodes_float32_and_rejects_garbage() {
        let data: Vec<u8> = [0.5f32, -0.5].iter().flat_map(|s| s.to_le_bytes()).collect();
        let out = decode_wav_to_pcm16k(&wav(3, 1, 16_000, 32, &data)).unwrap();
        assert_eq!(i16::from_le_bytes([out[0], out[1]]), 16383);
        assert!(decode_wav_to_pcm16k(b"not a wav file at all").is_err());
        assert!(decode_wav_to_pcm16k(&wav(2, 1, 16_000, 4, &[0, 0])).is_err());
    }

    fn pcm(samples: impl IntoIterator<Item = i16>) -> Vec<u8> {
        samples.into_iter().flat_map(i16::to_le_bytes).collect()
    }

    fn samples(pcm: &[u8]) -> Vec<i16> {
        pcm.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
    }

    #[test]
    fn remote_conditioner_removes_a_dc_offset_across_chunks() {
        // A take from 18D1:9450 starts with the decoder sitting near +4000.
        let mut c = RemoteConditioner::default();
        let mut tail = Vec::new();
        for _ in 0..10 {
            tail = samples(&c.process(&pcm(std::iter::repeat_n(4000i16, 1600)), 0.0));
        }
        // After a second of constant input the output has settled at zero.
        assert!(tail.iter().all(|&v| v.abs() <= 2), "{:?}", &tail[..8]);
    }

    #[test]
    fn remote_conditioner_limits_instead_of_clipping_and_keeps_speech_band() {
        let mut c = RemoteConditioner::default();
        // A 1 kHz tone at -6 dBFS with 12 dB of gain would clip at full scale.
        let tone: Vec<i16> = (0..3200)
            .map(|n| (16_000.0 * (2.0 * std::f32::consts::PI * 1000.0 * n as f32 / 16_000.0).sin()) as i16)
            .collect();
        let out = samples(&c.process(&pcm(tone.iter().copied()), 12.0));
        assert_eq!(out.len(), tone.len());
        assert!(out.iter().all(|&v| v.abs() <= REMOTE_LIMIT));
        assert!(out.iter().any(|&v| v.abs() == REMOTE_LIMIT));
        // Without gain the 1 kHz band passes almost untouched (about -0.2 dB, 0.3.1's filter).
        let mut c = RemoteConditioner::default();
        let quiet: Vec<i16> = tone.iter().map(|v| v / 4).collect();
        let out = samples(&c.process(&pcm(quiet.iter().copied()), 0.0));
        let peak = out[1600..].iter().map(|v| v.abs()).max().unwrap();
        assert!((3800..=4010).contains(&peak), "{peak}");
        // Soft-knee limiter smoothly compresses moderate peaks (~30k) below REMOTE_LIMIT instead of hard flat-topping.
        let mut c = RemoteConditioner::default();
        let moderate: Vec<i16> = tone.iter().map(|v| v / 2).collect(); // peak 8000 -> +12 dB = 31849
        let out = samples(&c.process(&pcm(moderate.iter().copied()), 12.0));
        let mod_peak = out[1600..].iter().map(|v| v.abs()).max().unwrap();
        assert!(mod_peak > 26_000 && mod_peak < REMOTE_LIMIT, "soft-knee peak={mod_peak}");
        // Priming sample 0 eliminates the initial DC step thump on short takes.
        let mut c = RemoteConditioner::default();
        let dc_short = samples(&c.process(&pcm(std::iter::repeat_n(-900i16, 160)), 12.0));
        assert!(dc_short.iter().all(|&v| v == 0), "primed DC step: {:?}", &dc_short[..8]);
    }
}
