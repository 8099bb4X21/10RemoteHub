#!/usr/bin/env bash
# Build unified 10RemoteHub-1.0.0-alpha.57-macos-{arm64|x64}-Setup.pkg
# Usage: build_setup_pkg.sh [OUT_DIR] [arm64|x64]
# Strictly fails fast if any mandatory component is missing (zero silent skips!).
# Bundles in a single password prompt (zero paid Apple Team ID required):
#   1. /Applications/10RemoteHub.app (Tauri v2 app + bundled 10remotehub-cli + LGPL notices)
#   2. /Library/Audio/Plug-Ins/HAL/RemoteHubAudio.driver (proven CoreAudio virtual mic)
#   3. /Library/PrivilegedHelperTools/10RemoteHub/ (remotehub-mac-helper + Capture.c device-capture + libusb)
#      + /Library/LaunchDaemons/org.remotehub.mac-helper.plist (USB 0416:0602 full keys & remote mic)

set -euo pipefail
export COPYFILE_DISABLE=1

PKG_VERSION="1.0.0-alpha.57"
SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
V1_DIR="$(cd "${SCRIPT_DIR}/../../../.." && pwd)"
REPO_ROOT="$(cd "${V1_DIR}/.." && pwd)"
OUT_DIR="${1:-${V1_DIR}/dist-pkg}"
TARGET_ARCH="${2:-arm64}"

# Auto-detect the local "10RemoteHub" code-signing certificate (same identity used by V0.3.2)
# so macOS TCC preserves Accessibility & Input Monitoring grants across upgrades.
# Falls back cleanly to ad-hoc "-" on CI machines without a local certificate.
if [[ -z "${CODESIGN_IDENTITY:-}" ]]; then
  DETECTED_ID="$(security find-identity -v -p codesigning 2>/dev/null | awk -F'"' '/"10RemoteHub"/{print $2; exit}' || true)"
  if [[ -n "${DETECTED_ID}" ]]; then
    CODESIGN_IDENTITY="${DETECTED_ID}"
    echo "Using local codesign identity: ${CODESIGN_IDENTITY}"
  else
    CODESIGN_IDENTITY="-"
    echo "No local '10RemoteHub' signing certificate found; falling back to ad-hoc signing (-)"
  fi
fi

case "${TARGET_ARCH}" in
  arm64|aarch64)
    PKG_ARCH="arm64"
    CLANG_ARCH="arm64"
    RUST_TARGET="aarch64-apple-darwin"
    ;;
  x64|x86_64)
    PKG_ARCH="x64"
    CLANG_ARCH="x86_64"
    RUST_TARGET="x86_64-apple-darwin"
    ;;
  *)
    echo "ERROR: Unsupported macOS target arch '${TARGET_ARCH}' (use arm64 or x64)" >&2
    exit 1
    ;;
esac

WORK_DIR="$(mktemp -d)"
trap 'rm -rf "${WORK_DIR}"' EXIT

APP_BUNDLE="${V1_DIR}/apps/desktop/src-tauri/target/${RUST_TARGET}/release/bundle/macos/10RemoteHub.app"
HELPER_BIN="${V1_DIR}/target/${RUST_TARGET}/release/remotehub-mac-helper"
CLI_BIN="${V1_DIR}/target/${RUST_TARGET}/release/10remotehub-cli"

AUDIO_SRC="${REPO_ROOT}/desktop/native/macos-audio/RemoteHubAudio.c"
LOOPBACK_SRC="${REPO_ROOT}/desktop/native/loopback.c"
AUDIO_PLIST="${REPO_ROOT}/desktop/native/macos-audio/Info.plist"
AUDIO_LICENSE="${REPO_ROOT}/desktop/native/macos-audio/LICENSE.txt"
CAPTURE_SRC="${V1_DIR}/crates/hal-macos/native/Capture.c"
# Prefer the copy built by build_libusb.sh (deployment target macOS 12.0, one per CPU);
# Homebrew's targets the build machine's macOS and would not load on older systems.
BUILT_LIBUSB="$(ls -d "${REPO_ROOT}"/artifacts/libusb-*-macos12/"${PKG_ARCH}" 2>/dev/null | sort -V | tail -1 || true)"
if [[ -z "${LIBUSB_PREFIX:-}" && -n "${BUILT_LIBUSB}" ]]; then
  LIBUSB_PREFIX="${BUILT_LIBUSB}"
