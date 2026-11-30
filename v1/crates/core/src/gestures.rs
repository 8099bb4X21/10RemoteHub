//! Deterministic gesture recognizer (single / double / long) and bounded hold trackers.
//!
//! Completely decoupled from any GUI event loop or OS timer: callers feed `(down, now_ms)`
//! and poll `tick(now_ms)` / `next_deadline_ms()`.

use crate::model::{Action, HoldMode};
use std::collections::BTreeMap;

pub const DOUBLE_INTERVAL_MS: u64 = 280;
pub const LONG_PRESS_MS: u64 = 550;
pub const REPEAT_INITIAL_DELAY_MS: u64 = 360;
pub const DEFAULT_HOLD_TIMEOUT_MS: u64 = 60_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GestureEvent {
    Triggered(Action),
    Released(Action),
    RepeatStart(Action),
    RepeatStop,
}

/// Per-button gesture state machine matching v0.3.x behavior without floating-point drift,
/// extended so `Action::RepeatSingle` on long-press coexists cleanly with double-click.
#[derive(Debug, Clone)]
pub struct KeyGesture {
    single_action: Action,
    double_action: Action,
    long_action: Action,
    holding: bool,
    awaiting_second: bool,
    long_fired: bool,
    from_long: bool,
    active_repeat: bool,
    active_hold: Option<Action>,
    single_deadline_ms: Option<u64>,
    long_deadline_ms: Option<u64>,
}

impl KeyGesture {
    pub fn new(single_action: Action, double_action: Action, long_action: Action) -> Self {
        Self {
            single_action,
            double_action,
            long_action,
            holding: false,
            awaiting_second: false,
            long_fired: false,
            from_long: false,
            active_repeat: false,
            active_hold: None,
            single_deadline_ms: None,
            long_deadline_ms: None,
        }
    }

    pub fn needed(double_action: &Action, long_action: &Action) -> bool {
        !double_action.is_none()
            || (!long_action.is_none() && !matches!(long_action, Action::RepeatSingle))
    }

    pub fn is_holding(&self) -> bool {
        self.holding
    }

    pub fn is_idle(&self) -> bool {
        !self.holding
            && !self.awaiting_second
            && !self.active_repeat
            && self.active_hold.is_none()
            && self.single_deadline_ms.is_none()
            && self.long_deadline_ms.is_none()
    }

    pub fn matches_actions(&self, single: &Action, double: &Action, long: &Action) -> bool {
        &self.single_action == single
            && &self.double_action == double
            && &self.long_action == long
    }

    fn long_delay_ms(&self) -> u64 {
        if matches!(self.long_action, Action::RepeatSingle) {
            REPEAT_INITIAL_DELAY_MS
        } else {
            LONG_PRESS_MS
        }
    }

