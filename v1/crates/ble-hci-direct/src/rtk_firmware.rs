//! Dynamic `0BDA:*` USB Bluetooth firmware & config discovery, validation, and HCI download framing.
//!
//! Eliminates fixed VID:PID allowlists (fixing `0BDA:B761`, `0BDA:8771`, and future `0BDA:*` chips)
//! Local firmware (Windows DriverStore staging or a user copy in `<config>/firmware/`) wins; the
//! unmodified, redistributable 8761B USB image from `linux-firmware` is compiled in as a fallback for
//! machines without a vendor driver (macOS, see `firmware/README.md`).

use crate::hci_proto::encode_hci_command;
use std::fs;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const RTK_VENDOR_ID: u16 = 0x0BDA;
pub const RTK_FW_MAGIC: &[u8; 8] = b"Realtech";
/// epatch v1 extension-section signature (`0x77FD0451` LE), as in Linux `btrtl.c` `extension_sig`.
pub const RTK_EPATCH_SIG_END: [u8; 4] = [0x51, 0x04, 0xFD, 0x77];
pub const RTK_CONFIG_MAGIC: [u8; 4] = [0x55, 0xAB, 0x23, 0x87]; // 0x8723AB55 LE
pub const HCI_OP_RTK_READ_ROM_VERSION: u16 = 0xFC6D;
pub const HCI_OP_RTK_DOWNLOAD: u16 = 0xFC20;
pub const RTK_FRAGMENT_MAX_LEN: usize = 252;

#[derive(Debug, Error)]
pub enum RtkFirmwareError {
    #[error("firmware I/O error: {0}")]
    Io(String),
    #[error("invalid firmware header")]
    InvalidHeader,
    #[error("unsupported 0BDA Bluetooth chip (lmp=0x{lmp_subversion:04X}, pid=0x{pid:04X})")]
    UnsupportedChip { lmp_subversion: u16, pid: u16 },
    #[error("missing firmware file for {chip}")]
    MissingFirmware { chip: String },
    #[error("ROM version unavailable for multi-entry epatch image")]
    MissingRomVersion,
    #[error("no epatch entry matching ROM version {rom_version}")]
    NoMatchingRomPatch { rom_version: u8 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RtkChipSpec {
    pub stem: &'static str,
    pub fw_names: &'static [&'static str],
    pub config_names: &'static [&'static str],
}

pub const RTK_DRIVERSTORE_CHIPS: &[RtkChipSpec] = &[
    RtkChipSpec {
        stem: "rtl8761b",
        fw_names: &["rtl8761bu_fw.bin", "rtl8761b_fw.bin"],
        config_names: &["rtl8761bu_config.bin", "rtl8761b_config.bin"],
    },
    RtkChipSpec {
        stem: "rtl8761a",
        fw_names: &["rtl8761a_fw.bin"],
        config_names: &["rtl8761a_config.bin"],
    },
    RtkChipSpec {
        stem: "rtl8761c",
        fw_names: &["rtl8761cu_fw.bin"],
        config_names: &["rtl8761cu_config.bin"],
    },
    RtkChipSpec {
        stem: "rtl8723b",
        fw_names: &["rtl8723b_fw.bin"],
        config_names: &["rtl8723b_config.bin"],
    },
    RtkChipSpec {
        stem: "rtl8723d",
        fw_names: &["rtl8723d_fw.bin"],
        config_names: &["rtl8723d_config.bin"],
    },
    RtkChipSpec {
        stem: "rtl8821a",
        fw_names: &["rtl8821a_fw.bin"],
        config_names: &["rtl8821a_config.bin"],
    },
    RtkChipSpec {
        stem: "rtl8821c",
        fw_names: &["rtl8821c_fw.bin"],
        config_names: &["rtl8821c_config.bin"],
    },
    RtkChipSpec {
        stem: "rtl8822b",
        fw_names: &["rtl8822b_fw.bin"],
        config_names: &["rtl8822b_config.bin"],
    },
    RtkChipSpec {
        stem: "rtl8822c",
        fw_names: &["rtl8822cu_fw.bin", "rtl8822c_fw.bin"],
        config_names: &["rtl8822cu_config.bin", "rtl8822c_config.bin"],
    },
    RtkChipSpec {
        stem: "rtl8852a",
        fw_names: &["rtl8852au_fw.bin", "rtl8852a_fw.bin"],
        config_names: &["rtl8852au_config.bin", "rtl8852a_config.bin"],
    },
    RtkChipSpec {
        stem: "rtl8852b",
        fw_names: &["rtl8852bu_fw.bin", "rtl8852b_fw.bin"],
        config_names: &["rtl8852bu_config.bin", "rtl8852b_config.bin"],
    },
    RtkChipSpec {
        stem: "rtl8852c",
        fw_names: &["rtl8852cu_fw.bin", "rtl8852c_fw.bin"],
        config_names: &["rtl8852cu_config.bin", "rtl8852c_config.bin"],
    },
];

