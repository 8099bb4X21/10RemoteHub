//! Offline Chinese nine-key (T9) Pinyin / ABC / 123 / Symbols composition engine.
//!
//! Matches the exact lookup order and multi-tap timing of v0.3.x, usable identically
//! on desktop HUD overlays, Android IME/floating keypad, and iOS companion UI.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::Path;
use thiserror::Error;

pub const KEY_LABELS: [&str; 9] = ["", "ABC", "DEF", "GHI", "JKL", "MNO", "PQRS", "TUV", "WXYZ"];
pub const CANDIDATE_LIMIT: usize = 24;
pub const MAX_DIGITS: usize = 48;
pub const MULTITAP_MS: u64 = 700;

pub const SYMBOLS: [&str; 22] = [
    "，", "。", "？", "！", "、", "：", "；", "…", "（", "）", "「", "」", ",", ".", "?", "!", ":",
    "/", "-", "@", "#", "*",
];

pub const VALID_BINDING_ROLES: [&str; 16] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "symbols", "mode", "left", "confirm",
    "right", "back",
];

#[derive(Debug, Error, PartialEq, Eq)]
pub enum NineKeyError {
    #[error("nine-key bindings invalid: {0}")]
    InvalidBindings(String),
    #[error("pinyin dictionary empty or unreadable: {0}")]
    Dictionary(String),
}

/// Slots a registered layout must fill. `back` is optional (v0.3.1 `BINDING_ROLES`): without it
/// the key that opened the panel closes it.
pub const REQUIRED_BINDING_ROLES: [&str; 15] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "symbols", "mode", "left", "confirm",
    "right",
];

/// Required slots `bindings` leaves empty, in keypad order, by their on-screen names.
pub fn missing_required_bindings(bindings: &BTreeMap<String, String>) -> Vec<&'static str> {
    REQUIRED_BINDING_ROLES
        .iter()
        .filter(|role| bindings.get(**role).map_or(true, |v| v.is_empty()))
        .map(|role| match *role {
            "symbols" => "*",
            "mode" => "#",
            "left" => "左",
            "confirm" => "确定",
            "right" => "右",
            digit => digit,
        })
        .collect()
}

pub fn validate_bindings(bindings: &BTreeMap<String, String>) -> Result<(), NineKeyError> {
    let mut seen_ids = HashSet::new();
    for (role, ident) in bindings {
        if !VALID_BINDING_ROLES.contains(&role.as_str()) || ident.is_empty() {
            return Err(NineKeyError::InvalidBindings(
                "九键键位配置包含无效按键".to_string(),
            ));
        }
        if !seen_ids.insert(ident.as_str()) {
            return Err(NineKeyError::InvalidBindings(
                "一个实体键只能绑定一个九键位置".to_string(),
            ));
        }
    }
    Ok(())
}

pub fn pinyin_to_digits(pinyin: &str) -> Option<String> {
    let mut out = String::with_capacity(pinyin.len());
    for ch in pinyin.to_lowercase().chars() {
        match ch {
            ' ' => continue,
            'a' | 'b' | 'c' => out.push('2'),
            'd' | 'e' | 'f' => out.push('3'),
            'g' | 'h' | 'i' => out.push('4'),
            'j' | 'k' | 'l' => out.push('5'),
            'm' | 'n' | 'o' => out.push('6'),
            'p' | 'q' | 'r' | 's' => out.push('7'),
            't' | 'u' | 'v' | 'ü' => out.push('8'),
            'w' | 'x' | 'y' | 'z' => out.push('9'),
            _ => return None,
        }
    }
    (!out.is_empty()).then_some(out)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub text: String,
    pub pinyin: String,
    pub consumed: usize,
    pub weight: u64,
}

#[derive(Debug, Clone)]
pub struct PinyinDictionary {
    by_code: HashMap<String, Vec<Candidate>>,
    codes: Vec<String>,
}

impl PinyinDictionary {
    pub fn from_path(path: &Path) -> Result<Self, NineKeyError> {
        let content = std::fs::read_to_string(path)
            .map_err(|e| NineKeyError::Dictionary(e.to_string()))?;
        Self::parse(&content)
    }

