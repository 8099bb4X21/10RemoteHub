//! Exclusive HID keyboard probe: read the receiver's key interface **after** it has been bound to
//! WinUSB.
//!
//! Why this exists: Windows refuses user-mode access to a keyboard HID collection while `kbdhid`
//! owns it (`CreateFile` → `ERROR_ACCESS_DENIED`). The only way to read the arrows/OK/menu keys
//! without the OS also acting on them is to replace that driver with WinUSB (the "接管" step) and
//! then read the interrupt endpoint ourselves.
//!
//! This module is deliberately side-effect free: it assumes the caller already switched the
//! driver and will switch it back. It fetches the HID report descriptor through a standard control
//! transfer, parses it with [`HidReports`] (the same parser the 0416:0602 collector uses), and
//! prints the decoded key edges for a few seconds.

use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use nusb::transfer::{ControlIn, ControlType, Direction, EndpointType, Recipient, RequestBuffer};
use remotehub_core::hid_reports::HidReports;
use serde::Serialize;

use crate::usb_0416::{block_on_cancellable_pair, hid_report_descriptor_length};

/// Result of one exclusive-key probe run.
#[derive(Debug, Clone, Serialize)]
pub struct ExclusiveKeyProbe {
    /// Interface number that was bound and read (e.g. `2` for `MI_02`).
    pub interface: u8,
    /// HID report descriptor length actually returned.
    pub descriptor_bytes: usize,
    /// Whether [`HidReports`] accepted the descriptor.
    pub descriptor_parsed: bool,
    /// Raw input reports as lowercase hex.
    pub reports: Vec<String>,
    /// Decoded edges such as `hid:7:80 down`.
    pub edges: Vec<String>,
    /// Present when the descriptor or the endpoint could not be used.
    pub error: Option<String>,
}

/// The boot-keyboard HID interface of one USB device (`class 3 / subclass 1 / protocol 1`).
///
/// This is what must be bound to WinUSB for exclusive key reading: `MI_02` on the 1915:1025
/// receiver, but discovered rather than hard-coded.
pub fn find_boot_keyboard_interface(vid: u16, pid: u16) -> Option<u8> {
    let devices = nusb::list_devices().ok()?;
    for info in devices {
        if info.vendor_id() != vid || info.product_id() != pid {
            continue;
        }
        for interface in info.interfaces() {
            if interface.class() == 0x03
                && interface.subclass() == 0x01
                && interface.protocol() == 0x01
            {
                return Some(interface.interface_number());
            }
        }
    }
    None
}

