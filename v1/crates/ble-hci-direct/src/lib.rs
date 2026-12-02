//! Pure-Rust USB Bluetooth HCI direct stack (`remotehub-ble-hci-direct`).
//!
//! Supports arbitrary standard USB Bluetooth HCI dongles (`E0/01/01`), dynamic `0BDA:*`
//! firmware/config staging from Windows DriverStore (bundled 8761B USB fallback), macOS
//! configuration selection for driverless dongles, low-latency 7.5–15 ms voice links,
//! and persistent BLE JustWorks bonding.

pub mod collector;
pub mod diag_log;
pub mod hci_proto;
pub mod rtk_firmware;
pub mod usb_transport;

pub use collector::{
    BleDiscoveredPeer, BleDongleCollector, BleVoiceHandle, HciCandidateInfo, LeConnComplete,
    format_bd_addr_le, parse_ad_structures, parse_bd_addr_le, parse_le_adv_reports,
    parse_le_conn_complete, score_ble_advertiser, select_auto_reconnect_target,
    select_external_hci_device, select_external_hci_index,
};

pub use hci_proto::{
    AclReassembler, ATT_ERR_INSUFFICIENT_AUTH, ATT_ERR_INSUFFICIENT_ENC, ATT_ERR_INSUFFICIENT_ENC_KEY_SIZE,
    BT_HCI_USB_CLASS, BleBondRecord, BleBondStore, GattLayout, BlePeerInfo, HCI_EVT_ENCRYPTION_CHANGE,
    HCI_OP_LE_RAND, HCI_OP_READ_BD_ADDR, HciError, L2CAP_CID_ATT, L2CAP_CID_SMP, LocalVersionInfo,
    SMP_KEY_DIST_ENC, SMP_KEY_DIST_ID, SMP_OP_ENCRYPTION_INFO, SMP_OP_IDENT_ADDR_INFO,
    SMP_OP_IDENT_INFO, SMP_OP_MASTER_IDENT, SMP_OP_PAIRING_CONFIRM, SMP_OP_PAIRING_FAILED,
    SMP_OP_PAIRING_RANDOM, SMP_OP_PAIRING_REQ, SMP_OP_PAIRING_RSP, SMP_OP_SECURITY_REQ, SmpAction,
    SmpJustWorksInitiator, SmpPhase, VOICE_CONN_INTERVAL_MAX, VOICE_CONN_INTERVAL_MIN,
    aes128_encrypt_block, encode_att_write_cmd, encode_hci_command, encode_le_start_encryption,
    encode_smp_justworks_pairing_req, encode_voice_conn_update, hex_to_fixed,
    is_known_external_bt_dongle, is_known_integrated_bt_device, is_usb_bluetooth_hci,
    parse_att_notification, parse_local_version_resp, parse_smp_encryption_info,
    parse_smp_master_ident, select_unbound_external_dongles, smp_c1, smp_s1,
};
pub use rtk_firmware::{
    RTK_CONFIG_MAGIC, RTK_EPATCH_SIG_END, RTK_FW_MAGIC, RTK_VENDOR_ID, RtkFirmwareError,
    build_rtk_download_chunks, bundled_rtk_firmware, download_rtk_firmware_with,
    extract_rtk_epatch_for_rom,
    has_valid_rtk_config_magic, has_valid_rtk_fw_magic, is_rtk_usb_dongle,
    load_rtk_firmware_for_chip, load_rtk_firmware_or_bundled, parse_rtk_rom_version,
    select_rtk_chip_spec,
    stage_driverstore_firmware,
};
pub use usb_transport::{
    DiscoveredBtDongle, UsbConfigSummary, dongle_configuration_to_select,
    scan_usb_bt_dongles_readonly,
};

#[cfg(test)]
mod smp_tests {
    use super::*;

    #[test]
    fn smp_encryption_info_and_master_ident_roundtrip() {
        let mut enc_pdu = vec![SMP_OP_ENCRYPTION_INFO];
        enc_pdu.extend_from_slice(&[
            0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x10, 0x32, 0x54, 0x76, 0x98, 0xba,
            0xdc, 0xfe,
        ]);
        let ltk_hex = parse_smp_encryption_info(&enc_pdu).unwrap();
        assert_eq!(ltk_hex, "0123456789abcdef1032547698badcfe");

        let mut mid_pdu = vec![SMP_OP_MASTER_IDENT, 0x34, 0x12];
        mid_pdu.extend_from_slice(&[0xaa, 0xbb, 0xcc, 0xdd, 0x11, 0x22, 0x33, 0x44]);
        let (ediv, rand_hex) = parse_smp_master_ident(&mid_pdu).unwrap();
        assert_eq!(ediv, 0x1234);
        assert_eq!(rand_hex, "aabbccdd11223344");

        let ltk = hex_to_fixed::<16>(&ltk_hex).unwrap();
        let rand_b = hex_to_fixed::<8>(&rand_hex).unwrap();
        let cmd = encode_le_start_encryption(0x0040, &rand_b, ediv, &ltk);
        assert_eq!(cmd.len(), 3 + 28);
        assert_eq!(&cmd[..3], &[0x19, 0x20, 28]);
        assert_eq!(&cmd[3..5], &[0x40, 0x00]);
        assert_eq!(&cmd[5..13], &rand_b);
        assert_eq!(&cmd[13..15], &[0x34, 0x12]);
        assert_eq!(&cmd[15..31], &ltk);

        let pair_req = encode_smp_justworks_pairing_req();
        assert_eq!(pair_req[0], 0x01);
        assert_eq!(pair_req[3], 0x01); // Bonding flag set
    }
}