/// Returns `true` for any `0BDA:*` USB Bluetooth HCI dongle (no hardcoded PID allowlist).
pub fn is_rtk_usb_dongle(vendor: u16, product: u16) -> bool {
    vendor == RTK_VENDOR_ID && product != 0
}

pub fn has_valid_rtk_fw_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 16 && &bytes[..8] == RTK_FW_MAGIC
}

pub fn has_valid_rtk_config_magic(bytes: &[u8]) -> bool {
    bytes.len() >= 6 && bytes[..4] == RTK_CONFIG_MAGIC
}

/// Stage matching `*fw*` and `*config*` blobs from local DriverStore directories into `dest_dir`.
/// Strictly verifies magic headers before copying and never leaves the local filesystem.
pub fn stage_driverstore_firmware(
    source_dirs: &[PathBuf],
    dest_dir: &Path,
) -> Result<Vec<PathBuf>, RtkFirmwareError> {
    fs::create_dir_all(dest_dir).map_err(|e| RtkFirmwareError::Io(e.to_string()))?;
    let mut staged = Vec::new();

    for root in source_dirs {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            let low = name.to_ascii_lowercase();
            if !(low.ends_with(".bin") || low.ends_with(".dll")) {
                continue;
            }
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };

            let is_fw = has_valid_rtk_fw_magic(&bytes);
            let is_cfg = low.contains("config") && has_valid_rtk_config_magic(&bytes);
            if !is_fw && !is_cfg {
                continue;
            }

            for spec in RTK_DRIVERSTORE_CHIPS {
                if !low.contains(spec.stem) {
                    continue;
                }
                let targets = if is_fw {
                    spec.fw_names
                } else {
                    spec.config_names
                };
                for target_name in targets {
                    let dst = dest_dir.join(target_name);
                    if !dst.exists() {
                        fs::write(&dst, &bytes)
                            .map_err(|e| RtkFirmwareError::Io(e.to_string()))?;
                        staged.push(dst);
                    }
                }
            }
        }
    }
    Ok(staged)
}

/// Parse `HCI_OP_RTK_READ_ROM_VERSION` (`0xFC6D`) Command Complete return parameters `[status, rom_ver]`.
pub fn parse_rtk_rom_version(params: &[u8]) -> Option<u8> {
    if params.len() >= 2 && params[0] == 0x00 {
        Some(params[1])
    } else {
        None
    }
}

/// Select the exact `0BDA` chip firmware spec from controller LMP subversion, ROM version, and USB PID.
pub fn select_rtk_chip_spec(
    lmp_subversion: u16,
    rom_version: Option<u8>,
    pid: u16,
) -> Option<&'static RtkChipSpec> {
    let stem = match lmp_subversion {
        0x8761 => {
            if pid == 0x8761 && rom_version == Some(1) {
                "rtl8761a"
            } else if rom_version.is_some_and(|r| r >= 3) || pid == 0xC82C {
                "rtl8761c"
            } else {
                "rtl8761b"
            }
        }
        0x8723 => {
            if rom_version.is_some_and(|r| r >= 2) || pid == 0xD723 {
                "rtl8723d"
            } else {
                "rtl8723b"
            }
        }
        0x8821 => {
            if rom_version.is_some_and(|r| r >= 2) {
                "rtl8821c"
            } else {
                "rtl8821a"
            }
        }
        0x8822 => {
            if rom_version.is_some_and(|r| r >= 3) {
                "rtl8822c"
            } else {
                "rtl8822b"
            }
        }
        0x8852 => match rom_version {
            Some(2) => "rtl8852b",
            Some(3) => "rtl8852c",
            _ => "rtl8852a",
        },
        _ => match pid {
            0xB761 | 0x8771 | 0xA761 => "rtl8761b",
            0x8761 => "rtl8761a",
            0xD723 => "rtl8723d",
            0xB820 | 0xC820 => "rtl8821c",
            _ => return None,
        },
    };
    RTK_DRIVERSTORE_CHIPS.iter().find(|s| s.stem == stem)
}

