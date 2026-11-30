//! Built-in mSBC decoder (`remotehub-codec-msbc`), LGPL-2.1-or-later.
//!
//! Pure-Rust port of the mSBC path of FFmpeg n7.1 `libavcodec/sbcdec.c`, `sbc.c` and
//! `sbcdec_data.c` (see `NOTICE.md`): 16 kHz, mono, 8 subbands, 15 blocks, loudness allocation,
//! bitpool 26. Fixed-point arithmetic follows FFmpeg so output matches `ffmpeg -f sbc` sample for
//! sample.
//!
//! One 57-byte frame (sync `0xAD 0x00 0x00`) decodes to 120 samples (7.5 ms).

#![forbid(unsafe_code)]

use thiserror::Error;

pub const MSBC_SYNCWORD: u8 = 0xAD;
pub const MSBC_FRAME_LEN: usize = 57;
pub const MSBC_SAMPLES: usize = 120;

const BLOCKS: usize = 15;
const SUBBANDS: usize = 8;
const BITPOOL: i32 = 26;
const FIXED_EXTRA_BITS: u32 = 2;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MsbcError {
    #[error("mSBC frame too short ({0} bytes)")]
    TooShort(usize),
    #[error("not an mSBC frame (bad sync)")]
    BadSync,
    #[error("mSBC frame CRC mismatch")]
    BadCrc,
}

/// A2DP Appendix B loudness offsets, 8 subbands, 16 kHz row.
const OFFSET8_16K: [i32; 8] = [-2, 0, 0, 0, 0, 0, 0, 1];

const fn ss8(v: u32) -> i32 {
    (v as i32) >> 14
}
const fn sn8(v: u32) -> i32 {
    (v as i32) >> (11 + 1 + FIXED_EXTRA_BITS)
}

const PROTO_8_80M0: [i32; 40] = [
    ss8(0x00000000), ss8(0xfe8d1970), ss8(0xee979f00), ss8(0x11686100),
    ss8(0x0172e690), ss8(0xfff5bd1a), ss8(0xfdf1c8d4), ss8(0xeac182c0),
    ss8(0x0d9daee0), ss8(0x00e530da), ss8(0xffe9811d), ss8(0xfd52986c),
    ss8(0xe7054ca0), ss8(0x0a00d410), ss8(0x006c1de4), ss8(0xffdba705),
    ss8(0xfcbc98e8), ss8(0xe3889d20), ss8(0x06af2308), ss8(0x000bb7db),
    ss8(0xffca00ed), ss8(0xfc3fbb68), ss8(0xe071bc00), ss8(0x03bf7948),
    ss8(0xffc4e05c), ss8(0xffb54b3b), ss8(0xfbedadc0), ss8(0xdde26200),
    ss8(0x0142291c), ss8(0xff960e94), ss8(0xff9f3e17), ss8(0xfbd8f358),
    ss8(0xdbf79400), ss8(0xff405e01), ss8(0xff7d4914), ss8(0xff8b1a31),
    ss8(0xfc1417b8), ss8(0xdac7bb40), ss8(0xfdbb828c), ss8(0xff762170),
];

const PROTO_8_80M1: [i32; 40] = [
    ss8(0xff7c272c), ss8(0xfcb02620), ss8(0xda612700), ss8(0xfcb02620),
    ss8(0xff7c272c), ss8(0xff762170), ss8(0xfdbb828c), ss8(0xdac7bb40),
    ss8(0xfc1417b8), ss8(0xff8b1a31), ss8(0xff7d4914), ss8(0xff405e01),
    ss8(0xdbf79400), ss8(0xfbd8f358), ss8(0xff9f3e17), ss8(0xff960e94),
    ss8(0x0142291c), ss8(0xdde26200), ss8(0xfbedadc0), ss8(0xffb54b3b),
    ss8(0xffc4e05c), ss8(0x03bf7948), ss8(0xe071bc00), ss8(0xfc3fbb68),
    ss8(0xffca00ed), ss8(0x000bb7db), ss8(0x06af2308), ss8(0xe3889d20),
    ss8(0xfcbc98e8), ss8(0xffdba705), ss8(0x006c1de4), ss8(0x0a00d410),
    ss8(0xe7054ca0), ss8(0xfd52986c), ss8(0xffe9811d), ss8(0x00e530da),
    ss8(0x0d9daee0), ss8(0xeac182c0), ss8(0xfdf1c8d4), ss8(0xfff5bd1a),
];

