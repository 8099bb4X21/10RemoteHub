//! Compiles `native/BleVoice.m` (CoreBluetooth transport) into a static library on macOS targets.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=native/BleVoice.m");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let arch = match env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        Ok(other) => panic!("unsupported macOS arch {other}"),
        Err(_) => panic!("CARGO_CFG_TARGET_ARCH"),
    };
    let obj = out.join("BleVoice.o");
    let lib = out.join("librhblevoice.a");
    let status = Command::new("clang")
        .args(["-c", "-fobjc-arc", "-O2", "-Wall", "-mmacosx-version-min=12.0", "-arch", arch])
        .arg("native/BleVoice.m")
        .arg("-o")
        .arg(&obj)
        .status()
        .expect("run clang");
    assert!(status.success(), "clang failed on native/BleVoice.m");
    let _ = std::fs::remove_file(&lib);
    let status = Command::new("ar")
        .arg("crs")
        .arg(&lib)
        .arg(&obj)
        .status()
        .expect("run ar");
    assert!(status.success(), "ar failed");
    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=rhblevoice");
    println!("cargo:rustc-link-lib=framework=CoreBluetooth");
    println!("cargo:rustc-link-lib=framework=Foundation");
}
