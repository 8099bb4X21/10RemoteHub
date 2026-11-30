//! Safe macOS Shortcuts runner (`/usr/bin/shortcuts run <name>`).

use remotehub_core::model::MAX_SHORTCUT_NAME_LENGTH;
use std::process::{Command, Stdio};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ShortcutError {
    #[error("invalid shortcut name")]
    InvalidName,
    #[error("shortcuts runner failed: {0}")]
    Exec(String),
}

pub fn validate_shortcut_name(name: &str) -> Result<&str, ShortcutError> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || name.chars().count() > MAX_SHORTCUT_NAME_LENGTH
        || name.chars().any(|c| (c as u32) < 32)
    {
        return Err(ShortcutError::InvalidName);
    }
    Ok(name)
}

/// Run `/usr/bin/shortcuts run <name>` without going through a shell and without blocking
/// the runtime engine mutex on long-running interactive shortcuts (reaped asynchronously).
pub fn launch_mac_shortcut(name: &str) -> Result<(), ShortcutError> {
    let valid = validate_shortcut_name(name)?;
    let mut child = Command::new("/usr/bin/shortcuts")
        .args(["run", valid])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| ShortcutError::Exec(e.to_string()))?;

    // Only check immediate launch failure without sleeping hundreds of milliseconds under the engine lock.
    match child.try_wait() {
        Ok(Some(status)) => {
            if status.success() {
                return Ok(());
            }
            let mut err_buf = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                let _ = std::io::Read::read_to_string(&mut stderr, &mut err_buf);
            }
            let detail = err_buf.trim();
            Err(ShortcutError::Exec(if detail.is_empty() {
                format!("快捷指令「{valid}」运行失败（退出码 {:?}）", status.code())
            } else {
                format!("快捷指令「{valid}」运行失败：{detail}")
            }))
        }
        Ok(None) => {
            // Drain stderr concurrently while waiting so verbose shortcuts NEVER deadlock on a full pipe,
            // while keeping macro cancellation and HID responsiveness instant.
            let _ = std::thread::Builder::new()
                .name("remotehub-shortcut-reap".to_string())
                .spawn(move || {
                    if let Some(mut stderr) = child.stderr.take() {
                        let mut buf = [0u8; 4096];
                        while let Ok(n) = std::io::Read::read(&mut stderr, &mut buf) {
                            if n == 0 {
                                break;
                            }
                        }
                    }
                    let _ = child.wait();
                });
            Ok(())
        }
        Err(e) => Err(ShortcutError::Exec(e.to_string())),
    }
}
