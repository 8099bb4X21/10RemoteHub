#!/usr/bin/env bash
# Cross-compile `remotehub-ffi` into Android jniLibs (.so) for arm64-v8a & armeabi-v7a.
# Prerequisite: Android NDK installed and `cargo install cargo-ndk`.

set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
V1_DIR="$(cd "${SCRIPT_DIR}/../../.." && pwd)"
JNI_OUT="${V1_DIR}/apps/android/app/src/main/jniLibs"

mkdir -p "${JNI_OUT}"
cd "${V1_DIR}"
cargo ndk -t arm64-v8a -t armeabi-v7a -o "${JNI_OUT}" build --release -p remotehub-ffi
echo "Built Android Rust JNI libraries into ${JNI_OUT}"