fi
if [[ -z "${LIBUSB_PREFIX:-}" ]]; then
  if [[ "${PKG_ARCH}" == "x64" ]]; then
    LIBUSB_PREFIX="/usr/local/opt/libusb"
  else
    LIBUSB_PREFIX="$(brew --prefix libusb 2>/dev/null || echo "/opt/homebrew/opt/libusb")"
  fi
fi
LIBUSB_DYLIB="${LIBUSB_PREFIX}/lib/libusb-1.0.0.dylib"

# Fail fast if any mandatory component is missing or wrong CPU architecture
for req in "${APP_BUNDLE}" "${HELPER_BIN}" "${CLI_BIN}" "${AUDIO_SRC}" "${LOOPBACK_SRC}" "${AUDIO_PLIST}" "${CAPTURE_SRC}" "${LIBUSB_DYLIB}"; do
  if [[ ! -e "${req}" ]]; then
    echo "ERROR: Required packaging artifact missing: ${req}" >&2
    exit 1
  fi
done
for bin in "${APP_BUNDLE}/Contents/MacOS/10RemoteHub" "${HELPER_BIN}" "${CLI_BIN}" "${LIBUSB_DYLIB}"; do
  if ! lipo -archs "${bin}" | grep -qw "${CLANG_ARCH}"; then
    echo "ERROR: Binary ${bin} does not contain ${CLANG_ARCH} slice (found: $(lipo -archs "${bin}"))" >&2
    exit 1
  fi
done
BUNDLE_VER="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "${APP_BUNDLE}/Contents/Info.plist" 2>/dev/null || true)"
if [[ "${BUNDLE_VER}" != "${PKG_VERSION}" ]]; then
  echo "ERROR: App bundle version mismatch: Info.plist has '${BUNDLE_VER}', expected '${PKG_VERSION}'" >&2
  exit 1
fi

mkdir -p \
  "${OUT_DIR}" \
  "${WORK_DIR}/root/Applications" \
  "${WORK_DIR}/root/Library/Audio/Plug-Ins/HAL" \
  "${WORK_DIR}/root/Library/PrivilegedHelperTools/10RemoteHub" \
  "${WORK_DIR}/root/Library/LaunchDaemons" \
  "${WORK_DIR}/scripts"

# 1. Stage main app + embedded CLI & helper binaries
cp -R "${APP_BUNDLE}" "${WORK_DIR}/root/Applications/10RemoteHub.app"
MACOS_BIN_DIR="${WORK_DIR}/root/Applications/10RemoteHub.app/Contents/MacOS"
cp "${HELPER_BIN}" "${MACOS_BIN_DIR}/"
cp "${CLI_BIN}" "${MACOS_BIN_DIR}/"
# Sign nested executables first, then seal the outer bundle with stable identifier `org.remotehub.desktop`
# so macOS TCC binds Accessibility & Input Monitoring grants to the certificate + bundle ID.
codesign --force --sign "${CODESIGN_IDENTITY}" "${MACOS_BIN_DIR}/remotehub-mac-helper"
codesign --force --sign "${CODESIGN_IDENTITY}" "${MACOS_BIN_DIR}/10remotehub-cli"
codesign --force --sign "${CODESIGN_IDENTITY}" --identifier "org.remotehub.desktop" "${WORK_DIR}/root/Applications/10RemoteHub.app"
codesign --verify --deep --strict "${WORK_DIR}/root/Applications/10RemoteHub.app"

# 2. Build proven CoreAudio AudioServerPlugIn virtual mic from RemoteHubAudio.c + loopback.c
DRIVER_BUNDLE="${WORK_DIR}/root/Library/Audio/Plug-Ins/HAL/RemoteHubAudio.driver"
mkdir -p "${DRIVER_BUNDLE}/Contents/MacOS" "${DRIVER_BUNDLE}/Contents/Resources" "${WORK_DIR}/inc"
cat > "${WORK_DIR}/inc/branding.h" <<'HDR'
#define RH_MIC_NAME "10RemoteHub Microphone"
#define RH_FEED_NAME "10RemoteHub Audio Feed"
#define RH_PRODUCT_NAME "10RemoteHub"
#define RH_AUDIO_NAME "10RemoteHub Audio"
HDR
cp "${AUDIO_PLIST}" "${DRIVER_BUNDLE}/Contents/Info.plist"
[[ -f "${AUDIO_LICENSE}" ]] && cp "${AUDIO_LICENSE}" "${DRIVER_BUNDLE}/Contents/Resources/LICENSE.txt"
clang -std=c11 -O2 -fblocks -bundle \
  -fmacro-prefix-map="${REPO_ROOT}=/src" \
  -arch "${CLANG_ARCH}" -mmacosx-version-min=12.0 \
  -I"${WORK_DIR}/inc" \
  -framework CoreAudio -framework CoreFoundation \
  -o "${DRIVER_BUNDLE}/Contents/MacOS/RemoteHubAudio" \
  "${AUDIO_SRC}" "${LOOPBACK_SRC}"
