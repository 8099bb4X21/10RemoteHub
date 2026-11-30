//! Live `nusb` USB Bluetooth HCI dongle discovery & `0BDA:*` DriverStore firmware staging helper.

use crate::hci_proto::{
    is_known_external_bt_dongle, is_known_integrated_bt_device, is_usb_bluetooth_hci,
};
use crate::rtk_firmware::is_rtk_usb_dongle;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredBtDongle {
    pub vendor: u16,
    pub product: u16,
    pub is_rtk: bool,
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance_id: Option<String>,
    /// Windows only: who drives the dongle now. `direct` (WinUSB, the app can use it), `system`
    /// (the Windows Bluetooth driver; switch it to use it here) or `failed` (the Windows driver
    /// did not load, e.g. problem 31 on clone `0A12:0001` sticks; switching still works).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
}

/// Shared USB BT HCI candidate predicate used by BOTH `UsbHciLink::open_external` and settings
/// `scan_usb_bt_dongles_readonly` (R6-18, R7-15) so Windows whole-device WinUSB composite adapters
/// (`class=0x00/0xEF` with empty `interfaces()` in `nusb 0.1.14`) are never dropped in settings!
pub fn is_candidate_usb_bt_device(info: &nusb::DeviceInfo, removable: Option<bool>) -> bool {
    is_usb_bluetooth_hci(info.class(), info.subclass(), info.protocol())
        || info
            .interfaces()
            .any(|i| is_usb_bluetooth_hci(i.class(), i.subclass(), i.protocol()))
        || ((info.class() == 0x00 || info.class() == 0xEF)
            && info.interfaces().next().is_none()
            && (is_known_external_bt_dongle(info.vendor_id(), info.product_id())
                || removable == Some(true)))
}

/// Read-only scan for attached external USB Bluetooth HCI dongles (`Class E0 / SubClass 01 / Protocol 01`).
/// Filters out known built-in motherboard/combo radios and fixed internal USB ports so settings UI
/// never offers to hijack the host's built-in Bluetooth controller.
pub fn scan_usb_bt_dongles_readonly() -> Vec<DiscoveredBtDongle> {
    let Ok(iter) = nusb::list_devices() else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for info in iter {
        let vid = info.vendor_id();
        let pid = info.product_id();
        if is_known_integrated_bt_device(vid, pid) {
            continue;
        }
        #[cfg(target_os = "linux")]
        let removable = std::fs::read_to_string(info.sysfs_path().join("removable"))
            .ok()
            .and_then(|raw| match raw.trim() {
                "removable" => Some(true),
                "fixed" => Some(false),
                _ => None,
            });
        #[cfg(not(target_os = "linux"))]
        let removable: Option<bool> = None;
        if removable == Some(false) {
            continue;
        }
        if !is_candidate_usb_bt_device(&info, removable) {
            continue;
        }
        // Apply the exact external-dongle eligibility rule used by `select_external_hci_device`
        // (`open_external`) so settings UI NEVER offers an unverified adapter that `open_external`
        // would subsequently refuse (R8-09)!
        if !(is_known_external_bt_dongle(vid, pid) || removable == Some(true)) {
            continue;
        }
        found.push(DiscoveredBtDongle {
            vendor: vid,
            product: pid,
            is_rtk: is_rtk_usb_dongle(vid, pid),
            label: format!("USB 蓝牙棒 ({vid:04X}:{pid:04X})"),
            instance_id: None,
            mode: None,
        });
    }
    found
}

/// `(class, subclass, protocol)` of every alt setting in one USB configuration descriptor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbConfigSummary {
    pub value: u8,
    pub interface_classes: Vec<(u8, u8, u8)>,
}

/// macOS has no driver for third-party HCI dongles such as `0BDA:8771`, so nobody selects their
/// configuration: the device stays unconfigured, no interface nubs exist and claiming fails with
/// "interface not found". Returns the configuration value worth selecting, only when every guard holds:
/// a known external dongle (never an integrated radio), currently unconfigured, exactly one
/// configuration, that configuration exposes an HCI interface (`E0/01/01`) and no HID (`03`) interface.
/// HID receivers are excluded on purpose: re-configuring a device the HID stack owns is what
/// triggered the IOHIDFamily panic fixed in `feacc7d`.
pub fn dongle_configuration_to_select(
    vid: u16,
    pid: u16,
    active_configured: bool,
    configs: &[UsbConfigSummary],
) -> Option<u8> {
    if active_configured
        || is_known_integrated_bt_device(vid, pid)
        || !is_known_external_bt_dongle(vid, pid)
    {
        return None;
    }
    let [only] = configs else {
        return None;
    };
    let has_hci = only
        .interface_classes
        .iter()
        .any(|&(c, s, p)| is_usb_bluetooth_hci(c, s, p));
    let has_hid = only.interface_classes.iter().any(|&(c, _, _)| c == 0x03);
    (only.value != 0 && has_hci && !has_hid).then_some(only.value)
}