/// Extract the ROM-specific patch payload from an epatch image (magic header `b"Realtech"`), or return
/// the raw validated firmware image when it is a single-entry blob.
pub fn extract_rtk_epatch_for_rom(
    fw: &[u8],
    rom_version: Option<u8>,
) -> Result<Vec<u8>, RtkFirmwareError> {
    if !has_valid_rtk_fw_magic(fw) {
        return Err(RtkFirmwareError::InvalidHeader);
    }
    // Check if the blob has the standard epatch footer (`51 FD 52 B9`).
    let has_epatch_footer = fw.len() >= 22 && fw[fw.len() - 4..] == RTK_EPATCH_SIG_END;
    if !has_epatch_footer {
        return Ok(fw.to_vec());
    }
    let Some(rom_ver) = rom_version else {
        return Err(RtkFirmwareError::MissingRomVersion);
    };
    let num_patches = usize::from(u16::from_le_bytes([fw[12], fw[13]]));
    let table_end = 14usize.saturating_add(num_patches.saturating_mul(8));
    if num_patches == 0 || num_patches > 64 || table_end > fw.len() {
        return Err(RtkFirmwareError::InvalidHeader);
    }
    let want_chip_id = u16::from(rom_ver).saturating_add(1);
    let fw_ver = &fw[8..12];
    for i in 0..num_patches {
        let chip_off = 14 + i * 2;
        let len_off = 14 + num_patches * 2 + i * 2;
        let ptr_off = 14 + num_patches * 4 + i * 4;
        let chip_id = u16::from_le_bytes([fw[chip_off], fw[chip_off + 1]]);
        if chip_id != want_chip_id {
            continue;
        }
        let patch_len = usize::from(u16::from_le_bytes([fw[len_off], fw[len_off + 1]]));
        let patch_offset = u32::from_le_bytes([
            fw[ptr_off],
            fw[ptr_off + 1],
            fw[ptr_off + 2],
            fw[ptr_off + 3],
        ]) as usize;
        if patch_len < 4 || patch_offset.saturating_add(patch_len) > fw.len() {
            return Err(RtkFirmwareError::InvalidHeader);
        }
        let mut out = fw[patch_offset..patch_offset + patch_len].to_vec();
        let tail_start = out.len() - 4;
        out[tail_start..].copy_from_slice(fw_ver);
        return Ok(out);
    }
    Err(RtkFirmwareError::NoMatchingRomPatch {
        rom_version: rom_ver,
    })
}

/// Load the chip- and ROM-matched `0BDA` firmware (and optional matching config) from `fw_dir`.
/// Never picks an unrelated chip's files by directory order.
pub fn load_rtk_firmware_for_chip(
    fw_dir: &Path,
    lmp_subversion: u16,
    rom_version: Option<u8>,
    pid: u16,
) -> Result<(Vec<u8>, Option<Vec<u8>>), RtkFirmwareError> {
    let spec = select_rtk_chip_spec(lmp_subversion, rom_version, pid)
        .ok_or(RtkFirmwareError::UnsupportedChip {
            lmp_subversion,
            pid,
        })?;
    let mut fw_raw = None;
    for name in spec.fw_names {
        let p = fw_dir.join(name);
        if p.is_file() {
            let data = fs::read(&p).map_err(|e| RtkFirmwareError::Io(e.to_string()))?;
            if has_valid_rtk_fw_magic(&data) {
                fw_raw = Some(data);
                break;
            }
        }
    }
    let fw_raw = fw_raw.ok_or_else(|| RtkFirmwareError::MissingFirmware {
        chip: spec.stem.to_string(),
    })?;
    let fw_patch = extract_rtk_epatch_for_rom(&fw_raw, rom_version)?;

    let mut cfg_raw = None;
    for name in spec.config_names {
        let p = fw_dir.join(name);
        if p.is_file() {
            if let Ok(data) = fs::read(&p) {
                if has_valid_rtk_config_magic(&data) {
                    cfg_raw = Some(data);
                    break;
                }
            }
        }
    }
    Ok((fw_patch, cfg_raw))
}

/// Compiled-in `(stem, firmware, config)` images; see `firmware/README.md` for source and licence.
const BUNDLED_RTK_FIRMWARE: &[(&str, &[u8], &[u8])] = &[(
    "rtl8761b",
    include_bytes!("../firmware/rtl8761bu_fw.bin"),
    include_bytes!("../firmware/rtl8761bu_config.bin"),
)];

/// Compiled-in firmware (and config) for `stem`, if this build bundles one.
pub fn bundled_rtk_firmware(stem: &str) -> Option<(&'static [u8], &'static [u8])> {
    BUNDLED_RTK_FIRMWARE
        .iter()
        .find(|(s, _, _)| *s == stem)
        .map(|(_, fw, cfg)| (*fw, *cfg))
}

