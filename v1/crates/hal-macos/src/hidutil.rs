//! Safe macOS `hidutil` key-suppression builder & RAII restore guard.
//!
//! Converts canonical `hid:<page>:<usage>` trigger codes to macOS IOHID 64-bit usage IDs
//! mapped to `0x700000000` (Keyboard NoEvent) scoped strictly to the target remote's VID/PID.

use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::process::Command;
use thiserror::Error;

pub const HID_NO_EVENT: u64 = 0x7_0000_0000;

#[derive(Debug, Error)]
pub enum HidUtilError {
    #[error("hidutil invocation failed: {0}")]
    Command(String),
}

/// Parse `"hid:<page>:<usage>"` into macOS 64-bit HID usage (`(page << 32) | usage`).
pub fn trigger_to_mac_usage(trigger: &str) -> Option<u64> {
    let rest = trigger.strip_prefix("hid:")?;
    let (page_s, usage_s) = rest.split_once(':')?;
    let page: u64 = page_s.parse().ok()?;
    let usage: u64 = usage_s.parse().ok()?;
    if !matches!(page, 7 | 9 | 12) || usage == 0 || usage > 0xFFFF {
        return None;
    }
    Some((page << 32) | usage)
}

/// Build the JSON payload passed to `hidutil property --matching <m> --set <payload>`.
pub fn build_suppression_payload(triggers: &[String]) -> Value {
    let mut unique = BTreeSet::new();
    for t in triggers {
        if let Some(u) = trigger_to_mac_usage(t) {
            unique.insert(u);
        }
    }
    let mappings: Vec<Value> = unique
        .into_iter()
        .map(|src| {
            json!({
                "HIDKeyboardModifierMappingSrc": src,
                "HIDKeyboardModifierMappingDst": HID_NO_EVENT,
            })
        })
        .collect();
    json!({ "UserKeyMapping": mappings })
}

pub fn build_matching_filter(vendor: u16, product: u16) -> Value {
    json!({
        "VendorID": vendor,
        "ProductID": product,
    })
}

/// Apply or clear `hidutil` mappings for one specific `(vendor, product)` pair.
pub fn apply_hidutil_suppression(
    vendor: u16,
    product: u16,
    triggers: &[String],
) -> Result<(), HidUtilError> {
    let matching = build_matching_filter(vendor, product).to_string();
    let payload = build_suppression_payload(triggers).to_string();
    let status = Command::new("/usr/bin/hidutil")
        .args(["property", "--matching", &matching, "--set", &payload])
        .status()
        .map_err(|e| HidUtilError::Command(e.to_string()))?;
    if !status.success() {
        return Err(HidUtilError::Command(format!("exit status {status}")));
    }
    Ok(())
}

/// RAII guard that automatically clears `UserKeyMapping` on drop so original remote keys
/// are never left suppressed after exit or crash recovery.
pub struct SuppressionGuard {
    vendor: u16,
    product: u16,
    active: bool,
}

impl SuppressionGuard {
    pub fn new(vendor: u16, product: u16) -> Self {
        Self {
            vendor,
            product,
            active: false,
        }
    }

    pub fn update(&mut self, triggers: &[String]) -> Result<(), HidUtilError> {
        apply_hidutil_suppression(self.vendor, self.product, triggers)?;
        self.active = !triggers.is_empty();
        Ok(())
    }

    pub fn clear(&mut self) -> Result<(), HidUtilError> {
        if self.active {
            apply_hidutil_suppression(self.vendor, self.product, &[])?;
            self.active = false;
        }
        Ok(())
    }
}

impl Drop for SuppressionGuard {
    fn drop(&mut self) {
        let _ = self.clear();
    }
}
