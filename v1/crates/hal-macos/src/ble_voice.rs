//! Remote-microphone voice over the Mac's built-in Bluetooth: CoreBluetooth transport for
//! [`remotehub_core::system_ble_voice::AtvLink`]. `native/BleVoice.m` only moves bytes.

pub use remotehub_core::system_ble_voice::{SYSTEM_BLE_SOURCE_ID, SystemBleVoiceEvent};

#[cfg(target_os = "macos")]
pub use native::{MacBleVoice, MacBleVoiceHandle};

#[cfg(target_os = "macos")]
mod native {
    use remotehub_core::system_ble_voice::{AtvLink, LinkStep, SystemBleVoiceEvent};
    use std::ffi::c_void;
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    type NativeCb = extern "C" fn(*mut c_void, i32, *const u8, usize);

    unsafe extern "C" {
        fn rh_ble_voice_start(cb: NativeCb, ctx: *mut c_void) -> *mut c_void;
        fn rh_ble_voice_write(handle: *mut c_void, data: *const u8, len: usize);
        fn rh_ble_voice_stop(handle: *mut c_void);
        fn rh_ble_voice_skip(handle: *mut c_void);
    }

    const KIND_STATE: i32 = 0;
    const KIND_READY: i32 = 1;
    const KIND_GONE: i32 = 2;
    const KIND_CTL: i32 = 3;
    const KIND_AUDIO: i32 = 4;
    const KIND_PNP: i32 = 5;
    const KIND_LOG: i32 = 6;
    const KIND_MODEL: i32 = 7;
    const KIND_BATTERY: i32 = 8;

    /// Timer step while a remote is connected (latched MIC_OPEN, MIC_EXTEND); idle otherwise.
    const TICK: Duration = Duration::from_millis(50);
    const IDLE_WAIT: Duration = Duration::from_millis(500);

    enum Cmd {
        Native(i32, Vec<u8>),
        SetVoice(bool),
        SetModes { toggle: bool, use_remote_mic: bool },
        SetWanted(Option<(u16, u16)>),
        Enable(bool),
        Shutdown,
    }

    extern "C" fn on_native(ctx: *mut c_void, kind: i32, data: *const u8, len: usize) {
        // SAFETY: `ctx` is the worker's boxed `Sender`, freed only after `rh_ble_voice_stop`
        // returned, after which no callback runs.
        let tx = unsafe { &*(ctx as *const Sender<Cmd>) };
        let bytes = if data.is_null() || len == 0 {
            Vec::new()
        } else {
            unsafe { std::slice::from_raw_parts(data, len) }.to_vec()
        };
        let _ = tx.send(Cmd::Native(kind, bytes));
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    fn app_support() -> Option<std::path::PathBuf> {
        let home = std::env::var_os("HOME")?;
        Some(std::path::Path::new(&home).join("Library/Application Support/RemoteHub"))
    }

    /// Audio notifications per second for `ble-system.log`: how many, bytes, whether a take was
    /// decoding them, and max inter-packet gap (ms) to surface BLE RF loss/stalls directly.
    #[derive(Default)]
    struct AudioTally {
        since: Option<Instant>,
        last_at: Option<Instant>,
        notes: u32,
        bytes: usize,
        in_take: u32,
        max_gap_ms: u64,
    }

    impl AudioTally {
        fn note(&mut self, len: usize, taking: bool) {
            let now = Instant::now();
            self.since.get_or_insert(now);
            if let Some(prev) = self.last_at {
                let gap = now.saturating_duration_since(prev).as_millis() as u64;
                if gap > self.max_gap_ms {
                    self.max_gap_ms = gap;
                }
            }
            self.last_at = Some(now);
            self.notes += 1;
            self.bytes += len;
            if taking {
                self.in_take += 1;
            }
        }

        fn flush(&mut self, force: bool) -> Option<String> {
            let due = self
                .since
                .is_some_and(|t| force || t.elapsed() >= Duration::from_secs(1));
            if !due || self.notes == 0 {
                return None;
            }
            let line = format!(
                "audio {} notes {} B in take {} (max_gap {} ms)",
                self.notes, self.bytes, self.in_take, self.max_gap_ms
            );
            *self = Self::default();
            Some(line)
        }
    }

    /// `logs/ble-system.log`: link, control traffic, and per-second audio counts (never raw audio).
    fn diag(line: &str) {
        let Some(base) = app_support() else {
            return;
        };
        let dir = base.join("logs");
        let path = dir.join("ble-system.log");
        let _ = std::fs::create_dir_all(&dir);
        if std::fs::metadata(&path).is_ok_and(|m| m.len() >= 512 * 1024) {
            let _ = std::fs::rename(&path, path.with_extension("log.1"));
        }
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            use std::io::Write;
            let _ = writeln!(f, "{ts:.3} {line}");
        }
    }

