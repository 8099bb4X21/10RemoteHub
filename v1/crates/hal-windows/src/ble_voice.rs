//! Remote-microphone voice over the PC's own Bluetooth: WinRT GATT transport for
//! [`remotehub_core::system_ble_voice::AtvLink`], for remotes Windows keeps connected and that
//! carry voice on the ATV Voice service (`AB5E0001`). Windows owns their HID service, so their keys
//! keep arriving through Raw Input; the voice service is not HID and any app may open it.
//!
//! One worker thread owns the link: it finds a connected remote exposing the service, subscribes
//! to audio and control, writes commands, and polls the connection. WinRT callbacks only queue
//! bytes to it, so runtime callbacks never run inside WinRT or a lock.

pub use remotehub_core::recovered_keys::EtwTarget;
pub use remotehub_core::system_ble_voice::{SYSTEM_BLE_SOURCE_ID, SystemBleVoiceEvent};

/// The 补键组件 target for a link whose characteristics WinRT reports by `AttributeHandle`.
///
/// That is the characteristic *declaration* handle (a remote's battery level: declaration `0x20`,
/// value `0x21`), while ATT writes and notifications carry the value handle, which the Core spec
/// (Vol 3 Part G 3.3.2) places right after the declaration.
pub fn etw_target_from_declarations(tx_declaration: u16, voice_declarations: &[u16]) -> EtwTarget {
    EtwTarget {
        tx_handle: tx_declaration.wrapping_add(1),
        first_write: remotehub_core::protocols::AtvVoiceSession::caps_command(),
        voice_handles: voice_declarations.iter().map(|h| h.wrapping_add(1)).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::etw_target_from_declarations;
    use remotehub_core::protocols::AtvVoiceSession;
    use remotehub_core::recovered_keys::{BTHPORT_ACL_RECEIVED, BTHPORT_ACL_SENT, EtwBinder, EtwBinderEvent};

    fn acl(conn: u16, att: &[u8]) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&conn.to_le_bytes());
        p.extend_from_slice(&((att.len() + 4) as u16).to_le_bytes());
        p.extend_from_slice(&(att.len() as u16).to_le_bytes());
        p.extend_from_slice(&4u16.to_le_bytes());
        p.extend_from_slice(att);
        p
    }

    /// Handles as the Windows test PC saw `18D1:9450`: WinRT lists TX `0x51`, audio `0x53` and
    /// control `0x56`; BthPort shows the capability query going to `0x52` on connection `0x0A`.
    #[test]
    fn winrt_declaration_handles_bind_the_connection_the_query_went_to() {
        let mut b = EtwBinder::default();
        b.set_target(Some(etw_target_from_declarations(0x51, &[0x53, 0x56])));
        let mut query = vec![0x52, 0x52, 0x00];
        query.extend(AtvVoiceSession::caps_command());
        assert!(b.on_packet(BTHPORT_ACL_SENT, &acl(0x000A, &query)).is_empty());
        assert!(b.is_bound());
        // The voice key's control notification is voice, not a key.
        assert!(b.on_packet(BTHPORT_ACL_RECEIVED, &acl(0x200A, &[0x1B, 0x57, 0x00, 0x04])).is_empty());
        assert_eq!(
            b.on_packet(BTHPORT_ACL_RECEIVED, &acl(0x200A, &[0x1B, 0x26, 0x00, 0x42, 0x00])),
            vec![EtwBinderEvent::Report { handle: 0x26, value: vec![0x42, 0x00] }]
        );
    }
}

#[cfg(target_os = "windows")]
pub use native::{WinBleVoice, WinBleVoiceHandle};

