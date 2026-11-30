//! Diagnose the virtual mic end to end on a real machine (Windows only).
//!
//! `vmic_diag <render-id> <capture-id> <out-dir> [lead_ms] [second_capture_at_ms] [mute_at_ms] [--guard] [--state-dir D]`
//!
//! Feeds a 1 kHz tone through `WasapiWriter` in 16 ms chunks at real-time pace for 4 s (the first
//! `lead_ms` held back and pushed in one go, like a take's lead-in), records the capture side
//! with the take recorder, and optionally opens a second shared capture stream on the capture
//! side after `second_capture_at_ms` (an input method starting to listen). With `mute_at_ms`, this
//! process's sessions on the render side are muted the way some input methods mute other apps
//! while they record (session `ISimpleAudioVolume::SetMute`). Prints the recorded
//! level every 100 ms; the WAV pair lands in `out-dir`.

#[cfg(target_os = "windows")]
fn main() {
    use remotehub_hal_windows::wasapi::{PCM_RATE, TakeGuard, WasapiWriter};
    use std::time::{Duration, Instant};
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::*;
    use windows::core::{HSTRING, Interface};

    let args: Vec<String> = std::env::args().collect();
    let render = &args[1];
    let capture = args[2].clone();
    let out = std::path::PathBuf::from(&args[3]);
    let lead_ms: u64 = args.get(4).and_then(|a| a.parse().ok()).unwrap_or(0);
    let second_at: Option<u64> = args.get(5).and_then(|a| a.parse().ok());
    let mute_at: Option<u64> = args.get(6).and_then(|a| a.parse().ok());
    let mut muted = false;
    // `--guard`: run it as a real take (keep its session audible, hold other apps off).
    let guard = args.iter().any(|a| a == "--guard");
    // `--state-dir D`: keep the take's restore record in D (as the app does in its config dir).
    let store = std::sync::Arc::new(remotehub_hal_windows::vmic_state::StateStore::default());
    if let Some(d) = args.iter().position(|a| a == "--state-dir").and_then(|i| args.get(i + 1)) {
        store.open(std::path::Path::new(d));
    }

    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    let chunk = (PCM_RATE as usize) * 16 / 1000;
    let total = PCM_RATE as usize * 4;
    let tone: Vec<i16> = (0..total)
        .map(|n| (0.3 * 32767.0 * (2.0 * std::f32::consts::PI * 1000.0 * n as f32 / PCM_RATE as f32).sin()) as i16)
        .collect();

    let mut writer = WasapiWriter::start(render, Some(capture.clone()), Some(out.clone()), guard.then(|| TakeGuard { store: store.clone(), hold_others: true })).expect("writer");
    let t0 = Instant::now();
    let mut second: Option<IAudioClient> = None;
    let mut pos = 0usize;
    let mut held: Vec<i16> = Vec::new();
    while pos < total {
        let due = t0 + Duration::from_millis((pos / chunk) as u64 * 16);
        if let Some(d) = due.checked_duration_since(Instant::now()) {
            std::thread::sleep(d);
        }
        let now_ms = t0.elapsed().as_millis() as u64;
        if second.is_none() && second_at.is_some_and(|at| now_ms >= at) {
            unsafe {
                let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
                let dev = e.GetDevice(&HSTRING::from(capture.as_str())).unwrap();
                let c: IAudioClient = dev.Activate(CLSCTX_ALL, None).unwrap();
                let fmt = c.GetMixFormat().unwrap();
                c.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 2_000_000, 0, fmt, None).unwrap();
                c.Start().unwrap();
                let rate = std::ptr::addr_of!((*fmt).nSamplesPerSec).read_unaligned();
                println!("{now_ms} ms: second capture opened ({rate} Hz)");
                second = Some(c);
            }
        }
        if !muted && mute_at.is_some_and(|at| now_ms >= at) {
            muted = true;
            unsafe {
                let e: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
                let dev = e.GetDevice(&HSTRING::from(render.as_str())).unwrap();
                let m: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None).unwrap();
                let list = m.GetSessionEnumerator().unwrap();
                for i in 0..list.GetCount().unwrap() {
                    let ctl = list.GetSession(i).unwrap();
                    let ctl2: IAudioSessionControl2 = ctl.cast().unwrap();
                    if ctl2.GetProcessId().unwrap_or(0) == std::process::id() {
                        let v: ISimpleAudioVolume = ctl.cast().unwrap();
                        v.SetMute(true, std::ptr::null()).unwrap();
                        println!("{now_ms} ms: muted own session {i}");
                    }
                }
            }
        }
        let piece = &tone[pos..(pos + chunk).min(total)];
        if now_ms < lead_ms {
            held.extend_from_slice(piece);
        } else {
            if !held.is_empty() {
                writer.push(&std::mem::take(&mut held)).unwrap();
            }
            writer.push(piece).unwrap();
        }
        pos += chunk;
    }
    writer.stop(Duration::from_millis(1500));
    println!("report: {}", writer.report().summary());
    drop(writer);
    if let Some(c) = second {
        unsafe { c.Stop().ok() };
    }
    let mut takes: Vec<_> = std::fs::read_dir(&out).unwrap().flatten().map(|e| e.path()).collect();
    takes.sort();
    let heard = takes.iter().rev().find(|p| p.to_string_lossy().contains("-2-")).expect("heard wav");
    let bytes = std::fs::read(heard).unwrap();
    let s: Vec<i16> = bytes[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
    let line: Vec<String> = s
        .chunks(PCM_RATE as usize / 10)
        .map(|b| format!("{}", ((b.iter().map(|&x| (x as f64).powi(2)).sum::<f64>() / b.len() as f64).sqrt()) as i64))
        .collect();
    println!("heard {} ms, rms per 100 ms: {}", s.len() * 1000 / PCM_RATE as usize, line.join(" "));
}

#[cfg(not(target_os = "windows"))]
fn main() {}