const SYNMATRIX8: [[i32; 8]; 16] = [
    [sn8(0x05a82798), sn8(0xfa57d868), sn8(0xfa57d868), sn8(0x05a82798),
     sn8(0x05a82798), sn8(0xfa57d868), sn8(0xfa57d868), sn8(0x05a82798)],
    [sn8(0x0471ced0), sn8(0xf8275a10), sn8(0x018f8b84), sn8(0x06a6d988),
     sn8(0xf9592678), sn8(0xfe70747c), sn8(0x07d8a5f0), sn8(0xfb8e3130)],
    [sn8(0x030fbc54), sn8(0xf89be510), sn8(0x07641af0), sn8(0xfcf043ac),
     sn8(0xfcf043ac), sn8(0x07641af0), sn8(0xf89be510), sn8(0x030fbc54)],
    [sn8(0x018f8b84), sn8(0xfb8e3130), sn8(0x06a6d988), sn8(0xf8275a10),
     sn8(0x07d8a5f0), sn8(0xf9592678), sn8(0x0471ced0), sn8(0xfe70747c)],
    [sn8(0x00000000), sn8(0x00000000), sn8(0x00000000), sn8(0x00000000),
     sn8(0x00000000), sn8(0x00000000), sn8(0x00000000), sn8(0x00000000)],
    [sn8(0xfe70747c), sn8(0x0471ced0), sn8(0xf9592678), sn8(0x07d8a5f0),
     sn8(0xf8275a10), sn8(0x06a6d988), sn8(0xfb8e3130), sn8(0x018f8b84)],
    [sn8(0xfcf043ac), sn8(0x07641af0), sn8(0xf89be510), sn8(0x030fbc54),
     sn8(0x030fbc54), sn8(0xf89be510), sn8(0x07641af0), sn8(0xfcf043ac)],
    [sn8(0xfb8e3130), sn8(0x07d8a5f0), sn8(0xfe70747c), sn8(0xf9592678),
     sn8(0x06a6d988), sn8(0x018f8b84), sn8(0xf8275a10), sn8(0x0471ced0)],
    [sn8(0xfa57d868), sn8(0x05a82798), sn8(0x05a82798), sn8(0xfa57d868),
     sn8(0xfa57d868), sn8(0x05a82798), sn8(0x05a82798), sn8(0xfa57d868)],
    [sn8(0xf9592678), sn8(0x018f8b84), sn8(0x07d8a5f0), sn8(0x0471ced0),
     sn8(0xfb8e3130), sn8(0xf8275a10), sn8(0xfe70747c), sn8(0x06a6d988)],
    [sn8(0xf89be510), sn8(0xfcf043ac), sn8(0x030fbc54), sn8(0x07641af0),
     sn8(0x07641af0), sn8(0x030fbc54), sn8(0xfcf043ac), sn8(0xf89be510)],
    [sn8(0xf8275a10), sn8(0xf9592678), sn8(0xfb8e3130), sn8(0xfe70747c),
     sn8(0x018f8b84), sn8(0x0471ced0), sn8(0x06a6d988), sn8(0x07d8a5f0)],
    [sn8(0xf8000000), sn8(0xf8000000), sn8(0xf8000000), sn8(0xf8000000),
     sn8(0xf8000000), sn8(0xf8000000), sn8(0xf8000000), sn8(0xf8000000)],
    [sn8(0xf8275a10), sn8(0xf9592678), sn8(0xfb8e3130), sn8(0xfe70747c),
     sn8(0x018f8b84), sn8(0x0471ced0), sn8(0x06a6d988), sn8(0x07d8a5f0)],
    [sn8(0xf89be510), sn8(0xfcf043ac), sn8(0x030fbc54), sn8(0x07641af0),
     sn8(0x07641af0), sn8(0x030fbc54), sn8(0xfcf043ac), sn8(0xf89be510)],
    [sn8(0xf9592678), sn8(0x018f8b84), sn8(0x07d8a5f0), sn8(0x0471ced0),
     sn8(0xfb8e3130), sn8(0xf8275a10), sn8(0xfe70747c), sn8(0x06a6d988)],
];

