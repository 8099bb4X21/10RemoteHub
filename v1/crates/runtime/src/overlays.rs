//! Interactive HUD overlay state machine: 9-Grid, Nine-Key Pinyin, Cheat Sheet, App Switcher, Toast.
//!
//! Produces serializable `HudSnapshot` payloads consumed directly by the transparent Tauri HUD window.

use remotehub_core::model::{
    Action, AppLayer, Button, GridCell, MouseAction, NineKeySpec, Profile, UiElementOp,
    all_common_actions, effective_button,
};
use remotehub_core::nine_key::{Composition, InputMode, PinyinDictionary, SYMBOLS};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::Arc;

pub const CHEAT_SHEET_AUTO_CLOSE_MS: u64 = 6_000;
pub const APP_SWITCHER_IDLE_COMMIT_MS: u64 = 1_200;
pub const APP_SWITCHER_MAX_MS: u64 = 15_000;
pub const HUD_TOAST_DURATION_MS: u64 = 2_600;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum HudSnapshot {
    Hidden,
    Grid {
        title: String,
        cells: Vec<HudGridCell>,
        selected: usize,
    },
    NineKey {
        mode_label: String,
        draft: String,
        candidates: Vec<String>,
        selected: usize,
        symbol_mode: bool,
        notice: String,
        /// Pinyin spelled by the selected candidate (v0.3.1 shows「draft · pinyin」).
        #[serde(default)]
        pinyin: String,
        /// Keypad slot just pressed (`"0"`–`"9"`), lit briefly on the HUD keypad.
        #[serde(default)]
        highlight: String,
        /// Remote key name per control slot (`left`/`right`/`confirm`/`mode`/`back`) for the hint line.
        #[serde(default)]
        key_names: BTreeMap<String, String>,
    },
    CheatSheet {
        remote_name: String,
        profile_name: String,
        entries: Vec<CheatSheetEntry>,
        /// Lets the HUD draw the remote photo with callouts from the library (v0.3.1 canvas).
        #[serde(default)]
        remote_id: String,
        #[serde(default)]
        profile_id: String,
        /// Active app layer id, empty for the global layer.
        #[serde(default)]
        layer_id: String,
    },
    AppSwitcher,
    VoiceStatus {
        label: String,
        remote_mic: bool,
        level: u8,
    },
    MouseMove {
        #[serde(default)]
        active_dir: String,
        #[serde(default)]
        left_held: bool,
        #[serde(default)]
        opener_label: String,
        #[serde(default)]
        ok_label: String,
        #[serde(default)]
        back_label: String,
    },
    Toast {
        message: String,
        is_error: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HudGridCell {
    pub index: usize,
    pub title: String,
    pub action_kind: String,
    pub empty: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheatSheetEntry {
    pub name: String,
    pub tap: String,
    pub double: String,
    pub hold: String,
    pub rect: [i32; 4], // permille 0..=1000
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverlayEffect {
    None,
    RunAction(Action),
    CommitText(String),
    AppSwitcherStep { forward: bool },
    AppSwitcherCommit,
    AppSwitcherCancel,
    Toast(String),
}

enum ActiveOverlay {
    None,
    Grid {
        title: String,
        cells: Vec<GridCell>,
        selected: usize,
    },
    NineKey {
        bindings: BTreeMap<String, String>,
        mode: InputMode,
        draft_pinyin: String,
        draft_abc: String,
        draft_number: String,
        candidates: Vec<remotehub_core::nine_key::Candidate>,
        selected: usize,
        symbol_index: Option<usize>,
        last_digit: Option<char>,
        last_tap_ms: u64,
        notice: String,
        names: BTreeMap<String, String>,
        highlight: Option<char>,
        /// Key that opened the panel when no `back` key is registered (v0.3.1 `shared_opener`):
        /// it closes the panel — on a tap when it types nothing, on a long press when it is
        /// also a registered keypad key. `None` when `back` is registered.
        exit_key: Option<String>,
        /// When the `exit_key` that is also a keypad key went down (its slot types on release).
        exit_key_down_ms: Option<u64>,
    },
    CheatSheet {
        remote_name: String,
        profile_name: String,
        entries: Vec<CheatSheetEntry>,
        opened_at_ms: u64,
        remote_id: String,
        profile_id: String,
        layer_id: String,
    },
    AppSwitcher {
        trigger_button_id: String,
        opened_at_ms: u64,
        last_activity_ms: u64,
    },
    VoiceStatus {
        label: String,
        remote_mic: bool,
        level: u8,
    },
    Toast {
        message: String,
        is_error: bool,
        expires_at_ms: u64,
    },
}

pub fn format_action_brief(action: &Action) -> String {
    match action {
        Action::None => String::new(),
        Action::Shortcut { keys } => keys
            .iter()
            .map(|k| match k.as_str() {
                "cmd" => "⌘/Win".to_string(),
                "ctrl" => "Ctrl".to_string(),
                "alt" => "Alt/⌥".to_string(),
                "shift" => "Shift".to_string(),
                "rcmd" => "右⌘/Win".to_string(),
                "rctrl" => "右Ctrl".to_string(),
                "ralt" => "右Alt/⌥".to_string(),
                "rshift" => "右Shift".to_string(),
                other => other.to_ascii_uppercase(),
            })
            .collect::<Vec<_>>()
            .join("+"),
        Action::Common { target } => all_common_actions()
            .into_iter()
            .find_map(|(k, label)| (k == target).then_some(label.to_string()))
            .unwrap_or_else(|| target.clone()),
        Action::Hold { keys, .. } => format!("按住 {}", keys.join("+")),
        Action::ToggleApp { target } => {
            let name = std::path::Path::new(target)
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(target);
            format!("应用: {name}")
        }
        Action::File { target, .. } => {
            let name = std::path::Path::new(target)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or(target);
            format!("打开 {name}")
        }
        Action::MinimizeWindow => "最小化窗口".to_string(),
        Action::CloseWindow => "关闭窗口".to_string(),
        Action::QuitApp => "退出应用".to_string(),
        Action::Voice => "语音输入".to_string(),
        Action::Text { text, .. } => {
            let preview: String = text.chars().take(12).collect();
            format!("输入「{preview}」")
        }
        Action::Grid { target, .. } => {
            if target.trim().is_empty() {
                "九宫格面板".to_string()
            } else {
                format!("九宫格 · {target}")
            }
        }
        Action::NineKey { .. } => "九键输入".to_string(),
        Action::CheatSheet => "键位速查".to_string(),
        Action::Macro { target, steps } => {
            if target.trim().is_empty() {
                format!("动作链 ({} 步)", steps.len())
            } else {
                format!("动作链 · {target}")
            }
        }
        Action::CycleProfile => "切换配置方案".to_string(),
        Action::UiElement { target, spec, .. } => {
            let verb = match target {
                UiElementOp::Press => "点击",
                UiElementOp::Focus => "聚焦",
            };
            let lbl = if spec.label.trim().is_empty() {
                "控件"
            } else {
                spec.label.trim()
            };
            format!("{verb} {lbl}")
        }
        Action::AppMenu { spec, .. } => format!("菜单 {}", spec.path.join("/")),
        Action::Mouse { target } => match target {
            MouseAction::Left => "鼠标左键".to_string(),
            MouseAction::Right => "鼠标右键".to_string(),
            MouseAction::Middle => "鼠标中键".to_string(),
            MouseAction::LeftDouble => "鼠标双击".to_string(),
        },
        Action::MouseMove { .. } => "鼠标移动模式".to_string(),
        Action::MacShortcut { target } => format!("快捷指令 · {target}"),
        Action::RepeatSingle => "连发单击".to_string(),
    }
}

pub struct OverlayManager {
    active: ActiveOverlay,
    dict: Option<Arc<PinyinDictionary>>,
}

impl Default for OverlayManager {
    fn default() -> Self {
        Self::new(None)
    }
}

impl OverlayManager {
    pub fn new(dict: Option<Arc<PinyinDictionary>>) -> Self {
        Self {
            active: ActiveOverlay::None,
            dict,
        }
    }

    pub fn set_dictionary(&mut self, dict: Arc<PinyinDictionary>) {
        self.dict = Some(dict);
    }

    /// Interactive overlays (Grid / NineKey / CheatSheet / AppSwitcher) intercept remote keys;
    /// passive floating toasts and voice status pills do NOT intercept remote keys.
    pub fn is_open(&self) -> bool {
        !matches!(
            self.active,
            ActiveOverlay::None | ActiveOverlay::Toast { .. } | ActiveOverlay::VoiceStatus { .. }
        )
    }

    pub fn is_visible(&self) -> bool {
        !matches!(self.active, ActiveOverlay::None)
    }

    pub fn is_cheat_sheet(&self) -> bool {
        matches!(self.active, ActiveOverlay::CheatSheet { .. })
    }

    pub fn is_app_switcher(&self) -> bool {
        matches!(self.active, ActiveOverlay::AppSwitcher { .. })
    }

    pub fn close(&mut self) {
        self.active = ActiveOverlay::None;
    }

    pub fn show_voice_status(&mut self, label: String, remote_mic: bool) -> bool {
        if !self.is_open() {
            self.active = ActiveOverlay::VoiceStatus {
                label,
                remote_mic,
                level: 0,
            };
            return true;
        }
        false
    }

    pub fn update_voice_level(&mut self, new_level: u8) -> bool {
        if let ActiveOverlay::VoiceStatus { level, .. } = &mut self.active {
            if level.abs_diff(new_level) >= 4 || (new_level == 0 && *level != 0) {
                *level = new_level;
                return true;
            }
        }
        false
    }

    pub fn hide_voice_status(&mut self) -> bool {
        if matches!(self.active, ActiveOverlay::VoiceStatus { .. }) {
            self.active = ActiveOverlay::None;
            return true;
        }
        false
    }

    pub fn show_toast(&mut self, message: String, is_error: bool, now_ms: u64) {
        if !self.is_open() {
            self.active = ActiveOverlay::Toast {
                message,
                is_error,
                expires_at_ms: now_ms.saturating_add(HUD_TOAST_DURATION_MS),
            };
        }
    }

    pub fn open_grid(&mut self, title: String, cells: Vec<GridCell>) {
        let first_non_empty = cells.iter().position(|c| !c.action.is_none()).unwrap_or(0);
        self.active = ActiveOverlay::Grid {
            title,
            cells,
            selected: first_non_empty,
        };
    }

    pub fn click_grid_cell(&mut self, index: usize) -> Option<Action> {
        if let ActiveOverlay::Grid { cells, .. } = &self.active {
            if let Some(cell) = cells.get(index) {
                if !cell.action.is_none() {
                    let act = cell.action.clone();
                    self.active = ActiveOverlay::None;
                    return Some(act);
                }
            }
        }
        None
    }

    pub fn open_nine_key(&mut self, spec: &NineKeySpec) {
        self.open_nine_key_with_names(spec, BTreeMap::new());
    }

    /// Open nine-key input; `names` maps control slots to the remote's key names for the hint line.
    pub fn open_nine_key_with_names(&mut self, spec: &NineKeySpec, names: BTreeMap<String, String>) {
        self.open_nine_key_from(spec, names, None);
    }

    /// Open nine-key input from the key `opener`. With no `back` key registered, `opener` is the
    /// way out (v0.3.1): tap it to close, or hold it when it is also a keypad key.
    pub fn open_nine_key_from(
        &mut self,
        spec: &NineKeySpec,
        names: BTreeMap<String, String>,
        opener: Option<&str>,
    ) {
        let exit_key = if spec.bindings.contains_key("back") {
            None
        } else {
            opener.map(str::to_string)
        };
        self.active = ActiveOverlay::NineKey {
            bindings: spec.bindings.clone(),
            mode: InputMode::Pinyin,
            draft_pinyin: String::new(),
            draft_abc: String::new(),
            draft_number: String::new(),
            candidates: Vec::new(),
            selected: 0,
            symbol_index: None,
            last_digit: None,
            last_tap_ms: 0,
            notice: if self.dict.is_none() {
                "九键词库未加载（可正常使用 ABC 和数字模式）".to_string()
            } else {
                String::new()
            },
            names,
            highlight: None,
            exit_key,
            exit_key_down_ms: None,
        };
    }

    pub fn open_cheat_sheet(
        &mut self,
        remote_name: String,
        profile: &Profile,
        layer: Option<&AppLayer>,
        now_ms: u64,
    ) {
        self.open_cheat_sheet_for(String::new(), remote_name, profile, layer, now_ms);
    }

    /// Like [`Self::open_cheat_sheet`], naming the remote so the HUD can draw its photo.
    pub fn open_cheat_sheet_for(
        &mut self,
        remote_id: String,
        remote_name: String,
        profile: &Profile,
        layer: Option<&AppLayer>,
        now_ms: u64,
    ) {
        let profile_label = match layer {
            Some(l) => format!("{} · {}", profile.name, l.name),
            None => profile.name.clone(),
        };
        let entries = profile
            .buttons
            .iter()
            .filter(|b| b.configurable())
            .map(|raw| {
                let eff = effective_button(raw, layer);
                CheatSheetEntry {
                    name: eff.name,
                    tap: format_action_brief(&eff.action),
                    double: format_action_brief(&eff.double_action),
                    hold: format_action_brief(&eff.long_action),
                    rect: [
                        (eff.rect[0] * 1000.0).round() as i32,
                        (eff.rect[1] * 1000.0).round() as i32,
                        (eff.rect[2] * 1000.0).round() as i32,
                        (eff.rect[3] * 1000.0).round() as i32,
                    ],
                }
            })
            .collect();
        self.active = ActiveOverlay::CheatSheet {
            remote_name,
            profile_name: profile_label,
            entries,
            opened_at_ms: now_ms,
            remote_id,
            profile_id: profile.id.clone(),
            layer_id: layer.map(|l| l.id.clone()).unwrap_or_default(),
        };
    }

    pub fn open_app_switcher(&mut self, trigger_button_id: String, now_ms: u64) {
        self.active = ActiveOverlay::AppSwitcher {
            trigger_button_id,
            opened_at_ms: now_ms,
            last_activity_ms: now_ms,
        };
    }

    /// Periodic tick handling auto-close timeouts (CheatSheet 6s, AppSwitcher 1.2s idle / 15s max, Toast 2.6s).
    /// Returns `(hud_changed, effect)`.
    pub fn tick(&mut self, now_ms: u64) -> (bool, OverlayEffect) {
        match &self.active {
            ActiveOverlay::CheatSheet { opened_at_ms, .. } => {
                if now_ms.saturating_sub(*opened_at_ms) >= CHEAT_SHEET_AUTO_CLOSE_MS {
                    self.active = ActiveOverlay::None;
                    return (true, OverlayEffect::None);
                }
            }
            ActiveOverlay::AppSwitcher {
                opened_at_ms,
                last_activity_ms,
                ..
            } => {
                if now_ms.saturating_sub(*last_activity_ms) >= APP_SWITCHER_IDLE_COMMIT_MS
                    || now_ms.saturating_sub(*opened_at_ms) >= APP_SWITCHER_MAX_MS
                {
                    self.active = ActiveOverlay::None;
                    return (true, OverlayEffect::AppSwitcherCommit);
                }
            }
            ActiveOverlay::Toast { expires_at_ms, .. } if now_ms >= *expires_at_ms => {
                self.active = ActiveOverlay::None;
                return (true, OverlayEffect::None);
            }
            _ => {}
        }
        (false, OverlayEffect::None)
    }

    pub fn snapshot(&self) -> HudSnapshot {
        match &self.active {
            ActiveOverlay::None => HudSnapshot::Hidden,
            ActiveOverlay::Toast {
                message, is_error, ..
            } => HudSnapshot::Toast {
                message: message.clone(),
                is_error: *is_error,
            },
            ActiveOverlay::Grid {
                title,
                cells,
                selected,
            } => HudSnapshot::Grid {
                title: title.clone(),
                cells: cells
                    .iter()
                    .enumerate()
                    .map(|(idx, c)| HudGridCell {
                        index: idx + 1,
                        title: if c.title.is_empty() {
                            format!("格位 {}", idx + 1)
                        } else {
                            c.title.clone()
                        },
                        action_kind: format_action_brief(&c.action),
                        empty: c.action.is_none(),
                    })
                    .collect(),
                selected: *selected,
            },
            ActiveOverlay::NineKey {
                mode,
                draft_pinyin,
                draft_abc,
                draft_number,
                candidates,
                selected,
                symbol_index,
                notice,
                names,
                highlight,
                ..
            } => {
                let highlight = highlight.map(String::from).unwrap_or_default();
                let draft = match mode {
                    InputMode::Pinyin => draft_pinyin.clone(),
                    InputMode::Abc => draft_abc.clone(),
                    InputMode::Number => draft_number.clone(),
                };
                if let Some(sym_idx) = symbol_index {
                    HudSnapshot::NineKey {
                        mode_label: "标点".to_string(),
                        draft,
                        candidates: SYMBOLS.iter().map(|s| (*s).to_string()).collect(),
                        selected: *sym_idx,
                        symbol_mode: true,
                        notice: notice.clone(),
                        pinyin: String::new(),
                        highlight,
                        key_names: names.clone(),
                    }
                } else {
                    HudSnapshot::NineKey {
                        mode_label: mode.label().to_string(),
                        draft,
                        candidates: candidates.iter().map(|c| c.text.clone()).collect(),
                        selected: *selected,
                        symbol_mode: false,
                        notice: notice.clone(),
                        pinyin: candidates
                            .get(*selected)
                            .map(|c| c.pinyin.clone())
                            .unwrap_or_default(),
                        highlight,
                        key_names: names.clone(),
                    }
                }
            }
            ActiveOverlay::CheatSheet {
                remote_name,
                profile_name,
                entries,
                remote_id,
                profile_id,
                layer_id,
                ..
            } => HudSnapshot::CheatSheet {
                remote_name: remote_name.clone(),
                profile_name: profile_name.clone(),
                entries: entries.clone(),
                remote_id: remote_id.clone(),
                profile_id: profile_id.clone(),
                layer_id: layer_id.clone(),
            },
            ActiveOverlay::AppSwitcher { .. } => HudSnapshot::AppSwitcher,
            ActiveOverlay::VoiceStatus {
                label,
                remote_mic,
                level,
            } => HudSnapshot::VoiceStatus {
                label: label.clone(),
                remote_mic: *remote_mic,
                level: *level,
            },
        }
    }

    /// Intercept a physical button press while an interactive overlay is open.
    /// Returns `(consumed, effect)`.
    pub fn handle_button(
        &mut self,
        button: &Button,
        down: bool,
        now_ms: u64,
    ) -> (bool, OverlayEffect) {
        if !self.is_open() {
            return (false, OverlayEffect::None);
        }
        let mut exit_key_tap = false;
        if let ActiveOverlay::NineKey {
            bindings,
            exit_key: Some(exit_key),
            exit_key_down_ms,
            ..
        } = &mut self.active
        {
            if *exit_key == button.id {
                let types_a_slot = types_a_nine_key_slot(bindings, button);
                if !types_a_slot {
                    if down {
                        self.active = ActiveOverlay::None;
                    }
                    return (true, OverlayEffect::None);
                }
                if down {
                    exit_key_down_ms.get_or_insert(now_ms);
                    return (true, OverlayEffect::None);
                }
                let Some(at) = exit_key_down_ms.take() else {
                    // Release of the press that opened the panel.
                    return (true, OverlayEffect::None);
                };
                if now_ms.saturating_sub(at) >= remotehub_core::gestures::LONG_PRESS_MS {
                    self.active = ActiveOverlay::None;
                    return (true, OverlayEffect::None);
                }
                exit_key_tap = true;
            }
        }
        if !down && !exit_key_tap {
            // Releasing the CheatSheet hold button closes CheatSheet cleanly
            if matches!(self.active, ActiveOverlay::CheatSheet { .. })
                && matches!(
                    button.long_action,
                    Action::CheatSheet
                )
            {
                self.active = ActiveOverlay::None;
                return (true, OverlayEffect::None);
            }
            return (true, OverlayEffect::None);
        }

        let role = resolve_role(button);

        match &mut self.active {
            ActiveOverlay::None
            | ActiveOverlay::Toast { .. }
            | ActiveOverlay::VoiceStatus { .. } => (false, OverlayEffect::None),
            ActiveOverlay::CheatSheet { .. } => {
                self.active = ActiveOverlay::None;
                (true, OverlayEffect::None)
            }
            ActiveOverlay::AppSwitcher {
                trigger_button_id,
                last_activity_ms,
                ..
            } => {
                *last_activity_ms = now_ms;
                if button.id == *trigger_button_id {
                    return (true, OverlayEffect::AppSwitcherStep { forward: true });
                }
                match role {
                    "right" | "down" => (true, OverlayEffect::AppSwitcherStep { forward: true }),
                    "left" | "up" => (true, OverlayEffect::AppSwitcherStep { forward: false }),
                    "ok" => {
                        self.active = ActiveOverlay::None;
                        (true, OverlayEffect::AppSwitcherCommit)
                    }
                    "back" => {
                        self.active = ActiveOverlay::None;
                        (true, OverlayEffect::AppSwitcherCancel)
                    }
                    // Any other key commits & releases the held Alt/Cmd modifier (parity with v0.3.2
                    // `app_switcher.py::handle_key` -> `finish("other_key")`), preventing stuck Alt/Cmd.
                    _ => {
                        self.active = ActiveOverlay::None;
                        (true, OverlayEffect::AppSwitcherCommit)
                    }
                }
            }
            ActiveOverlay::Grid {
                cells, selected, ..
            } => {
                // Direct number 1..=9 launches cell immediately
                if let Some(d) = role.chars().next().filter(|c| ('1'..='9').contains(c)) {
                    let idx = (d as usize) - ('1' as usize);
                    if let Some(cell) = cells.get(idx) {
                        if !cell.action.is_none() {
                            let act = cell.action.clone();
                            self.active = ActiveOverlay::None;
                            return (true, OverlayEffect::RunAction(act));
                        }
                    }
                    return (true, OverlayEffect::None);
                }
                match role {
                    "up" => *selected = (*selected + 6) % 9,
                    "down" => *selected = (*selected + 3) % 9,
                    "left" => {
                        let row = *selected / 3;
                        let col = (*selected % 3 + 2) % 3;
                        *selected = row * 3 + col;
                    }
                    "right" => {
                        let row = *selected / 3;
                        let col = (*selected % 3 + 1) % 3;
                        *selected = row * 3 + col;
                    }
                    "ok" => {
                        if let Some(cell) = cells.get(*selected) {
                            if !cell.action.is_none() {
                                let act = cell.action.clone();
                                self.active = ActiveOverlay::None;
                                return (true, OverlayEffect::RunAction(act));
                            }
                        }
                    }
                    "back" => {
                        self.active = ActiveOverlay::None;
                    }
                    _ => {}
                }
                (true, OverlayEffect::None)
            }
            ActiveOverlay::NineKey {
                bindings,
                mode,
                draft_pinyin,
                draft_abc,
                draft_number,
                candidates,
                selected,
                symbol_index,
                last_digit,
                last_tap_ms,
                notice,
                highlight,
                ..
            } => {
                // Registered bindings are authoritative; role/HID-code guessing only covers
                // legacy nine_key actions saved without bindings.
                let slot = bindings
                    .iter()
                    .find_map(|(k, v)| (v == &button.id).then_some(k.as_str()))
                    .or_else(|| {
                        if bindings.is_empty() {
                            role_to_nine_key_slot(role)
                        } else {
                            None
                        }
                    });

                let Some(slot) = slot else {
                    return (true, OverlayEffect::None);
                };

                // Rebuild temporary Composition facade over our owned state + shared dictionary.
                let mut comp = Composition::new(self.dict.as_deref());
                comp.mode = *mode;
                let existing_text = match *mode {
                    InputMode::Pinyin => draft_pinyin.clone(),
                    InputMode::Abc => draft_abc.clone(),
                    InputMode::Number => draft_number.clone(),
                };
                comp.update(existing_text);
                comp.selected = (*selected).min(comp.candidates.len().saturating_sub(1));
                comp.symbol_index = *symbol_index;

                let mut effect = OverlayEffect::None;
                let mut should_close = false;
                // Light the keypad key just pressed (v0.3.1 `nine_key_highlight`: digits only).
                *highlight = slot.chars().next().filter(|c| slot.len() == 1 && c.is_ascii_digit());

                match slot {
                    "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" => {
                        let ch = slot.chars().next().unwrap();
                        if comp.mode == InputMode::Abc
                            && ch != '0'
                            && ch != '1'
                            && *last_digit == Some(ch)
                            && now_ms.saturating_sub(*last_tap_ms) < 700
                        {
                            let mut cur = comp.text().to_string();
                            let idx = (ch as u8 - b'1') as usize;
                            let letters: Vec<char> = remotehub_core::nine_key::KEY_LABELS[idx]
                                .to_ascii_lowercase()
                                .chars()
                                .collect();
                            if let Some(last_ch) = cur.chars().last() {
                                if let Some(pos) = letters.iter().position(|&c| c == last_ch) {
                                    cur.pop();
                                    cur.push(letters[(pos + 1) % letters.len()]);
                                    comp.update(cur);
                                } else {
                                    comp.enter_digit(ch, now_ms);
                                }
                            } else {
                                comp.enter_digit(ch, now_ms);
                            }
                            *last_digit = Some(ch);
                            *last_tap_ms = now_ms;
                        } else {
                            comp.enter_digit(ch, now_ms);
                            *last_digit = Some(ch);
                            *last_tap_ms = now_ms;
                        }
                    }
                    "symbols" => {
                        if comp.symbol_index.is_some() {
                            comp.symbol_index = None;
                        } else {
                            comp.open_symbols();
                        }
                    }
                    "mode" => {
                        match *mode {
                            InputMode::Pinyin => *draft_pinyin = comp.text().to_string(),
                            InputMode::Abc => *draft_abc = comp.text().to_string(),
                            InputMode::Number => *draft_number = comp.text().to_string(),
                        }
                        *mode = mode.next();
                        let next_text = match *mode {
                            InputMode::Pinyin => draft_pinyin.clone(),
                            InputMode::Abc => draft_abc.clone(),
                            InputMode::Number => draft_number.clone(),
                        };
                        comp.mode = *mode;
                        comp.symbol_index = None;
                        comp.update(next_text);
                        *last_digit = None;
                    }
                    "left" => comp.move_selection(-1),
                    "right" => comp.move_selection(1),
                    "confirm" => {
                        if let Some(cand) = comp.confirmation("") {
                            let text = cand.text.clone();
                            comp.accept(&cand);
                            *last_digit = None;
                            effect = OverlayEffect::CommitText(text);
                        }
                    }
                    "back" => {
                        if !comp.go_back() {
                            should_close = true;
                        }
                        *last_digit = None;
                    }
                    _ => {}
                }

                if should_close {
                    self.active = ActiveOverlay::None;
                } else {
                    match *mode {
                        InputMode::Pinyin => *draft_pinyin = comp.text().to_string(),
                        InputMode::Abc => *draft_abc = comp.text().to_string(),
                        InputMode::Number => *draft_number = comp.text().to_string(),
                    }
                    *candidates = comp.candidates;
                    *selected = comp.selected;
                    *symbol_index = comp.symbol_index;
                    *notice = comp.notice;
                }
                (true, effect)
            }
        }
    }
}

fn resolve_role(button: &Button) -> &str {
    if !button.role.is_empty() {
        return button.role.as_str();
    }
    match button.trigger.as_str() {
        "hid:7:82" | "hid:12:66" => "up",
        "hid:7:81" | "hid:12:67" => "down",
        "hid:7:80" | "hid:12:68" => "left",
        "hid:7:79" | "hid:12:69" => "right",
        "hid:7:40" | "hid:7:88" | "hid:12:65" => "ok",
        "hid:12:548" | "hid:7:41" | "hid:7:42" => "back",
        "hid:7:30" | "hid:7:89" => "1",
        "hid:7:31" | "hid:7:90" => "2",
        "hid:7:32" | "hid:7:91" => "3",
        "hid:7:33" | "hid:7:92" => "4",
        "hid:7:34" | "hid:7:93" => "5",
        "hid:7:35" | "hid:7:94" => "6",
        "hid:7:36" | "hid:7:95" => "7",
        "hid:7:37" | "hid:7:96" => "8",
        "hid:7:38" | "hid:7:97" => "9",
        "hid:7:39" | "hid:7:98" => "0",
        "hid:7:85" => "star",
        "hid:7:204" => "hash",
        _ => "",
    }
}

/// Remote key name per nine-key control slot, for the HUD hint line (v0.3.1 `nine_key_names`).
/// Registered bindings win; legacy actions without bindings fall back to button roles.
pub fn nine_key_slot_names(spec: &NineKeySpec, profile: &Profile) -> BTreeMap<String, String> {
    const CONTROLS: [&str; 5] = ["left", "right", "confirm", "mode", "back"];
    let mut names = BTreeMap::new();
    for button in &profile.buttons {
        let slot = spec
            .bindings
            .iter()
            .find_map(|(k, v)| (v == &button.id).then_some(k.as_str()))
            .or_else(|| {
                if spec.bindings.is_empty() {
                    role_to_nine_key_slot(resolve_role(button))
                } else {
                    None
                }
            });
        if let Some(slot) = slot.filter(|s| CONTROLS.contains(s)) {
            names.entry(slot.to_string()).or_insert_with(|| button.name.clone());
        }
    }
    names
}

/// Whether `button` types a keypad slot: registered bindings win, legacy layouts (no bindings)
/// go by the key's role.
pub fn types_a_nine_key_slot(bindings: &BTreeMap<String, String>, button: &Button) -> bool {
    if bindings.is_empty() {
        role_to_nine_key_slot(resolve_role(button)).is_some()
    } else {
        bindings.values().any(|v| v == &button.id)
    }
}

/// Whether a legacy layout (no registered bindings) closes the panel with this button.
pub fn is_back_role(button: &Button) -> bool {
    role_to_nine_key_slot(resolve_role(button)) == Some("back")
}

fn role_to_nine_key_slot(role: &str) -> Option<&'static str> {
    match role {
        "0" => Some("0"),
        "1" => Some("1"),
        "2" => Some("2"),
        "3" => Some("3"),
        "4" => Some("4"),
        "5" => Some("5"),
        "6" => Some("6"),
        "7" => Some("7"),
        "8" => Some("8"),
        "9" => Some("9"),
        "star" => Some("symbols"),
        "hash" => Some("mode"),
        "left" => Some("left"),
        "right" => Some("right"),
        "ok" => Some("confirm"),
        "back" => Some("back"),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// HUD window placement (v0.3.1 `input_overlays.overlay_position` + preference defaults)
// ---------------------------------------------------------------------------

/// Distance kept from the screen work-area edges and from the input target.
pub const HUD_EDGE_MARGIN: f64 = 8.0;

/// `(position, fallback)` for a HUD kind. v0.3.1 defaults: the voice status sits in the
/// top-right corner; nine-key follows the input caret and falls back to the bottom-right
/// corner; panels (grid, cheat sheet, app switcher, toast) are centred.
pub fn hud_placement(kind: &str) -> (&'static str, &'static str) {
    match kind {
        "voice_status" | "mouse_move" | "app_switcher" => ("top_right", "top_right"),
        "nine_key" => ("input", "bottom_right"),
        _ => ("center", "center"),
    }
}

/// `(position, fallback)` honouring the user's `settings.input_overlays` preferences
/// (v0.3.1 keys `nine_position` / `nine_fallback` / `voice_position` / `voice_fallback`).
pub fn hud_placement_with(kind: &str, prefs: Option<&serde_json::Value>) -> (&'static str, &'static str) {
    const POSITIONS: [&str; 5] = ["input", "top_left", "top_right", "bottom_left", "bottom_right"];
    let (default_pos, default_fb) = hud_placement(kind);
    let (pos_key, fb_key) = match kind {
        "nine_key" => ("nine_position", "nine_fallback"),
        "voice_status" => ("voice_position", "voice_fallback"),
        _ => return (default_pos, default_fb),
    };
    let pick = |key: &str, allowed: &[&'static str], default: &'static str| -> &'static str {
        prefs
            .and_then(|p| p.get(key))
            .and_then(|v| v.as_str())
            .and_then(|v| allowed.iter().copied().find(|a| *a == v))
            .unwrap_or(default)
    };
    (pick(pos_key, &POSITIONS, default_pos), pick(fb_key, &POSITIONS[1..], default_fb))
}

/// Top-left point for a `width`×`height` HUD inside the work `area` (`[x, y, w, h]`, logical
/// points). `position` is `input`, `center` or a corner; `input` goes just below the caret /
/// field (or above when there is no room) and otherwise uses `fallback`.
pub fn hud_position(
    area: [f64; 4],
    width: f64,
    height: f64,
    position: &str,
    fallback: &str,
    field: Option<[f64; 4]>,
    caret: Option<[f64; 4]>,
) -> (f64, f64) {
    let m = HUD_EDGE_MARGIN;
    let (left, top) = (area[0] + m, area[1] + m);
    let right = (area[0] + area[2] - m - width).max(left);
    let bottom = (area[1] + area[3] - m - height).max(top);
    let intersects = |r: [f64; 4]| {
        r[0] < area[0] + area[2] && r[0] + r[2] > area[0] && r[1] < area[1] + area[3] && r[1] + r[3] > area[1]
    };
    let mut pos = position;
    if pos == "input" {
        // A tall multi-line field is a poor reference; prefer the caret then.
        let reference = match field {
            Some(f) if f[3] <= 110.0 => Some(f),
            _ => caret.or(field),
        };
        if let Some(r) = reference.filter(|r| intersects(*r)) {
            let x = caret.unwrap_or(r)[0].clamp(left, right);
            let below = r[1] + r[3] + m;
            let above = r[1] - m - height;
            if below <= bottom {
                return (x, below.max(top));
            }
            if above >= top {
                return (x, above);
            }
        }
        pos = fallback;
    }
    if pos == "center" {
        return (
            (area[0] + (area[2] - width) / 2.0).clamp(left, right),
            (area[1] + (area[3] - height) / 2.0).clamp(top, bottom),
        );
    }
    (
        if pos.ends_with("right") { right } else { left },
        if pos.starts_with("bottom") { bottom } else { top },
    )
}

#[cfg(test)]
mod hud_position_tests {
    use super::*;

    const AREA: [f64; 4] = [0.0, 25.0, 1440.0, 875.0];

    #[test]
    fn voice_status_sits_in_the_top_right_corner() {
        let (pos, fb) = hud_placement("voice_status");
        let (x, y) = hud_position(AREA, 300.0, 80.0, pos, fb, None, None);
        assert_eq!((x, y), (1440.0 - 8.0 - 300.0, 25.0 + 8.0));
    }

    #[test]
    fn nine_key_goes_below_the_caret_then_above_then_fallback() {
        let caret = Some([400.0, 300.0, 2.0, 18.0]);
        let (x, y) = hud_position(AREA, 420.0, 160.0, "input", "bottom_right", None, caret);
        assert_eq!((x, y), (400.0, 326.0));
        let low = Some([400.0, 840.0, 2.0, 18.0]);
        let (_, y2) = hud_position(AREA, 420.0, 160.0, "input", "bottom_right", None, low);
        assert_eq!(y2, 840.0 - 8.0 - 160.0);
        let (x3, y3) = hud_position(AREA, 420.0, 160.0, "input", "bottom_right", None, None);
        assert_eq!((x3, y3), (1440.0 - 8.0 - 420.0, 25.0 + 875.0 - 8.0 - 160.0));
    }

    #[test]
    fn preferences_override_defaults_and_ignore_invalid_values() {
        let prefs = serde_json::json!({
            "nine_position": "top_left",
            "voice_position": "input",
            "voice_fallback": "bottom_left",
            "nine_fallback": "nowhere",
        });
        assert_eq!(hud_placement_with("nine_key", Some(&prefs)), ("top_left", "bottom_right"));
        assert_eq!(hud_placement_with("voice_status", Some(&prefs)), ("input", "bottom_left"));
        assert_eq!(hud_placement_with("grid", Some(&prefs)), ("center", "center"));
        assert_eq!(hud_placement_with("voice_status", None), ("top_right", "top_right"));
    }

    #[test]
    fn hud_never_leaves_the_work_area() {
        let caret = Some([1430.0, 300.0, 2.0, 18.0]);
        let (x, _) = hud_position(AREA, 420.0, 160.0, "input", "bottom_right", None, caret);
        assert_eq!(x, 1440.0 - 8.0 - 420.0);
        let (cx, cy) = hud_position(AREA, 560.0, 480.0, "center", "center", None, None);
        assert_eq!((cx, cy), (440.0, 222.5));
    }
}

#[cfg(test)]
mod nine_key_binding_tests {
    use super::*;

    fn key(id: &str, trigger: &str, role: &str) -> Button {
        Button {
            id: id.into(),
            name: id.into(),
            trigger: trigger.into(),
            extra_triggers: vec![],
            action: Action::None,
            double_action: Action::None,
            long_action: Action::None,
            rect: [0.0, 0.0, 0.1, 0.1],
            role: role.into(),
            raw_packet: None,
        }
    }

    fn draft(m: &OverlayManager) -> String {
        match m.snapshot() {
            HudSnapshot::NineKey { draft, .. } => draft,
            other => panic!("nine-key overlay not open: {other:?}"),
        }
    }

    #[test]
    fn registered_bindings_are_authoritative_while_open() {
        let mut m = OverlayManager::new(None);
        let mut bindings = BTreeMap::new();
        // Composed layout: the volume-up key types "2"; the real "2" key is not registered.
        bindings.insert("2".to_string(), "vol".to_string());
        m.open_nine_key(&NineKeySpec { bindings });

        let (consumed, _) = m.handle_button(&key("real2", "hid:7:31", "2"), true, 0);
        assert!(consumed, "open overlay swallows every key, so normal actions never fire");
        assert_eq!(draft(&m), "", "an unregistered key must not type via its role");

        m.handle_button(&key("vol", "hid:12:233", ""), true, 10);
        assert!(!draft(&m).is_empty(), "the registered key types its slot");
    }

    fn profile_with(buttons: Vec<Button>) -> Profile {
        let mut p: Profile = serde_json::from_value(serde_json::json!({"id": "p1", "name": "默认方案"})).unwrap();
        p.buttons = buttons;
        p
    }

    #[test]
    fn snapshot_lights_the_pressed_digit_and_names_control_keys() {
        let mut bindings = BTreeMap::new();
        bindings.insert("2".to_string(), "k2".to_string());
        bindings.insert("confirm".to_string(), "ok".to_string());
        bindings.insert("left".to_string(), "l".to_string());
        let spec = NineKeySpec { bindings };
        let mut ok = key("ok", "hid:7:40", "ok");
        ok.name = "确定".into();
        let mut left = key("l", "hid:7:80", "left");
        left.name = "左".into();
        let names = nine_key_slot_names(&spec, &profile_with(vec![key("k2", "hid:7:31", "2"), ok, left]));
        assert_eq!(names.get("confirm").map(String::as_str), Some("确定"));
        assert_eq!(names.get("left").map(String::as_str), Some("左"));
        assert!(!names.contains_key("2"), "digit slots are drawn on the keypad, not named");

        let mut m = OverlayManager::new(None);
        m.open_nine_key_with_names(&spec, names);
        m.handle_button(&key("k2", "hid:7:31", "2"), true, 0);
        match m.snapshot() {
            HudSnapshot::NineKey { highlight, key_names, .. } => {
                assert_eq!(highlight, "2");
                assert_eq!(key_names.get("confirm").map(String::as_str), Some("确定"));
            }
            other => panic!("nine-key overlay not open: {other:?}"),
        }
        m.handle_button(&key("l", "hid:7:80", "left"), true, 20);
        match m.snapshot() {
            HudSnapshot::NineKey { highlight, .. } => assert_eq!(highlight, "", "only digits light up"),
            other => panic!("nine-key overlay not open: {other:?}"),
        }
    }

    #[test]
    fn cheat_sheet_snapshot_names_remote_profile_and_layer() {
        let mut m = OverlayManager::new(None);
        let profile = profile_with(vec![key("ok", "hid:7:40", "ok")]);
        m.open_cheat_sheet_for("r1".into(), "遥控器".into(), &profile, None, 0);
        match m.snapshot() {
            HudSnapshot::CheatSheet { remote_id, profile_id, layer_id, .. } => {
                assert_eq!((remote_id.as_str(), profile_id.as_str(), layer_id.as_str()), ("r1", "p1", ""));
            }
            other => panic!("cheat sheet not open: {other:?}"),
        }
    }

    fn layout_without_back() -> NineKeySpec {
        let mut bindings = BTreeMap::new();
        for role in remotehub_core::nine_key::REQUIRED_BINDING_ROLES {
            bindings.insert(role.to_string(), format!("k{role}"));
        }
        NineKeySpec { bindings }
    }

    fn is_open(m: &OverlayManager) -> bool {
        matches!(m.snapshot(), HudSnapshot::NineKey { .. })
    }

    #[test]
    fn without_back_a_dedicated_opener_closes_on_tap() {
        let mut m = OverlayManager::new(None);
        m.open_nine_key_from(&layout_without_back(), BTreeMap::new(), Some("opener"));
        let opener = key("opener", "hid:12:999", "");
        // Release of the press that opened the panel keeps it open.
        m.handle_button(&opener, false, 5);
        m.handle_button(&key("k2", "hid:7:31", "2"), true, 10);
        assert!(is_open(&m));
        let (consumed, _) = m.handle_button(&opener, true, 20);
        assert!(consumed);
        assert!(!is_open(&m), "a remote without a back key must still leave nine-key input");
    }

    #[test]
    fn without_back_a_shared_opener_types_on_tap_and_closes_on_hold() {
        let mut m = OverlayManager::new(None);
        m.open_nine_key_from(&layout_without_back(), BTreeMap::new(), Some("k2"));
        let k2 = key("k2", "hid:7:31", "2");
        m.handle_button(&k2, false, 5); // release of the opening press
        assert_eq!(draft(&m), "");
        m.handle_button(&k2, true, 100);
        m.handle_button(&k2, false, 180);
        assert!(!draft(&m).is_empty(), "a short press still types its slot");
        m.handle_button(&k2, true, 1000);
        m.handle_button(&k2, false, 1000 + remotehub_core::gestures::LONG_PRESS_MS);
        assert!(!is_open(&m), "holding the opener closes the panel");
    }

    #[test]
    fn a_registered_back_key_keeps_the_opener_a_plain_key() {
        let mut spec = layout_without_back();
        spec.bindings.insert("back".to_string(), "kb".to_string());
        let mut m = OverlayManager::new(None);
        m.open_nine_key_from(&spec, BTreeMap::new(), Some("opener"));
        m.handle_button(&key("opener", "hid:12:999", ""), true, 20);
        assert!(is_open(&m));
        m.handle_button(&key("kb", "hid:12:548", ""), true, 30);
        assert!(!is_open(&m));
    }

    #[test]
    fn legacy_actions_without_bindings_fall_back_to_roles() {
        let mut m = OverlayManager::new(None);
        m.open_nine_key(&NineKeySpec::default());
        m.handle_button(&key("real2", "hid:7:31", "2"), true, 0);
        assert!(!draft(&m).is_empty());
    }
}
