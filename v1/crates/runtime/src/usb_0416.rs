//! Cross-platform `nusb` collector for the `0416:0602` USB receiver and USB HID discovery.
//!
//! Shared across macOS, Windows (WinUSB), and Linux:
//! - Strictly decouples key interfaces (`MI_01`, `MI_04`) from voice interface (`MI_03`).
//! - Never reports a fake green light when `MI_04` fails to open.
//! - Runs `Usb0416VoiceSession` handshake, keepalive (`01 0a 54 45`), idle sync, and G.722.1 decode.

use crate::platform::DetectedDevice;
use nusb::transfer::{ControlIn, ControlType, Recipient, RequestBuffer};
use remotehub_core::diagnostics::CollectorStage;
use remotehub_core::hid_reports::HidReports;
use remotehub_core::model::RawKeyPacket;
use remotehub_core::protocols::{
    RECEIVER_0416_0602, USB_0416_KEY_INTERFACES, USB_0416_MOUSE_INTERFACE,
    USB_0416_VOICE_INTERFACE, Usb0416VoicePipes, UsbPipeKind, usb_0416_voice_pipes,
    Usb0416VoiceSession,
};
use remotehub_core::source::{ChannelHealth, HealthCode, SourceEvent, SourceStatus, TransportKind};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Read-only USB HID device scan (never opens or claims any live interface).
pub fn scan_usb_devices_readonly() -> Vec<DetectedDevice> {
    let Ok(iter) = nusb::list_devices() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for info in iter {
        let vid = info.vendor_id();
        let pid = info.product_id();
        let is_0416 = (vid, pid) == RECEIVER_0416_0602;
        let has_hid = info.interfaces().any(|i| i.class() == 0x03);
        if !is_0416 && !has_hid {
            continue;
        }
        let name = if is_0416 {
            "专用 USB 接收器 (0416:0602)".to_string()
        } else {
            format!("USB 遥控器 ({vid:04X}:{pid:04X})")
        };
        found.push(DetectedDevice {
            id: format!("usb:{vid:04x}:{pid:04x}"),
            name,
            transport: "USB".to_string(),
            vendor: vid,
            product: pid,
            vendor_id_source: None,
            voice_protocol: is_0416.then(|| "usb-0416-0602".to_string()),
            exclusive_ready: is_0416,
            needs_takeover: cfg!(target_os = "windows") && is_0416,
            instance_id: None,
        });
    }
    found
}

/// Live background supervisor for a `0416:0602` USB receiver using pure-Rust `nusb`.
/// Lightweight cloneable command handle for `Usb0416Collector` that does NOT own the worker
/// `JoinHandle`, so callbacks can safely dispatch voice commands without any risk of self-join deadlock (R6-09).
#[derive(Clone)]
pub struct Usb0416VoiceHandle {
    voice_tx: Sender<bool>,
}

impl Usb0416VoiceHandle {
    pub fn set_voice_active(&self, active: bool) {
        let _ = self.voice_tx.send(active);
    }
}

/// While set, the collector releases the receiver and does not reopen it. Windows needs this
/// while the driver helper swaps the interface driver: an open WinUSB handle vetoes the device
/// restart, and the stock driver would only come back after a reboot.
static PAUSED: AtomicBool = AtomicBool::new(false);

/// Release (true) or allow reopening (false) the `0416:0602` receiver.
pub fn set_usb0416_paused(paused: bool) {
    PAUSED.store(paused, Ordering::SeqCst);
}

fn usb0416_paused() -> bool {
    PAUSED.load(Ordering::SeqCst)
}

pub struct Usb0416Collector {
    stop_flag: Arc<AtomicBool>,
    voice_tx: Sender<bool>,
    worker: Option<JoinHandle<()>>,
}

impl Usb0416Collector {
    pub fn spawn<F>(on_event: F) -> Self
    where
        F: Fn(SourceEvent) + Send + Sync + 'static,
    {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_bg = Arc::clone(&stop_flag);
        let (voice_tx, voice_rx) = mpsc::channel::<bool>();
        let cb = Arc::new(on_event);

        let worker = thread::Builder::new()
            .name("remotehub-usb-0416".to_string())
            .spawn(move || run_supervisor(stop_bg, voice_rx, cb))
            .ok();

        Self {
            stop_flag,
            voice_tx,
            worker,
        }
    }