    pub fn next_deadline_ms(&self) -> Option<u64> {
        match (self.single_deadline_ms, self.long_deadline_ms) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (Some(a), None) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    pub fn handle(&mut self, down: bool, now_ms: u64) -> Vec<GestureEvent> {
        let mut out = Vec::new();
        if down {
            if self.awaiting_second {
                let action = self.double_action.clone();
                self.reset(&mut out);
                self.holding = true;
                self.long_fired = true; // second down consumes this click
                self.fire(action, &mut out);
                return out;
            }
            if self.holding {
                return out;
            }
            self.holding = true;
            // Always arm long timer so holding past threshold on an unassigned long action
            // never accidentally falls back to single tap, and RepeatSingle starts promptly.
            self.long_deadline_ms = Some(now_ms.saturating_add(self.long_delay_ms()));
            return out;
        }

        if !self.holding {
            return out;
        }
        self.holding = false;
        self.release_hold(&mut out);
        self.long_deadline_ms = None;

        if self.long_fired {
            self.reset(&mut out);
        } else if !self.double_action.is_none() {
            self.awaiting_second = true;
            self.single_deadline_ms = Some(now_ms.saturating_add(DOUBLE_INTERVAL_MS));
        } else {
            let action = self.single_action.clone();
            self.reset(&mut out);
            self.fire(action, &mut out);
        }
        out
    }

    pub fn tick(&mut self, now_ms: u64) -> Vec<GestureEvent> {
        let mut out = Vec::new();
        if let Some(deadline) = self.long_deadline_ms {
            if now_ms >= deadline {
                self.long_deadline_ms = None;
                self.long_fired = true;
                self.awaiting_second = false;
                self.single_deadline_ms = None;
                if matches!(self.long_action, Action::RepeatSingle) {
                    if !self.single_action.is_none() {
                        self.active_repeat = true;
                        out.push(GestureEvent::RepeatStart(self.single_action.clone()));
                    }
                } else if !self.long_action.is_none() {
                    self.from_long = true;
                    let action = self.long_action.clone();
                    self.fire(action, &mut out);
                }
            }
        }
        if let Some(deadline) = self.single_deadline_ms {
            if now_ms >= deadline {
                self.single_deadline_ms = None;
                let action = self.single_action.clone();
                self.reset(&mut out);
                self.fire(action, &mut out);
            }
        }
        out
    }

    pub fn cancel(&mut self) -> Vec<GestureEvent> {
        let mut out = Vec::new();
        self.reset(&mut out);
        out
    }

    fn fire(&mut self, action: Action, out: &mut Vec<GestureEvent>) {
        let held = matches!(
            &action,
            Action::Hold {
                target: HoldMode::Hold,
                ..
            }
        ) || (self.from_long && matches!(&action, Action::CheatSheet));
        if held {
            self.active_hold = Some(action.clone());
        }
        out.push(GestureEvent::Triggered(action));
        // Delayed single fires after physical release: pair down + up immediately.
        if held && !self.holding {
            self.release_hold(out);
        }
    }

    fn release_hold(&mut self, out: &mut Vec<GestureEvent>) {
        if let Some(action) = self.active_hold.take() {
            out.push(GestureEvent::Released(action));
        }
        if self.active_repeat {
            self.active_repeat = false;
            out.push(GestureEvent::RepeatStop);
        }
    }

    fn reset(&mut self, out: &mut Vec<GestureEvent>) {
        self.release_hold(out);
        self.single_deadline_ms = None;
        self.long_deadline_ms = None;
        self.holding = false;
        self.awaiting_second = false;
        self.long_fired = false;
        self.from_long = false;
        self.active_repeat = false;
    }
}

/// Bounded ownership tracker for held modifier chords or mouse buttons.
/// Guarantees every held key/button expires after `timeout_ms` or releases cleanly on shutdown.
#[derive(Debug, Default, Clone)]
pub struct HoldTracker<T: Clone + Eq> {
    active: BTreeMap<String, (T, u64)>,
}

impl<T: Clone + Eq> HoldTracker<T> {
    pub fn new() -> Self {
        Self {
            active: BTreeMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.active.is_empty()
    }

    pub fn owned(&self, owner: &str) -> bool {
        self.active.contains_key(owner)
    }

    pub fn hold(&mut self, owner: impl Into<String>, value: T, now_ms: u64, timeout_ms: u64) {
        self.active
            .insert(owner.into(), (value, now_ms.saturating_add(timeout_ms)));
    }

    pub fn release(&mut self, owner: &str) -> Option<T> {
        self.active.remove(owner).map(|(v, _)| v)
    }

    /// Returns `Some(released)` if the owner was already held (toggle off), or `None` after holding (toggle on).
    pub fn toggle(
        &mut self,
        owner: impl Into<String>,
        value: T,
        now_ms: u64,
        timeout_ms: u64,
    ) -> Option<T> {
        let key = owner.into();
        if let Some((old, _)) = self.active.remove(&key) {
            Some(old)
        } else {
            self.active
                .insert(key, (value, now_ms.saturating_add(timeout_ms)));
            None
        }
    }

    pub fn expire_due(&mut self, now_ms: u64) -> Vec<(String, T)> {
        let expired_keys: Vec<String> = self
            .active
            .iter()
            .filter(|(_, (_, deadline))| *deadline <= now_ms)
            .map(|(k, _)| k.clone())
            .collect();
        let mut released = Vec::with_capacity(expired_keys.len());
        for k in expired_keys {
            if let Some((val, _)) = self.active.remove(&k) {
                released.push((k, val));
            }
        }
        released
    }

    pub fn release_all(&mut self) -> Vec<(String, T)> {
        let entries = std::mem::take(&mut self.active);
        entries.into_iter().map(|(k, (v, _))| (k, v)).collect()
    }
}
