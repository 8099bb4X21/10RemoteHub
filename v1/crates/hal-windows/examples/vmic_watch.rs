//! Temporary on-device probe for the virtual mic path (Windows only, not part of the app).
//!
//! `vmic_watch watch <render-id> <capture-id> [--seconds N] [--guard-pid PID] [--listen OUT.wav]`
//!   Every 20 ms, log changes of every audio session on both endpoints (pid, state, mute, volume),
//!   of the endpoints' own mute/volume, and of the default recording device. `--guard-pid` unmutes
//!   that process's sessions whenever someone mutes them. `--listen` also records the capture side
//!   from this process and logs its level (note: the app then sees this process as a listener).
//!
//! `vmic_watch recover <config-dir>`
//!   Run the app's start-up recovery against `<config-dir>` (restore record left by a take).
//!
//! `vmic_watch play <render-id> <in.wav> [--loop N] [--hp]`
//!   Play a 16 kHz mono PCM16 WAV into the render endpoint at real-time pace, `--loop` times with a
//!   one-second gap; `--hp` applies a 100 Hz high-pass first (removes DC offset).

#[cfg(target_os = "windows")]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let flag = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned();
    match args.get(1).map(String::as_str) {
        Some("watch") => win::watch(
            &args[2],
            &args[3],
            flag("--seconds").and_then(|s| s.parse().ok()).unwrap_or(300),
            flag("--guard-pid").and_then(|s| s.parse().ok()),
            flag("--listen"),
        ),
        Some("play") => win::play(
            &args[2],
            &args[3],
            flag("--loop").and_then(|s| s.parse().ok()).unwrap_or(1),
            args.iter().any(|a| a == "--hp"),
        ),
        // What the app does at start: undo what an unfinished take left in <config-dir>.
        Some("recover") => {
            remotehub_hal_windows::WinAudioBridge::new().set_state_dir(std::path::Path::new(&args[2]));
            println!("recovered from {}", args[2]);
        }
        _ => eprintln!("usage: vmic_watch watch|play|recover ..."),
    }
}

#[cfg(target_os = "windows")]
mod win {
    use remotehub_hal_windows::wasapi::{PCM_RATE, WasapiWriter, wav_bytes};
    use std::collections::BTreeMap;
    use std::time::{Duration, Instant};
    use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::*;
    use windows::core::{HSTRING, Interface};

    #[derive(PartialEq, Clone)]
    struct Sess {
        pid: u32,
        state: i32,
        mute: bool,
        vol: f32,
    }

