use remotehub_codec_g7221::Decoder;

fn decode_hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i+2], 16).unwrap()).collect()
}

#[test]
fn bit_exact_parity_with_python_reference() {
    let vectors: &[(&str, [i16; 8], u64)] = &[
        ("16041604160416041604160416041604160416041604160416041604160416041604160416041604", [0, 0, 0, 0, 0, 0, 0, 0], 1),
        ("0b30557a9fc4e90e33587da2c7ec11365b80a5caef14395e83a8cdf2173c6186abd0f51a3f6489ae", [0, 0, 0, 0, 0, 0, 0, 0], 2),
        ("5a6774818e9ba8b5c2cfdce9f603101d2a3744515e6b7885929facb9c6d3e0edfa0714212e3b4855", [0, 0, 0, 0, 0, 0, 0, 0], 3),
        ("ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff", [0, 0, 0, 0, 0, 0, 0, 0], 4),
        ("00000000000000000000000000000000000000000000000000000000000000000000000000000000", [0, 0, 0, 0, 0, 0, 0, 0], 5),
        ("a5a2abb0b9868f949d9ae3e8f1fec7ccd5d2db2029363f040d0a1318616e777c45424b5059a6afb4", [0, 0, 0, 0, 0, 0, 0, 0], 6),
    ];
    let mut dec = Decoder::new();
    for (idx, (hx, expected_first8, expected_concealed)) in vectors.iter().enumerate() {
        let payload = decode_hex(hx);
        let samples = dec.decode_samples(&payload).expect("decode must succeed");
        assert_eq!(&samples[..8], expected_first8, "frame {idx} sample mismatch");
        assert_eq!(dec.concealed, *expected_concealed, "frame {idx} concealed mismatch");
    }
    assert_eq!(dec.frames, vectors.len() as u64);
}

#[test]
fn rejects_wrong_length() {
    let mut dec = Decoder::new();
    assert!(dec.decode(&[0u8; 39]).is_err());
    assert!(dec.decode(&[0u8; 41]).is_err());
}
