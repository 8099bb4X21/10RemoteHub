# Built-in G.722.1 Receiver Audio Decoder (`remotehub-codec-g7221`)

This component is licensed under **LGPL-2.1-or-later**; see `COPYING.LGPLv2.1`.
It is a pure-Rust port adapted from open-source FFmpeg decoding algorithms and tables.

`crates/codec-g7221/src/tables.rs` contains numerically unchanged decoding tables extracted from
[FFmpeg n8.0 libavcodec/siren.c](https://github.com/FFmpeg/FFmpeg/blob/n8.0/libavcodec/siren.c).
`crates/codec-g7221/src/lib.rs` ports FFmpeg's envelope, category allocation, vector decoding,
and analytical orthonormal DCT-IV synthesis algorithms to pure Rust (`no_std`-compatible core
math with zero external C codec or Python/NumPy runtime dependencies) and adds compatibility
with the 16 kbit/s / 16 kHz receiver G.722.1 profile.

Original copyright holders:

- Copyright (c) 2012 Youness Alaoui
- Copyright (c) 2018 Paul B Mahol
- Copyright (c) 2019 Lynne

Rust port and receiver compatibility modifications: 10RemoteHub contributors.
The code is provided without warranty, under the terms of the included license.

## Changes from FFmpeg

- Bounded 320-bit reader and fixed 16 kbit/s / 16 kHz profile (40-byte frame -> 320 samples / 640 bytes PCM LE16).
- Receiver word permutation/XOR reversal.
- Fixed-profile noise magnitudes, deterministic 16-bit generator, and consecutive ten-coefficient noise groups.
- Rate-control-15 bit-budget exhaustion uses noise fill; other exhausted frames or invalid padding/range use previous coefficients once, then silence.
- Analytical orthonormal DCT-IV and overlap/add with `sqrt(512)` normalization implemented in pure Rust.
- Saturating little-endian PCM output with explicit state reset for every recording session.

## Modification and rebuilding

The complete corresponding source of this modified component consists of
`crates/codec-g7221/Cargo.toml`, `crates/codec-g7221/src/lib.rs`, `crates/codec-g7221/src/tables.rs`,
this notice (`NOTICE.md`), and `COPYING.LGPLv2.1`.

To rebuild with modifications, edit `v1/crates/codec-g7221/` and run:
`cargo test -p remotehub-codec-g7221` and `pnpm tauri build` from `v1/apps/desktop/`.
