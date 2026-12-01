//! Just enough of a HID report descriptor parser to find battery fields.
//!
//! Walks the descriptor's short items, keeps the global/local state the HID
//! spec defines, and records where each Input/Feature field sits in its
//! report. Output reports and collections are not needed and are skipped.

use std::collections::HashMap;

/// Usage = page << 16 | id.
const fn usage(page: u16, id: u16) -> u32 {
    (page as u32) << 16 | id as u32
}

/// Generic Device Controls page: Battery Strength.
pub const BATTERY_STRENGTH: u32 = usage(0x06, 0x20);
/// Battery System page: state of charge and remaining capacity.
pub const RELATIVE_STATE_OF_CHARGE: u32 = usage(0x85, 0x64);
pub const ABSOLUTE_STATE_OF_CHARGE: u32 = usage(0x85, 0x65);
pub const REMAINING_CAPACITY: u32 = usage(0x85, 0x66);
/// Battery System page: charging flag.
pub const CHARGING: u32 = usage(0x85, 0x44);

/// Level usages, best first.
const LEVEL_USAGES: [u32; 4] = [
    BATTERY_STRENGTH,
    RELATIVE_STATE_OF_CHARGE,
    ABSOLUTE_STATE_OF_CHARGE,
    REMAINING_CAPACITY,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReportKind {
    Input,
    Feature,
}

/// Where one value lives inside a report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field {
    pub kind: ReportKind,
    /// 0 = the interface does not use report ids.
    pub report_id: u8,
    /// Offset after the report id byte.
    pub bit_offset: u32,
    pub bit_size: u32,
    pub logical_min: i32,
    pub logical_max: i32,
}

impl Field {
    /// Read the raw field from report data that starts *after* the report id.
    pub fn raw(&self, data: &[u8]) -> Option<i64> {
        if self.bit_size == 0 || self.bit_size > 32 {
            return None;
        }
        let mut v: u64 = 0;
        for i in 0..self.bit_size {
            let bit = self.bit_offset + i;
            let byte = *data.get((bit / 8) as usize)?;
            if byte >> (bit % 8) & 1 == 1 {
                v |= 1 << i;
            }
        }
        // Sign-extend when the logical range is signed.
        if self.logical_min < 0 && self.bit_size < 64 && v >> (self.bit_size - 1) & 1 == 1 {
            return Some(v as i64 - (1i64 << self.bit_size));
        }
        Some(v as i64)
    }