/// SBC CRC-8 (polynomial `0x1D`, init `0x0F`) over the first `bits` bits of `data`.
fn crc8(data: &[u8], bits: usize) -> u8 {
    let mut crc: u8 = 0x0F;
    for i in 0..bits {
        let bit = (data[i >> 3] >> (7 - (i & 7))) & 1;
        let mask = bit ^ (crc >> 7);
        crc = (crc << 1) ^ if mask != 0 { 0x1D } else { 0 };
    }
    crc
}

/// A2DP loudness bit allocation for one mono 8-subband channel (FFmpeg `ff_sbc_calculate_bits`).
fn calculate_bits(scale_factor: &[u8; SUBBANDS]) -> [i32; SUBBANDS] {
    let mut bitneed = [0i32; SUBBANDS];
    let mut max_bitneed = 0;
    for sb in 0..SUBBANDS {
        bitneed[sb] = if scale_factor[sb] == 0 {
            -5
        } else {
            let loudness = i32::from(scale_factor[sb]) - OFFSET8_16K[sb];
            if loudness > 0 { loudness / 2 } else { loudness }
        };
        max_bitneed = max_bitneed.max(bitneed[sb]);
    }

    let mut bitcount = 0;
    let mut slicecount = 0;
    let mut bitslice = max_bitneed + 1;
    loop {
        bitslice -= 1;
        bitcount += slicecount;
        slicecount = 0;
        for &need in &bitneed {
            if need > bitslice + 1 && need < bitslice + 16 {
                slicecount += 1;
            } else if need == bitslice + 1 {
                slicecount += 2;
            }
        }
        if bitcount + slicecount >= BITPOOL {
            break;
        }
    }
    if bitcount + slicecount == BITPOOL {
        bitcount += slicecount;
        bitslice -= 1;
    }

    let mut bits = [0i32; SUBBANDS];
    for sb in 0..SUBBANDS {
        bits[sb] = if bitneed[sb] < bitslice + 2 {
            0
        } else {
            (bitneed[sb] - bitslice).min(16)
        };
    }
    let mut sb = 0;
    while bitcount < BITPOOL && sb < SUBBANDS {
        if bits[sb] >= 2 && bits[sb] < 16 {
            bits[sb] += 1;
            bitcount += 1;
        } else if bitneed[sb] == bitslice + 1 && BITPOOL > bitcount + 1 {
            bits[sb] = 2;
            bitcount += 2;
        }
        sb += 1;
    }
    let mut sb = 0;
    while bitcount < BITPOOL && sb < SUBBANDS {
        if bits[sb] < 16 {
            bits[sb] += 1;
            bitcount += 1;
        }
        sb += 1;
    }
    bits
}