    pub fn voice_handle(&self) -> Usb0416VoiceHandle {
        Usb0416VoiceHandle {
            voice_tx: self.voice_tx.clone(),
        }
    }

    pub fn set_voice_active(&self, active: bool) {
        let _ = self.voice_tx.send(active);
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(handle) = self.worker.take() {
            if handle.thread().id() == thread::current().id() {
                return;
            }
            handle.thread().unpark();
            // Every USB transfer in `run_supervisor` is cancellable via `stop_flag` + bounded
            // deadline (R6-17), so joining waits cleanly for interface release!
            let _ = handle.join();
        }
    }
}

impl Drop for Usb0416Collector {
    fn drop(&mut self) {
        self.stop();
    }
}

fn run_supervisor(
    stop: Arc<AtomicBool>,
    voice_rx: Receiver<bool>,
    on_event: Arc<dyn Fn(SourceEvent) + Send + Sync>,
) {
    let start_epoch = Instant::now();
    while !stop.load(Ordering::Relaxed) {
        if usb0416_paused() {
            sleep_interruptible(&stop, Duration::from_millis(300));
            continue;
        }
        let dev_info = nusb::list_devices().ok().and_then(|mut it| {
            it.find(|d| (d.vendor_id(), d.product_id()) == RECEIVER_0416_0602)
        });

        let Some(info) = dev_info else {
            on_event(SourceEvent::StatusChanged(SourceStatus {
                source_id: "usb:0416:0602".to_string(),
                transport: TransportKind::UsbDirect,
                keys: ChannelHealth::Unavailable {
                    code: HealthCode::WaitingForDevice,
                    hint: "等待 USB 接收器插入。".to_string(),
                },
                voice: ChannelHealth::NotApplicable,
                exclusive_keys: false,
            }));
            sleep_interruptible(&stop, Duration::from_millis(1200));
            continue;
        };

        let device = match info.open() {
            Ok(d) => d,
            Err(err) => {
                on_event(SourceEvent::CollectorDiagnostic {
                    stage: CollectorStage::ClaimFailed,
                    interface: None,
                    errno: err.raw_os_error(),
                });
                on_event(SourceEvent::StatusChanged(SourceStatus {
                    source_id: "usb:0416:0602".to_string(),
                    transport: TransportKind::UsbDirect,
                    keys: ChannelHealth::Unavailable {
                        code: HealthCode::DriverInterfaceInactive,
                        hint: "无法打开接收器接口，请重新插拔接收器或检查权限。".to_string(),
                    },
                    voice: ChannelHealth::Unavailable {
                        code: HealthCode::VoiceChannelUnavailable,
                        hint: "语音接口暂不可用。".to_string(),
                    },
                    exclusive_keys: false,
                }));
                sleep_interruptible(&stop, Duration::from_millis(2000));
                continue;
            }
        };

        // 1. Independently claim key interfaces (`MI_01`, `MI_04`)
        let keys_stop = Arc::new(AtomicBool::new(false));
        let mut key_threads = Vec::new();
        let mut mi04_claimed = false;
        let mut mi01_claimed = false;

        for iface_num in USB_0416_KEY_INTERFACES {
            let iface = match claim_usb_interface(&device, iface_num) {
                Ok(i) => i,
                Err(err) => {
                    on_event(SourceEvent::CollectorDiagnostic {
                        stage: CollectorStage::KeyClaimFailed,
                        interface: Some(iface_num),
                        errno: err.raw_os_error(),
                    });
                    continue;
                }
            };
            // Parse exact HID report descriptor length from the 0x21 HID descriptor so 0416:0602 never stalls on oversized GET_DESCRIPTOR.
            // Use cancellable bounded wait so `stop()` promptly cancels init transfers and releases interfaces (R6-17)!
            let desc_len = hid_report_descriptor_length(&iface).unwrap_or(256);
            let Some(desc_res) = block_on_cancellable_pair(
                iface.control_in(ControlIn {
                    control_type: ControlType::Standard,
                    recipient: Recipient::Interface,
                    request: 0x06,
                    value: 0x2200,
                    index: u16::from(iface_num),
                    length: desc_len,
                }),
                &stop,
                &keys_stop,
                Some(Instant::now() + Duration::from_millis(1500)),
            ) else {
                if stop.load(Ordering::Acquire) {
                    break;
                }
                continue;
            };
            let Ok(desc) = desc_res.into_result() else {
                continue;
            };
            let Ok(mut parser) = HidReports::parse(&desc) else {
                continue;
            };
            let Some((ep_addr, ep_is_bulk, ep_pkt_size)) = iface.descriptors().find_map(|alt| {
                alt.endpoints()
                    .find(|e| e.direction() == nusb::transfer::Direction::In)
                    .map(|e| {
                        (
                            e.address(),
                            e.transfer_type() == nusb::transfer::EndpointType::Bulk,
                            e.max_packet_size().clamp(8, 64),
                        )
                    })
            }) else {
                continue;
            };

            if iface_num == 4 {
                mi04_claimed = true;
            } else {
                mi01_claimed = true;
            }
            let k_stop = Arc::clone(&keys_stop);
            let g_stop = Arc::clone(&stop);
            let cb = Arc::clone(&on_event);
            if let Ok(h) = thread::Builder::new()
                .name(format!("remotehub-usb-keys-{iface_num}"))
                .spawn(move || {
                    while !k_stop.load(Ordering::Acquire) && !g_stop.load(Ordering::Acquire) {
                        let comp_opt = if ep_is_bulk {
                            block_on_cancellable_pair(
                                iface.bulk_in(ep_addr, RequestBuffer::new(ep_pkt_size)),
                                &k_stop,
                                &g_stop,
                                None,
                            )
                        } else {
                            block_on_cancellable_pair(
                                iface.interrupt_in(ep_addr, RequestBuffer::new(ep_pkt_size)),
                                &k_stop,
                                &g_stop,
                                None,
                            )
                        };
                        let Some(comp) = comp_opt else {
                            break;
                        };
                        match comp.into_result() {
                            Ok(data) if !data.is_empty() => {
                                let hex = RawKeyPacket::bytes_to_hex(&data);
                                let report_id = parser.has_ids.then_some(data[0]);
                                if let Ok(edges) = parser.decode(&data) {
                                    for (trigger, down) in edges {
                                        let parsed_usage = RawKeyPacket::parse_hid_trigger(&trigger);
                                        let raw_packet = RawKeyPacket {
                                            source: "captured".to_string(),
                                            transport: "usb_direct".to_string(),
                                            vendor: RECEIVER_0416_0602.0,
                                            product: RECEIVER_0416_0602.1,
                                            interface: Some(iface_num),
                                            report_id,
                                            usage_page: parsed_usage.map(|(p, _)| p),
                                            usage: parsed_usage.map(|(_, u)| u),
                                            press_hex: if down { hex.clone() } else { String::new() },
                                            release_hex: if down { String::new() } else { hex.clone() },
                                        };
                                        cb(SourceEvent::Key {
                                            trigger,
                                            down,
                                            raw_packet: Some(raw_packet),
                                        });
                                    }
                                }
                            }
                            Ok(_) => {}
                            Err(_) => {
                                k_stop.store(true, Ordering::SeqCst);
                                break;
                            }
                        }
                    }
                })
            {
                key_threads.push(h);
            }
        }

        let keys_full_ready = mi04_claimed;
        let keys_any_claimed = mi04_claimed || mi01_claimed;

        // Park mouse interface 2 so air-mouse doesn't drift cursor (best effort)
        let _parked_mouse = claim_usb_interface(&device, USB_0416_MOUSE_INTERFACE).ok();

        // 2. Independently claim voice interface (`MI_03`) and perform initial handshake BEFORE reporting Ready
        let voice_iface = match claim_usb_interface(&device, USB_0416_VOICE_INTERFACE) {
            Ok(vi) => {
                let pipes = voice_pipes(&vi);
                let ready = Usb0416VoiceSession::ready_handshake_frame();
                if send_voice_frame(&vi, pipes, ready, &stop) {
                    on_event(SourceEvent::CollectorDiagnostic {
                        stage: CollectorStage::VoiceClaimed,
                        interface: Some(USB_0416_VOICE_INTERFACE),
                        errno: None,
                    });
                    Some((vi, pipes))
                } else {
                    on_event(SourceEvent::CollectorDiagnostic {
                        stage: CollectorStage::CommandFailed,
                        interface: Some(USB_0416_VOICE_INTERFACE),
                        errno: None,
                    });
                    None
                }
            }
            Err(err) => {
                on_event(SourceEvent::CollectorDiagnostic {
                    stage: CollectorStage::VoiceClaimFailed,
                    interface: Some(USB_0416_VOICE_INTERFACE),
                    errno: err.raw_os_error(),
                });
                None
            }
        };
        let voice_claimed = voice_iface.is_some();

        if !keys_any_claimed && !voice_claimed {
            keys_stop.store(true, Ordering::SeqCst);
            on_event(SourceEvent::StatusChanged(SourceStatus {
                source_id: "usb:0416:0602".to_string(),
                transport: TransportKind::UsbDirect,
                keys: ChannelHealth::Unavailable {
                    code: HealthCode::DriverInterfaceInactive,
                    hint: "接收器按键与语音接口均未打开，请拔插接收器后重试。".to_string(),
                },
                voice: ChannelHealth::Unavailable {
                    code: HealthCode::VoiceChannelUnavailable,
                    hint: "请拔插接收器后重试。".to_string(),
                },
                exclusive_keys: false,
            }));
            sleep_interruptible(&stop, Duration::from_millis(2000));
            continue;
        }

        let keys_health = if keys_full_ready {
            ChannelHealth::Ready
        } else if mi01_claimed {
            ChannelHealth::Unavailable {
                code: HealthCode::DriverInterfaceInactive,
                hint: "仅打开了媒体键接口（MI_01），完整按键接口（MI_04）尚未激活，请拔插一次接收器。".to_string(),
            }
        } else {
            ChannelHealth::Unavailable {
                code: HealthCode::DriverInterfaceInactive,
                hint: "按键独占接口（MI_04）暂未打开，请拔插一次接收器。".to_string(),
            }
        };

        on_event(SourceEvent::StatusChanged(SourceStatus {
            source_id: "usb:0416:0602".to_string(),
            transport: TransportKind::UsbDirect,
            keys: keys_health.clone(),
            voice: if voice_claimed {
                ChannelHealth::Ready
            } else {
                ChannelHealth::Unavailable {
                    code: HealthCode::VoiceChannelUnavailable,
                    hint: "遥控器麦克风接口（MI_03）暂未打开，按键仍可正常使用。".to_string(),
                }
            },
            exclusive_keys: keys_full_ready,
        }));

        if let Some((v_iface, pipes)) = voice_iface {
            let voice_stop = Arc::new(AtomicBool::new(false));
            run_voice_loop(
                v_iface,
                pipes,
                &stop,
                &keys_stop,
                &voice_stop,
                &voice_rx,
                start_epoch,
                &on_event,
            );
            // If voice failed while keys are still alive, keep serving keys degraded instead of killing keys!
            if !stop.load(Ordering::Relaxed)
                && !keys_stop.load(Ordering::Relaxed)
                && !usb0416_paused()
                && keys_any_claimed
            {
                on_event(SourceEvent::StatusChanged(SourceStatus {
                    source_id: "usb:0416:0602".to_string(),
                    transport: TransportKind::UsbDirect,
                    keys: keys_health,
                    voice: ChannelHealth::Unavailable {
                        code: HealthCode::VoiceChannelUnavailable,
                        hint: "遥控器语音通道已中断，按键仍可正常使用；请拔插接收器恢复语音。".to_string(),
                    },
                    exclusive_keys: keys_full_ready,
                }));
                while !stop.load(Ordering::Relaxed)
                    && !keys_stop.load(Ordering::Relaxed)
                    && !usb0416_paused()
                {
                    thread::sleep(Duration::from_millis(120));
                }
            }
        } else {
            // Keys-only degraded loop: keep running until disconnect, shutdown or pause
            while !stop.load(Ordering::Relaxed)
                && !keys_stop.load(Ordering::Relaxed)
                && !usb0416_paused()
            {
                thread::sleep(Duration::from_millis(120));
            }
        }

        keys_stop.store(true, Ordering::SeqCst);
        for h in &key_threads {
            h.thread().unpark();
        }
        for h in key_threads {
            let _ = h.join();
        }
        on_event(SourceEvent::Disconnected);
        sleep_interruptible(&stop, Duration::from_millis(1000));
    }
}