    /// The field scaled to 0..=100 using its logical range.
    pub fn percent(&self, data: &[u8]) -> Option<u8> {
        let raw = self.raw(data)?;
        let (min, max) = (self.logical_min as i64, self.logical_max as i64);
        if max <= min {
            return None;
        }
        Some(((raw - min) * 100 / (max - min)).clamp(0, 100) as u8)
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BatteryFields {
    pub level: Option<Field>,
    pub charging: Option<Field>,
}

#[derive(Debug, Clone, Copy, Default)]
struct Globals {
    usage_page: u16,
    logical_min: i32,
    logical_max_raw: u32,
    logical_max_size: usize,
    report_size: u32,
    report_id: u8,
    report_count: u32,
}

impl Globals {
    /// HID descriptors often write e.g. `Logical Maximum (255)` as one byte
    /// `0xFF`, which is -1 if read as signed. Read it unsigned when the
    /// signed value would be below the minimum.
    fn logical_max(&self) -> i32 {
        let signed = sign_extend(self.logical_max_raw, self.logical_max_size);
        if signed < self.logical_min {
            self.logical_max_raw as i32
        } else {
            signed
        }
    }
}

fn sign_extend(v: u32, size: usize) -> i32 {
    match size {
        1 => v as u8 as i8 as i32,
        2 => v as u16 as i16 as i32,
        _ => v as i32,
    }
}

/// Find the battery level and charging fields, if the descriptor has them.
pub fn find_battery(desc: &[u8]) -> BatteryFields {
    let mut g = Globals::default();
    let mut stack: Vec<Globals> = Vec::new();
    let mut usages: Vec<u32> = Vec::new();
    let mut usage_min: Option<u32> = None;
    let mut usage_max: Option<u32> = None;
    let mut offsets: HashMap<(ReportKind, u8), u32> = HashMap::new();
    let mut found: HashMap<u32, Field> = HashMap::new();

    let mut i = 0;
    while i < desc.len() {
        let prefix = desc[i];
        if prefix == 0xFE {
            // Long item: [0xFE, size, tag, data...]. None are defined; skip.
            let size = *desc.get(i + 1).unwrap_or(&0) as usize;
            i += 3 + size;
            continue;
        }
        let size = match prefix & 0b11 {
            3 => 4,
            n => n as usize,
        };
        let Some(bytes) = desc.get(i + 1..i + 1 + size) else {
            break; // truncated descriptor
        };
        let data = bytes.iter().rev().fold(0u32, |acc, &b| acc << 8 | b as u32);
        let item_type = (prefix >> 2) & 0b11;
        let tag = prefix >> 4;
        // A usage of 1-2 bytes takes the current usage page; 4 bytes carry their own.
        let full_usage = |d: u32| {
            if size == 4 {
                d
            } else {
                (g.usage_page as u32) << 16 | d
            }
        };

        match item_type {
            // Main
            0 => {
                let kind = match tag {
                    8 => Some(ReportKind::Input),
                    11 => Some(ReportKind::Feature),
                    _ => None, // Output, Collection, End Collection
                };
                if let Some(kind) = kind {
                    let constant = data & 1 == 1;
                    let off = offsets.entry((kind, g.report_id)).or_insert(0);
                    for n in 0..g.report_count {
                        let u = if let Some(&u) = usages.get(n as usize).or(usages.last()) {
                            Some(u)
                        } else {
                            match (usage_min, usage_max) {
                                (Some(lo), Some(hi)) => Some((lo + n).min(hi)),
                                _ => None,
                            }
                        };
                        if let (false, Some(u)) = (constant, u) {
                            found.entry(u).or_insert(Field {
                                kind,
                                report_id: g.report_id,
                                bit_offset: *off,
                                bit_size: g.report_size,
                                logical_min: g.logical_min,
                                logical_max: g.logical_max(),
                            });
                        }
                        *off += g.report_size;
                    }
                }
                usages.clear();
                usage_min = None;
                usage_max = None;
            }
            // Global
            1 => match tag {
                0 => g.usage_page = data as u16,
                1 => g.logical_min = sign_extend(data, size),
                2 => {
                    g.logical_max_raw = data;
                    g.logical_max_size = size;
                }
                7 => g.report_size = data,
                8 => g.report_id = data as u8,
                9 => g.report_count = data,
                10 => stack.push(g),
                11 => g = stack.pop().unwrap_or_default(),
                _ => {}
            },
            // Local
            2 => match tag {
                0 => usages.push(full_usage(data)),
                1 => usage_min = Some(full_usage(data)),
                2 => usage_max = Some(full_usage(data)),
                _ => {}
            },
            _ => {}
        }
        i += 1 + size;
    }

    BatteryFields {
        level: LEVEL_USAGES.iter().find_map(|u| found.get(u).copied()),
        charging: found.get(&CHARGING).copied(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A wireless mouse: report 1 = buttons + X/Y, report 5 = feature with
    /// Battery Strength (0..100, 8 bits) after 8 padding bits.
    pub const MOUSE_WITH_FEATURE_BATTERY: &[u8] = &[
        0x05, 0x01, // Usage Page (Generic Desktop)
        0x09, 0x02, // Usage (Mouse)
        0xA1, 0x01, // Collection (Application)
        0x85, 0x01, //   Report ID (1)
        0x05, 0x09, //   Usage Page (Button)
        0x19, 0x01, //   Usage Minimum (1)
        0x29, 0x03, //   Usage Maximum (3)
        0x15, 0x00, //   Logical Minimum (0)
        0x25, 0x01, //   Logical Maximum (1)
        0x75, 0x01, //   Report Size (1)
        0x95, 0x03, //   Report Count (3)
        0x81, 0x02, //   Input (Data,Var,Abs)
        0x95, 0x05, //   Report Count (5)
        0x81, 0x01, //   Input (Const) padding
        0x05, 0x01, //   Usage Page (Generic Desktop)
        0x09, 0x30, //   Usage (X)
        0x09, 0x31, //   Usage (Y)
        0x15, 0x81, //   Logical Minimum (-127)
        0x25, 0x7F, //   Logical Maximum (127)
        0x75, 0x08, //   Report Size (8)
        0x95, 0x02, //   Report Count (2)
        0x81, 0x06, //   Input (Data,Var,Rel)
        0x85, 0x05, //   Report ID (5)
        0x75, 0x08, //   Report Size (8)
        0x95, 0x01, //   Report Count (1)
        0xB1, 0x01, //   Feature (Const) padding
        0x05, 0x06, //   Usage Page (Generic Device Controls)
        0x09, 0x20, //   Usage (Battery Strength)
        0x15, 0x00, //   Logical Minimum (0)
        0x25, 0x64, //   Logical Maximum (100)
        0xB1, 0x02, //   Feature (Data,Var,Abs)
        0xC0, // End Collection
    ];

    /// A battery-system collection: report 7 input with state of charge
    /// (0..255 written as one byte 0xFF) and a charging bit.
    pub const BATTERY_SYSTEM_INPUT: &[u8] = &[
        0x05, 0x85, // Usage Page (Battery System)
        0x09, 0x01, // Usage (SMB Battery Mode) - any collection usage
        0xA1, 0x01, // Collection (Application)
        0x85, 0x07, //   Report ID (7)
        0x09, 0x65, //   Usage (Absolute State Of Charge)
        0x15, 0x00, //   Logical Minimum (0)
        0x25, 0xFF, //   Logical Maximum (255) - one byte, must read unsigned
        0x75, 0x08, //   Report Size (8)
        0x95, 0x01, //   Report Count (1)
        0x81, 0x02, //   Input (Data,Var,Abs)
        0x09, 0x44, //   Usage (Charging)
        0x25, 0x01, //   Logical Maximum (1)
        0x75, 0x01, //   Report Size (1)
        0x81, 0x02, //   Input (Data,Var,Abs)
        0x75, 0x07, //   Report Size (7)
        0x81, 0x01, //   Input (Const) padding
        0xC0, // End Collection
    ];

    #[test]
    fn finds_feature_battery_strength() {
        let f = find_battery(MOUSE_WITH_FEATURE_BATTERY);
        assert_eq!(
            f.level,
            Some(Field {
                kind: ReportKind::Feature,
                report_id: 5,
                bit_offset: 8,
                bit_size: 8,
                logical_min: 0,
                logical_max: 100,
            })
        );
        assert_eq!(f.charging, None);
        assert_eq!(f.level.unwrap().percent(&[0x00, 42]), Some(42));
    }

    #[test]
    fn finds_battery_system_input_and_charging() {
        let f = find_battery(BATTERY_SYSTEM_INPUT);
        let level = f.level.unwrap();
        assert_eq!(level.kind, ReportKind::Input);
        assert_eq!(level.report_id, 7);
        assert_eq!(level.logical_max, 255);
        assert_eq!(level.percent(&[255, 0]), Some(100));
        assert_eq!(level.percent(&[0x80, 0]), Some(50));
        let charging = f.charging.unwrap();
        assert_eq!(charging.bit_offset, 8);
        assert_eq!(charging.raw(&[0, 1]), Some(1));
        assert_eq!(charging.raw(&[0, 0]), Some(0));
    }

    #[test]
    fn descriptor_without_battery() {
        let plain_mouse = &MOUSE_WITH_FEATURE_BATTERY[..44];
        assert_eq!(find_battery(plain_mouse), BatteryFields::default());
        assert_eq!(find_battery(&[]), BatteryFields::default());
    }

    #[test]
    fn truncated_descriptor_does_not_panic() {
        for n in 0..BATTERY_SYSTEM_INPUT.len() {
            find_battery(&BATTERY_SYSTEM_INPUT[..n]);
        }
        find_battery(&[0xFE, 0xFF]);
        find_battery(&[0x27, 0x01]);
    }

    #[test]
    fn signed_field_and_short_data() {
        let f = Field {
            kind: ReportKind::Input,
            report_id: 0,
            bit_offset: 0,
            bit_size: 8,
            logical_min: -127,
            logical_max: 127,
        };
        assert_eq!(f.raw(&[0xFF]), Some(-1));
        assert_eq!(f.raw(&[]), None);
    }
}
