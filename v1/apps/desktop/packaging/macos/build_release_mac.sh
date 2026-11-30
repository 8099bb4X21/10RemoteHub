#!/bin/zsh -l
# Compile the 10RemoteHub macOS release for Apple silicon and Intel (no signing or packaging;
# build_setup_pkg.sh packages each architecture afterwards).
#
# Usage: v1/apps/desktop/packaging/macos/build_release_mac.sh [targets...]
#   default targets: aarch64-apple-darwin x86_64-apple-darwin
#
# Local paths are remapped out of the binaries (home directory -> /home, repository -> /src) so a
# published build carries no user name or folder layout of the build machine.
set -euo pipefail
V1_DIR="$(cd "$(dirname "$0")/../../../.." && pwd)"
TARGETS=("$@")
(( ${#TARGETS} )) || TARGETS=(aarch64-apple-darwin x86_64-apple-darwin)

unset RUSTFLAGS
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=${HOME}=/home"$'\x1f'"--remap-path-prefix=${V1_DIR}=/src"

cd "${V1_DIR}"
for T in "${TARGETS[@]}"; do
  echo "==> ${T}"
  # Two commands: a --bin filter would also apply to remotehub-cli and skip its binary.
  cargo build --release --target "${T}" -p remotehub-hal-macos --bin remotehub-mac-helper
  cargo build --release --target "${T}" -p remotehub-cli
  (cd apps/desktop && pnpm tauri build --target "${T}" --bundles app)
  for b in "apps/desktop/src-tauri/target/${T}/release/10RemoteHub" "target/${T}/release/remotehub-mac-helper" \
           "target/${T}/release/10remotehub-cli"; do
    if strings -a "${b}" | grep -qE "${HOME}|${V1_DIR}"; then
      echo "ERROR: ${b} still contains a local path" >&2
      exit 1
    fi
  done
  ls -d "apps/desktop/src-tauri/target/${T}/release/bundle/macos/10RemoteHub.app"
done
echo BUILD_DONE
