//! Linux `evdev` (`EVIOCGRAB`) + `uinput` key translation table.
//!
//! Shared directly between Desktop Linux (`.deb` / `.AppImage`) and Android Root/Shizuku
//! enhanced daemon (`aarch64-linux-android`) for kernel-level exclusive key capture & injection.

/// Translate Linux input-event-codes (`KEY_*`) to canonical HID Page 7 / Page 12 triggers,
/// falling back to `ev:<code>` for vendor-specific keys.
pub fn evdev_code_to_trigger(code: u16) -> String {
    match code {
        1 => "hid:7:41".into(),    // KEY_ESC
        2 => "hid:7:30".into(),    // KEY_1
        3 => "hid:7:31".into(),    // KEY_2
        4 => "hid:7:32".into(),    // KEY_3
        5 => "hid:7:33".into(),    // KEY_4
        6 => "hid:7:34".into(),    // KEY_5
        7 => "hid:7:35".into(),    // KEY_6
        8 => "hid:7:36".into(),    // KEY_7
        9 => "hid:7:37".into(),    // KEY_8
        10 => "hid:7:38".into(),   // KEY_9
        11 => "hid:7:39".into(),   // KEY_0
        14 => "hid:7:42".into(),   // KEY_BACKSPACE
        28 => "hid:7:40".into(),   // KEY_ENTER
        103 => "hid:7:82".into(),  // KEY_UP
        105 => "hid:7:80".into(),  // KEY_LEFT
        106 => "hid:7:79".into(),  // KEY_RIGHT
        108 => "hid:7:81".into(),  // KEY_DOWN
        113 => "hid:12:226".into(), // KEY_MUTE
        114 => "hid:12:234".into(), // KEY_VOLUMEDOWN
        115 => "hid:12:233".into(), // KEY_VOLUMEUP
        158 => "hid:12:548".into(), // KEY_BACK
        172 => "hid:12:547".into(), // KEY_HOMEPAGE
        164 => "hid:12:205".into(), // KEY_PLAYPAUSE
        353 => "hid:12:65".into(),  // KEY_OK
        other => format!("ev:{other}"),
    }
}

/// Deterministic `70-10remotehub.rules` udev policy installed by `.deb` `postinst`
/// so non-root desktop users can access `0416:0602` and `uinput` without `sudo`.
pub fn generate_udev_rules() -> &'static str {
    concat!(
        "# 10RemoteHub USB receiver & uinput permissions (installed automatically)\n",
        "SUBSYSTEM==\"usb\", ATTR{idVendor}==\"0416\", ATTR{idProduct}==\"0602\", MODE=\"0660\", TAG+=\"uaccess\"\n",
        "SUBSYSTEM==\"hidraw\", ATTRS{idVendor}==\"0416\", ATTRS{idProduct}==\"0602\", MODE=\"0660\", TAG+=\"uaccess\"\n",
        "KERNEL==\"uinput\", SUBSYSTEM==\"misc\", MODE=\"0660\", TAG+=\"uaccess\", OPTIONS+=\"static_node=uinput\"\n",
    )
}
