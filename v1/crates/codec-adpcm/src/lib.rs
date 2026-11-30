//! Pure-Rust Intel/DVI IMA-ADPCM decoder and 8 kHz -> 16 kHz linear upsampler.
//!
//! Bit-exact port of `ble_voice_atv.py` for BLE ATV Voice (AB5E0001) remotes.

const INDEX_TABLE: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

const STEP_TABLE: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408,
    449, 494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066,
    2272, 2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630,
    9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794,
    32767,
];

/// Stateful IMA-ADPCM decoder state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ImaAdpcmState {
    pub predictor: i16,
    pub step_index: u8,
}

/// Decode an IMA-ADPCM payload into signed 16-bit PCM samples.
pub fn decode_frame(
    payload: &[u8],
    initial: ImaAdpcmState,
    high_nibble_first: bool,
) -> (Vec<i16>, ImaAdpcmState) {
    let mut pred = i32::from(initial.predictor);
    let mut idx = i32::from(initial.step_index.min(88));
    let mut samples = Vec::with_capacity(payload.len() * 2);

    for &byte in payload {
        let nibbles = if high_nibble_first {
            [(byte >> 4) & 0x0F, byte & 0x0F]
        } else {
            [byte & 0x0F, (byte >> 4) & 0x0F]
        };
        for code in nibbles {
            let step = STEP_TABLE[idx as usize];
            let mut diff = step >> 3;
            if code & 1 != 0 {
                diff += step >> 2;
            }
            if code & 2 != 0 {
                diff += step >> 1;
            }
            if code & 4 != 0 {
                diff += step;
            }
            if code & 8 != 0 {
                pred -= diff;
            } else {
                pred += diff;
            }
            pred = pred.clamp(-32768, 32767);
            idx = (idx + INDEX_TABLE[code as usize]).clamp(0, 88);
            samples.push(pred as i16);
        }
    }

    (
        samples,
        ImaAdpcmState {
            predictor: pred as i16,
            step_index: idx as u8,
        },
    )
}

/// 2x linear interpolation from 8 kHz to 16 kHz (matching Python `(prev + cur) >> 1`).
pub fn upsample_8k_to_16k(samples: &[i16], prev_sample: Option<i16>) -> Vec<i16> {
    if samples.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(samples.len() * 2);
    let mut prev = i32::from(prev_sample.unwrap_or(samples[0]));
    for &cur_i16 in samples {
        let cur = i32::from(cur_i16);
        out.push(((prev + cur) >> 1) as i16);
        out.push(cur_i16);
        prev = cur;
    }
    out
}

/// Convert PCM samples to little-endian bytes (`<h`).
pub fn pcm_to_le_bytes(samples: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(samples.len() * 2);
    for &s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_and_upsample_smoke() {
        let payload = [0x12u8, 0x34, 0x89, 0xFE, 0x00, 0x77, 0xA5, 0x5A];
        let (samples, state) = decode_frame(
            &payload,
            ImaAdpcmState {
                predictor: 120,
                step_index: 10,
            },
            true,
        );
        assert_eq!(samples.len(), 16);
        assert_eq!(samples[samples.len() - 1], state.predictor);
        let up = upsample_8k_to_16k(&samples, Some(100));
        assert_eq!(up.len(), 32);
    }
}
