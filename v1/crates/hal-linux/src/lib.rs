//! Linux & Android-Root HAL (`remotehub-hal-linux`).

pub mod evdev_uinput;

pub use evdev_uinput::{evdev_code_to_trigger, generate_udev_rules};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evdev_maps_standard_and_vendor_codes_and_generates_udev_rules() {
        assert_eq!(evdev_code_to_trigger(103), "hid:7:82");
        assert_eq!(evdev_code_to_trigger(115), "hid:12:233");
        assert_eq!(evdev_code_to_trigger(582), "ev:582");
        let rules = generate_udev_rules();
        assert!(rules.contains("0416"));
        assert!(rules.contains("0602"));
        assert!(rules.contains("uinput"));
    }
}
