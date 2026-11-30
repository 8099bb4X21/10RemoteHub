# Built-in mSBC Audio Decoder (`remotehub-codec-msbc`)

This component is licensed under **LGPL-2.1-or-later**; see `COPYING.LGPLv2.1`.
It is a pure-Rust port of the mSBC decoding path of FFmpeg n7.1
[libavcodec/sbcdec.c](https://github.com/FFmpeg/FFmpeg/blob/n7.1/libavcodec/sbcdec.c),
[sbc.c](https://github.com/FFmpeg/FFmpeg/blob/n7.1/libavcodec/sbc.c) and
[sbcdec_data.c](https://github.com/FFmpeg/FFmpeg/blob/n7.1/libavcodec/sbcdec_data.c).
`src/lib.rs` contains the numerically unchanged 8-subband prototype filter and synthesis matrix
tables and ports frame unpacking, loudness bit allocation, CRC-8 and fixed-point synthesis.

Original copyright holders:

- Copyright (C) 2017 Aurelien Jacobs
- Copyright (C) 2012-2014 Intel Corporation
- Copyright (C) 2008-2010 Nokia Corporation
- Copyright (C) 2004-2010 Marcel Holtmann
- Copyright (C) 2004-2005 Henryk Ploetz
- Copyright (C) 2005-2008 Brad Midgley

Rust port: 10RemoteHub contributors.
The code is provided without warranty, under the terms of the included license.

## Changes from FFmpeg

- mSBC only (16 kHz, mono, 8 subbands, 15 blocks, loudness, bitpool 26); SBC / 4-subband / stereo paths removed.
- Bitwise CRC-8 (polynomial `0x1D`, init `0x0F`) instead of the libavutil table.
- Safe Rust with wrapping arithmetic reproducing the C unsigned-multiply casts; output is bit-exact with `ffmpeg -f sbc`.

`tests/fixtures/sweep.msbc` is a synthetic sweep encoded with `ffmpeg -c:a sbc -msbc 1`;
`sweep.ffmpeg.s16le` is its FFmpeg decode used as the bit-exact reference.
