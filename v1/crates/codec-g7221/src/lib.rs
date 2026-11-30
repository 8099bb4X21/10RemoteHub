// SPDX-License-Identifier: LGPL-2.1-or-later
// G.722.1 decoder adapted from FFmpeg n8.0 libavcodec/siren.c.
// Copyright (c) 2012 Youness Alaoui; 2018 Paul B Mahol; 2019 Lynne.
// Rust port and receiver compatibility changes: 10RemoteHub contributors.
// See COPYING.LGPLv2.1 and NOTICE.md. No vendor library or reference core used.

//! Stateful 16 kbit/s, 16 kHz G.722.1 receiver decoder using analytical DCT-IV synthesis.
//!
//! Only accepts a complete 40-byte payload and outputs 640 bytes (320 signed 16-bit LE samples).

mod tables;

use std::f64::consts::PI;
use std::sync::LazyLock;
use thiserror::Error;

use tables::{
    DECODER_TREES, DIFFERENTIAL_DECODER_TREE, EXPECTED_BITS_TABLE, INDEX_TABLE, MLT_QUANT,
    NUMBER_OF_VECTORS, VECTOR_DIMENSION,
};

struct SynthesisTables {
    transform: Box<[[f64; 320]]>,
    window: [f64; 320],
}

static SYNTHESIS: LazyLock<SynthesisTables> = LazyLock::new(|| {
    let scale = (512.0_f64 * 2.0 / 320.0).sqrt();
    let mut transform = vec![[0.0_f64; 320]; 320].into_boxed_slice();
    let mut window = [0.0_f64; 320];
    for i in 0..320 {
        let ki = i as f64 + 0.5;
        window[i] = (ki * PI / 640.0).sin();
        for j in 0..320 {
            let kj = j as f64 + 0.5;
            transform[i][j] = (PI / 320.0 * ki * kj).cos() * scale;
        }
    }
    SynthesisTables { transform, window }
});

#[derive(Debug, Error, PartialEq, Eq)]
pub enum G7221Error {
    #[error("expected exactly 40 payload bytes, got {0}")]
    InvalidPayloadLength(usize),
    #[error("invalid G.722.1 frame: {0}")]
    InvalidFrame(&'static str),
}

enum BitError {
    Exhausted,
}

struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
    total: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            total: data.len() * 8,
        }
    }

    fn left(&self) -> usize {
        self.total - self.pos
    }

    fn read(&mut self, width: usize) -> Result<u32, BitError> {
        if self.left() < width {
            return Err(BitError::Exhausted);
        }
        let mut out = 0u32;
        for _ in 0..width {
            let byte = self.data[self.pos >> 3];
            let bit = (byte >> (7 - (self.pos & 7))) & 1;
            out = (out << 1) | u32::from(bit);
            self.pos += 1;
        }
        Ok(out)
    }

    fn all_remaining_ones(&mut self) -> bool {
        while self.pos < self.total {
            let byte = self.data[self.pos >> 3];
            let bit = (byte >> (7 - (self.pos & 7))) & 1;
            self.pos += 1;
            if bit == 0 {
                return false;
            }
        }
        true
    }
}

fn categorize(powers: &[i32; 14], available: i32) -> Result<([usize; 14], [usize; 15]), G7221Error> {
    let mut offset: i32 = -32;
    let mut delta: i32 = 32;
    while delta != 0 {
        let estimate: i32 = powers
            .iter()
            .map(|&p| EXPECTED_BITS_TABLE[((delta + offset - p) >> 1).clamp(0, 7) as usize])
            .sum();
        if estimate >= available - 32 {
            offset += delta;
        }
        delta /= 2;
    }

    let mut high = [0usize; 14];
    for i in 0..14 {
        high[i] = ((offset - powers[i]) >> 1).clamp(0, 7) as usize;
    }
    let mut low = high;
    let mut minimum: i32 = high.iter().map(|&c| EXPECTED_BITS_TABLE[c]).sum();
    let mut maximum = minimum;
    let mut before = Vec::with_capacity(15);
    let mut after = Vec::with_capacity(15);

    for _ in 0..15 {
        if minimum + maximum > available * 2 {
            // Python: choices = [r for r in reversed(range(14)) if low[r] < 7]
            // max(choices, key=...) picks the first item with maximum score (highest r on tie).
            let mut best: Option<(usize, i32)> = None;
            for r in (0..14).rev() {
                if low[r] < 7 {
                    let score = offset - powers[r] - 2 * low[r] as i32;
                    if best.is_none_or(|(_, s)| score > s) {
                        best = Some((r, score));
                    }
                }
            }
            let (r, _) = best.ok_or(G7221Error::InvalidFrame("invalid low-rate categories"))?;
            after.push(r);
            minimum += EXPECTED_BITS_TABLE[low[r] + 1] - EXPECTED_BITS_TABLE[low[r]];
            low[r] += 1;
        } else {
            // Python: choices = [r for r in range(14) if high[r] > 0]
            // min(choices, key=...) picks the first item with minimum score (lowest r on tie).
            let mut best: Option<(usize, i32)> = None;
            for r in 0..14 {
                if high[r] > 0 {
                    let score = offset - powers[r] - 2 * high[r] as i32;
                    if best.is_none_or(|(_, s)| score < s) {
                        best = Some((r, score));
                    }
                }
            }
            let (r, _) = best.ok_or(G7221Error::InvalidFrame("invalid high-rate categories"))?;
            before.push(r);
            maximum += EXPECTED_BITS_TABLE[high[r] - 1] - EXPECTED_BITS_TABLE[high[r]];
            high[r] -= 1;
        }
    }

    let mut balance = [0usize; 15];
    let mut idx = 0;
    for &r in before.iter().rev() {
        balance[idx] = r;
        idx += 1;
    }
    for &r in &after {
        balance[idx] = r;
        idx += 1;
    }
    Ok((high, balance))
}