fn claim_usb_interface(device: &nusb::Device, iface_num: u8) -> Result<nusb::Interface, nusb::Error> {
    #[cfg(target_os = "linux")]
    {
        device
            .detach_and_claim_interface(iface_num)
            .or_else(|_| device.claim_interface(iface_num))
    }
    #[cfg(not(target_os = "linux"))]
    {
        device.claim_interface(iface_num)
    }
}

/// Extract exact HID Report Descriptor length (descriptor type 0x22 inside 0x21 HID descriptor),
/// matching 0.3.2 `Capture.c:report_length`.
pub(crate) fn hid_report_descriptor_length(iface: &nusb::Interface) -> Option<u16> {
    for alt in iface.descriptors() {
        for desc in alt.descriptors() {
            let raw: &[u8] = &desc;
            if raw.len() >= 9 && raw[1] == 0x21 {
                let count = usize::from(raw[5]);
                for i in 0..count {
                    let off = 6 + i * 3;
                    if off + 3 <= raw.len() && raw[off] == 0x22 {
                        let size = u16::from_le_bytes([raw[off + 1], raw[off + 2]]);
                        if size > 0 && size <= 1024 {
                            return Some(size);
                        }
                    }
                }
            }
        }
    }
    None
}

/// The voice interface's pipes, from its own descriptor (receiver batches differ).
fn voice_pipes(iface: &nusb::Interface) -> Usb0416VoicePipes {
    use nusb::transfer::EndpointType;
    let endpoints: Vec<(u8, UsbPipeKind)> = iface
        .descriptors()
        .filter(|alt| alt.alternate_setting() == 0)
        .flat_map(|alt| {
            alt.endpoints()
                .map(|e| {
                    let kind = match e.transfer_type() {
                        EndpointType::Bulk => UsbPipeKind::Bulk,
                        EndpointType::Interrupt => UsbPipeKind::Interrupt,
                        _ => UsbPipeKind::Other,
                    };
                    (e.address(), kind)
                })
                .collect::<Vec<_>>()
        })
        .collect();
    usb_0416_voice_pipes(&endpoints)
}

