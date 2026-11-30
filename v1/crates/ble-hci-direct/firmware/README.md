# Bundled `0BDA:*` USB Bluetooth controller firmware

These files are compiled into `remotehub-ble-hci-direct` (`include_bytes!`) as the fallback firmware
source for external `0BDA:8771`-class dongles (8761B chip) on machines without a vendor driver
(macOS, Linux without `linux-firmware`, Windows without a DriverStore copy). A local copy in
`<config>/firmware/` (including Windows DriverStore staging) always takes precedence.

| File | SHA-256 |
|---|---|
| `rtl8761bu_fw.bin` | `1d7a9597349ad89344fa16c1913d3e39e9a12e966e417ca16871bc79bbe59edb` |
| `rtl8761bu_config.bin` | `6c28a3f07c6a30ed208c4b64862a23f02b7d93543ea980edd24df16bab45095f` |

- Source: `linux-firmware` (`rtl_bt/rtl8761bu_fw.bin`, `rtl_bt/rtl8761bu_config.bin`), taken unmodified
  from Ubuntu 22.04 package `linux-firmware 20220329.git681281e4-0ubuntu3.40`. Upstream `WHENCE`:
  "Found in vendor driver, 20200806_LINUX_BT_DRIVER_RTL8761B_COEX_v0202.zip".
- Format: epatch v1 (`Realtech` header, 2 ROM patches for chip ids 1/2, project id 14, extension
  signature `51 04 FD 77`).
- Licence: redistributable in unmodified binary form, see `LICENCE.rtlwifi_firmware.txt`. The notice is
  shipped with every installer as `resources/NOTICE-bt-dongle-firmware.txt`. Do not modify, patch or
  disassemble these files.