/// Stateful 16 kbit/s, 16 kHz G.722.1 decoder.
pub struct Decoder {
    seeds: [u16; 4],
    previous: [f64; 160],
    backup: [f64; 320],
    pub frames: u64,
    pub concealed: u64,
    pub last_powers: [i32; 14],
    pub last_categories: [usize; 14],
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub fn new() -> Self {
        Self {
            seeds: [1, 1, 1, 1],
            previous: [0.0; 160],
            backup: [0.0; 320],
            frames: 0,
            concealed: 0,
            last_powers: [0; 14],
            last_categories: [0; 14],
        }
    }

    pub fn reset(&mut self) {
        self.seeds = [1, 1, 1, 1];
        self.previous.fill(0.0);
        self.backup.fill(0.0);
        self.frames = 0;
        self.concealed = 0;
        self.last_powers = [0; 14];
        self.last_categories = [0; 14];
    }

    fn random_word(&mut self) -> u16 {
        let mut value = self.seeds[0].wrapping_add(self.seeds[3]);
        if value & 0x8000 != 0 {
            value = value.wrapping_add(1);
        }
        self.seeds = [value, self.seeds[0], self.seeds[1], self.seeds[2]];
        value
    }

    fn coefficients(&mut self, data: &[u8; 40]) -> Result<[f64; 320], G7221Error> {
        let mut bits = Bits::new(data);
        let mut powers = [0i32; 14];
        powers[0] = bits
            .read(5)
            .map_err(|_| G7221Error::InvalidFrame("truncated envelope"))? as i32
            - 7;

        for region in 1..14 {
            let tree = &DIFFERENTIAL_DECODER_TREE[region - 1];
            let mut index: i32 = 0;
            loop {
                if bits.left() < 4 + 14 - region {
                    return Err(G7221Error::InvalidFrame("truncated envelope"));
                }
                if index < 0 || index as usize >= tree.len() {
                    return Err(G7221Error::InvalidFrame("invalid envelope node"));
                }
                let bit = bits
                    .read(1)
                    .map_err(|_| G7221Error::InvalidFrame("truncated envelope"))?
                    as usize;
                index = i32::from(tree[index as usize][bit]);
                if index <= 0 {
                    break;
                }
            }
            powers[region] = powers[region - 1] - index - 12;
        }

        let control = bits
            .read(4)
            .map_err(|_| G7221Error::InvalidFrame("truncated control"))? as usize;
        let (mut categories, balance) = categorize(&powers, bits.left() as i32)?;
        for &region in &balance[..control.min(15)] {
            categories[region] += 1;
        }
        self.last_powers = powers;
        self.last_categories = categories;

        let max_bins: [usize; 7] = [13, 9, 6, 4, 3, 2, 1];
        #[allow(clippy::approx_constant)]
        let noise_scales: [f64; 3] = [0.17678, 0.25, 0.70711];
        let mut coefs = [0.0_f64; 320];
        let mut exhausted = false;

        for region in 0..14 {
            let mut category = categories[region];
            let base = region * 20;
            let clamped_power = powers[region].clamp(-24, 39) as f64;
            let stddev = 2.0_f64.powf(clamped_power / 2.0);

            if category < 7 && !exhausted {
                let tree = DECODER_TREES[category];
                let dim = VECTOR_DIMENSION[category];
                let shift = INDEX_TABLE[category];
                let mask = (1usize << shift) - 1;

                'vectors: for vector in 0..NUMBER_OF_VECTORS[category] {
                    let mut index: usize = 0;
                    while index & 1 == 0 {
                        let bit = match bits.read(1) {
                            Ok(b) => b as usize,
                            Err(BitError::Exhausted) => {
                                exhausted = true;
                                break 'vectors;
                            }
                        };
                        let node = index + bit;
                        if node >= tree.len() {
                            return Err(G7221Error::InvalidFrame("invalid vector node"));
                        }
                        index = usize::from(tree[node]);
                    }
                    index >>= 1;
                    let mut bins = [0usize; 5];
                    let mut nonzero = 0usize;
                    for (j, slot) in bins.iter_mut().enumerate().take(dim) {
                        let b = (index >> (shift * j)) & mask;
                        *slot = b;
                        if b != 0 {
                            nonzero += 1;
                        }
                    }
                    if nonzero > bits.left() {
                        exhausted = true;
                        break 'vectors;
                    }
                    for j in 0..dim {
                        let bin_index = bins[j];
                        if bin_index > max_bins[category] {
                            return Err(G7221Error::InvalidFrame("invalid quantizer bin"));
                        }
                        let mut value = MLT_QUANT[category][bin_index] * stddev;
                        if value != 0.0 {
                            let sign_bit = match bits.read(1) {
                                Ok(b) => b,
                                Err(BitError::Exhausted) => {
                                    exhausted = true;
                                    break 'vectors;
                                }
                            };
                            if sign_bit == 0 {
                                value = -value;
                            }
                        }
                        coefs[base + vector * dim + j] = value;
                    }
                }
            }

            if exhausted {
                category = 7;
            }
            if category >= 5 {
                let noise = stddev * noise_scales[category - 5];
                for group in 0..2 {
                    let mut word = self.random_word();
                    for j in 0..10 {
                        let position = base + group * 10 + j;
                        if category == 7 || coefs[position] == 0.0 {
                            coefs[position] = if word & 1 != 0 { noise } else { -noise };
                            word >>= 1;
                        }
                    }
                }
            }
        }

