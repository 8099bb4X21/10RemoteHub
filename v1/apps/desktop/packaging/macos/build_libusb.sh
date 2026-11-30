#!/usr/bin/env bash
# Build libusb for the macOS installer: one copy per CPU (arm64, x86_64), deployment target
# macOS 12.0 to match the package's minimum (Homebrew's copy targets the build machine's macOS,
# e.g. 26.0, and would not load on older systems; Intel Homebrew may not be installed at all).
#
# Usage: build_libusb.sh [OUT_ROOT]
#   OUT_ROOT defaults to <repo>/artifacts/libusb-<version>-macos12; each arch lands in
#   OUT_ROOT/<arm64|x64>/{lib,include,COPYING}, ready as LIBUSB_PREFIX for build_setup_pkg.sh.
# Nothing is installed system-wide.
set -euo pipefail
VERSION="1.0.30"
# SHA-256 of the release tarball, as pinned by Homebrew's libusb formula.
SHA256="fea36f34f9156400209595e300840767ab1a385ede1dc7ee893015aea9c6dbaf"
URL="https://github.com/libusb/libusb/releases/download/v${VERSION}/libusb-${VERSION}.tar.bz2"
MIN_MACOS="12.0"

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../../../.." && pwd)"
OUT_ROOT="${1:-${REPO_ROOT}/artifacts/libusb-${VERSION}-macos12}"
WORK="$(mktemp -d)"
trap 'rm -rf "${WORK}"' EXIT

curl -fsSL -o "${WORK}/libusb.tar.bz2" "${URL}"
echo "${SHA256}  ${WORK}/libusb.tar.bz2" | shasum -a 256 -c -

for arch in arm64 x86_64; do
  pkg_arch="${arch/x86_64/x64}"
  src="${WORK}/src-${arch}"
  mkdir -p "${src}"
  tar -xjf "${WORK}/libusb.tar.bz2" -C "${src}" --strip-components 1
  (
    cd "${src}"
    export CFLAGS="-arch ${arch} -mmacosx-version-min=${MIN_MACOS} -O2"
    export LDFLAGS="-arch ${arch} -mmacosx-version-min=${MIN_MACOS}"
    host="${arch/arm64/aarch64}-apple-darwin"
    # pipe2() only exists on newer macOS than the 12.0 target; without this libusb would call
    # it unguarded and crash on older systems. It then falls back to pipe() + fcntl().
    ac_cv_func_pipe2=no ./configure --host="${host}" --prefix="${OUT_ROOT}/${pkg_arch}" --disable-static --quiet
    make -j"$(sysctl -n hw.ncpu)" >/dev/null
    rm -rf "${OUT_ROOT:?}/${pkg_arch}"
    make install >/dev/null
    cp COPYING "${OUT_ROOT}/${pkg_arch}/COPYING"
  )
  dylib="${OUT_ROOT}/${pkg_arch}/lib/libusb-1.0.0.dylib"
  if nm -u "${dylib}" | grep -q '_pipe2$'; then
    echo "ERROR: ${dylib} still imports pipe2" >&2
    exit 1
  fi
  echo "${pkg_arch}: $(lipo -archs "${dylib}") minos=$(otool -l "${dylib}" | awk '/minos/{print $2; exit}')"
done
echo "LIBUSB_PREFIX for build_setup_pkg.sh: ${OUT_ROOT}/<arm64|x64>"
