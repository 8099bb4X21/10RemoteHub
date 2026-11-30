use remotehub_codec_msbc::{Decoder, MSBC_FRAME_LEN, MSBC_SAMPLES, MsbcError};

/// Fixture: 0.6 s sweep + noise, `ffmpeg -c:a sbc -msbc 1`, reference decoded by `ffmpeg -f sbc`.
#[test]
fn decodes_bit_exact_with_ffmpeg_reference() {
    let frames = include_bytes!("fixtures/sweep.msbc");
    let reference = include_bytes!("fixtures/sweep.ffmpeg.s16le");
    assert_eq!(frames.len() % MSBC_FRAME_LEN, 0);
    let mut dec = Decoder::new();
    let mut out = Vec::new();
    for frame in frames.chunks_exact(MSBC_FRAME_LEN) {
        out.extend_from_slice(&dec.decode(frame).unwrap());
    }
    assert_eq!(out.len(), reference.len());
    let mismatches = out.iter().zip(reference.iter()).filter(|(a, b)| a != b).count();
    assert_eq!(mismatches, 0, "PCM differs from ffmpeg in {mismatches} bytes");
}

/// Optional real-remote capture check: `MSBC_CAPTURE=<frames.msbc>` with `<frames.msbc>.s16le` beside it.
#[test]
fn decodes_capture_bit_exact_when_provided() {
    let Some(path) = std::env::var_os("MSBC_CAPTURE") else {
        return;
    };
    let frames = std::fs::read(&path).unwrap();
    let mut ref_path = path.clone();
    ref_path.push(".s16le");
    let reference = std::fs::read(ref_path).unwrap();
    let mut dec = Decoder::new();
    let mut out = Vec::new();
    for frame in frames.chunks_exact(MSBC_FRAME_LEN) {
        out.extend_from_slice(&dec.decode(frame).unwrap());
    }
    assert_eq!(out, reference);
}

#[test]
fn rejects_bad_sync_crc_and_short_frames() {
    let frames = include_bytes!("fixtures/sweep.msbc");
    let mut dec = Decoder::new();
    let mut bad_crc = frames[..MSBC_FRAME_LEN].to_vec();
    bad_crc[3] ^= 0xFF;
    assert_eq!(dec.decode_samples(&bad_crc), Err(MsbcError::BadCrc));
    let mut bad_sync = frames[..MSBC_FRAME_LEN].to_vec();
    bad_sync[0] = 0x9C;
    assert_eq!(dec.decode_samples(&bad_sync), Err(MsbcError::BadSync));
    assert!(matches!(dec.decode_samples(&frames[..3]), Err(MsbcError::TooShort(3))));
    assert!(matches!(dec.decode_samples(&frames[..20]), Err(MsbcError::TooShort(20))));
    assert_eq!(dec.decode_samples(&frames[..MSBC_FRAME_LEN]).unwrap().len(), MSBC_SAMPLES);
}