    pub fn parse(content: &str) -> Result<Self, NineKeyError> {
        let mut raw: HashMap<String, Vec<Candidate>> = HashMap::new();
        for line in content.lines() {
            let mut parts = line.split('\t');
            let (Some(word), Some(pinyin), Some(weight_str), None) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                continue;
            };
            if weight_str.is_empty() || !weight_str.bytes().all(|b| b.is_ascii_digit()) {
                continue;
            }
            let Ok(weight) = weight_str.parse::<u64>() else {
                continue;
            };
            let Some(code) = pinyin_to_digits(pinyin) else {
                continue;
            };
            let consumed = code.len();
            raw.entry(code).or_default().push(Candidate {
                text: word.to_string(),
                pinyin: pinyin.to_string(),
                consumed,
                weight,
            });
        }
        if raw.is_empty() {
            return Err(NineKeyError::Dictionary("九键词库为空".to_string()));
        }

        let mut by_code = HashMap::with_capacity(raw.len());
        let mut codes = Vec::with_capacity(raw.len());
        for (code, mut entries) in raw {
            entries.sort_by_key(|a| std::cmp::Reverse(a.weight));
            entries.truncate(CANDIDATE_LIMIT);
            codes.push(code.clone());
            by_code.insert(code, entries);
        }
        codes.sort();
        Ok(Self { by_code, codes })
    }

    pub fn lookup(&self, digits: &str) -> Vec<Candidate> {
        if digits.is_empty() {
            return Vec::new();
        }
        let exact = self.by_code.get(digits).map(Vec::as_slice).unwrap_or(&[]);

        let first = self.codes.partition_point(|c| c.as_str() < digits);
        let mut completions: Vec<&Candidate> = Vec::new();
        for code in &self.codes[first..] {
            if !code.starts_with(digits) {
                break;
            }
            if code.as_str() == digits {
                continue;
            }
            if let Some(list) = self.by_code.get(code) {
                completions.extend(list.iter());
            }
        }
        completions.sort_by_key(|a| std::cmp::Reverse(a.weight));
        completions.truncate(CANDIDATE_LIMIT);

        let mut partial: &[Candidate] = &[];
        for end in (1..digits.len()).rev() {
            if let Some(list) = self.by_code.get(&digits[..end]) {
                if !list.is_empty() {
                    partial = &list[..list.len().min(4)];
                    break;
                }
            }
        }

        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut out: Vec<Candidate> = Vec::with_capacity(CANDIDATE_LIMIT);
        let exact_head = &exact[..exact.len().min(16)];
        let exact_tail = if exact.len() > 16 { &exact[16..] } else { &[] };

        let chain = exact_head
            .iter()
            .chain(partial.iter())
            .chain(completions)
            .chain(exact_tail.iter());

        for item in chain {
            if seen.insert(item.text.clone()) {
                out.push(Candidate {
                    text: item.text.clone(),
                    pinyin: item.pinyin.clone(),
                    consumed: item.consumed.min(digits.len()),
                    weight: item.weight,
                });
                if out.len() >= CANDIDATE_LIMIT {
                    break;
                }
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputMode {
    Pinyin,
    Abc,
    Number,
}

impl InputMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pinyin => "拼音",
            Self::Abc => "ABC",
            Self::Number => "123",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Pinyin => Self::Abc,
            Self::Abc => Self::Number,
            Self::Number => Self::Pinyin,
        }
    }
}

/// Interactive nine-key composition buffer.
pub struct Composition<'a> {
    dict: Option<&'a PinyinDictionary>,
    pub mode: InputMode,
    draft_pinyin: String,
    draft_abc: String,
    draft_number: String,
    pub candidates: Vec<Candidate>,
    pub selected: usize,
    pub symbol_index: Option<usize>,
    last_digit: Option<char>,
    last_tap_ms: u64,
    pub notice: String,
}

impl<'a> Composition<'a> {
    pub fn new(dict: Option<&'a PinyinDictionary>) -> Self {
        Self {
            dict,
            mode: InputMode::Pinyin,
            draft_pinyin: String::new(),
            draft_abc: String::new(),
            draft_number: String::new(),
            candidates: Vec::new(),
            selected: 0,
            symbol_index: None,
            last_digit: None,
            last_tap_ms: 0,
            notice: String::new(),
        }
    }

    pub fn text(&self) -> &str {
        match self.mode {
            InputMode::Pinyin => &self.draft_pinyin,
            InputMode::Abc => &self.draft_abc,
            InputMode::Number => &self.draft_number,
        }
    }

    fn set_draft(&mut self, text: String) {
        match self.mode {
            InputMode::Pinyin => self.draft_pinyin = text,
            InputMode::Abc => self.draft_abc = text,
            InputMode::Number => self.draft_number = text,
        }
    }

    pub fn selected_candidate(&self) -> Option<&Candidate> {
        self.candidates.get(self.selected)
    }

    pub fn open_symbols(&mut self) {
        self.symbol_index = Some(0);
    }