/// Like [`load_rtk_firmware_for_chip`], but falls back to the compiled-in image when `fw_dir` has no
/// firmware for the matched chip. Local files always take precedence.
pub fn load_rtk_firmware_or_bundled(
    fw_dir: &Path,
    lmp_subversion: u16,
    rom_version: Option<u8>,
    pid: u16,
) -> Result<(Vec<u8>, Option<Vec<u8>>), RtkFirmwareError> {
    match load_rtk_firmware_for_chip(fw_dir, lmp_subversion, rom_version, pid) {
        Err(RtkFirmwareError::MissingFirmware { chip }) => {
            let Some((fw, cfg)) = bundled_rtk_firmware(&chip) else {
                return Err(RtkFirmwareError::MissingFirmware { chip });
            };
            let patch = extract_rtk_epatch_for_rom(fw, rom_version)?;
            let cfg = has_valid_rtk_config_magic(cfg).then(|| cfg.to_vec());
            Ok((patch, cfg))
        }
        other => other,
    }
}

/// Fragment a combined firmware (+ optional config) image into `0xFC20` HCI download payloads.
/// Follows Linux `drivers/bluetooth/btrtl.c`:
/// - `frag_num = len / 252 + 1` (exact 252-byte multiples emit a final 0-byte terminator chunk with bit 7 set).
/// - Index increments `0..=0x7f` and wraps to `1` (never `0`), with bit 7 (`0x80`) ORed on the final chunk.
pub fn build_rtk_download_chunks(fw_plus_config: &[u8]) -> Vec<Vec<u8>> {
    if fw_plus_config.is_empty() {
        return Vec::new();
    }
    let frag_num = fw_plus_config.len() / RTK_FRAGMENT_MAX_LEN + 1;
    let mut out = Vec::with_capacity(frag_num);
    let mut idx_seq: u8 = 0;
    for i in 0..frag_num {
        let start = i * RTK_FRAGMENT_MAX_LEN;
        let end = (start + RTK_FRAGMENT_MAX_LEN).min(fw_plus_config.len());
        let chunk = if start < fw_plus_config.len() {
            &fw_plus_config[start..end]
        } else {
            &[]
        };
        let mut idx = idx_seq;
        if i + 1 == frag_num {
            idx |= 0x80;
        }
        let mut payload = Vec::with_capacity(1 + chunk.len());
        payload.push(idx);
        payload.extend_from_slice(chunk);
        out.push(payload);
        idx_seq = idx_seq.wrapping_add(1);
        if idx_seq > 0x7F {
            idx_seq = 1;
        }
    }
    out
}

/// Frame every `0BDA` download chunk inside a complete `HCI_OP_RTK_DOWNLOAD` (`0xFC20`) HCI command
/// (`[0x20, 0xFC, param_len, index, payload...]`) and strictly verify each chunk's controller
/// Command Complete status (`0x00`) and echoed index byte.
pub fn download_rtk_firmware_with<F>(
    fw_plus_config: &[u8],
    mut send_hci_cmd: F,
) -> Result<usize, String>
where
    F: FnMut(&[u8]) -> Result<Vec<u8>, String>,
{
    let chunks = build_rtk_download_chunks(fw_plus_config);
    if chunks.is_empty() {
        return Err("蓝牙固件内容为空".to_string());
    }
    let total = chunks.len();
    for (seq, chunk) in chunks.iter().enumerate() {
        let framed = encode_hci_command(HCI_OP_RTK_DOWNLOAD, chunk);
        let resp = send_hci_cmd(&framed)
            .map_err(|e| format!("蓝牙固件分片 {}/{total} 发送失败：{e}", seq + 1))?;
        let Some(&status) = resp.first() else {
            return Err(format!("蓝牙固件分片 {}/{total} 未返回状态码", seq + 1));
        };
        if status != 0x00 {
            return Err(format!(
                "蓝牙固件分片 {}/{total} 控制器拒绝 (status=0x{status:02X})",
                seq + 1
            ));
        }
        let Some(&ack_idx) = resp.get(1) else {
            return Err(format!(
                "蓝牙固件分片 {}/{total} 响应缺少确认索引字节",
                seq + 1
            ));
        };
        if (ack_idx & 0x7F) != (chunk[0] & 0x7F) {
            return Err(format!(
                "蓝牙固件分片 {}/{total} 索引不匹配 (expected=0x{:02X}, got=0x{ack_idx:02X})",
                seq + 1,
                chunk[0]
            ));
        }
    }
    Ok(total)
}