#[cfg(target_os = "windows")]
mod native {
    use super::EtwTarget;
    use remotehub_core::system_ble_voice::{AtvLink, LinkStep, SystemBleVoiceEvent};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};
    use windows::Devices::Bluetooth::GenericAttributeProfile::{
        GattCharacteristic, GattClientCharacteristicConfigurationDescriptorValue,
        GattCharacteristicProperties, GattCommunicationStatus, GattDeviceService,
        GattValueChangedEventArgs, GattWriteOption,
    };
    use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothConnectionStatus, BluetoothLEDevice};
    use windows::Devices::Enumeration::DeviceInformation;
    use windows::Foundation::TypedEventHandler;
    use windows::Storage::Streams::{DataReader, DataWriter};
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    use windows::core::GUID;

    const ATVV_SERVICE: GUID = GUID::from_u128(0xab5e0001_5a21_4f05_bc7d_af01f617b664);
    const ATVV_TX: GUID = GUID::from_u128(0xab5e0002_5a21_4f05_bc7d_af01f617b664);
    const ATVV_AUDIO: GUID = GUID::from_u128(0xab5e0003_5a21_4f05_bc7d_af01f617b664);
    const ATVV_CTL: GUID = GUID::from_u128(0xab5e0004_5a21_4f05_bc7d_af01f617b664);
    const DIS_SERVICE: GUID = GUID::from_u128(0x0000180a_0000_1000_8000_00805f9b34fb);
    const DIS_PNP_ID: GUID = GUID::from_u128(0x00002a50_0000_1000_8000_00805f9b34fb);
    const DIS_MODEL: GUID = GUID::from_u128(0x00002a24_0000_1000_8000_00805f9b34fb);
    const BATTERY_SERVICE: GUID = GUID::from_u128(0x0000180f_0000_1000_8000_00805f9b34fb);
    const BATTERY_LEVEL: GUID = GUID::from_u128(0x00002a19_0000_1000_8000_00805f9b34fb);
    /// Battery level is read at connect and re-read this often while connected.
    const BATTERY_POLL: Duration = Duration::from_secs(600);
    /// Timer step while a remote is connected (latched MIC_OPEN, MIC_EXTEND); idle otherwise.
    const TICK: Duration = Duration::from_millis(50);
    const IDLE_WAIT: Duration = Duration::from_millis(500);

    enum Cmd {
        Ctl(u64, Vec<u8>),
        Audio(u64, Vec<u8>),
        SetVoice(bool),
        SetModes { toggle: bool, use_remote_mic: bool },
        SetWanted(Option<(u16, u16)>),
        Enable(bool),
        RequeryCaps,
        Shutdown,
    }

    /// An open link: characteristics plus the handler tokens to remove on close.
    struct Link {
        generation: u64,
        device: BluetoothLEDevice,
        tx: GattCharacteristic,
        write_option: GattWriteOption,
        audio: (GattCharacteristic, i64),
        ctl: (GattCharacteristic, i64),
    }

    impl Link {
        fn write(&self, data: &[u8]) {
            let result = (|| -> windows::core::Result<()> {
                let w = DataWriter::new()?;
                w.WriteBytes(data)?;
                let buf = w.DetachBuffer()?;
                self.tx.WriteValueWithOptionAsync(&buf, self.write_option)?.get()?;
                Ok(())
            })();
            if let Err(e) = result {
                diag(&format!("write failed: {e}"));
            }
        }

        fn connected(&self) -> bool {
            self.device.ConnectionStatus().is_ok_and(|s| s == BluetoothConnectionStatus::Connected)
        }
    }

    impl Drop for Link {
        fn drop(&mut self) {
            let _ = self.audio.0.RemoveValueChanged(self.audio.1);
            let _ = self.ctl.0.RemoveValueChanged(self.ctl.1);
            for c in [&self.audio.0, &self.ctl.0] {
                if let Ok(op) = c.WriteClientCharacteristicConfigurationDescriptorAsync(
                    GattClientCharacteristicConfigurationDescriptorValue::None,
                ) {
                    let _ = op.get();
                }
            }
        }
    }

    fn characteristic(svc: &GattDeviceService, uuid: GUID) -> windows::core::Result<GattCharacteristic> {
        let r = svc.GetCharacteristicsForUuidWithCacheModeAsync(uuid, BluetoothCacheMode::Uncached)?.get()?;
        if r.Status()? != GattCommunicationStatus::Success {
            return Err(windows::core::Error::from_hresult(windows::core::HRESULT(0x8000_4005u32 as i32)));
        }
        r.Characteristics()?.GetAt(0)
    }

    fn subscribe(
        c: &GattCharacteristic,
        tx: &Sender<Cmd>,
        generation: u64,
        audio: bool,
    ) -> windows::core::Result<i64> {
        let tx = tx.clone();
        let token = c.ValueChanged(&TypedEventHandler::<GattCharacteristic, GattValueChangedEventArgs>::new(
            move |_, args| {
                let args = args.ok()?;
                let reader = DataReader::FromBuffer(&args.CharacteristicValue()?)?;
                let mut bytes = vec![0u8; reader.UnconsumedBufferLength()? as usize];
                reader.ReadBytes(&mut bytes)?;
                let _ = tx.send(if audio {
                    Cmd::Audio(generation, bytes)
                } else {
                    Cmd::Ctl(generation, bytes)
                });
                Ok(())
            },
        ))?;
        let status = c
            .WriteClientCharacteristicConfigurationDescriptorAsync(
                GattClientCharacteristicConfigurationDescriptorValue::Notify,
            )?
            .get()?;
        if status != GattCommunicationStatus::Success {
            let _ = c.RemoveValueChanged(token);
            return Err(windows::core::Error::from_hresult(windows::core::HRESULT(0x8000_4005u32 as i32)));
        }
        Ok(token)
    }

    fn read_pnp(device: &BluetoothLEDevice) -> Option<Vec<u8>> {
        read_dis(device, DIS_PNP_ID)
    }

    /// A Device Information value (PnP ID `2A50`, model number `2A24`).
    fn read_dis(device: &BluetoothLEDevice, uuid: GUID) -> Option<Vec<u8>> {
        read_value(device, DIS_SERVICE, uuid)
    }

    /// Battery Level (`180F` / `2A19`), 0–100 %.
    fn read_battery(device: &BluetoothLEDevice) -> Option<u8> {
        // 0 is "not measured yet" (remotes answer it right after connecting).
        read_value(device, BATTERY_SERVICE, BATTERY_LEVEL)?
            .first()
            .copied()
            .filter(|&p| (1..=100).contains(&p))
    }

    fn read_value(device: &BluetoothLEDevice, service: GUID, uuid: GUID) -> Option<Vec<u8>> {
        let r = device.GetGattServicesForUuidAsync(service).ok()?.get().ok()?;
        let svc = r.Services().ok()?.GetAt(0).ok()?;
        let c = characteristic(&svc, uuid).ok()?;
        let v = c.ReadValueWithCacheModeAsync(BluetoothCacheMode::Uncached).ok()?.get().ok()?;
        let reader = DataReader::FromBuffer(&v.Value().ok()?).ok()?;
        let mut bytes = vec![0u8; reader.UnconsumedBufferLength().ok()? as usize];
        reader.ReadBytes(&mut bytes).ok()?;
        Some(bytes)
    }

    /// Open the first connected Bluetooth LE remote that exposes the ATV Voice service and is
    /// not in `skipped` (Bluetooth addresses that turned out not to be the wanted remote).
    fn open(tx: &Sender<Cmd>, generation: u64, skipped: &std::collections::HashSet<u64>) -> Option<(Link, String)> {
        let selector =
            BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected).ok()?;
        let infos = DeviceInformation::FindAllAsyncAqsFilter(&selector).ok()?.get().ok()?;
        for i in 0..infos.Size().unwrap_or(0) {
            let Ok(info) = infos.GetAt(i) else { continue };
            let Ok(id) = info.Id() else { continue };
            let Ok(device) = BluetoothLEDevice::FromIdAsync(&id).and_then(|op| op.get()) else {
                continue;
            };
            if device.BluetoothAddress().is_ok_and(|a| skipped.contains(&a)) {
                continue;
            }
            let Ok(services) = device
                .GetGattServicesForUuidWithCacheModeAsync(ATVV_SERVICE, BluetoothCacheMode::Uncached)
                .and_then(|op| op.get())
            else {
                continue;
            };
            if services.Status().ok() != Some(GattCommunicationStatus::Success) {
                continue;
            }
            let Ok(svc) = services.Services().and_then(|v| v.GetAt(0)) else { continue };
            let link = (|| -> windows::core::Result<Link> {
                let tx_c = characteristic(&svc, ATVV_TX)?;
                let audio_c = characteristic(&svc, ATVV_AUDIO)?;
                let ctl_c = characteristic(&svc, ATVV_CTL)?;
                let write_option = if (tx_c.CharacteristicProperties()?.0
                    & GattCharacteristicProperties::WriteWithoutResponse.0)
                    != 0
                {
                    GattWriteOption::WriteWithoutResponse
                } else {
                    GattWriteOption::WriteWithResponse
                };
                let audio_t = subscribe(&audio_c, tx, generation, true)?;
                let ctl_t = subscribe(&ctl_c, tx, generation, false)?;
                Ok(Link {
                    generation,
                    device: device.clone(),
                    tx: tx_c,
                    write_option,
                    audio: (audio_c, audio_t),
                    ctl: (ctl_c, ctl_t),
                })
            })();
            match link {
                Ok(link) => {
                    let addr = link.device.BluetoothAddress().unwrap_or(0);
                    let name = link.device.Name().map(|n| n.to_string()).unwrap_or_default();
                    let id = (0..6)
                        .rev()
                        .map(|i| format!("{:02X}", (addr >> (i * 8)) & 0xFF))
                        .collect::<Vec<_>>()
                        .join(":");
                    diag(&format!("ready: {id} {name}"));
                    return Some((link, format!("{id}\t{name}")));
                }
                Err(e) => diag(&format!("open failed: {e}")),
            }
        }
        None
    }

    /// Audio notifications per second for `ble-system.log`: how many, and whether a take was
    /// decoding them (a remote that announces a stream but sends nothing shows no line at all).
    #[derive(Default)]
    struct AudioTally {
        since: Option<Instant>,
        notes: u32,
        bytes: usize,
        in_take: u32,
        /// Audio from a link that is no longer the open one.
        foreign: u32,
    }

    impl AudioTally {
        fn note(&mut self, len: usize, taking: bool) {
            self.since.get_or_insert_with(Instant::now);
            self.notes += 1;
            self.bytes += len;
            if taking {
                self.in_take += 1;
            }
        }

        fn flush(&mut self) -> Option<String> {
            let due = self.since.is_some_and(|t| t.elapsed() >= Duration::from_secs(1))
                || (self.since.is_none() && self.foreign > 0);
            if !due {
                return None;
            }
            let line = format!(
                "audio {} notes {} B in take {} (old link {})",
                self.notes, self.bytes, self.in_take, self.foreign
            );
            *self = Self::default();
            Some(line)
        }
    }

    fn diag(line: &str) {
        let Some(base) = std::env::var_os("APPDATA") else { return };
        let dir = std::path::Path::new(&base).join("RemoteHub").join("logs");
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

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }

    type EventFn = Box<dyn Fn(SystemBleVoiceEvent) + Send>;
    type TargetFn = Box<dyn Fn(Option<EtwTarget>) + Send>;

    fn run(rx: Receiver<Cmd>, tx: Sender<Cmd>, on_event: EventFn, on_target: TargetFn) {
        // SAFETY: plain MTA initialisation of this worker thread for WinRT.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let epoch = Instant::now();
        let mut link = match std::env::var_os("APPDATA") {
            Some(base) => AtvLink::with_state_file(
                std::path::Path::new(&base).join("RemoteHub").join("ble-voice-streams"),
            ),
            None => AtvLink::new(),
        };
        let mut last_tick = Instant::now();
        let mut open_link: Option<Link> = None;
        let mut enabled = false;
        let mut generation = 0u64;
        let mut next_check = Instant::now();
        let mut searching_reported = false;
        let mut skipped = std::collections::HashSet::new();
        let mut next_battery = Instant::now();
        // Reads in a row that gave no level (retried after 5 s, a few times).
        let mut battery_misses = 0u8;
        let mut audio = AudioTally::default();
        loop {
            let wait = if link.is_connected() { TICK } else { IDLE_WAIT };
            let step = match rx.recv_timeout(wait) {
                Ok(Cmd::Ctl(g, bytes)) if open_link.as_ref().is_some_and(|l| l.generation == g) => {
                    diag(&format!("ctl {}", hex(&bytes)));
                    link.on_ctl(&bytes)
                }
                Ok(Cmd::Audio(g, bytes)) if open_link.as_ref().is_some_and(|l| l.generation == g) => {
                    audio.note(bytes.len(), link.taking());
                    link.on_audio(&bytes)
                }
                Ok(Cmd::Audio(..)) => {
                    audio.foreign += 1;
                    LinkStep::default()
                }
                Ok(Cmd::Ctl(..)) => LinkStep::default(),
                Ok(Cmd::SetVoice(active)) => link.set_voice_active(active),
                Ok(Cmd::SetModes {
                    toggle,
                    use_remote_mic,
                }) => link.set_modes(toggle, use_remote_mic),
                Ok(Cmd::SetWanted(wanted)) => link.set_wanted(wanted),
                Ok(Cmd::RequeryCaps) => link.requery_caps(),
                Ok(Cmd::Enable(on)) => {
                    if on == enabled {
                        LinkStep::default()
                    } else {
                        enabled = on;
                        diag(if on { "enabled" } else { "disabled" });
                        next_check = Instant::now();
                        searching_reported = false;
                        if on {
                            LinkStep::default()
                        } else {
                            // Close a running take's stream while the link can still write it.
                            let mut step = link.shutdown();
                            if let Some(l) = open_link.take() {
                                for w in std::mem::take(&mut step.writes) {
                                    diag(&format!("tx {}", hex(&w)));
                                    l.write(&w);
                                }
                                on_target(None);
                            }
                            step
                        }
                    }
                }
                Ok(Cmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                    if let Some(l) = &open_link {
                        for w in link.shutdown().writes {
                            diag(&format!("tx {}", hex(&w)));
                            l.write(&w);
                        }
                    }
                    break;
                }
                Err(RecvTimeoutError::Timeout) => LinkStep::default(),
            };
            if let Some(line) = audio.flush() {
                diag(&line);
            }
            let mut steps = vec![step];
            // The timer runs between messages too: audio arrives every few milliseconds.
            if last_tick.elapsed() >= TICK {
                last_tick = Instant::now();
                steps.push(link.tick(epoch.elapsed().as_millis() as u64));
            }
            if enabled && Instant::now() >= next_check {
                next_check = Instant::now() + Duration::from_secs(3);
                if open_link.as_ref().is_some_and(|l| !l.connected()) {
                    diag("disconnected");
                    open_link = None;
                    on_target(None);
                    steps.push(link.on_gone());
                }
                if open_link.is_none() {
                    generation += 1;
                    if let Some((l, ready)) = open(&tx, generation, &skipped) {
                        let pnp = read_pnp(&l.device);
                        let model = read_dis(&l.device, DIS_MODEL);
                        let voice: Vec<u16> = [&l.audio.0, &l.ctl.0]
                            .iter()
                            .filter_map(|c| c.AttributeHandle().ok())
                            .collect();
                        let target = super::etw_target_from_declarations(
                            l.tx.AttributeHandle().unwrap_or(0),
                            &voice,
                        );
                        // The ETW reader binds the connection on the capability query below.
                        on_target(Some(target));
                        open_link = Some(l);
                        searching_reported = false;
                        steps.push(link.on_ready(&ready));
                        if let Some(p) = pnp {
                            diag(&format!("pnp {}", hex(&p)));
                            steps.push(link.on_pnp(&p));
                        }
                        if let Some(m) = model {
                            diag(&format!("model {}", String::from_utf8_lossy(&m).trim()));
                            steps.push(link.on_model(&m));
                        }
                        next_battery = Instant::now();
                        battery_misses = 0;
                    } else {
                        // Every candidate was skipped: try them again next round.
                        skipped.clear();
                        if !searching_reported {
                            searching_reported = true;
                            steps.push(link.on_state(3));
                        }
                    }
                }
            }
            if let Some(l) = open_link.as_ref().filter(|_| Instant::now() >= next_battery) {
                let level = read_battery(&l.device);
                battery_misses = if level.is_some() { 0 } else { battery_misses.saturating_add(1) };
                next_battery = Instant::now()
                    + if level.is_none() && battery_misses <= 3 { Duration::from_secs(5) } else { BATTERY_POLL };
                if let Some(p) = level {
                    diag(&format!("battery {p}%"));
                    steps.push(LinkStep {
                        events: vec![SystemBleVoiceEvent::Source(
                            remotehub_core::source::SourceEvent::Battery(p),
                        )],
                        ..Default::default()
                    });
                }
            }
            let mut skip = false;
            for step in steps {
                if let Some(l) = &open_link {
                    for w in &step.writes {
                        diag(&format!("tx {}", hex(w)));
                        l.write(w);
                    }
                }
                skip |= step.skip_peer;
                for ev in step.events {
                    on_event(ev);
                }
            }
            if skip {
                skip_link(&mut open_link, &mut skipped, &mut link, &on_target, &on_event);
                next_check = Instant::now();
            }
        }
        drop(open_link);
    }

    /// Drop the open link because it is not the wanted remote, and look for another one now.
    fn skip_link(
        open_link: &mut Option<Link>,
        skipped: &mut std::collections::HashSet<u64>,
        link: &mut AtvLink,
        on_target: &TargetFn,
        on_event: &EventFn,
    ) {
        if let Some(l) = open_link.take() {
            diag("skipping a remote that is not the wanted one");
            if let Ok(a) = l.device.BluetoothAddress() {
                skipped.insert(a);
            }
            on_target(None);
            for ev in link.on_gone().events {
                on_event(ev);
            }
        }
    }

    /// Cheap handle for runtime callbacks: only queues commands.
    #[derive(Clone)]
    pub struct WinBleVoiceHandle {
        tx: Sender<Cmd>,
    }

    impl WinBleVoiceHandle {
        pub fn set_voice_active(&self, active: bool) {
            let _ = self.tx.send(Cmd::SetVoice(active));
        }

        pub fn set_modes(&self, toggle: bool, use_remote_mic: bool) {
            let _ = self.tx.send(Cmd::SetModes {
                toggle,
                use_remote_mic,
            });
        }

        /// The 补键组件 (re)connected: repeat the capability query it binds the connection on.
        pub fn requery_caps(&self) {
            let _ = self.tx.send(Cmd::RequeryCaps);
        }
    }

    /// Built-in Bluetooth voice link. Idle (no Bluetooth traffic) until
    /// [`WinBleVoice::set_enabled`] turns it on for a remote that needs it.
    pub struct WinBleVoice {
        tx: Sender<Cmd>,
        worker: Option<JoinHandle<()>>,
    }

    impl WinBleVoice {
        /// `on_target` learns which ATT handles the open link uses (for the 补键组件), `None`
        /// when it closes.
        pub fn new<F, T>(on_event: F, on_target: T) -> Self
        where
            F: Fn(SystemBleVoiceEvent) + Send + Sync + 'static,
            T: Fn(Option<EtwTarget>) + Send + Sync + 'static,
        {
            let (tx, rx) = channel();
            let worker_tx = tx.clone();
            let worker = thread::Builder::new()
                .name("ble-system-voice".into())
                .spawn(move || run(rx, worker_tx, Box::new(on_event), Box::new(on_target)))
                .ok();
            Self { tx, worker }
        }

        pub fn voice_handle(&self) -> WinBleVoiceHandle {
            WinBleVoiceHandle {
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

    impl Drop for WinBleVoice {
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
