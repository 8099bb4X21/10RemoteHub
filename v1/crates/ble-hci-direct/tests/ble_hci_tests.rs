use remotehub_ble_hci_direct::*;
use std::fs;

#[test]
fn rtk_dynamic_detection_covers_b761_8771_and_future_pids() {
    assert!(is_rtk_usb_dongle(0x0BDA, 0x8771));
    assert!(is_rtk_usb_dongle(0x0BDA, 0xB761));
    assert!(is_rtk_usb_dongle(0x0BDA, 0x9999));
    assert!(!is_rtk_usb_dongle(0x8087, 0x0029));
}

#[test]
fn rtk_driverstore_stages_both_fw_and_config_with_magic_validation() {
    let base = std::env::temp_dir().join(format!("rtk-fw-test-{}", std::process::id()));
    let _ = fs::remove_dir_all(&base);
    let src = base.join("rtkfilter_repo");
    let dst = base.join("staged");
    fs::create_dir_all(&src).unwrap();

    let mut fw = b"Realtech".to_vec();
    fw.extend_from_slice(&[0x11; 32]);
    fs::write(src.join("rtl8761bu_fw.bin"), &fw).unwrap();

    let mut cfg = RTK_CONFIG_MAGIC.to_vec();
    cfg.extend_from_slice(&[0x06, 0x00, 0xAA, 0xBB]);
    fs::write(src.join("rtl8761bu_config.bin"), &cfg).unwrap();

    // Corrupt file should be skipped
    fs::write(src.join("rtl8761b_bad_config.bin"), b"NOT_VALID").unwrap();

    let staged = stage_driverstore_firmware(&[src], &dst).unwrap();
    assert!(dst.join("rtl8761bu_fw.bin").exists());
    assert!(dst.join("rtl8761b_fw.bin").exists());
    assert!(dst.join("rtl8761bu_config.bin").exists());
    assert!(dst.join("rtl8761b_config.bin").exists());
    assert_eq!(staged.len(), 4);

    // Fragmentation test: final chunk sets bit 7
    let blob = vec![0x5Au8; 600];
    let chunks = build_rtk_download_chunks(&blob);
    assert_eq!(chunks.len(), 3);
    assert_eq!(chunks[0][0], 0);
    assert_eq!(chunks[1][0], 1);
    assert_eq!(chunks[2][0], 0x82);

    let _ = fs::remove_dir_all(&base);
}

#[test]
fn hci_voice_interval_att_and_external_dongle_selection() {
    assert!(is_usb_bluetooth_hci(0xE0, 0x01, 0x01));
    assert!(!is_usb_bluetooth_hci(0x03, 0x01, 0x01));

    let upd = encode_voice_conn_update(0x0040);
    assert_eq!(&upd[0..3], &[0x13, 0x20, 14]);
    assert_eq!(u16::from_le_bytes([upd[5], upd[6]]), VOICE_CONN_INTERVAL_MIN);
    assert_eq!(u16::from_le_bytes([upd[7], upd[8]]), VOICE_CONN_INTERVAL_MAX);

    let ntf = [0x1B, 0x25, 0x00, 0x01, 0x02];
    let (handle, payload) = parse_att_notification(&ntf).unwrap();
    assert_eq!(handle, 0x0025);
    assert_eq!(payload, &[0x01, 0x02]);

    // Single built-in Intel radio -> never suggested!
    let single_builtin = vec![(0x8087, 0x0033, "BTHUSB".into(), "Built-in BT".into())];
    assert!(select_unbound_external_dongles(&single_builtin).is_empty());

    // Built-in Intel + external 0BDA:B761 -> only 0BDA:B761 suggested!
    let mixed = vec![
        (0x8087, 0x0033, "BTHUSB".into(), "Built-in BT".into()),
        (0x0BDA, 0xB761, "BTHUSB".into(), "USB BT Dongle".into()),
    ];
    let picked = select_unbound_external_dongles(&mixed);
    assert_eq!(picked.len(), 1);
    assert_eq!((picked[0].0, picked[0].1), (0x0BDA, 0xB761));

    // BLE AD structure parsing, advertiser scoring, and BD_ADDR LE roundtrip
    let ad = [
        0x03, 0x03, 0x12, 0x18, // Complete 16-bit Service UUID: 0x1812 (HID)
        0x03, 0x19, 0x80, 0x01, // Appearance: 0x0180 (Generic Remote Control)
        0x08, 0x09, b'F', b'I', b'B', b'E', b'R', b'0', b'D', // Complete Local Name
    ];
    let (name, has_hid, app) = remotehub_ble_hci_direct::parse_ad_structures(&ad);
    assert_eq!(name, "FIBER0D");
    assert!(has_hid);
    assert_eq!(app, Some(0x0180));
    assert_eq!(remotehub_ble_hci_direct::score_ble_advertiser(&name, has_hid, app), 2);
    let le = remotehub_ble_hci_direct::parse_bd_addr_le("AA:BB:CC:DD:EE:FF/P").unwrap();
    assert_eq!(remotehub_ble_hci_direct::format_bd_addr_le(&le), "AA:BB:CC:DD:EE:FF");
}

