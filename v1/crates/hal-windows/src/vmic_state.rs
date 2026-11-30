//! What a remote-mic take changed on the system, kept on disk until it is undone.
//!
//! A take switches the default recording device to the virtual mic and holds other apps' audio
//! on the virtual mic's input off. Both are undone when the take ends; this record survives a
//! crash, a kill or an upgrade in the middle of a take so the next start can undo them.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// File name of the record inside the app's config directory.
pub const STATE_FILE: &str = "virtual-mic-restore.json";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct VmicState {
    /// Default recording roles switched to the virtual mic: (role, original endpoint id).
    #[serde(default)]
    pub capture_roles: Vec<(u32, String)>,
    /// The virtual mic's recording endpoint those roles were switched to.
    #[serde(default)]
    pub capture_target: Option<String>,
    /// Other apps' sessions muted on the virtual mic's input: (render endpoint id, session id).
    #[serde(default)]
    pub muted_sessions: Vec<(String, String)>,
}

impl VmicState {
    pub fn is_empty(&self) -> bool {
        self.capture_roles.is_empty() && self.muted_sessions.is_empty()
    }
}

/// The record and where it lives (`None`: not persisted, e.g. in tests or the CLI).
#[derive(Debug, Default)]
pub struct StateStore {
    path: Mutex<Option<PathBuf>>,
    state: Mutex<VmicState>,
}

impl StateStore {
    /// Point the store at `config_dir` and return what an earlier run left behind.
    pub fn open(&self, config_dir: &Path) -> VmicState {
        let path = config_dir.join(STATE_FILE);
        let left = std::fs::read(&path)
            .ok()
            .and_then(|b| serde_json::from_slice::<VmicState>(&b).ok())
            .unwrap_or_default();
        *self.path.lock().unwrap() = Some(path);
        *self.state.lock().unwrap() = left.clone();
        left
    }

    pub fn get(&self) -> VmicState {
        self.state.lock().unwrap().clone()
    }

    /// Change the record and write it out (an empty record removes the file).
    pub fn update(&self, f: impl FnOnce(&mut VmicState)) {
        let mut state = self.state.lock().unwrap();
        let before = state.clone();
        f(&mut state);
        if *state == before {
            return;
        }
        if let Some(path) = self.path.lock().unwrap().as_ref() {
            if state.is_empty() {
                let _ = std::fs::remove_file(path);
            } else if let Ok(json) = serde_json::to_vec_pretty(&*state) {
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                let tmp = path.with_extension("json.tmp");
                if std::fs::write(&tmp, json).is_ok() {
                    let _ = std::fs::rename(&tmp, path);
                }
            }
        }
    }

    /// The config directory this store writes into.
    pub fn config_dir(&self) -> Option<PathBuf> {
        self.path.lock().unwrap().as_ref().and_then(|p| p.parent().map(Path::to_path_buf))
    }
}

/// Append one line to `<config>/logs/voice.log` (shared with the app's voice log, same 512 KiB cap).
pub fn append_voice_log(config_dir: &Path, line: &str) {
    let dir = config_dir.join("logs");
    let path = dir.join("voice.log");
    let _ = std::fs::create_dir_all(&dir);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() >= 512 * 1024) {
        let _ = std::fs::rename(&path, path.with_extension("log.1"));
    }
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        use std::io::Write;
        let _ = writeln!(f, "{ts:.3} {line}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_survives_a_restart_and_disappears_once_undone() {
        let dir = std::env::temp_dir().join(format!("rh-vmic-state-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = StateStore::default();
        assert_eq!(store.open(&dir), VmicState::default());
        store.update(|s| {
            s.capture_roles = vec![(0, "{mic}".into()), (2, "{mic}".into())];
            s.capture_target = Some("{cable-out}".into());
            s.muted_sessions.push(("{cable-in}".into(), "app-session".into()));
        });
        assert!(dir.join(STATE_FILE).exists());

        // A new run (after a crash) finds what has to be undone.
        let next = StateStore::default();
        let left = next.open(&dir);
        assert_eq!(left.capture_roles.len(), 2);
        assert_eq!(left.capture_target.as_deref(), Some("{cable-out}"));
        assert_eq!(left.muted_sessions, vec![("{cable-in}".to_string(), "app-session".to_string())]);

        next.update(|s| *s = VmicState::default());
        assert!(!dir.join(STATE_FILE).exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn voice_log_lines_are_appended_with_a_timestamp() {
        let dir = std::env::temp_dir().join(format!("rh-vmic-log-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        append_voice_log(&dir, "vmic take a");
        append_voice_log(&dir, "vmic take b");
        let text = std::fs::read_to_string(dir.join("logs").join("voice.log")).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines[1].ends_with(" vmic take b"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