codesign --force --sign "${CODESIGN_IDENTITY:--}" "${DRIVER_BUNDLE}"

# 3. Build & bundle privileged macOS USB 0416:0602 collector (remotehub-mac-helper + Capture.c + libusb)
HELPER_DIR="${WORK_DIR}/root/Library/PrivilegedHelperTools/10RemoteHub"
cp "${HELPER_BIN}" "${HELPER_DIR}/remotehub-mac-helper"
cp "${LIBUSB_DYLIB}" "${HELPER_DIR}/libusb-1.0.dylib"
chmod 0755 "${HELPER_DIR}/libusb-1.0.dylib"
install_name_tool -id "@loader_path/libusb-1.0.dylib" "${HELPER_DIR}/libusb-1.0.dylib"
[[ -f "${LIBUSB_PREFIX}/COPYING" ]] && cp "${LIBUSB_PREFIX}/COPYING" "${HELPER_DIR}/libusb-COPYING"

clang -std=c11 -O2 -arch "${CLANG_ARCH}" -mmacosx-version-min=12.0 \
  -fmacro-prefix-map="${REPO_ROOT}=/src" \
  -I"${LIBUSB_PREFIX}/include/libusb-1.0" \
  "${CAPTURE_SRC}" \
  "${HELPER_DIR}/libusb-1.0.dylib" \
  -o "${HELPER_DIR}/device-capture"
install_name_tool -change "${LIBUSB_DYLIB}" "@loader_path/libusb-1.0.dylib" "${HELPER_DIR}/device-capture" 2>/dev/null || true
chmod 0755 "${HELPER_DIR}/remotehub-mac-helper" "${HELPER_DIR}/device-capture"
codesign --force --sign "${CODESIGN_IDENTITY:--}" "${HELPER_DIR}/libusb-1.0.dylib"
codesign --force --sign "${CODESIGN_IDENTITY:--}" "${HELPER_DIR}/device-capture"
codesign --force --sign "${CODESIGN_IDENTITY:--}" "${HELPER_DIR}/remotehub-mac-helper"

cat > "${WORK_DIR}/root/Library/LaunchDaemons/org.remotehub.mac-helper.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key>
  <string>org.remotehub.mac-helper</string>
  <key>ProgramArguments</key>
  <array>
    <string>/Library/PrivilegedHelperTools/10RemoteHub/remotehub-mac-helper</string>
  </array>
  <key>RunAtLoad</key>
  <true/>
  <key>KeepAlive</key>
  <true/>
  <key>ProcessType</key>
  <string>Interactive</string>
</dict>
</plist>
PLIST
chmod 0644 "${WORK_DIR}/root/Library/LaunchDaemons/org.remotehub.mac-helper.plist"

# 4. Preinstall gracefully stops any running 10RemoteHub app (so upgrading never leaves a stale
# resident process or detaches USB mid-flight) and unloads obsolete LaunchDaemons cleanly.
cat > "${WORK_DIR}/scripts/preinstall" <<'EOF'
#!/bin/sh
set -e
pkill -TERM -x "10RemoteHub" >/dev/null 2>&1 || true
i=0
while pgrep -x "10RemoteHub" >/dev/null 2>&1 && [ "$i" -lt 20 ]; do
  sleep 0.1
  i=$((i + 1))
done
for plist in /Library/LaunchDaemons/org.remotehub.device-helper.plist /Library/LaunchDaemons/org.remotehub.mac-helper.plist; do
  if [ -f "$plist" ]; then
    launchctl bootout system "$plist" >/dev/null 2>&1 || true
    rm -f "$plist"
  fi
