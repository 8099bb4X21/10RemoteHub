//! Temporary BLE remote sniffer for adapting a new voice remote.
//!
//! Auto-reconnects the most recently bonded remote through the external USB dongle (same code path
//! as the app, same `<config>/ble-bonds.json`) and prints every key / voice event; the GATT layout
//! and every raw notification go to `<config>/logs/ble-direct.log`. Quit the app first: the dongle
//! can only be claimed by one process.
//!
//! Usage: cargo run --release -p remotehub-ble-hci-direct --example ble_sniff -- <config_dir> [seconds]

use remotehub_ble_hci_direct::collector::BleDongleCollector;
use remotehub_core::source::SourceEvent;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(dir) = args.next().map(PathBuf::from) else {
        eprintln!("usage: ble_sniff <config_dir> [seconds]");
        std::process::exit(2);
    };
    let secs: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(180);
    let start = Instant::now();
    let pcm_bytes = Arc::new(AtomicUsize::new(0));
    let pcm = Arc::clone(&pcm_bytes);
    println!("sniffing {secs}s, log: {}", dir.join("logs/ble-direct.log").display());
    let collector = BleDongleCollector::spawn_with_source(dir, move |sid, ev| {
        let t = start.elapsed().as_secs_f32();
        match ev {
            SourceEvent::VoicePcm16k(b) => {
                pcm.fetch_add(b.len(), Ordering::Relaxed);
            }
            SourceEvent::VoiceEnd => {
                println!("{t:7.2}s {sid} VoiceEnd pcm_total={}B", pcm.load(Ordering::Relaxed));
            }
            other => println!("{t:7.2}s {sid} {other:?}"),
        }
    });
    std::thread::sleep(Duration::from_secs(secs));
    drop(collector);
    println!("done, decoded pcm total={}B", pcm_bytes.load(Ordering::Relaxed));
}