/// Read the key interface for `seconds` and decode what the remote sends.
///
/// Fails with a readable message when the device is not present, the interface cannot be claimed
/// (usually because it is still bound to the inbox HID driver), or the report descriptor is
/// unreadable.
pub fn probe(vid: u16, pid: u16, interface: u8, seconds: u64) -> Result<ExclusiveKeyProbe, String> {
    let info = nusb::list_devices()
        .map_err(|e| format!("枚举 USB 设备失败：{e}"))?
        .find(|d| d.vendor_id() == vid && d.product_id() == pid)
        .ok_or_else(|| format!("没有找到 {vid:04X}:{pid:04X}，请确认已插入"))?;
    let device = info.open().map_err(|e| format!("打开设备失败：{e}"))?;
    let iface = device
        .claim_interface(interface)
        .map_err(|e| format!("接管接口 MI_{interface:02} 失败（可能还没有绑定 WinUSB）：{e}"))?;

    let descriptor_len = hid_report_descriptor_length(&iface).unwrap_or(512);
    let idle = AtomicBool::new(false);
    let descriptor = block_on_cancellable_pair(
        iface.control_in(ControlIn {
            control_type: ControlType::Standard,
            recipient: Recipient::Interface,
            request: 0x06,
            value: 0x2200,
            index: u16::from(interface),
            length: descriptor_len,
        }),
        &idle,
        &idle,
        Some(Instant::now() + Duration::from_millis(1500)),
    )
    .and_then(|res| res.into_result().ok())
    .unwrap_or_default();

    let parser = HidReports::parse(&descriptor).ok();
    let descriptor_parsed = parser.is_some();
    let mut parser = match parser {
        Some(parser) => parser,
        None => {
            return Ok(ExclusiveKeyProbe {
                interface,
                descriptor_bytes: descriptor.len(),
                descriptor_parsed: false,
                reports: Vec::new(),
                edges: Vec::new(),
                error: Some("HID 报告描述符读取或解析失败".to_string()),
            });
        }
    };

    let Some((address, is_bulk, packet_size)) = iface.descriptors().find_map(|alt| {
        alt.endpoints()
            .find(|e| e.direction() == Direction::In)
            .map(|e| {
                (
                    e.address(),
                    e.transfer_type() == EndpointType::Bulk,
                    e.max_packet_size().clamp(8, 64),
                )
            })
    }) else {
        return Ok(ExclusiveKeyProbe {
            interface,
            descriptor_bytes: descriptor.len(),
            descriptor_parsed,
            reports: Vec::new(),
            edges: Vec::new(),
            error: Some("接口没有输入端点".to_string()),
        });
    };

    let deadline = Instant::now() + Duration::from_secs(seconds.clamp(1, 60));
    let stop = AtomicBool::new(false);
    let mut reports = Vec::new();
    let mut edges = Vec::new();
    while Instant::now() < deadline && reports.len() < 40 {
        let completion = if is_bulk {
            block_on_cancellable_pair(
                iface.bulk_in(address, RequestBuffer::new(packet_size)),
                &stop,
                &stop,
                Some(deadline),
            )
        } else {
            block_on_cancellable_pair(
                iface.interrupt_in(address, RequestBuffer::new(packet_size)),
                &stop,
                &stop,
                Some(deadline),
            )
        };
        let Some(completion) = completion else {
            break;
        };
        let data = match completion.into_result() {
            Ok(data) if !data.is_empty() => data,
            Ok(_) => continue,
            Err(err) => {
                return Ok(ExclusiveKeyProbe {
                    interface,
                    descriptor_bytes: descriptor.len(),
                    descriptor_parsed,
                    reports,
                    edges,
                    error: Some(format!("读取报文失败：{err}")),
                });
            }
        };
        reports.push(hex(&data));
        if let Ok(decoded) = parser.decode(&data) {
            for (trigger, down) in decoded {
                edges.push(format!("{trigger} {}", if down { "down" } else { "up" }));
            }
        }
    }

    Ok(ExclusiveKeyProbe {
        interface,
        descriptor_bytes: descriptor.len(),
        descriptor_parsed,
        reports,
        edges,
        error: None,
    })
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Long-running reader for the taken-over keyboard interface.
///
/// The interface is bound to WinUSB, so Windows no longer sees the remote's arrows/OK/menu at all;
/// every edge is emitted from here. Opens are retried (device re-enumeration after a reboot or a
/// re-plug) until [`stop`](Self::stop) is called.
pub struct ExclusiveKeyboardCollector {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl ExclusiveKeyboardCollector {
    pub fn spawn(
        vid: u16,
        pid: u16,
        interface: u8,
        on_event: std::sync::Arc<dyn Fn(remotehub_core::source::SourceEvent) + Send + Sync>,
    ) -> Self {
        use std::sync::atomic::{AtomicBool, Ordering};
        let stop = std::sync::Arc::new(AtomicBool::new(false));
        let thread_stop = std::sync::Arc::clone(&stop);
        let handle = std::thread::Builder::new()
            .name(format!("remotehub-usb-kbd-{interface}"))
            .spawn(move || {
                while !thread_stop.load(Ordering::Acquire) {
                    let failure = read_reports_until_error(vid, pid, interface, &on_event, &thread_stop);
                    if thread_stop.load(Ordering::Acquire) {
                        break;
                    }
                    remotehub_core::trace_log!(
                        remotehub_core::trace::TraceLevel::Warn, "usb_kbd_retry",
                        "interface" => interface,
                        "reason" => failure.unwrap_or_else(|| "closed".to_string())
                    );
                    for _ in 0..20 {
                        if thread_stop.load(Ordering::Acquire) {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
            })
            .ok();
        Self { stop, handle }
    }

    /// Stop the reader. Safe to call from the app shutdown path.
    pub fn stop(&mut self) {
        self.stop
            .store(true, std::sync::atomic::Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

/// One connection attempt: open, read the descriptor, then forward every decoded edge.
fn read_reports_until_error(
    vid: u16,
    pid: u16,
    interface: u8,
    on_event: &std::sync::Arc<dyn Fn(remotehub_core::source::SourceEvent) + Send + Sync>,
    stop: &AtomicBool,
) -> Option<String> {
    use remotehub_core::model::RawKeyPacket;
    use remotehub_core::source::SourceEvent;
    use std::sync::atomic::Ordering;

    let info = nusb::list_devices()
        .ok()?
        .find(|d| d.vendor_id() == vid && d.product_id() == pid)?;
    let device = info.open().ok()?;
    let iface = device.claim_interface(interface).ok()?;

    let descriptor_len = hid_report_descriptor_length(&iface).unwrap_or(512);
    let idle = AtomicBool::new(false);
    let descriptor = block_on_cancellable_pair(
        iface.control_in(ControlIn {
            control_type: ControlType::Standard,
            recipient: Recipient::Interface,
            request: 0x06,
            value: 0x2200,
            index: u16::from(interface),
            length: descriptor_len,
        }),
        &idle,
        &idle,
        Some(Instant::now() + Duration::from_millis(1500)),
    )
    .and_then(|res| res.into_result().ok())?;
    let mut parser = HidReports::parse(&descriptor).ok()?;

    let (address, is_bulk, packet_size) = iface.descriptors().find_map(|alt| {
        alt.endpoints()
            .find(|e| e.direction() == Direction::In)
            .map(|e| {
                (
                    e.address(),
                    e.transfer_type() == EndpointType::Bulk,
                    e.max_packet_size().clamp(8, 64),
                )
            })
    })?;

    loop {
        if stop.load(Ordering::Acquire) {
            return None;
        }
        let completion = if is_bulk {
            block_on_cancellable_pair(
                iface.bulk_in(address, RequestBuffer::new(packet_size)),
                stop,
                stop,
                None,
            )
        } else {
            block_on_cancellable_pair(
                iface.interrupt_in(address, RequestBuffer::new(packet_size)),
                stop,
                stop,
                None,
            )
        };
        let Some(completion) = completion else {
            continue;
        };
        let data = match completion.into_result() {
            Ok(data) if !data.is_empty() => data,
            Ok(_) => continue,
            Err(err) => return Some(format!("read_failed {err}")),
        };
        let Ok(edges) = parser.decode(&data) else {
            continue;
        };
        let hex_data = hex(&data);
        let report_id = parser.has_ids.then_some(data[0]);
        for (trigger, down) in edges {
            let parsed = RawKeyPacket::parse_hid_trigger(&trigger);
            let raw_packet = RawKeyPacket {
                source: "captured".to_string(),
                transport: "usb_direct".to_string(),
                vendor: vid,
                product: pid,
                interface: Some(interface),
                report_id,
                usage_page: parsed.map(|(page, _)| page),
                usage: parsed.map(|(_, usage)| usage),
                press_hex: if down { hex_data.clone() } else { String::new() },
                release_hex: if down { String::new() } else { hex_data.clone() },
            };
            on_event(SourceEvent::Key {
                trigger,
                down,
                raw_packet: Some(raw_packet),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_is_lowercase_and_compact() {
        assert_eq!(hex(&[0x00, 0xab, 0x0f]), "00ab0f");
    }
}