    pub fn update(&mut self, text: String) {
        self.set_draft(text);
        self.notice.clear();
        self.selected = 0;
        let current = self.text().to_string();
        match self.mode {
            InputMode::Pinyin => {
                if current.is_empty() {
                    self.candidates.clear();
                } else if let Some(dict) = self.dict {
                    self.candidates = dict.lookup(&current);
                } else {
                    self.candidates.clear();
                    self.notice = "无法加载九键词库".to_string();
                }
            }
            InputMode::Abc | InputMode::Number => {
                self.candidates = if current.is_empty() {
                    Vec::new()
                } else {
                    vec![Candidate {
                        consumed: current.chars().count(),
                        text: current,
                        pinyin: String::new(),
                        weight: 0,
                    }]
                };
            }
        }
    }

    pub fn cycle_mode(&mut self) {
        self.mode = self.mode.next();
        self.symbol_index = None;
        self.last_digit = None;
        let current = self.text().to_string();
        self.update(current);
    }

    pub fn move_selection(&mut self, offset: isize) {
        if let Some(idx) = self.symbol_index {
            let len = SYMBOLS.len() as isize;
            self.symbol_index = Some(((idx as isize + offset).rem_euclid(len)) as usize);
        } else if !self.candidates.is_empty() {
            let len = self.candidates.len() as isize;
            self.selected = ((self.selected as isize + offset).rem_euclid(len)) as usize;
        }
    }

    pub fn enter_digit(&mut self, digit: char, now_ms: u64) {
        if !digit.is_ascii_digit() {
            return;
        }
        match self.mode {
            InputMode::Number => {
                let mut next = self.text().to_string();
                if next.len() < MAX_DIGITS {
                    next.push(digit);
                }
                self.update(next);
            }
            InputMode::Abc => {
                if digit == '0' {
                    self.last_digit = None;
                    let mut next = self.text().to_string();
                    if next.len() < MAX_DIGITS {
                        next.push(' ');
                    }
                    self.update(next);
                } else if digit != '1' {
                    let idx = (digit as u8 - b'1') as usize;
                    let letters: Vec<char> = KEY_LABELS[idx].to_ascii_lowercase().chars().collect();
                    let within_multitap = self.last_digit == Some(digit)
                        && now_ms.saturating_sub(self.last_tap_ms) < MULTITAP_MS;
                    let mut next = self.text().to_string();
                    if within_multitap {
                        if let Some(last) = next.chars().last() {
                            if let Some(pos) = letters.iter().position(|&c| c == last) {
                                next.pop();
                                next.push(letters[(pos + 1) % letters.len()]);
                                self.update(next);
                                self.last_digit = Some(digit);
                                self.last_tap_ms = now_ms;
                                return;
                            }
                        }
                    }
                    if next.len() < MAX_DIGITS {
                        next.push(letters[0]);
                    }
                    self.update(next);
                    self.last_digit = Some(digit);
                    self.last_tap_ms = now_ms;
                }
            }
            InputMode::Pinyin => {
                if digit == '1' {
                    self.move_selection(1);
                } else if digit != '0' {
                    let mut next = self.text().to_string();
                    if next.len() < MAX_DIGITS {
                        next.push(digit);
                    }
                    self.update(next);
                }
            }
        }
    }

    pub fn confirmation(&self, suffix: &str) -> Option<Candidate> {
        let effective_suffix = self
            .symbol_index
            .map(|i| SYMBOLS[i])
            .unwrap_or(suffix);
        let candidate = self.selected_candidate().cloned();
        if effective_suffix.is_empty() {
            return candidate;
        }
        if let Some(cand) = candidate {
            if cand.consumed == self.text().chars().count() {
                return Some(Candidate {
                    text: format!("{}{}", cand.text, effective_suffix),
                    pinyin: cand.pinyin,
                    consumed: cand.consumed,
                    weight: cand.weight,
                });
            }
        }
        Some(Candidate {
            text: effective_suffix.to_string(),
            pinyin: String::new(),
            consumed: 0,
            weight: 0,
        })
    }

    pub fn accept(&mut self, candidate: &Candidate) {
        self.symbol_index = None;
        self.last_digit = None;
        let remaining: String = self.text().chars().skip(candidate.consumed).collect();
        self.update(remaining);
    }

    /// Returns `true` if something was popped/closed, `false` if already empty (exit nine-key).
    pub fn go_back(&mut self) -> bool {
        if self.symbol_index.is_some() {
            self.symbol_index = None;
            return true;
        }
        if !self.text().is_empty() {
            self.last_digit = None;
            let mut next = self.text().to_string();
            next.pop();
            self.update(next);
            return true;
        }
        false
    }
}