#[test]
fn rtk_chip_selection_rom_extraction_and_hci_wire_framing() {
    assert_eq!(parse_rtk_rom_version(&[0x00, 0x02]), Some(2));
    assert_eq!(parse_rtk_rom_version(&[0x01, 0x02]), None);

    assert_eq!(select_rtk_chip_spec(0x8761, Some(2), 0xB761).unwrap().stem, "rtl8761b");
    assert_eq!(select_rtk_chip_spec(0x8761, Some(1), 0x8761).unwrap().stem, "rtl8761a");
    assert_eq!(select_rtk_chip_spec(0x8821, Some(2), 0xC820).unwrap().stem, "rtl8821c");
    assert!(select_rtk_chip_spec(0x9999, None, 0x1234).is_none());

    // Build a valid 2-entry 0BDA epatch image (chip_id 2 -> rom_ver 1, chip_id 3 -> rom_ver 2)
    let mut epatch = Vec::new();
    epatch.extend_from_slice(RTK_FW_MAGIC); // 0..8
    epatch.extend_from_slice(&[0x11, 0x22, 0x33, 0x44]); // fw_ver 8..12
    epatch.extend_from_slice(&2u16.to_le_bytes()); // num_patches = 2 (12..14)
    // chip_ids (14..18)
    epatch.extend_from_slice(&2u16.to_le_bytes());
    epatch.extend_from_slice(&3u16.to_le_bytes());
    // lengths (18..22)
    epatch.extend_from_slice(&8u16.to_le_bytes());
    epatch.extend_from_slice(&8u16.to_le_bytes());
    // offsets (22..30): table ends at 30
    epatch.extend_from_slice(&30u32.to_le_bytes());
    epatch.extend_from_slice(&38u32.to_le_bytes());
    // patch 0 (rom_ver 1) at 30..38
    epatch.extend_from_slice(&[0xAA, 0xAA, 0xAA, 0xAA, 0x00, 0x00, 0x00, 0x00]);
    // patch 1 (rom_ver 2) at 38..46
    epatch.extend_from_slice(&[0xBB, 0xBB, 0xBB, 0xBB, 0x00, 0x00, 0x00, 0x00]);
    epatch.extend_from_slice(&RTK_EPATCH_SIG_END);

    let extracted = extract_rtk_epatch_for_rom(&epatch, Some(2)).unwrap();
    assert_eq!(extracted, vec![0xBB, 0xBB, 0xBB, 0xBB, 0x11, 0x22, 0x33, 0x44]);
    assert!(extract_rtk_epatch_for_rom(&epatch, Some(9)).is_err());

    // Ensure load_rtk_firmware_for_chip never falls back to another chip's firmware!
    let dir = std::env::temp_dir().join(format!("rtk-chip-select-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("rtl8821c_fw.bin"), &epatch).unwrap();
    assert!(load_rtk_firmware_for_chip(&dir, 0x8761, Some(2), 0xB761).is_err());
    fs::write(dir.join("rtl8761bu_fw.bin"), &epatch).unwrap();
    let (fw, _) = load_rtk_firmware_for_chip(&dir, 0x8761, Some(2), 0xB761).unwrap();
    assert_eq!(&fw[..4], &[0xBB, 0xBB, 0xBB, 0xBB]);
    let _ = fs::remove_dir_all(&dir);

    // Wire framing: download_rtk_firmware_with MUST emit [0x20, 0xFC, param_len, idx, payload...]
    let mut sent = Vec::new();
    let count = download_rtk_firmware_with(&[0x55u8; 300], |cmd| {
        assert_eq!(&cmd[..2], &[0x20, 0xFC]);
        assert_eq!(usize::from(cmd[2]), cmd.len() - 3);
        let idx = cmd[3];
        sent.push(idx);
        Ok(vec![0x00, idx])
    })
    .unwrap();
    assert_eq!(count, 2);
    assert_eq!(sent, vec![0x00, 0x81]);

    // Controller error status MUST abort download
    let err = download_rtk_firmware_with(&[0x55u8; 32], |_| Ok(vec![0x0C, 0x80])).unwrap_err();
    assert!(err.contains("0x0C"));
    // Status-only 1-byte reply without echoed index MUST abort download (R2-04)
    let err_short = download_rtk_firmware_with(&[0x55u8; 32], |_| Ok(vec![0x00])).unwrap_err();
    assert!(err_short.contains("缺少确认索引"));
    // Mismatched echoed index MUST abort download
    let err2 = download_rtk_firmware_with(&[0x55u8; 32], |_| Ok(vec![0x00, 0x05])).unwrap_err();
    assert!(err2.contains("索引不匹配"));
    // Multi-patch epatch image with unknown ROM version MUST fail instead of returning whole container (R2-04)
    assert!(matches!(
        extract_rtk_epatch_for_rom(&epatch, None),
        Err(RtkFirmwareError::MissingRomVersion)
    ));
}

#[test]
fn ble_smp_crypto_vectors_and_justworks_full_handshake() {
    // 1. FIPS-197 Appendix B AES-128 test vector
    let key = [
        0x2b, 0x7e, 0x15, 0x16, 0x28, 0xae, 0xd2, 0xa6, 0xab, 0xf7, 0x15, 0x88, 0x09, 0xcf, 0x4f,
        0x3c,
    ];
    let pt = [
        0x32, 0x43, 0xf6, 0xa8, 0x88, 0x5a, 0x30, 0x8d, 0x31, 0x31, 0x98, 0xa2, 0xe0, 0x37, 0x07,
        0x34,
    ];
    let ct = aes128_encrypt_block(&key, &pt);
    assert_eq!(
        ct,
        [
            0x39, 0x25, 0x84, 0x1d, 0x02, 0xdc, 0x09, 0xfb, 0xdc, 0x11, 0x85, 0x97, 0x19, 0x6a,
            0x0b, 0x32
        ]
    );

    // 2. Bluetooth Core Spec Vol 3 Part H Appendix D.2 (c1) & D.3 (s1)
    let k = [0u8; 16];
    let r_le = [
        0xE0, 0x2E, 0x70, 0xC6, 0x4E, 0x27, 0x88, 0x63, 0x0E, 0x6F, 0xAD, 0x56, 0x21, 0xD5, 0x83,
        0x57,
    ];
    let ia_le = [0xA6, 0xA5, 0xA4, 0xA3, 0xA2, 0xA1];
    let ra_le = [0xB6, 0xB5, 0xB4, 0xB3, 0xB2, 0xB1];
    let preq_le = [0x01, 0x01, 0x00, 0x00, 0x10, 0x07, 0x07];
    let pres_le = [0x02, 0x03, 0x00, 0x00, 0x08, 0x00, 0x05];
    let c1_out = smp_c1(&k, &r_le, &preq_le, &pres_le, 0x01, &ia_le, 0x00, &ra_le);
    let mut c1_be = c1_out;
    c1_be.reverse();
    assert_eq!(
        c1_be,
        [
            0x1E, 0x1E, 0x3F, 0xEF, 0x87, 0x89, 0x88, 0xEA, 0xD2, 0xA7, 0x4D, 0xC5, 0xBE, 0xF1,
            0x3B, 0x86
        ]
    );

    let r1_le = [
        0x88, 0x77, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0x09, 0x0A, 0x0B, 0x0C, 0x0D, 0x0E, 0x0F,
        0x00,
    ];
    let r2_le = [
        0x00, 0xFF, 0xEE, 0xDD, 0xCC, 0xBB, 0xAA, 0x99, 0x08, 0x07, 0x06, 0x05, 0x04, 0x03, 0x02,
        0x01,
    ];
    let s1_out = smp_s1(&k, &r1_le, &r2_le);
    let mut s1_be = s1_out;
    s1_be.reverse();
    assert_eq!(
        s1_be,
        [
            0x9A, 0x1F, 0xE1, 0xF0, 0xE8, 0xB0, 0xF4, 0x9B, 0x5B, 0x42, 0x16, 0xAE, 0x79, 0x6D,
            0xA0, 0x62
        ]
    );

    // 3. Full JustWorks initiator state machine: SecurityReq -> PairingReq/Rsp -> Confirm -> Random -> STK -> Enc -> LTK/MasterIdent
    let mrand = [0x11u8; 16];
    let srand = [0x22u8; 16];
    let mut init = SmpJustWorksInitiator::new(0x00, ia_le, 0x01, ra_le, mrand);
    let preq = match init.on_smp_pdu(&[SMP_OP_SECURITY_REQ, 0x01]) {
        SmpAction::SendSmp(p) => p,
        other => panic!("expected PairingReq, got {other:?}"),
    };
    assert_eq!(preq[0], SMP_OP_PAIRING_REQ);
    assert_eq!(preq[5], 0x03); // Initiator offers EncKey | IdKey
    assert_eq!(preq[6], 0x03); // Responder asked for EncKey | IdKey

    let pres = [SMP_OP_PAIRING_RSP, 0x03, 0x00, 0x01, 0x10, 0x00, 0x01];
    let mconfirm_pdu = match init.on_smp_pdu(&pres) {
        SmpAction::SendSmp(p) => p,
        other => panic!("expected Mconfirm, got {other:?}"),
    };
    assert_eq!(mconfirm_pdu[0], SMP_OP_PAIRING_CONFIRM);

    let mut preq_arr = [0u8; 7];
    preq_arr.copy_from_slice(&preq);
    let sconfirm = smp_c1(&[0u8; 16], &srand, &preq_arr, &pres, 0x00, &ia_le, 0x01, &ra_le);
    let mut sconfirm_pdu = vec![SMP_OP_PAIRING_CONFIRM];
    sconfirm_pdu.extend_from_slice(&sconfirm);
    let mrand_pdu = match init.on_smp_pdu(&sconfirm_pdu) {
        SmpAction::SendSmp(p) => p,
        other => panic!("expected Mrand, got {other:?}"),
    };
    assert_eq!(mrand_pdu[0], SMP_OP_PAIRING_RANDOM);
    assert_eq!(&mrand_pdu[1..17], &mrand);

    let mut srand_pdu = vec![SMP_OP_PAIRING_RANDOM];
    srand_pdu.extend_from_slice(&srand);
    let stk = match init.on_smp_pdu(&srand_pdu) {
        SmpAction::StartEncryption { stk } => stk,
        other => panic!("expected StartEncryption, got {other:?}"),
    };
    assert_eq!(stk, smp_s1(&[0u8; 16], &srand, &mrand));
    assert_eq!(init.on_encryption_change(0x00, 0x01), SmpAction::Encrypted);

    let mut enc_info = vec![SMP_OP_ENCRYPTION_INFO];
    enc_info.extend_from_slice(&[0xAB; 16]);
    assert_eq!(init.on_smp_pdu(&enc_info), SmpAction::None);

    let mut mid = vec![SMP_OP_MASTER_IDENT, 0x78, 0x56];
    mid.extend_from_slice(&[0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08]);
    assert_eq!(
        init.on_smp_pdu(&mid),
        SmpAction::BondReady {
            ltk_hex: "abababababababababababababababab".into(),
            ediv: 0x5678,
            rand_hex: "0102030405060708".into(),
        }
    );
    assert_eq!(init.phase, SmpPhase::Bonded);
    assert!(init.take_initiator_key_pdus().is_empty());

    // 3b. Bidirectional EncKey | IdKey distribution: waits for responder's IRK + Identity Address
    //     before completing the bond, then emits initiator's EncKey + IdKey (including local BD_ADDR).
    let mut bi = SmpJustWorksInitiator::new(0x00, ia_le, 0x00, ra_le, mrand);
    let preq_bi = bi.start_pairing();
    let pres_bi = [SMP_OP_PAIRING_RSP, 0x03, 0x00, 0x01, 0x10, 0x03, 0x03];
    assert!(matches!(bi.on_smp_pdu(&pres_bi), SmpAction::SendSmp(_)));
    let mut preq_bi_arr = [0u8; 7];
    preq_bi_arr.copy_from_slice(&preq_bi);
    let sconfirm_bi = smp_c1(&[0u8; 16], &srand, &preq_bi_arr, &pres_bi, 0x00, &ia_le, 0x00, &ra_le);
    let mut sc_bi = vec![SMP_OP_PAIRING_CONFIRM];
    sc_bi.extend_from_slice(&sconfirm_bi);
    assert!(matches!(bi.on_smp_pdu(&sc_bi), SmpAction::SendSmp(_)));
    assert!(matches!(bi.on_smp_pdu(&srand_pdu), SmpAction::StartEncryption { .. }));
    assert_eq!(bi.on_encryption_change(0x00, 0x01), SmpAction::Encrypted);
    assert_eq!(bi.on_smp_pdu(&enc_info), SmpAction::None);
    // Responder advertised IdKey (0x02) too, so MasterIdent alone must wait for IdentInfo + IdentAddr.
    assert_eq!(bi.on_smp_pdu(&mid), SmpAction::None);
    let mut irk_pdu = vec![SMP_OP_IDENT_INFO];
    irk_pdu.extend_from_slice(&[0x33; 16]);
    assert_eq!(bi.on_smp_pdu(&irk_pdu), SmpAction::None);
    let mut id_addr_pdu = vec![SMP_OP_IDENT_ADDR_INFO, 0x00];
    id_addr_pdu.extend_from_slice(&ra_le);
    assert!(matches!(bi.on_smp_pdu(&id_addr_pdu), SmpAction::BondReady { .. }));
    let init_pdus = bi.take_initiator_key_pdus();
    assert_eq!(init_pdus.len(), 4);
    assert_eq!(init_pdus[0][0], SMP_OP_ENCRYPTION_INFO);
    assert_eq!(init_pdus[1][0], SMP_OP_MASTER_IDENT);
    assert_eq!(init_pdus[2][0], SMP_OP_IDENT_INFO);
    assert_eq!(init_pdus[3][0], SMP_OP_IDENT_ADDR_INFO);
    assert_eq!(init_pdus[3][1], 0x00);
    assert_eq!(&init_pdus[3][2..8], &ia_le);
    assert!(bi.take_initiator_key_pdus().is_empty());

    // Confirm mismatch MUST emit PairingFailed (Confirm Value Failed = 0x04)
    let mut bad = SmpJustWorksInitiator::new(0x00, ia_le, 0x01, ra_le, mrand);
    let _ = bad.start_pairing();
    let _ = bad.on_smp_pdu(&pres);
    let _ = bad.on_smp_pdu(&sconfirm_pdu);
    let mut wrong_srand = vec![SMP_OP_PAIRING_RANDOM];
    wrong_srand.extend_from_slice(&[0x99; 16]);
    assert_eq!(bad.on_smp_pdu(&wrong_srand), SmpAction::SendSmp(vec![SMP_OP_PAIRING_FAILED, 0x04]));
    assert_eq!(bad.phase, SmpPhase::Failed(0x04));
}

#[test]
fn ble_auto_reconnect_respects_preferred_address_without_cross_fallback() {
    use std::collections::BTreeMap;
    let mut bonds = BTreeMap::new();
    bonds.insert(
        "AA:AA:AA:AA:AA:AA".to_string(),
        BleBondRecord {
            address: "AA:AA:AA:AA:AA:AA".into(),
            address_type: "random".into(),
            name: "Remote A".into(),
            vendor: 0x1915,
            product: 0x0001,
            ltk_hex: String::new(),
            ediv: 0,
            rand_hex: String::new(),
            voice_protocol: Some("fiber0d".into()),
            last_used_ms: 100,
            gatt_layout: None,
        },
    );
    // Preferred B is NOT bonded yet -> MUST return None, NEVER fall back to A!
    assert!(select_auto_reconnect_target(Some("BB:BB:BB:BB:BB:BB"), &bonds).is_none());
    // Preferred A (case-insensitive) -> selects A
    assert_eq!(
        select_auto_reconnect_target(Some("aa:aa:aa:aa:aa:aa"), &bonds)
            .unwrap()
            .address,
        "AA:AA:AA:AA:AA:AA"
    );
    // Unpinned -> picks most recently paired
    bonds.insert(
        "BB:BB:BB:BB:BB:BB".to_string(),
        BleBondRecord {
            address: "BB:BB:BB:BB:BB:BB".into(),
            address_type: "public".into(),
            name: "Remote B".into(),
            vendor: 0x1915,
            product: 0x0002,
            ltk_hex: String::new(),
            ediv: 0,
            rand_hex: String::new(),
            voice_protocol: Some("atv_voice".into()),
            last_used_ms: 200,
            gatt_layout: None,
        },
    );
    assert_eq!(
        select_auto_reconnect_target(None, &bonds).unwrap().address,
        "BB:BB:BB:BB:BB:BB"
    );
}

#[test]
fn round2_ble_enhanced_conn_smp_key_size_external_policy_and_peer_dto() {
    // R2-01: Decode BOTH Legacy (0x01) and Enhanced (0x0A) LE Connection Complete events!
    let mut enh = vec![0x3E, 30, 0x0A, 0x00, 0x07, 0x00, 0x00, 0x01];
    enh.extend_from_slice(&[0x66, 0x55, 0x44, 0x33, 0x22, 0x11]); // peer addr LE
    enh.extend_from_slice(&[0u8; 18]); // local/peer RPA + interval/latency/timeout/mca
    let cc = parse_le_conn_complete(&enh).expect("Enhanced Connection Complete 0x0A must decode");
    assert_eq!(cc.status, 0);
    assert_eq!(cc.handle, 7);
    assert_eq!(cc.peer_addr_type, 1);
    assert_eq!(cc.peer_addr_le, [0x66, 0x55, 0x44, 0x33, 0x22, 0x11]);

    // R2-05: Initiator now distributes EncKey | IdKey (0x03) per Core Spec Phase 3 so strict HID
    // remotes commit the bond with our Identity Address, and negotiated 12-byte key size masks STK[12..16] to 0!
    let req = encode_smp_justworks_pairing_req();
    assert_eq!(req[5], SMP_KEY_DIST_ENC | SMP_KEY_DIST_ID);
    assert_eq!(req[6], SMP_KEY_DIST_ENC | SMP_KEY_DIST_ID);

    let ia = [0xA6, 0xA5, 0xA4, 0xA3, 0xA2, 0xA1];
    let ra = [0xB6, 0xB5, 0xB4, 0xB3, 0xB2, 0xB1];
    let mrand = [0x33u8; 16];
    let srand = [0x44u8; 16];
    let mut smp = SmpJustWorksInitiator::new(0x00, ia, 0x01, ra, mrand);
    let preq = smp.start_pairing();
    let pres_12 = [SMP_OP_PAIRING_RSP, 0x03, 0x00, 0x01, 12, 0x00, 0x01];
    assert!(matches!(smp.on_smp_pdu(&pres_12), SmpAction::SendSmp(_)));
    let mut preq_arr = [0u8; 7];
    preq_arr.copy_from_slice(&preq);
    let sconfirm = smp_c1(&[0u8; 16], &srand, &preq_arr, &pres_12, 0x00, &ia, 0x01, &ra);
    let mut sc_pdu = vec![SMP_OP_PAIRING_CONFIRM];
    sc_pdu.extend_from_slice(&sconfirm);
    assert!(matches!(smp.on_smp_pdu(&sc_pdu), SmpAction::SendSmp(_)));
    let mut sr_pdu = vec![SMP_OP_PAIRING_RANDOM];
    sr_pdu.extend_from_slice(&srand);
    let stk = match smp.on_smp_pdu(&sr_pdu) {
        SmpAction::StartEncryption { stk } => stk,
        other => panic!("expected StartEncryption, got {other:?}"),
    };
    assert_eq!(&stk[12..16], &[0, 0, 0, 0], "STK octets above negotiated 12-byte width must be zeroed");

    // R2-34: BlePeerInfo strips LTK/EDIV/Rand completely!
    let rec = BleBondRecord {
        address: "11:22:33:44:55:66".into(),
        address_type: "random".into(),
        name: "FIBER0D".into(),
        vendor: 0x0416,
        product: 0x0300,
        ltk_hex: "deadbeefdeadbeefdeadbeefdeadbeef".into(),
        ediv: 0x1234,
        rand_hex: "0102030405060708".into(),
        voice_protocol: Some("fiber0d".into()),
        last_used_ms: 99,
        gatt_layout: None,
    };
    let dto_json = serde_json::to_string(&BlePeerInfo::from(&rec)).unwrap();
    assert!(!dto_json.contains("deadbeef"));
    assert!(!dto_json.contains("ltk"));
    assert!(!dto_json.contains("ediv"));

    // R2-36 & R3-07: External HCI selector rejects sole integrated Intel, Apple (05AC:8215), and
    // 0BDA:B00C combo radios; prefers OS-confirmed removable external USB dongles!
    assert_eq!(select_external_hci_index(&[(0x8087, 0x0033)]), None);
    assert_eq!(select_external_hci_index(&[(0x05AC, 0x8215)]), None);
    assert_eq!(select_external_hci_index(&[(0x0BDA, 0xB00C)]), None);
    assert_eq!(select_external_hci_index(&[(0x0BDA, 0x8771)]), Some(0));
    assert_eq!(
        select_external_hci_index(&[(0x8087, 0x0033), (0x0BDA, 0xB761)]),
        Some(1)
    );
    assert_eq!(
        select_external_hci_device(&[HciCandidateInfo {
            vid: 0x0BDA,
            pid: 0x8771,
            removable: Some(false),
        }]),
        None
    );
    assert_eq!(
        select_external_hci_device(&[
            HciCandidateInfo {
                vid: 0x0BDA,
                pid: 0xB00C,
                removable: Some(false),
            },
            HciCandidateInfo {
                vid: 0x1234,
                pid: 0x5678,
                removable: Some(true),
            },
        ]),
        Some(1)
    );

    // R3-08: 0BDA firmware download exact 252-byte multiple emits empty final terminator chunk,
    // and fragment index wraps 0x7F -> 0x01 (never 0x00) per Linux btrtl.c!
    let exact_252 = build_rtk_download_chunks(&vec![0x5Au8; 252]);
    assert_eq!(exact_252.len(), 2, "252-byte image must append empty terminator chunk");
    assert_eq!(exact_252[0].len(), 253);
    assert_eq!(exact_252[0][0], 0x00);
    assert_eq!(exact_252[1], vec![0x81], "empty final terminator must carry index 0x80|1");

    let wrap_img = build_rtk_download_chunks(&vec![0x3Cu8; 252 * 130 + 10]);
    assert_eq!(wrap_img.len(), 131);
    assert_eq!(wrap_img[127][0], 0x7F);
    assert_eq!(wrap_img[128][0], 0x01, "index after 0x7F must wrap to 1, not 0");
    assert_eq!(wrap_img[129][0], 0x02);
    assert_eq!(wrap_img[130][0], 0x83);

    // R3-19: SMP must reject peer raw max_enc_key_size > 16 BEFORE taking min(local, peer)!
    let mut smp_bad = SmpJustWorksInitiator::new(0x00, ia, 0x01, ra, mrand);
    let _ = smp_bad.start_pairing();
    let pres_20 = [SMP_OP_PAIRING_RSP, 0x03, 0x00, 0x01, 20, 0x00, 0x01];
    assert_eq!(
        smp_bad.on_smp_pdu(&pres_20),
        SmpAction::SendSmp(vec![SMP_OP_PAIRING_FAILED, 0x06])
    );

    // R3-10: Corrupt ble-bonds.json returns Err instead of silently defaulting to empty store!
    let dir = std::env::temp_dir().join(format!("ble-bond-corrupt-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let bond_file = dir.join("ble-bonds.json");
    fs::write(&bond_file, "{ corrupt json").unwrap();
    assert!(BleBondStore::load(&bond_file).is_err());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn round4_ble_regressions() {
    use remotehub_ble_hci_direct::{
        is_known_integrated_bt_device, select_external_hci_index, BleBondRecord, BleBondStore,
    };

    // R4-08: Integrated VID 0x0CF3 is excluded; unknown VID/PID without removable=Some(true) is never claimed!
    assert!(is_known_integrated_bt_device(0x0CF3, 0xE300));
    assert_eq!(
        select_external_hci_index(&[(0x0CF3, 0xE300), (0x0BDA, 0x8771)]),
        Some(1)
    );
    assert_eq!(
        select_external_hci_index(&[(0x1234, 0x5678), (0x2345, 0x6789)]),
        None,
        "unknown VID/PID with removable=None must NEVER be claimed even when multiple adapters exist"
    );

    // R4-10: BleBondStore::save writes cleanly even if an unrelated .tmp file already exists!
    let dir = std::env::temp_dir().join(format!("ble-bond-r4-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let bond_file = dir.join("ble-bonds.json");
    let bystander = dir.join("ble-bonds.json.tmp");
    fs::write(&bystander, "do-not-delete").unwrap();
    let mut store = BleBondStore::default();
    store.upsert(BleBondRecord {
        address: "AA:BB:CC:DD:EE:FF".into(),
        address_type: "public".into(),
        name: "Test".into(),
        vendor: 0x1915,
        product: 0x0001,
        ltk_hex: "00112233445566778899aabbccddeeff".into(),
        ediv: 1,
        rand_hex: "0102030405060708".into(),
        voice_protocol: None,
        last_used_ms: 1,
        gatt_layout: None,
    });
    store.save(&bond_file).unwrap();
    assert!(bystander.exists(), "must not delete unrelated pre-existing tmp file");
    assert_eq!(BleBondStore::load(&bond_file).unwrap().bonds.len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn round5_ble_regressions() {
    use remotehub_ble_hci_direct::{is_known_external_bt_dongle, parse_le_adv_reports};

    // R5-12: TP-Link Wi-Fi adapter (2357:010C) MUST NOT be classified as an external BT dongle!
    assert!(!is_known_external_bt_dongle(0x2357, 0x010C));
    assert!(is_known_external_bt_dongle(0x2357, 0x0604));

    // R5-20: Batched HCI LE Advertising Report with 2 reports returns BOTH peers!
    let mut evt = vec![
        0x3E, // HCI_EVT_LE_META
        0x00, // param len placeholder
        0x02, // HCI_LE_SUB_ADV_REPORT
        0x02, // num_reports = 2
        // Report 1: public AA:BB:CC:DD:EE:01, ad_len=2, rssi=-50
        0x00, 0x00, 0x01, 0xEE, 0xDD, 0xCC, 0xBB, 0xAA, 0x02, 0x01, 0x06, (-50i8) as u8,
        // Report 2: random 11:22:33:44:55:66, ad_len=3, rssi=-65
        0x00, 0x01, 0x66, 0x55, 0x44, 0x33, 0x22, 0x11, 0x03, 0x02, 0x12, 0x18, (-65i8) as u8,
    ];
    evt[1] = (evt.len() - 2) as u8;
    let parsed = parse_le_adv_reports(&evt);
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed[0].0, "AA:BB:CC:DD:EE:01");
    assert_eq!(parsed[0].1, "public");
    assert_eq!(parsed[0].3, -50);
    assert_eq!(parsed[1].0, "11:22:33:44:55:66");
    assert_eq!(parsed[1].1, "random");
    assert_eq!(parsed[1].3, -65);
}

#[test]
fn bundled_8761b_usb_firmware_is_a_valid_epatch_with_linux_extension_signature() {
    let (fw, cfg) = bundled_rtk_firmware("rtl8761b").expect("8761B USB firmware is bundled");
    assert!(has_valid_rtk_fw_magic(fw));
    assert_eq!(&fw[fw.len() - 4..], &RTK_EPATCH_SIG_END);
    assert_eq!(RTK_EPATCH_SIG_END, [0x51, 0x04, 0xFD, 0x77]);
    assert!(has_valid_rtk_config_magic(cfg));
    let fw_version = &fw[8..12];
    // chip id = rom_version + 1; the image carries chip ids 1 (14048 B) and 2 (30204 B).
    let rom0 = extract_rtk_epatch_for_rom(fw, Some(0)).unwrap();
    assert_eq!(rom0.len(), 14048);
    assert_eq!(&rom0[rom0.len() - 4..], fw_version);
    let rom1 = extract_rtk_epatch_for_rom(fw, Some(1)).unwrap();
    assert_eq!(rom1.len(), 30204);
    assert_eq!(&rom1[rom1.len() - 4..], fw_version);
    // Never the whole file: the epatch header must not reach the controller.
    assert_ne!(&rom1[..8], RTK_FW_MAGIC);
    assert!(bundled_rtk_firmware("rtl8821c").is_none());
}

#[test]
fn rtk_firmware_falls_back_to_bundled_image_only_when_no_local_copy() {
    let dir = std::env::temp_dir().join(format!("rtk-bundled-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (fw, cfg) = load_rtk_firmware_or_bundled(&dir, 0x8761, Some(1), 0x8771).unwrap();
    assert_eq!(fw.len(), 30204);
    assert_eq!(
        cfg.as_deref(),
        bundled_rtk_firmware("rtl8761b").map(|(_, c)| c)
    );

    // A local (e.g. DriverStore-staged) copy wins over the bundled one.
    let mut local = RTK_FW_MAGIC.to_vec();
    local.extend_from_slice(&[0x01, 0x02, 0x03, 0x04, 0xEE, 0xEE, 0xEE, 0xEE]);
    fs::write(dir.join("rtl8761bu_fw.bin"), &local).unwrap();
    let (fw, _) = load_rtk_firmware_or_bundled(&dir, 0x8761, Some(1), 0x8771).unwrap();
    assert_eq!(fw, local);

    // Chips without a bundled image still report the missing firmware.
    assert!(matches!(
        load_rtk_firmware_or_bundled(&dir, 0x8821, Some(2), 0xB820),
        Err(RtkFirmwareError::MissingFirmware { .. })
    ));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn macos_dongle_configuration_is_selected_only_for_unconfigured_external_non_hid_hci() {
    let hci = |value| UsbConfigSummary {
        value,
        interface_classes: vec![(0xE0, 0x01, 0x01), (0xE0, 0x01, 0x01)],
    };
    assert_eq!(
        dongle_configuration_to_select(0x0BDA, 0x8771, false, &[hci(1)]),
        Some(1)
    );
    // Already configured (a driver or the system selected it): leave it alone.
    assert_eq!(
        dongle_configuration_to_select(0x0BDA, 0x8771, true, &[hci(1)]),
        None
    );
    // HID receiver, even one with an HCI-looking interface: never touch the HID stack.
    let hid = UsbConfigSummary {
        value: 1,
        interface_classes: vec![(0xE0, 0x01, 0x01), (0x03, 0x01, 0x01)],
    };
    assert_eq!(
        dongle_configuration_to_select(0x0BDA, 0x8771, false, &[hid]),
        None
    );
    assert_eq!(
        dongle_configuration_to_select(0x0416, 0x0602, false, &[hci(1)]),
        None
    );
    // Built-in radios (Apple, combo modules) and unknown devices are refused.
    assert_eq!(
        dongle_configuration_to_select(0x05AC, 0x8290, false, &[hci(1)]),
        None
    );
    assert_eq!(
        dongle_configuration_to_select(0x0BDA, 0xB00C, false, &[hci(1)]),
        None
    );
    // No HCI interface, multiple configurations, or config value 0 (= unconfigure).
    let vendor_only = UsbConfigSummary {
        value: 1,
        interface_classes: vec![(0xFF, 0x00, 0x00)],
    };
    assert_eq!(
        dongle_configuration_to_select(0x0BDA, 0x8771, false, &[vendor_only]),
        None
    );
    assert_eq!(
        dongle_configuration_to_select(0x0BDA, 0x8771, false, &[hci(1), hci(2)]),
        None
    );
    assert_eq!(
        dongle_configuration_to_select(0x0BDA, 0x8771, false, &[hci(0)]),
        None
    );
    assert_eq!(
        dongle_configuration_to_select(0x0BDA, 0x8771, false, &[]),
        None
    );
}

#[test]
fn ble_diag_log_traces_notifications_with_per_second_cap() {
    use remotehub_ble_hci_direct::diag_log::{DiagLog, NotifyTrace, hex_prefix};
    use std::time::{Duration, Instant};
    let dir = std::env::temp_dir().join(format!("ble-diag-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let log = DiagLog::new(&dir);
    assert_eq!(hex_prefix(&[0xAB, 0x01, 0x02], 2), "ab01…");
    {
        let mut trace = NotifyTrace::new(log.clone());
        let t0 = Instant::now();
        for _ in 0..25 {
            trace.record(0x0021, None, &[0x11; 40], t0);
        }
        trace.record(0x0018, Some(1), &[0x00, 0x52], t0);
        trace.flush_stale(t0 + Duration::from_millis(1200));
    }
    let text = fs::read_to_string(log.path()).unwrap();
    assert_eq!(text.matches("ntf h=0x0021 rid=- len=40").count(), 20);
    assert!(text.contains("ntf h=0x0021 +5 more (200 bytes)"));
    assert!(text.contains("ntf h=0x0018 rid=1 len=2 0052"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn bond_records_keep_a_gatt_layout_and_old_records_still_load() {
    let old = r#"{"address":"A2:00:00:00:00:01","address_type":"public","name":"RC","vendor":10007,"product":12984,"ltk_hex":"00","ediv":1,"rand_hex":"00","voice_protocol":"hid_msbc","last_used_ms":5}"#;
    let rec: BleBondRecord = serde_json::from_str(old).unwrap();
    assert!(rec.gatt_layout.is_none());

    let layout = GattLayout {
        report_map: vec![0x05, 0x01, 0x09, 0x06],
        report_map_handle: Some(0x24),
        firmware_handle: Some(0x16),
        input_reports: vec![(0x27, 1), (0x2E, 3)],
        input_cccds: vec![(0x28, 1), (0x2F, 3)],
        notifying_non_input: vec![(0x35, 5, vec![0x36]), (0x39, 6, vec![0x3A])],
        firmware: "0.0.1".into(),
        pnp_raw: vec![1, 0x17, 0x27, 0xB8, 0x32, 4, 0],
        ..Default::default()
    };
    let rec = BleBondRecord {
        gatt_layout: Some(layout.clone()),
        ..rec
    };
    let json = serde_json::to_string(&rec).unwrap();
    let back: BleBondRecord = serde_json::from_str(&json).unwrap();
    assert_eq!(back.gatt_layout, Some(layout));
}

// A remote that also acts as a GATT client / asks for parameters must get answers, or it drops
// the link after a few seconds (0416:0300 firmware CMIOT0B_B304, reason 0x13).
#[test]
fn peer_requests_are_answered_like_an_empty_gatt_server() {
    use remotehub_ble_hci_direct::hci_proto::{att_reply_for_peer, is_peer_originated_att};
    // MTU exchange: we accept up to 247 (2717:32B8 asks for 141).
    assert_eq!(att_reply_for_peer(&[0x02, 0x8D, 0x00]), Some(vec![0x03, 0xF7, 0]));
    // Indication -> confirmation.
    assert_eq!(att_reply_for_peer(&[0x1D, 0x2F, 0x00, 0x01]), Some(vec![0x1E]));
    // Primary service discovery of us from 0x0001 -> Attribute Not Found at 0x0001.
    assert_eq!(
        att_reply_for_peer(&[0x10, 0x01, 0x00, 0xFF, 0xFF, 0x00, 0x28]),
        Some(vec![0x01, 0x10, 0x01, 0x00, 0x0A])
    );
    // Read of our handle 0x0003 -> Invalid Handle.
    assert_eq!(att_reply_for_peer(&[0x0A, 0x03, 0x00]), Some(vec![0x01, 0x0A, 0x03, 0x00, 0x01]));
    // Responses, notifications and commands take no reply.
    for pdu in [&[0x0B, 1][..], &[0x1B, 0x2F, 0x00, 1], &[0x52, 0x10, 0x00, 1], &[0x01, 0x0A, 3, 0, 1]] {
        assert_eq!(att_reply_for_peer(pdu), None, "{pdu:02X?}");
    }
    // Our client exchange must skip what the remote starts, but keep real responses.
    for op in [0x02, 0x08, 0x10, 0x1B, 0x1D, 0x52] {
        assert!(is_peer_originated_att(op), "0x{op:02X}");
    }
    for op in [0x01, 0x03, 0x05, 0x09, 0x0B, 0x0D, 0x11, 0x13] {
        assert!(!is_peer_originated_att(op), "0x{op:02X}");
    }
    // Indications carry key reports just like notifications.
    assert_eq!(parse_att_notification(&[0x1D, 0x2F, 0x00, 0xAA]).unwrap(), (0x2F, &[0xAA][..]));
}

#[test]
fn peer_connection_parameter_requests_are_accepted_or_rejected() {
    use remotehub_ble_hci_direct::hci_proto::{le_signal_reply, remote_conn_param_reply};
    // L2CAP Connection Parameter Update Request id 7: 12..12 (15 ms), latency 0, timeout 400.
    let req = [0x12, 0x07, 0x08, 0x00, 12, 0, 12, 0, 0, 0, 0x90, 0x01];
    let (rsp, params) = le_signal_reply(&req).unwrap();
    assert_eq!(rsp, vec![0x13, 0x07, 0x02, 0x00, 0x00, 0x00], "accepted");
    let p = params.expect("valid parameters are applied");
    assert_eq!(
        p.encode_update(0x0010),
        encode_hci_command(0x2013, &[0x10, 0, 12, 0, 12, 0, 0, 0, 0x90, 0x01, 0, 0, 0, 0])
    );
    // Invalid (timeout 1) -> rejected, nothing applied.
    let bad = [0x12, 0x08, 0x08, 0x00, 12, 0, 12, 0, 0, 0, 1, 0];
    let (rsp, params) = le_signal_reply(&bad).unwrap();
    assert_eq!(rsp, vec![0x13, 0x08, 0x02, 0x00, 0x01, 0x00]);
    assert!(params.is_none());
    // Unknown request -> command not understood; a response from the remote -> no answer.
    assert_eq!(le_signal_reply(&[0x14, 0x09, 0x0A, 0x00]).unwrap().0, vec![0x01, 0x09, 0x02, 0x00, 0x00, 0x00]);
    assert!(le_signal_reply(&[0x13, 0x07, 0x02, 0x00, 0x00, 0x00]).is_none());

    // LL request (LE Meta 0x06) for handle 0x0010, 12..24, latency 0, timeout 400 -> Reply at 12.
    let evt = [0x3E, 0x0B, 0x06, 0x10, 0x00, 12, 0, 24, 0, 0, 0, 0x90, 0x01];
    assert_eq!(
        remote_conn_param_reply(&evt).unwrap(),
        encode_hci_command(0x2020, &[0x10, 0, 12, 0, 12, 0, 0, 0, 0x90, 0x01, 0, 0, 0, 0])
    );
    let bad_evt = [0x3E, 0x0B, 0x06, 0x10, 0x00, 12, 0, 24, 0, 0, 0, 1, 0];
    assert_eq!(remote_conn_param_reply(&bad_evt).unwrap(), encode_hci_command(0x2021, &[0x10, 0, 0x3B]));
    // Other LE Meta events are left alone.
    assert!(remote_conn_param_reply(&[0x3E, 0x0A, 0x03, 0x00, 0x10, 0, 12, 0, 0, 0, 0x90, 0x01]).is_none());
}

#[test]
fn acl_fragments_are_reassembled_into_whole_l2cap_pdus() {
    // ATT notification on handle 0x0039 with a 20-byte value: L2CAP length 23, CID 4.
    let value: Vec<u8> = (0u8..20).collect();
    let mut l2cap = vec![23, 0, 4, 0, 0x1B, 0x39, 0x00];
    l2cap.extend_from_slice(&value);
    let hci = |pb: u16, data: &[u8]| {
        let mut v = (0x0045u16 | (pb << 12)).to_le_bytes().to_vec();
        v.extend_from_slice(&(data.len() as u16).to_le_bytes());
        v.extend_from_slice(data);
        v
    };
    let whole = hci(0b10, &l2cap);

    // One PDU per transfer passes through unchanged and quietly.
    let mut r = AclReassembler::new();
    let (out, notes) = r.push(&whole);
    assert_eq!(out, vec![whole.clone()]);
    assert!(notes.is_empty());

    // Split over a start and a continuation fragment: one PDU, the full 20-byte value.
    let (out, _) = r.push(&hci(0b10, &l2cap[..13]));
    assert!(out.is_empty());
    let (out, notes) = r.push(&hci(0b01, &l2cap[13..]));
    assert_eq!(out, vec![whole.clone()]);
    assert!(!notes.is_empty());
    let (h, payload) = parse_att_notification(&out[0][8..]).unwrap();
    assert_eq!((h, payload), (0x0039, value.as_slice()));

    // Two HCI packets in one transfer are both delivered.
    let mut two = whole.clone();
    two.extend_from_slice(&whole);
    let (out, _) = r.push(&two);
    assert_eq!(out.len(), 2);

    // A continuation with no start is dropped, not mistaken for a PDU.
    let (out, notes) = r.push(&hci(0b01, &l2cap[13..]));
    assert!(out.is_empty());
    assert_eq!(notes.len(), 1);
}