    /// The native `RHBleVoice` plus the boxed sender its callbacks use.
    struct NativeLink {
        handle: *mut c_void,
        ctx: *mut Sender<Cmd>,
    }

    impl NativeLink {
        fn start(tx: &Sender<Cmd>) -> Self {
            let ctx = Box::into_raw(Box::new(tx.clone()));
            let handle = unsafe { rh_ble_voice_start(on_native, ctx.cast()) };
            Self { handle, ctx }
        }

        fn write(&self, data: &[u8]) {
            unsafe { rh_ble_voice_write(self.handle, data.as_ptr(), data.len()) };
        }
    }

    impl Drop for NativeLink {
        fn drop(&mut self) {
            unsafe {
                rh_ble_voice_stop(self.handle);
                drop(Box::from_raw(self.ctx));
            }
        }
    }

    /// Owns the link and the native side; every command and callback is handled here, so the
    /// runtime's callbacks never run inside a lock the runtime itself may hold.
    fn run_worker(rx: Receiver<Cmd>, tx: Sender<Cmd>, on_event: Box<dyn Fn(SystemBleVoiceEvent) + Send>) {
        let epoch = Instant::now();
        let mut link = match app_support() {
            Some(base) => AtvLink::with_state_file(base.join("ble-voice-streams")),
            None => AtvLink::new(),
        };
        let mut native: Option<NativeLink> = None;
        let mut last_wanted: Option<(u16, u16)> = None;
        let mut last_tick = Instant::now();
        let mut audio_tally = AudioTally::default();
        loop {
            let wait = if link.is_connected() { TICK } else { IDLE_WAIT };
            let step = match rx.recv_timeout(wait) {
                Ok(Cmd::Native(kind, bytes)) if native.is_some() => match kind {
                    KIND_STATE => link.on_state(bytes.first().copied().unwrap_or(3)),
                    KIND_READY => {
                        let ready = String::from_utf8_lossy(&bytes).into_owned();
                        diag(&format!("ready: {ready}"));
                        link.on_ready(&ready)
                    }
                    KIND_GONE => {
                        if let Some(line) = audio_tally.flush(true) {
                            diag(&line);
                        }
                        link.on_gone()
                    }
                    KIND_CTL => {
                        if bytes.first() == Some(&0x00) {
                            if let Some(line) = audio_tally.flush(true) {
                                diag(&line);
                            }
                        }
                        diag(&format!("ctl {}", hex(&bytes)));
                        link.on_ctl(&bytes)
                    }
                    KIND_AUDIO => {
                        audio_tally.note(bytes.len(), link.taking());
                        if let Some(line) = audio_tally.flush(false) {
                            diag(&line);
                        }
                        link.on_audio(&bytes)
                    }
                    KIND_PNP => {
                        diag(&format!("pnp {}", hex(&bytes)));
                        link.on_pnp(&bytes)
                    }
                    KIND_MODEL => {
                        diag(&format!("model {}", String::from_utf8_lossy(&bytes).trim()));
                        link.on_model(&bytes)
                    }
                    KIND_LOG => {
                        diag(&String::from_utf8_lossy(&bytes));
                        LinkStep::default()
                    }
                    KIND_BATTERY => match bytes.first().copied().filter(|&p| (1..=100).contains(&p)) {
                        Some(p) => {
                            diag(&format!("battery {p}%"));
                            LinkStep {
                                events: vec![SystemBleVoiceEvent::Source(
                                    remotehub_core::source::SourceEvent::Battery(p),
                                )],
                                ..Default::default()
                            }
                        }
                        None => LinkStep::default(),
                    },
                    _ => LinkStep::default(),
                },
                Ok(Cmd::Native(..)) => LinkStep::default(),
                Ok(Cmd::SetVoice(active)) => link.set_voice_active(active),
                Ok(Cmd::SetModes {
                    toggle,
                    use_remote_mic,
                }) => link.set_modes(toggle, use_remote_mic),
                Ok(Cmd::SetWanted(wanted)) => {
                    if wanted != last_wanted {
                        last_wanted = wanted;
                        diag(&match wanted {
                            Some((v, p)) => format!("wanted {v:04X}:{p:04X}"),
                            None => "wanted any".into(),
                        });
                    }
                    link.set_wanted(wanted)
                }
                Ok(Cmd::Enable(on)) => {
                    if on == native.is_some() {
                        LinkStep::default()
                    } else if on {
                        diag("enabled");
                        native = Some(NativeLink::start(&tx));
                        LinkStep::default()
                    } else {
                        diag("disabled");
                        // Close a running take's stream while the link can still write it.
                        let mut step = link.shutdown();
                        if let Some(n) = native.take() {
                            for w in std::mem::take(&mut step.writes) {
                                diag(&format!("tx {}", hex(&w)));
                                n.write(&w);
                            }
                        }
                        step
                    }
                }
                Ok(Cmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                    if let Some(n) = &native {
                        for w in link.shutdown().writes {
                            diag(&format!("tx {}", hex(&w)));
                            n.write(&w);
                        }
                    }
                    break;
                }
                Err(RecvTimeoutError::Timeout) => LinkStep::default(),
            };
            // The timer runs between messages too: audio arrives every few milliseconds.
            let mut step = step;
            if last_tick.elapsed() >= TICK {
                last_tick = Instant::now();
                if let Some(line) = audio_tally.flush(false) {
                    diag(&line);
                }
                let t = link.tick(epoch.elapsed().as_millis() as u64);
                step.writes.extend(t.writes);
                step.events.extend(t.events);
                step.skip_peer |= t.skip_peer;
            }
            if let Some(n) = &native {
                for w in &step.writes {
                    diag(&format!("tx {}", hex(w)));
                    n.write(w);
                }
                if step.skip_peer {
                    diag("skipping a remote that is not the wanted one");
                    unsafe { rh_ble_voice_skip(n.handle) };
                }
            }
            for ev in step.events {
                on_event(ev);
            }
        }
        drop(native);
    }