        let mut error = exhausted && control != 15;
        if !exhausted && bits.left() > 0 {
            error |= !bits.all_remaining_ones();
        }
        error |= powers.iter().any(|&p| !(-15..=24).contains(&p));

        if error {
            coefs = self.backup;
            self.backup.fill(0.0);
            self.concealed += 1;
        } else {
            self.backup = coefs;
        }
        Ok(coefs)
    }

    /// Decode one 40-byte receiver payload into 320 signed 16-bit PCM samples.
    pub fn decode_samples(&mut self, payload: &[u8]) -> Result<[i16; 320], G7221Error> {
        if payload.len() != 40 {
            return Err(G7221Error::InvalidPayloadLength(payload.len()));
        }
        let mut words = [0u16; 20];
        for (i, chunk) in payload.chunks_exact(2).enumerate() {
            words[i] = u16::from_le_bytes([chunk[0], chunk[1]]);
        }
        for (a, b, c) in [(4, 16, 9), (8, 3, 11), (2, 6, 18), (7, 13, 17)] {
            let (wa, wb, wc) = (words[a], words[b], words[c]);
            words[a] = wc;
            words[b] = wa;
            words[c] = wb;
        }
        let mut data = [0u8; 40];
        for (i, &w) in words.iter().enumerate() {
            let be = (w ^ 0x0416).to_be_bytes();
            data[i * 2] = be[0];
            data[i * 2 + 1] = be[1];
        }

        let coefs = self.coefficients(&data)?;
        let synth = &*SYNTHESIS;
        let mut current = [0.0_f64; 320];
        for (cur, row) in current.iter_mut().zip(synth.transform.iter()) {
            let mut acc = 0.0_f64;
            for (w, c) in row.iter().zip(coefs.iter()) {
                acc += w * c;
            }
            *cur = acc;
        }

        let mut samples = [0i16; 320];
        for i in 0..160 {
            let v0 = synth.window[i] * current[159 - i]
                + synth.window[319 - i] * self.previous[i];
            let s0 = v0.round_ties_even().clamp(-32768.0, 32767.0) as i16;
            samples[i] = s0 & !3;

            let v1 = synth.window[160 + i] * current[i]
                - synth.window[159 - i] * self.previous[159 - i];
            let s1 = v1.round_ties_even().clamp(-32768.0, 32767.0) as i16;
            samples[160 + i] = s1 & !3;
        }
        self.previous.copy_from_slice(&current[160..]);
        self.frames += 1;
        Ok(samples)
    }

    /// Decode one 40-byte receiver payload into 640 little-endian PCM bytes (`<320h`).
    pub fn decode(&mut self, payload: &[u8]) -> Result<[u8; 640], G7221Error> {
        let samples = self.decode_samples(payload)?;
        let mut out = [0u8; 640];
        for (i, &s) in samples.iter().enumerate() {
            let le = s.to_le_bytes();
            out[i * 2] = le[0];
            out[i * 2 + 1] = le[1];
        }
        Ok(out)
    }
}
