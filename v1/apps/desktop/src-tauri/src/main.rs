#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut smoke = false;
    let mut check_virtual_mic = false;
    let mut list_devices = false;
    let mut probe_hid: Option<String> = None;
    let mut probe_exclusive: Option<String> = None;
    let mut probe_seconds: u64 = 10;
    let mut mapping_e2e = false;
    let mut start_hidden = false;
    let mut config_dir: Option<PathBuf> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--smoke" => smoke = true,
            "--check-virtual-mic" => check_virtual_mic = true,
            "--list-devices" => list_devices = true,
            "--probe-hid" => {
                if let Some(val) = args.get(i + 1) {
                    probe_hid = Some(val.clone());
                    i += 1;
                }
            }
            "--probe-exclusive-keys" => {
                if let Some(val) = args.get(i + 1) {
                    probe_exclusive = Some(val.clone());
                    i += 1;
                }
            }
            "--probe-seconds" => {
                if let Some(val) = args.get(i + 1) {
                    probe_seconds = val.parse::<u64>().unwrap_or(10);
                    i += 1;
                }
            }
            "--mapping-e2e" => mapping_e2e = true,
            "--start-hidden" => start_hidden = true,
            "--config-dir" => {
                if let Some(val) = args.get(i + 1) {
                    config_dir = Some(PathBuf::from(val));
                    i += 1;
                }
            }
            other => {
                if let Some(val) = other.strip_prefix("--config-dir=") {
                    config_dir = Some(PathBuf::from(val));
                }
            }
        }
        i += 1;
    }

    if mapping_e2e {
        #[cfg(feature = "mapping-e2e")]
        let result = remotehub_desktop_lib::run_mapping_e2e(config_dir);
        #[cfg(not(feature = "mapping-e2e"))]
        let result: Result<(), String> = Err("此构建未启用 mapping-e2e 特性".into());
        if let Err(err) = result {
            eprintln!("{err}");
            std::process::exit(2);
        }
        return;
    }

    if smoke {
        remotehub_desktop_lib::run_smoke();
        return;
    }
    if list_devices {
        remotehub_desktop_lib::run_list_devices();
        return;
    }
    if let Some(spec) = probe_hid {
        std::process::exit(remotehub_desktop_lib::run_hid_probe(&spec, probe_seconds));
    }
    if let Some(spec) = probe_exclusive {
        std::process::exit(remotehub_desktop_lib::run_probe_exclusive_keys(
            &spec,
            probe_seconds,
        ));
    }
    if check_virtual_mic {
        std::process::exit(remotehub_desktop_lib::run_check_virtual_mic());
    }
    remotehub_desktop_lib::run_with_options(config_dir, start_hidden);
}
