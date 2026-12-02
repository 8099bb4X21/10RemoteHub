//! Bounded HID input report descriptor parser and stateful edge decoder.
//!
//! Supports Keyboard (Page 7), Button (Page 9), and Consumer Control (Page 12),
//! including non-standard usages such as `hid:7:204` (`#` key on 0416:0602).

use std::collections::{BTreeSet, HashMap};
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum HidError {
    #[error("HID long item truncated")]
    LongItemTruncated,
    #[error("HID item truncated")]
    ItemTruncated,
    #[error("HID global stack underflow")]
    StackUnderflow,
    #[error("HID field too large")]
    FieldTooLarge,
    #[error("HID input report truncated")]
    ReportTruncated,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum FieldUsages {
    List(Vec<u32>),
    Range { low: u32, high: u32 },
}

impl FieldUsages {
    fn get(&self, idx: usize) -> Option<u32> {
        match self {
            Self::List(list) => list.get(idx).copied(),
            Self::Range { low, high } => {
                let offset = u32::try_from(idx).ok()?;
                let u = low.checked_add(offset)?;
                (u <= *high).then_some(u)
            }
        }
    }

    fn has_decodable_usage(&self, page: u32) -> bool {
        match self {
            Self::List(list) => list.iter().any(|&u| page != 7 || u >= 4),
            Self::Range { low, high } => low <= high && (page != 7 || *high >= 4),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Field {
    offset: usize,
    size: usize,
    count: usize,
    page: u32,
    usages: FieldUsages,
    minimum: i32,
    variable: bool,
}

/// Stateful HID input report parser & edge emitter.
#[derive(Debug, Clone)]
pub struct HidReports {
    fields: HashMap<u8, Vec<Field>>,
    offsets: HashMap<u8, usize>,
    previous: BTreeSet<(u8, String)>,
    pub has_ids: bool,
    pub collections: BTreeSet<(u32, u32)>,
    pub input_pages: BTreeSet<u32>,
}

impl HidReports {
    pub fn parse(descriptor: &[u8]) -> Result<Self, HidError> {
        let mut fields: HashMap<u8, Vec<Field>> = HashMap::new();
        let mut offsets: HashMap<u8, usize> = HashMap::new();
        let mut has_ids = false;
        let mut collections = BTreeSet::new();
        let mut input_pages = BTreeSet::new();

        let mut depth: usize = 0;
        let mut page: u32 = 0;
        let mut size: usize = 0;
        let mut count: usize = 0;
        let mut report: u8 = 0;
        let mut minimum: i32 = 0;
        let mut usages: Vec<u32> = Vec::new();
        let mut low: Option<u32> = None;
        let mut high: Option<u32> = None;
        let mut stack: Vec<(u32, usize, usize, u8, i32)> = Vec::new();

        let mut i = 0;
        while i < descriptor.len() {
            let prefix = descriptor[i];
            i += 1;
            if prefix == 0xFE {
                if i + 2 > descriptor.len() {
                    return Err(HidError::LongItemTruncated);
                }
                let length = usize::from(descriptor[i]);
                if i + 2 + length > descriptor.len() {
                    return Err(HidError::LongItemTruncated);
                }
                i += 2 + length;
                continue;
            }
            let length = [0usize, 1, 2, 4][usize::from(prefix & 3)];
            if i + length > descriptor.len() {
                return Err(HidError::ItemTruncated);
            }
            let data = &descriptor[i..i + length];
            i += length;

            let value: u32 = match length {
                0 => 0,
                1 => u32::from(data[0]),
                2 => u32::from(u16::from_le_bytes([data[0], data[1]])),
                4 => u32::from_le_bytes([data[0], data[1], data[2], data[3]]),
                _ => unreachable!(),
            };
            let signed: i32 = match length {
                0 => 0,
                1 => i32::from(data[0] as i8),
                2 => i32::from(i16::from_le_bytes([data[0], data[1]])),
                4 => i32::from_le_bytes([data[0], data[1], data[2], data[3]]),
                _ => unreachable!(),
            };

            let kind = (prefix >> 2) & 3;
            let tag = prefix >> 4;
            match kind {
                1 => match tag {
                    0 => page = value,
                    1 => minimum = signed,
                    7 => size = value as usize,
                    8 => {
                        report = value as u8;
                        has_ids = true;
                    }
                    9 => count = value as usize,
                    10 => stack.push((page, size, count, report, minimum)),
                    11 => {
                        let popped = stack.pop().ok_or(HidError::StackUnderflow)?;
                        (page, size, count, report, minimum) = popped;
                    }
                    _ => {}
                },
                2 => match tag {
                    0 => usages.push(value),
                    1 => low = Some(value),
                    2 => high = Some(value),
                    _ => {}
                },
                0 => {
                    if tag == 10 {
                        if depth == 0 && value == 1 {
                            if let Some(&first_usage) = usages.first() {
                                collections.insert((page, first_usage));
                            }
                        }
                        depth += 1;
                    } else if tag == 12 {
                        depth = depth.saturating_sub(1);
                    }
                    if tag == 8 {
                        if value & 1 == 0 {
                            input_pages.insert(page);
                        }
                        if size > 32 || count > 1024 || size.saturating_mul(count) > 8192 {
                            return Err(HidError::FieldTooLarge);
                        }
                        let field_usages = if !usages.is_empty() {
                            FieldUsages::List(std::mem::take(&mut usages))
                        } else if let (Some(lo), Some(hi)) = (low, high) {
                            if hi >= lo {
                                FieldUsages::Range { low: lo, high: hi }
                            } else {
                                FieldUsages::List(Vec::new())
                            }
                        } else {
                            FieldUsages::List(Vec::new())
                        };
                        let offset = *offsets.get(&report).unwrap_or(&0);
                        if value & 1 == 0 && matches!(page, 7 | 9 | 12) {
                            fields.entry(report).or_default().push(Field {
                                offset,
                                size,
                                count,
                                page,
                                usages: field_usages,
                                minimum,
                                variable: (value & 2) != 0,
                            });
                        }
                        offsets.insert(report, offset + size * count);
                    }
                    usages.clear();
                    low = None;
                    high = None;
                }
                _ => {}
            }
        }

        Ok(Self {
            fields,
            offsets,
            previous: BTreeSet::new(),
            has_ids,
            collections,
            input_pages,
        })
    }

    pub fn clear_state(&mut self) {
        self.previous.clear();
    }

    pub fn decode(&mut self, packet: &[u8]) -> Result<Vec<(String, bool)>, HidError> {
        if packet.is_empty() {
            return Ok(Vec::new());
        }
        let (report, data) = if self.has_ids {
            (packet[0], &packet[1..])
        } else {
            (0u8, packet)
        };
        let Some(report_fields) = self.fields.get(&report) else {
            return Ok(Vec::new());
        };
        let needed_bits = *self.offsets.get(&report).unwrap_or(&0);
        let available_bits = data.len() * 8;
        if needed_bits > 0 && available_bits == 0 {
            return Err(HidError::ReportTruncated);
        }

        let mut current: BTreeSet<(u8, String)> = BTreeSet::new();
        for f in report_fields {
            for idx_in_field in 0..f.count {
                let bit_offset = f.offset + idx_in_field * f.size;
                // Some BLE HID remotes (e.g. `18D1:9450` 0x011B Report ID 2: 2-byte Consumer
                // Control + trailing 1-byte NullState Numeric Key Pad) omit trailing unused bytes
                // in notifications. Decode every complete field present in `data` instead of
                // rejecting the whole report.
                if bit_offset.saturating_add(f.size) > available_bits {
                    continue;
                }
                let raw = extract_bits_le(data, bit_offset, f.size);
                let index_signed = if f.variable {
                    if raw == 0 {
                        continue;
                    }
                    idx_in_field as i64
                } else {
                    let val = if f.minimum < 0 {
                        sign_extend_bits(raw, f.size)
                    } else {
                        i64::from(raw)
                    };
                    val - i64::from(f.minimum)
                };
                if index_signed < 0 {
                    continue;
                }
                let Some(usage) = f.usages.get(index_signed as usize) else {
                    continue;
                };
                if usage == 0 {
                    continue;
                }
                if f.page == 7 && usage < 4 {
                    if !f.variable {
                        // Keyboard rollover / error on resolved usage (R6-12): retain previous state.
                        return Ok(Vec::new());
                    }
                    continue;
                }
                current.insert((report, format!("hid:{}:{}", f.page, usage)));
            }
        }

        let prev_for_report: BTreeSet<(u8, String)> = self
            .previous
            .iter()
            .filter(|(r, _)| *r == report)
            .cloned()
            .collect();

        let mut events = Vec::new();
        for (_, code) in prev_for_report.difference(&current) {
            events.push((code.clone(), false));
        }
        for (_, code) in current.difference(&prev_for_report) {
            events.push((code.clone(), true));
        }

        self.previous.retain(|(r, _)| *r != report);
        self.previous.extend(current);
        Ok(events)
    }

    /// Return all Report IDs that contain at least one actually decodable Keyboard (Page 7)
    /// or Consumer Control (Page 12) input field.
    pub fn key_report_ids(&self) -> BTreeSet<u8> {
        self.fields
            .iter()
            .filter_map(|(&rid, flist)| {
                flist
                    .iter()
                    .any(|f| {
                        matches!(f.page, 7 | 12)
                            && f.size > 0
                            && f.count > 0
                            && f.usages.has_decodable_usage(f.page)
                    })
                    .then_some(rid)
            })
            .collect()
    }
}

fn extract_bits_le(data: &[u8], bit_offset: usize, bit_width: usize) -> u32 {
    if bit_width == 0 {
        return 0;
    }
    let mut out = 0u32;
    for b in 0..bit_width {
        let pos = bit_offset + b;
        let byte_idx = pos >> 3;
        let bit_idx = pos & 7;
        if byte_idx < data.len() && ((data[byte_idx] >> bit_idx) & 1) != 0 {
            out |= 1u32 << b;
        }
    }
    out
}

fn sign_extend_bits(raw: u32, bit_width: usize) -> i64 {
    if bit_width == 0 || bit_width >= 32 {
        return i64::from(raw as i32);
    }
    let sign_bit = 1u32 << (bit_width - 1);
    if (raw & sign_bit) != 0 {
        let mask = !((1u32 << bit_width) - 1);
        i64::from((raw | mask) as i32)
    } else {
        i64::from(raw)
    }
}