    /// Cheap handle for runtime callbacks: only queues commands, never blocks or joins.
    #[derive(Clone)]
    pub struct MacBleVoiceHandle {
        tx: Sender<Cmd>,
    }

    impl MacBleVoiceHandle {
        pub fn set_voice_active(&self, active: bool) {
            let _ = self.tx.send(Cmd::SetVoice(active));
        }

        pub fn set_modes(&self, toggle: bool, use_remote_mic: bool) {
            let _ = self.tx.send(Cmd::SetModes {
                toggle,
                use_remote_mic,
            });
        }
    }

    /// Built-in Bluetooth voice link. Idle (no Bluetooth access, so no permission prompt) until
    /// [`MacBleVoice::set_enabled`] turns it on for a remote that needs it.
    pub struct MacBleVoice {
        tx: Sender<Cmd>,
        worker: Option<JoinHandle<()>>,
    }

    impl MacBleVoice {
        pub fn new<F>(on_event: F) -> Self
        where
            F: Fn(SystemBleVoiceEvent) + Send + Sync + 'static,
        {
            let (tx, rx) = channel();
            let worker_tx = tx.clone();
            let worker = thread::Builder::new()
                .name("ble-system-voice".into())
                .spawn(move || run_worker(rx, worker_tx, Box::new(on_event)))
                .ok();
            Self { tx, worker }
        }

        pub fn voice_handle(&self) -> MacBleVoiceHandle {
            MacBleVoiceHandle {
                tx: self.tx.clone(),
            }
        }

        pub fn set_voice_active(&self, active: bool) {
            let _ = self.tx.send(Cmd::SetVoice(active));
        }

        pub fn set_modes(&self, toggle: bool, use_remote_mic: bool) {
            self.voice_handle().set_modes(toggle, use_remote_mic);
        }

        pub fn set_enabled(&self, enabled: bool) {
            let _ = self.tx.send(Cmd::Enable(enabled));
        }

        /// VID:PID of the remote to keep when several with the voice service are connected.
        pub fn set_wanted(&self, wanted: Option<(u16, u16)>) {
            let _ = self.tx.send(Cmd::SetWanted(wanted));
        }
    }

    impl Drop for MacBleVoice {
        fn drop(&mut self) {
            let _ = self.tx.send(Cmd::Shutdown);
            if let Some(w) = self.worker.take() {
                if w.thread().id() != thread::current().id() {
                    let _ = w.join();
                }
            }
        }
    }
}