done
rm -f /var/run/org.remotehub.mac-helper.sock
# Fingerprint the installed virtual-mic driver so postinstall restarts coreaudiod only when it
# actually changed. Restarting coreaudiod drops every app's microphone, and apps such as input
# methods keep a stale device list until they restart. The code signature is stripped before
# hashing: it carries the signing time, so an unchanged driver differed on every build.
DRIVER="/Library/Audio/Plug-Ins/HAL/RemoteHubAudio.driver"
driver_fingerprint() {
  [ -d "$1" ] || { echo absent; return; }
  t="$(mktemp)" || { echo unknown; return; }
  cp "$1/Contents/MacOS/RemoteHubAudio" "$t" 2>/dev/null && codesign --remove-signature "$t" 2>/dev/null
  { shasum -a 256 < "$t"; shasum -a 256 < "$1/Contents/Info.plist"; } 2>/dev/null
  rm -f "$t"
}
driver_fingerprint "$DRIVER" > /private/tmp/.remotehub-audio-before 2>/dev/null || echo unknown > /private/tmp/.remotehub-audio-before
exit 0
EOF
chmod +x "${WORK_DIR}/scripts/preinstall"

# 5. Postinstall enforces strict root ownership, boots mac-helper LaunchDaemon, and reloads coreaudiod
cat > "${WORK_DIR}/scripts/postinstall" <<'EOF'
#!/bin/sh
set -e
chown -R root:wheel "/Library/PrivilegedHelperTools/10RemoteHub"
chmod 0755 "/Library/PrivilegedHelperTools/10RemoteHub"
chmod 0755 "/Library/PrivilegedHelperTools/10RemoteHub/remotehub-mac-helper" "/Library/PrivilegedHelperTools/10RemoteHub/device-capture" "/Library/PrivilegedHelperTools/10RemoteHub/libusb-1.0.dylib"
chown root:wheel "/Library/LaunchDaemons/org.remotehub.mac-helper.plist"
chmod 0644 "/Library/LaunchDaemons/org.remotehub.mac-helper.plist"
launchctl bootout system "/Library/LaunchDaemons/org.remotehub.mac-helper.plist" >/dev/null 2>&1 || true
if ! launchctl bootstrap system "/Library/LaunchDaemons/org.remotehub.mac-helper.plist"; then
  echo "10RemoteHub postinstall: launchctl bootstrap failed for org.remotehub.mac-helper" >&2
  exit 1
fi
if ! launchctl print system/org.remotehub.mac-helper >/dev/null 2>&1; then
  echo "10RemoteHub postinstall: org.remotehub.mac-helper did not register with launchd" >&2
  exit 1
fi
if [ ! -x "/Library/PrivilegedHelperTools/10RemoteHub/remotehub-mac-helper" ]; then
  echo "10RemoteHub postinstall: missing executable remotehub-mac-helper" >&2
  exit 1
fi
DRIVER="/Library/Audio/Plug-Ins/HAL/RemoteHubAudio.driver"
# Same fingerprint as preinstall (signature stripped; see there).
driver_fingerprint() {
  [ -d "$1" ] || { echo absent; return; }
  t="$(mktemp)" || { echo unknown; return; }
  cp "$1/Contents/MacOS/RemoteHubAudio" "$t" 2>/dev/null && codesign --remove-signature "$t" 2>/dev/null
  { shasum -a 256 < "$t"; shasum -a 256 < "$1/Contents/Info.plist"; } 2>/dev/null
  rm -f "$t"
}
AFTER="$(driver_fingerprint "$DRIVER" 2>/dev/null || echo unknown)"
BEFORE="$(cat /private/tmp/.remotehub-audio-before 2>/dev/null || echo unknown)"
rm -f /private/tmp/.remotehub-audio-before
if [ "$AFTER" != "$BEFORE" ]; then
  killall coreaudiod >/dev/null 2>&1 || true
fi
exit 0
EOF
chmod +x "${WORK_DIR}/scripts/postinstall"

find "${WORK_DIR}/root" -name '._*' -delete
xattr -cr "${WORK_DIR}/root" 2>/dev/null || true
export COPYFILE_DISABLE=1

PKG_OUT="${OUT_DIR}/10RemoteHub-${PKG_VERSION}-macos-${PKG_ARCH}-Setup.pkg"
pkgbuild \
  --root "${WORK_DIR}/root" \
  --scripts "${WORK_DIR}/scripts" \
  --identifier "org.remotehub.desktop.setup" \
  --version "${PKG_VERSION}" \
  --install-location "/" \
  "${PKG_OUT}"

echo "Built unified installer: ${PKG_OUT}"
