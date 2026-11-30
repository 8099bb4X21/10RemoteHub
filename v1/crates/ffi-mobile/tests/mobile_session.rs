use remotehub_ffi::MobileCoreSession;

const KEYBOARD_DESC: &[u8] = &[
    0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25,
    0x01, 0x75, 0x01, 0x95, 0x08, 0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x06,
    0x75, 0x08, 0x15, 0x00, 0x26, 0xFF, 0x00, 0x05, 0x07, 0x19, 0x00, 0x2A, 0xFF, 0x00, 0x81,
    0x00, 0xC0,
];

#[test]
fn mobile_session_end_to_end_otg_ble_and_nine_key() {
    let session = MobileCoreSession::new();

    // 1. Android USB OTG key interface (including `#` = 0xCC)
    session.register_usb_hid_descriptor(4, KEYBOARD_DESC).unwrap();
    let down = session
        .feed_usb_key_report(4, &[0, 0, 0xCC, 0, 0, 0, 0, 0])
        .unwrap();
    assert_eq!(down.len(), 1);
    assert_eq!(down[0].trigger, "hid:7:204");
    assert!(down[0].down);

    // 2. Android USB OTG `0416:0602` voice handshake + G.722.1 audio frame -> 640B 16kHz PCM
    assert_eq!(session.usb_0416_ready_frame().len(), 64);
    let r1 = session.usb_0416_set_voice(true, 100);
    assert_eq!(r1.outbound_commands.len(), 2);
    let _ = session.feed_usb_0416_voice(&[0x01, 0x08, 0x01, 0x00], 120);
    let r3 = session.feed_usb_0416_voice(&[0x01, 0x01, 0x01, 0x00], 140);
    assert_eq!(r3.voice_edge, Some(true));
    let mut pkt = [0u8; 64];
    pkt[0] = 0x01;
    pkt[1] = 0x81;
    let audio = session.feed_usb_0416_voice(&pkt, 160);
    assert_eq!(audio.pcm_16k.len(), 640);

    // 3. Mobile BLE ATV Voice
    let open = session.feed_ble_atv_ctl(&[0x08]);
    assert_eq!(open.voice_edge, Some(true));
    assert_eq!(open.outbound_commands, vec![vec![0x0C, 0x00]]);

    // 4. Nine-key lookup
    session
        .load_pinyin_dictionary("你好\tni hao\t5000\n世界\tshi jie\t4000\n")
        .unwrap();
    assert_eq!(session.lookup_nine_key("64426"), vec!["你好".to_string()]);
}