/// Unpack one mSBC frame into fixed-point subband samples (FFmpeg `sbc_unpack_frame`, mSBC path).
fn unpack(data: &[u8]) -> Result<[[i32; SUBBANDS]; BLOCKS], MsbcError> {
    if data.len() < 4 {
        return Err(MsbcError::TooShort(data.len()));
    }
    if data[0] != MSBC_SYNCWORD || data[1] != 0 || data[2] != 0 {
        return Err(MsbcError::BadSync);
    }
    let len_bits = data.len() * 8;
    let mut consumed = 32usize;
    if len_bits < consumed + 4 * SUBBANDS {
        return Err(MsbcError::TooShort(data.len()));
    }
    let mut crc_header = [0u8; 11];
    crc_header[0] = data[1];
    crc_header[1] = data[2];
    let mut crc_pos = 16usize;
    let mut scale_factor = [0u8; SUBBANDS];
    for sf in &mut scale_factor {
        *sf = (data[consumed >> 3] >> (4 - (consumed & 7))) & 0x0F;
        crc_header[crc_pos >> 3] |= *sf << (4 - (crc_pos & 7));
        consumed += 4;
        crc_pos += 4;
    }
    if data[3] != crc8(&crc_header, crc_pos) {
        return Err(MsbcError::BadCrc);
    }

    let bits = calculate_bits(&scale_factor);
    let mut out = [[0i32; SUBBANDS]; BLOCKS];
    for block in &mut out {
        for sb in 0..SUBBANDS {
            let nbits = bits[sb];
            if nbits == 0 {
                block[sb] = 0;
                continue;
            }
            let levels = (1u32 << nbits) - 1;
            let shift = u32::from(scale_factor[sb]) + 1 + FIXED_EXTRA_BITS;
            let mut sample: u32 = 0;
            for bit in 0..nbits {
                if consumed >= len_bits {
                    return Err(MsbcError::TooShort(data.len()));
                }
                if (data[consumed >> 3] >> (7 - (consumed & 7))) & 1 != 0 {
                    sample |= 1 << (nbits - bit - 1);
                }
                consumed += 1;
            }
            let scaled = ((((u64::from(sample) << 1) | 1) << shift) / u64::from(levels)) as i32;
            block[sb] = scaled.wrapping_sub(1i32 << shift);
        }
    }
    Ok(out)
}

/// Stateful mSBC decoder; keeps the synthesis filter history between frames of one utterance.
pub struct Decoder {
    v: [i32; 170],
    offset: [usize; 16],
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub fn new() -> Self {
        let mut d = Self {
            v: [0; 170],
            offset: [0; 16],
        };
        d.reset();
        d
    }

    /// Clear the synthesis history; call at the start of every recording session.
    pub fn reset(&mut self) {
        self.v = [0; 170];
        for (i, o) in self.offset.iter_mut().enumerate() {
            *o = 10 * i + 10;
        }
    }

    /// Decode one 57-byte frame (trailing bytes ignored) to 120 signed 16-bit samples.
    pub fn decode_samples(&mut self, frame: &[u8]) -> Result<[i16; MSBC_SAMPLES], MsbcError> {
        let sb_samples = unpack(frame)?;
        let mut pcm = [0i16; MSBC_SAMPLES];
        for (blk, sb) in sb_samples.iter().enumerate() {
            self.synthesize(sb, &mut pcm[blk * SUBBANDS..(blk + 1) * SUBBANDS]);
        }
        Ok(pcm)
    }

    /// Decode one frame to 240 bytes of little-endian PCM16 (16 kHz mono).
    pub fn decode(&mut self, frame: &[u8]) -> Result<[u8; MSBC_SAMPLES * 2], MsbcError> {
        let samples = self.decode_samples(frame)?;
        let mut out = [0u8; MSBC_SAMPLES * 2];
        for (chunk, s) in out.chunks_exact_mut(2).zip(samples) {
            chunk.copy_from_slice(&s.to_le_bytes());
        }
        Ok(out)
    }

    /// FFmpeg `sbc_synthesize_eight` for one block (wrapping arithmetic like the C unsigned casts).
    fn synthesize(&mut self, sb: &[i32; SUBBANDS], out: &mut [i16]) {
        for (offset, row) in self.offset.iter_mut().zip(SYNMATRIX8.iter()) {
            if *offset == 0 {
                *offset = 159;
                self.v.copy_within(0..9, 160);
            } else {
                *offset -= 1;
            }
            let mut acc: i32 = 0;
            for (&m, &s) in row.iter().zip(sb.iter()) {
                acc = acc.wrapping_add(m.wrapping_mul(s));
            }
            self.v[*offset] = acc >> 15;
        }
        for (i, sample) in out.iter_mut().enumerate().take(8) {
            let k = (i + 8) & 0xF;
            let idx = i * 5;
            let (oi, ok) = (self.offset[i], self.offset[k]);
            let mut acc: i32 = 0;
            for n in 0..5 {
                acc = acc
                    .wrapping_add(self.v[oi + 2 * n].wrapping_mul(PROTO_8_80M0[idx + n]))
                    .wrapping_add(self.v[ok + 2 * n + 1].wrapping_mul(PROTO_8_80M1[idx + n]));
            }
            *sample = (acc >> 15).clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
        }
    }
}