fn send_voice_frame(
    iface: &nusb::Interface,
    pipes: Usb0416VoicePipes,
    frame: Vec<u8>,
    stop: &AtomicBool,
) -> bool {
    static NEVER_STOP: AtomicBool = AtomicBool::new(false);
    let deadline = Some(Instant::now() + Duration::from_millis(1500));
    let comp_opt = if pipes.out_bulk {
        block_on_cancellable_pair(
            iface.bulk_out(pipes.out_ep, frame),
            stop,
            &NEVER_STOP,
            deadline,
        )
    } else {
        block_on_cancellable_pair(
            iface.interrupt_out(pipes.out_ep, frame),
            stop,
            &NEVER_STOP,
            deadline,
        )
    };
    comp_opt.is_some_and(|c| c.into_result().is_ok())
}

#[allow(clippy::too_many_arguments)]
fn run_voice_loop(
    iface: nusb::Interface,
    pipes: Usb0416VoicePipes,
    stop: &Arc<AtomicBool>,
    keys_stop: &Arc<AtomicBool>,
    voice_stop: &Arc<AtomicBool>,
    voice_rx: &Receiver<bool>,
    epoch: Instant,
    on_event: &Arc<dyn Fn(SourceEvent) + Send + Sync>,
) {
    let mut proto = Usb0416VoiceSession::new();

    let (pkt_tx, pkt_rx) = mpsc::sync_channel::<Vec<u8>>(64);
    let r_iface = iface.clone();
    let r_stop = Arc::clone(stop);
    let r_vstop = Arc::clone(voice_stop);
    let r_on_event = Arc::clone(on_event);
    let reader = thread::Builder::new()
        .name("remotehub-usb-voice-in".to_string())
        .spawn(move || {
            while !r_stop.load(Ordering::Acquire) && !r_vstop.load(Ordering::Acquire) {
                let read = if pipes.in_bulk {
                    r_iface.bulk_in(pipes.in_ep, RequestBuffer::new(64))
                } else {
                    r_iface.interrupt_in(pipes.in_ep, RequestBuffer::new(64))
                };
                let Some(comp) = block_on_cancellable_pair(read, &r_stop, &r_vstop, None) else {
                    break;
                };
                match comp.into_result() {
                    Ok(buf) if !buf.is_empty() => {
                        if matches!(pkt_tx.try_send(buf), Err(mpsc::TrySendError::Full(_))) {
                            r_on_event(SourceEvent::VoiceDropped(1));
                        }
                    }
                    Ok(_) => {}
                    Err(_) => {
                        r_vstop.store(true, Ordering::SeqCst);
                        break;
                    }
                }
            }
        })
        .ok();

    while !stop.load(Ordering::Acquire)
        && !keys_stop.load(Ordering::Acquire)
        && !voice_stop.load(Ordering::Acquire)
        && !usb0416_paused()
    {
        let now_ms = epoch.elapsed().as_millis() as u64;
        while let Ok(req) = voice_rx.try_recv() {
            let ev = if req {
                proto.request_start(now_ms)
            } else {
                proto.request_stop(now_ms)
            };
            if !flush_voice_events(&iface, pipes, ev, stop, on_event) {
                voice_stop.store(true, Ordering::SeqCst);
                break;
            }
        }
        match pkt_rx.recv_timeout(Duration::from_millis(50)) {
            Ok(pkt) => {
                let now_ms = epoch.elapsed().as_millis() as u64;
                let ev = proto.feed_report(&pkt, now_ms);
                if !flush_voice_events(&iface, pipes, ev, stop, on_event) {
                    voice_stop.store(true, Ordering::SeqCst);
                    break;
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        let now_ms = epoch.elapsed().as_millis() as u64;
        let ev = proto.tick(now_ms);
        if !flush_voice_events(&iface, pipes, ev, stop, on_event) {
            voice_stop.store(true, Ordering::SeqCst);
            break;
        }
    }

    // Explicitly close session so remote LED never stays stuck on, then cancel & join reader promptly (R5-19).
    static NO_STOP: AtomicBool = AtomicBool::new(false);
    let _ = send_voice_frame(
        &iface,
        pipes,
        Usb0416VoiceSession::stop_frame(),
        &NO_STOP,
    );
    voice_stop.store(true, Ordering::SeqCst);
    if let Some(h) = reader {
        h.thread().unpark();
        let _ = h.join();
    }
}

fn flush_voice_events(
    iface: &nusb::Interface,
    pipes: Usb0416VoicePipes,
    ev: remotehub_core::protocols::ReportEvents,
    stop: &AtomicBool,
    on_event: &Arc<dyn Fn(SourceEvent) + Send + Sync>,
) -> bool {
    for cmd in ev.commands {
        if !send_voice_frame(iface, pipes, cmd, stop) {
            return false;
        }
    }
    match ev.voice {
        Some(true) => on_event(SourceEvent::VoiceStart),
        Some(false) => on_event(SourceEvent::VoiceEnd),
        None => {}
    }
    if ev.dropped_frames > 0 {
        on_event(SourceEvent::VoiceDropped(ev.dropped_frames));
    }
    if !ev.pcm_16k.is_empty() {
        on_event(SourceEvent::VoicePcm16k(ev.pcm_16k));
    }
    true
}

fn sleep_interruptible(stop: &AtomicBool, total: Duration) {
    let step = Duration::from_millis(50);
    let mut rem = total;
    while !stop.load(Ordering::Relaxed) && !rem.is_zero() {
        let d = rem.min(step);
        thread::sleep(d);
        rem = rem.saturating_sub(d);
    }
}

/// Cancellable single-future `block_on` for synchronous `nusb` transfers so stopping or recovering
/// immediately drops the pending URB and unblocks idle endpoints (R5-19).
pub(crate) fn block_on_cancellable_pair<F: std::future::Future>(
    fut: F,
    stop_a: &AtomicBool,
    stop_b: &AtomicBool,
    deadline: Option<Instant>,
) -> Option<F::Output> {
    use std::task::{Context, Poll, Wake, Waker};
    struct ThreadWaker(thread::Thread);
    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let waker = Waker::from(Arc::new(ThreadWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut fut = std::pin::pin!(fut);
    loop {
        if stop_a.load(Ordering::Acquire) || stop_b.load(Ordering::Acquire) {
            return None;
        }
        if let Some(dl) = deadline {
            if Instant::now() >= dl {
                return None;
            }
        }
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(val) => return Some(val),
            Poll::Pending => {
                let wait = deadline
                    .map(|dl| {
                        dl.saturating_duration_since(Instant::now())
                            .min(Duration::from_millis(25))
                    })
                    .unwrap_or_else(|| Duration::from_millis(25));
                thread::park_timeout(wait);
            }
        }
    }
}