    fn com() {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok().unwrap() };
    }

    fn enumerator() -> IMMDeviceEnumerator {
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap() }
    }

    fn sessions(dev: &IMMDevice, guard: Option<u32>, log: &mut dyn FnMut(String)) -> BTreeMap<String, Sess> {
        let mut out = BTreeMap::new();
        unsafe {
            let Ok(m) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { return out };
            let Ok(list) = m.GetSessionEnumerator() else { return out };
            for i in 0..list.GetCount().unwrap_or(0) {
                let Ok(c) = list.GetSession(i) else { continue };
                let Ok(c2) = c.cast::<IAudioSessionControl2>() else { continue };
                let pid = c2.GetProcessId().unwrap_or(0);
                let key = match c2.GetSessionInstanceIdentifier() {
                    Ok(p) => {
                        let s = p.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(p.0 as _));
                        s
                    }
                    Err(_) => format!("pid{pid}-{i}"),
                };
                let v: ISimpleAudioVolume = c.cast().unwrap();
                let mut mute = v.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                if mute && guard == Some(pid) {
                    let _ = v.SetMute(false, std::ptr::null());
                    log(format!("GUARD unmuted pid={pid} session={}", short(&key)));
                    mute = false;
                }
                out.insert(
                    key,
                    Sess { pid, state: c.GetState().map(|s| s.0).unwrap_or(-1), mute, vol: v.GetMasterVolume().unwrap_or(-1.0) },
                );
            }
        }
        out
    }

    fn short(key: &str) -> String {
        // Instance ids end in "|<exe path>%b{guid}"; keep the exe name and the tail.
        let exe = key.rsplit('\\').next().unwrap_or(key);
        exe.chars().take(60).collect()
    }

    fn endpoint(dev: &IMMDevice) -> (bool, f32) {
        unsafe {
            match dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                Ok(e) => (e.GetMute().map(|b| b.as_bool()).unwrap_or(false), e.GetMasterVolumeLevelScalar().unwrap_or(-1.0)),
                Err(_) => (false, -1.0),
            }
        }
    }

    fn default_capture(e: &IMMDeviceEnumerator) -> String {
        unsafe {
            [eConsole, eCommunications]
                .iter()
                .map(|&role| {
                    e.GetDefaultAudioEndpoint(eCapture, role)
                        .and_then(|d| d.GetId())
                        .map(|p| {
                            let s = p.to_string().unwrap_or_default();
                            CoTaskMemFree(Some(p.0 as _));
                            s
                        })
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join(" / ")
        }
    }

    fn pcm16k_format() -> WAVEFORMATEX {
        WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_PCM as u16,
            nChannels: 1,
            nSamplesPerSec: PCM_RATE,
            nAvgBytesPerSec: PCM_RATE * 2,
            nBlockAlign: 2,
            wBitsPerSample: 16,
            cbSize: 0,
        }
    }

    pub fn watch(render: &str, capture: &str, seconds: u64, guard: Option<u32>, listen: Option<String>) {
        com();
        let e = enumerator();
        let rdev = unsafe { e.GetDevice(&HSTRING::from(render)).unwrap() };
        let cdev = unsafe { e.GetDevice(&HSTRING::from(capture)).unwrap() };
        let t0 = Instant::now();
        let epoch = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs_f64();
        println!("start epoch={epoch:.3} own_pid={} guard={guard:?}", std::process::id());
        let mut log = |line: String| println!("{:>7} {line}", t0.elapsed().as_millis());
        let mut listen_client = listen.as_ref().map(|_| unsafe {
            let c: IAudioClient = cdev.Activate(CLSCTX_ALL, None).unwrap();
            c.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                2_000_000,
                0,
                &pcm16k_format(),
                None,
            )
            .unwrap();
            let r: IAudioCaptureClient = c.GetService().unwrap();
            c.Start().unwrap();
            (c, r, Vec::<i16>::new(), 0usize, 0i64)
        });
        let mut prev: BTreeMap<String, Sess> = BTreeMap::new();
        let (mut prev_ep, mut prev_def) = (None, String::new());
        while t0.elapsed() < Duration::from_secs(seconds) {
            let mut now = BTreeMap::new();
            for (side, dev) in [("IN ", &rdev), ("OUT", &cdev)] {
                for (k, s) in sessions(dev, guard, &mut log) {
                    now.insert(format!("{side} {k}"), s);
                }
            }
            for (k, s) in &now {
                if prev.get(k) != Some(s) {
                    log(format!(
                        "{} pid={} state={} mute={} vol={:.2}  [{}]",
                        &k[..3],
                        s.pid,
                        ["inactive", "active", "expired"].get(s.state as usize).unwrap_or(&"?"),
                        s.mute,
                        s.vol,
                        short(k)
                    ));
                }
            }
            for k in prev.keys().filter(|k| !now.contains_key(*k)) {
                log(format!("{} gone [{}]", &k[..3], short(k)));
            }
            prev = now;
            let ep = (endpoint(&rdev), endpoint(&cdev));
            if prev_ep != Some(ep) {
                log(format!("endpoint IN mute={} vol={:.2} | OUT mute={} vol={:.2}", ep.0.0, ep.0.1, ep.1.0, ep.1.1));
                prev_ep = Some(ep);
            }
            let def = default_capture(&e);
            if def != prev_def {
                log(format!("default capture (console / communications) = {def}"));
                prev_def = def;
            }
            if let Some((_, r, heard, block_at, last)) = listen_client.as_mut() {
                unsafe {
                    while r.GetNextPacketSize().unwrap_or(0) > 0 {
                        let (mut data, mut frames, mut flags) = (std::ptr::null_mut(), 0u32, 0u32);
                        if r.GetBuffer(&mut data, &mut frames, &mut flags, None, None).is_err() {
                            break;
                        }
                        if flags & 2 != 0 || data.is_null() {
                            heard.extend(std::iter::repeat_n(0i16, frames as usize));
                        } else {
                            heard.extend_from_slice(std::slice::from_raw_parts(data as *const i16, frames as usize));
                        }
                        let _ = r.ReleaseBuffer(frames);
                    }
                }
                let block = PCM_RATE as usize / 10;
                while heard.len() >= *block_at + block {
                    let b = &heard[*block_at..*block_at + block];
                    let rms = (b.iter().map(|&x| (x as f64).powi(2)).sum::<f64>() / block as f64).sqrt() as i64;
                    if rms > 0 || *last > 0 {
                        log(format!("level OUT rms={rms}"));
                    }
                    *last = rms;
                    *block_at += block;
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if let (Some(path), Some((c, _, heard, _, _))) = (listen, listen_client) {
            unsafe { c.Stop().ok() };
            std::fs::write(&path, wav_bytes(&heard)).unwrap();
            println!("saved {path}");
        }
        println!("done");
    }

    pub fn play(render: &str, wav: &str, loops: u32, hp: bool) {
        com();
        let bytes = std::fs::read(wav).unwrap();
        let mut s: Vec<i16> = bytes[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        if hp {
            let a = (-2.0 * std::f64::consts::PI * 100.0 / PCM_RATE as f64).exp();
            let (mut lx, mut ly) = (0.0f64, 0.0f64);
            for x in s.iter_mut() {
                let v = *x as f64;
                ly = a * (ly + v - lx);
                lx = v;
                *x = ly.clamp(-32767.0, 32767.0) as i16;
            }
        }
        let chunk = PCM_RATE as usize * 16 / 1000;
        let mut writer = WasapiWriter::start(render, None, None, None).expect("writer");
        for n in 0..loops {
            let t0 = Instant::now();
            for (i, piece) in s.chunks(chunk).enumerate() {
                if let Some(d) = (t0 + Duration::from_millis(i as u64 * 16)).checked_duration_since(Instant::now()) {
                    std::thread::sleep(d);
                }
                writer.push(piece).unwrap();
            }
            println!("played {} ({} ms) hp={hp}", n + 1, s.len() * 1000 / PCM_RATE as usize);
            std::thread::sleep(Duration::from_secs(1));
        }
        writer.stop(Duration::from_secs(1));
    }
}

#[cfg(not(target_os = "windows"))]
fn main() {}
