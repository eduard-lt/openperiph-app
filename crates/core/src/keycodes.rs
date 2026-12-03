//! QMK keycodes as VIA keyboards store them (PLAN.md Phase 8).
//!
//! A key in a VIA keymap is a 16-bit QMK keycode. Basic keys (`0x0000` to
//! `0x00FF`, mostly HID usages) and modifier combinations (`0x0100` to
//! `0x1FFF`) mean the same everywhere, but QMK renumbered most of the rest
//! (layer keys, macros, lighting, keyboard-specific keys) more than once, so
//! the VIA protocol version decides which numbering a board uses:
//!
//! | Protocol | [`Table`] | Notes |
//! |---|---|---|
//! | 10 | `V10` | QMK before 0.19: `MO(n)` = `0x5100 + n`, mod-tap `0x6000` |
//! | 11 | `V11` | QMK 0.19 numbering, VIA macros at `0x7702`, keyboard keys at `0x7F00` |
//! | 12 | `V12` | macros at `0x7700`, keyboard keys at `0x7E00`, `RM_*` keys |
//! | 13+ | `V13` | like 12, lighting keys renamed (`UG_*`) |
//!
//! Older protocols are shown but not edited. A code this module doesn't
//! know is shown as hex and never rewritten (a vendor's own keycode).
//!
//! Written from QMK's documented keycode values; the names are QMK's.

use anyhow::{anyhow, bail, Result};

/// Which numbering a keyboard uses. See the module docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Table {
    V10,
    V11,
    V12,
    V13,
}

/// Where a keycode is offered in the picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Basic,
    Modifiers,
    Media,
    Mouse,
    Layers,
    Lighting,
    Macros,
    /// The keyboard's own keys (a definition's `customKeycodes`).
    Keyboard,
    Special,
}

impl Category {
    pub fn name(self) -> &'static str {
        match self {
            Category::Basic => "Basic",
            Category::Modifiers => "Modifiers",
            Category::Media => "Media and system",
            Category::Mouse => "Mouse",
            Category::Layers => "Layers",
            Category::Lighting => "Lighting",
            Category::Macros => "Macros",
            Category::Keyboard => "Keyboard",
            Category::Special => "Special",
        }
    }
}

/// A keycode with a name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Named {
    pub code: u16,
    /// QMK name, e.g. `KC_ESC`.
    pub name: &'static str,
    /// What the key cap shows, e.g. `Esc`.
    pub label: &'static str,
    pub category: Category,
}

/// Layer-key families, `MO(n)` and friends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKey {
    /// `TO(n)`: switch to the layer.
    To,
    /// `MO(n)`: the layer while held.
    Momentary,
    /// `DF(n)`: set the default layer.
    Default,
    /// `TG(n)`: toggle the layer.
    Toggle,
    /// `OSL(n)`: the layer for the next key.
    OneShot,
    /// `TT(n)`: hold for the layer, tap a few times to toggle it.
    TapToggle,
}

impl LayerKey {
    pub const ALL: [LayerKey; 6] = [
        LayerKey::Momentary,
        LayerKey::Toggle,
        LayerKey::To,
        LayerKey::OneShot,
        LayerKey::TapToggle,
        LayerKey::Default,
    ];

    pub fn name(self) -> &'static str {
        match self {
            LayerKey::To => "TO",
            LayerKey::Momentary => "MO",
            LayerKey::Default => "DF",
            LayerKey::Toggle => "TG",
            LayerKey::OneShot => "OSL",
            LayerKey::TapToggle => "TT",
        }
    }

    pub fn describe(self) -> &'static str {
        match self {
            LayerKey::To => "Switch to layer",
            LayerKey::Momentary => "Layer while held",
            LayerKey::Default => "Set default layer",
            LayerKey::Toggle => "Toggle layer",
            LayerKey::OneShot => "Layer for the next key",
            LayerKey::TapToggle => "Hold for layer, tap to toggle",
        }
    }
}

/// Number ranges of one numbering.
struct Ranges {
    mod_tap: u16,
    layer_mod: u16,
    /// Bits of the modifier part of `LM(layer, mods)`.
    layer_mod_bits: u16,
    to: u16,
    momentary: u16,
    default: u16,
    toggle: u16,
    one_shot_layer: u16,
    one_shot_mod: u16,
    tap_toggle: u16,
    /// First VIA macro key (`M0`) and how many there are.
    macro_first: u16,
    macro_count: u16,
    /// First keyboard-specific key (`USER00` / `QK_KB_0`) and how many.
    kb_first: u16,
    kb_count: u16,
}

const MODS: u16 = 0x0100;
const LAYER_TAP: u16 = 0x4000;
/// Layer keys address layers 0–31, layer-tap 0–15.
const LAYER_SPAN: u16 = 0x20;

impl Table {
    /// The numbering a board speaking this VIA protocol uses; `None` for
    /// protocols too old to edit.
    pub fn for_protocol(protocol: u16) -> Option<Table> {
        Some(match protocol {
            10 => Table::V10,
            11 => Table::V11,
            12 => Table::V12,
            13.. => Table::V13,
            _ => return None,
        })
    }

    fn ranges(self) -> Ranges {
        match self {
            Table::V10 => Ranges {
                mod_tap: 0x6000,
                layer_mod: 0x5900,
                layer_mod_bits: 4,
                to: 0x5000,
                momentary: 0x5100,
                default: 0x5200,
                toggle: 0x5300,
                one_shot_layer: 0x5400,
                one_shot_mod: 0x5500,
                tap_toggle: 0x5800,
                macro_first: 0x5F12,
                macro_count: 16,
                kb_first: 0x5F80,
                kb_count: 16,
            },
            Table::V11 | Table::V12 | Table::V13 => {
                let (macro_first, macro_count, kb_first, kb_count) = if self == Table::V11 {
                    (0x7702, 16, 0x7F00, 0x100)
                } else {
                    (0x7700, 0x80, 0x7E00, 0x100)
                };
                Ranges {
                    mod_tap: 0x2000,
                    layer_mod: 0x5000,
                    layer_mod_bits: 5,
                    to: 0x5200,
                    momentary: 0x5220,
                    default: 0x5240,
                    toggle: 0x5260,
                    one_shot_layer: 0x5280,
                    one_shot_mod: 0x52A0,
                    tap_toggle: 0x52C0,
                    macro_first,
                    macro_count,
                    kb_first,
                    kb_count,
                }
            }
        }
    }

    fn layer_base(&self, k: LayerKey) -> u16 {
        let r = self.ranges();
        match k {
            LayerKey::To => r.to,
            LayerKey::Momentary => r.momentary,
            LayerKey::Default => r.default,
            LayerKey::Toggle => r.toggle,
            LayerKey::OneShot => r.one_shot_layer,
            LayerKey::TapToggle => r.tap_toggle,
        }
    }

    /// `MO(layer)` and friends.
    pub fn layer_key(self, k: LayerKey, layer: u8) -> Result<u16> {
        if u16::from(layer) >= LAYER_SPAN {
            bail!("layer {layer} is out of range (0–31)");
        }
        Ok(self.layer_base(k) + u16::from(layer))
    }

    /// `LT(layer, kc)`: the layer while held, `kc` when tapped.
    pub fn layer_tap(self, layer: u8, kc: u16) -> Result<u16> {
        if layer > 15 || kc > 0xFF {
            bail!("LT takes a layer 0–15 and a basic key");
        }
        Ok(LAYER_TAP | u16::from(layer) << 8 | kc)
    }

    /// `M<n>`: VIA macro `n`.
    pub fn macro_key(self, n: u8) -> Result<u16> {
        let r = self.ranges();
        if u16::from(n) >= r.macro_count {
            bail!("macro {n} is out of range (0–{})", r.macro_count - 1);
        }
        Ok(r.macro_first + u16::from(n))
    }

    /// The `n`th keyboard-specific key (a definition's `customKeycodes[n]`).
    pub fn custom_key(self, n: usize) -> Option<u16> {
        let r = self.ranges();
        (n < r.kb_count as usize).then(|| r.kb_first + n as u16)
    }

    /// Which custom key a code is, if it is one.
    pub fn custom_index(self, code: u16) -> Option<usize> {
        let r = self.ranges();
        (code >= r.kb_first && code < r.kb_first + r.kb_count).then(|| (code - r.kb_first) as usize)
    }

    /// Which macro a code plays, if any.
    pub fn macro_index(self, code: u16) -> Option<u8> {
        let r = self.ranges();
        (code >= r.macro_first && code < r.macro_first + r.macro_count)
            .then(|| (code - r.macro_first) as u8)
    }

    /// Every named keycode of this numbering (not the parameterised ones:
    /// see [`Table::layer_key`], [`Table::macro_key`]…).
    pub fn named(self) -> impl Iterator<Item = Named> {
        let mouse_old = self == Table::V10;
        BASIC
            .iter()
            .chain(MEDIA)
            .chain(MODIFIER_KEYS)
            .map(|&(code, name, label, category)| Named {
                code,
                name,
                label,
                category,
            })
            .chain(MOUSE.iter().filter(move |m| !(mouse_old && m.1 == 0)).map(
                move |&(new, old, name)| Named {
                    code: if mouse_old { old } else { new },
                    name,
                    label: mouse_label(name),
                    category: Category::Mouse,
                },
            ))
            .chain(
                self.quantum()
                    .iter()
                    .map(|&(code, name, label, category)| Named {
                        code,
                        name,
                        label,
                        category,
                    }),
            )
    }

    fn quantum(self) -> &'static [(u16, &'static str, &'static str, Category)] {
        match self {
            Table::V10 => QUANTUM_V10,
            Table::V11 => QUANTUM_V11,
            Table::V12 => QUANTUM_V12,
            Table::V13 => QUANTUM_V13,
        }
    }

    /// Keycodes OpenPeriph never assigns: they jump to the bootloader or
    /// wipe the keyboard's settings when pressed.
    pub fn is_forbidden(self, code: u16) -> bool {
        match self {
            // RESET, DEBUG, EEPROM reset
            Table::V10 => matches!(code, 0x5C00 | 0x5C01 | 0x5CDA),
            // QK_BOOT, QK_REBOOT, QK_DEBUG_TOGGLE, QK_CLEAR_EEPROM, QK_MAKE
            _ => matches!(code, 0x7C00..=0x7C04),
        }
    }

    fn find_code(self, code: u16) -> Option<Named> {
        self.named().find(|n| n.code == code)
    }

    fn find_name(self, name: &str) -> Option<u16> {
        let upper = name.to_ascii_uppercase();
        if let Some(n) = self.named().find(|n| n.name == upper) {
            return Some(n.code);
        }
        ALIASES
            .iter()
            .find(|(a, _)| *a == upper)
            .and_then(|(_, canon)| self.named().find(|n| n.name == *canon))
            .map(|n| n.code)
    }

    /// The QMK expression for a code: `KC_A`, `LCTL(KC_C)`, `MO(1)`,
    /// `LT(2,KC_SPC)`, `MT(LCTL|LSFT,KC_A)`, `M3`, `CUSTOM(4)`, or `0x7E05`.
    /// [`Table::parse`] reads all of these back.
    pub fn format(self, code: u16) -> String {
        if let Some(n) = self.find_code(code) {
            return n.name.to_owned();
        }
        let r = self.ranges();
        // A modifier part with no modifier in it has no expression.
        let has_mods = |bits: u16| bits & 0x0F != 0;
        match code {
            0x0100..=0x1FFF if has_mods(code >> 8) => {
                let kc = code & 0xFF;
                let mut s = self.format(kc);
                for m in mod_names((code >> 8) as u8 & 0x1F).iter().rev() {
                    s = format!("{m}({s})");
                }
                return s;
            }
            0x4000..=0x4FFF => {
                return format!("LT({},{})", (code >> 8) & 0x0F, self.format(code & 0xFF))
            }
            _ => {}
        }
        if code >= r.mod_tap && code < r.mod_tap + 0x2000 && has_mods(code >> 8) {
            let mods = ((code >> 8) & 0x1F) as u8;
            return format!(
                "MT({},{})",
                mod_names(mods).join("|"),
                self.format(code & 0xFF)
            );
        }
        let lm_span = 16u16 << r.layer_mod_bits;
        let lm_mask = (1u16 << r.layer_mod_bits) - 1;
        if code >= r.layer_mod
            && code < r.layer_mod + lm_span
            && has_mods((code - r.layer_mod) & lm_mask)
        {
            let off = code - r.layer_mod;
            let mask = lm_mask;
            return format!(
                "LM({},{})",
                off >> r.layer_mod_bits,
                mod_names((off & mask) as u8).join("|")
            );
        }
        if code >= r.one_shot_mod && code < r.one_shot_mod + 0x20 && has_mods(code - r.one_shot_mod)
        {
            return format!(
                "OSM({})",
                mod_names((code - r.one_shot_mod) as u8 & 0x1F).join("|")
            );
        }
        for k in LayerKey::ALL {
            let base = self.layer_base(k);
            if code >= base && code < base + LAYER_SPAN {
                return format!("{}({})", k.name(), code - base);
            }
        }
        if let Some(n) = self.macro_index(code) {
            return format!("M{n}");
        }
        if let Some(n) = self.custom_index(code) {
            return format!("CUSTOM({n})");
        }
        format!("0x{code:04X}")
    }

    /// What a key cap shows for a code: `A`, `Esc`, `Ctrl+C`, `MO 1`,
    /// `LT1 Space`, `M3`. `custom` names the keyboard's own keys.
    pub fn label(self, code: u16, custom: &[String]) -> String {
        if let Some(n) = self.find_code(code) {
            return n.label.to_owned();
        }
        let r = self.ranges();
        match code {
            0x0100..=0x1FFF => {
                let mods = mod_words((code >> 8) as u8 & 0x1F);
                return format!("{}+{}", mods, self.label(code & 0xFF, custom));
            }
            0x4000..=0x4FFF => {
                return format!(
                    "LT{} {}",
                    (code >> 8) & 0x0F,
                    self.label(code & 0xFF, custom)
                )
            }
            _ => {}
        }
        if code >= r.mod_tap && code < r.mod_tap + 0x2000 {
            let mods = mod_words(((code >> 8) & 0x1F) as u8);
            return format!("{} / {}", self.label(code & 0xFF, custom), mods);
        }
        if let Some(n) = self.custom_index(code) {
            if let Some(name) = custom.get(n) {
                return name.clone();
            }
        }
        let f = self.format(code);
        // MO(1) → "MO 1"
        if let Some((head, rest)) = f.split_once('(') {
            if LayerKey::ALL.iter().any(|k| k.name() == head) {
                return format!("{head} {}", rest.trim_end_matches(')'));
            }
        }
        f
    }

    /// Read a keycode: a name (`KC_A`, `A`, `ESC`), an expression as
    /// [`Table::format`] writes it, or a number (`0x7E05`). Custom keys by
    /// name need `custom`.
    pub fn parse(self, s: &str, custom: &[String]) -> Result<u16> {
        let s = s.trim();
        if s.is_empty() {
            bail!("empty keycode");
        }
        if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
            return u16::from_str_radix(hex, 16).map_err(|_| anyhow!("bad hex keycode '{s}'"));
        }
        if let Some(code) = self.find_name(s) {
            return Ok(code);
        }
        if !s.contains('(') {
            // Bare names without KC_: "A", "esc", "f5".
            if let Some(code) = self.find_name(&format!("KC_{s}")) {
                return Ok(code);
            }
            if let Some(n) = s.strip_prefix('M').or_else(|| s.strip_prefix('m')) {
                if let Ok(n) = n.parse::<u8>() {
                    return self.macro_key(n);
                }
            }
            if let Some(i) = custom.iter().position(|c| c.eq_ignore_ascii_case(s)) {
                return self
                    .custom_key(i)
                    .ok_or_else(|| anyhow!("too many keyboard keys"));
            }
            bail!("unknown keycode '{s}'");
        }
        let (head, rest) = s.split_once('(').unwrap_or((s, ""));
        let inner = rest
            .strip_suffix(')')
            .ok_or_else(|| anyhow!("missing ')' in '{s}'"))?;
        let head = head.trim().to_ascii_uppercase();
        let num = |t: &str| -> Result<u8> {
            t.trim()
                .parse::<u8>()
                .map_err(|_| anyhow!("expected a number, got '{t}'"))
        };
        if let Some(k) = LayerKey::ALL.iter().find(|k| k.name() == head) {
            return self.layer_key(*k, num(inner)?);
        }
        match head.as_str() {
            "LT" => {
                let (l, kc) = split2(inner)?;
                let kc = self.parse(kc, custom)?;
                self.layer_tap(num(l)?, kc)
            }
            "MT" => {
                let (m, kc) = split2(inner)?;
                let kc = self.parse(kc, custom)?;
                if kc > 0xFF {
                    bail!("MT takes a basic key");
                }
                Ok(self.ranges().mod_tap | u16::from(parse_mods(m)?) << 8 | kc)
            }
            "LM" => {
                let (l, m) = split2(inner)?;
                let r = self.ranges();
                let l = u16::from(num(l)?);
                let mods = u16::from(parse_mods(m)?);
                if l > 15 || mods >= 1 << r.layer_mod_bits {
                    bail!("LM takes a layer 0–15 and modifiers");
                }
                Ok(r.layer_mod + (l << r.layer_mod_bits) + mods)
            }
            "OSM" => Ok(self.ranges().one_shot_mod + u16::from(parse_mods(inner)?)),
            "CUSTOM" => self
                .custom_key(num(inner)? as usize)
                .ok_or_else(|| anyhow!("no keyboard key {inner}")),
            _ => {
                let bit = mod_bit(&head).ok_or_else(|| anyhow!("unknown function '{head}'"))?;
                let kc = self.parse(inner, custom)?;
                if kc > 0x1FFF {
                    bail!("{head}() takes a basic key");
                }
                let mods = ((kc >> 8) as u8 & 0x1F) | bit;
                // Left and right modifiers can't be mixed in one code.
                if (kc >> 8) != 0 && ((kc >> 8) as u8 & 0x10) != (bit & 0x10) {
                    bail!("can't mix left and right modifiers");
                }
                Ok((MODS * u16::from(mods)) | (kc & 0xFF))
            }
        }
    }
}

fn split2(s: &str) -> Result<(&str, &str)> {
    s.split_once(',')
        .ok_or_else(|| anyhow!("expected two arguments in '{s}'"))
}

/// Modifier bits: 1 Ctrl, 2 Shift, 4 Alt, 8 GUI, 0x10 right-hand.
fn mod_bit(name: &str) -> Option<u8> {
    Some(match name {
        "LCTL" | "C" => 0x01,
        "LSFT" | "S" => 0x02,
        "LALT" | "A" | "LOPT" => 0x04,
        "LGUI" | "G" | "LWIN" | "LCMD" => 0x08,
        "RCTL" => 0x11,
        "RSFT" => 0x12,
        "RALT" | "ROPT" | "ALGR" => 0x14,
        "RGUI" | "RWIN" | "RCMD" => 0x18,
        _ => return None,
    })
}

fn parse_mods(s: &str) -> Result<u8> {
    let mut bits = 0u8;
    for part in s.split('|') {
        let p = part.trim().to_ascii_uppercase();
        let p = p.strip_prefix("MOD_").unwrap_or(&p);
        bits |= mod_bit(p).ok_or_else(|| anyhow!("unknown modifier '{part}'"))?;
    }
    if bits == 0 {
        bail!("no modifiers");
    }
    Ok(bits)
}

fn mod_names(bits: u8) -> Vec<&'static str> {
    let right = bits & 0x10 != 0;
    let mut v = Vec::new();
    for (bit, l, r) in [
        (0x01, "LCTL", "RCTL"),
        (0x02, "LSFT", "RSFT"),
        (0x04, "LALT", "RALT"),
        (0x08, "LGUI", "RGUI"),
    ] {
        if bits & bit != 0 {
            v.push(if right { r } else { l });
        }
    }
    v
}

fn mod_words(bits: u8) -> String {
    let right = if bits & 0x10 != 0 { "R" } else { "" };
    let mut v = Vec::new();
    for (bit, w) in [
        (0x01, "Ctrl"),
        (0x02, "Shift"),
        (0x04, "Alt"),
        (0x08, "Win"),
    ] {
        if bits & bit != 0 {
            v.push(format!("{right}{w}"));
        }
    }
    v.join("+")
}

fn mouse_label(name: &str) -> &'static str {
    MOUSE_LABELS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, l)| *l)
        .unwrap_or("Mouse")
}

use Category::*;

type Row = (u16, &'static str, &'static str, Category);

/// `0x00`–`0xA4` and the modifiers: HID keyboard usages, the same in every
/// numbering.
const BASIC: &[Row] = &[
    (0x00, "KC_NO", "", Special),
    (0x01, "KC_TRNS", "▽", Special),
    (0x04, "KC_A", "A", Basic),
    (0x05, "KC_B", "B", Basic),
    (0x06, "KC_C", "C", Basic),
    (0x07, "KC_D", "D", Basic),
    (0x08, "KC_E", "E", Basic),
    (0x09, "KC_F", "F", Basic),
    (0x0A, "KC_G", "G", Basic),
    (0x0B, "KC_H", "H", Basic),
    (0x0C, "KC_I", "I", Basic),
    (0x0D, "KC_J", "J", Basic),
    (0x0E, "KC_K", "K", Basic),
    (0x0F, "KC_L", "L", Basic),
    (0x10, "KC_M", "M", Basic),
    (0x11, "KC_N", "N", Basic),
    (0x12, "KC_O", "O", Basic),
    (0x13, "KC_P", "P", Basic),
    (0x14, "KC_Q", "Q", Basic),
    (0x15, "KC_R", "R", Basic),
    (0x16, "KC_S", "S", Basic),
    (0x17, "KC_T", "T", Basic),
    (0x18, "KC_U", "U", Basic),
    (0x19, "KC_V", "V", Basic),
    (0x1A, "KC_W", "W", Basic),
    (0x1B, "KC_X", "X", Basic),
    (0x1C, "KC_Y", "Y", Basic),
    (0x1D, "KC_Z", "Z", Basic),
    (0x1E, "KC_1", "1", Basic),
    (0x1F, "KC_2", "2", Basic),
    (0x20, "KC_3", "3", Basic),
    (0x21, "KC_4", "4", Basic),
    (0x22, "KC_5", "5", Basic),
    (0x23, "KC_6", "6", Basic),
    (0x24, "KC_7", "7", Basic),
    (0x25, "KC_8", "8", Basic),
    (0x26, "KC_9", "9", Basic),
    (0x27, "KC_0", "0", Basic),
    (0x28, "KC_ENT", "Enter", Basic),
    (0x29, "KC_ESC", "Esc", Basic),
    (0x2A, "KC_BSPC", "Backspace", Basic),
    (0x2B, "KC_TAB", "Tab", Basic),
    (0x2C, "KC_SPC", "Space", Basic),
    (0x2D, "KC_MINS", "-", Basic),
    (0x2E, "KC_EQL", "=", Basic),
    (0x2F, "KC_LBRC", "[", Basic),
    (0x30, "KC_RBRC", "]", Basic),
    (0x31, "KC_BSLS", "\\", Basic),
    (0x32, "KC_NUHS", "ISO #", Basic),
    (0x33, "KC_SCLN", ";", Basic),
    (0x34, "KC_QUOT", "'", Basic),
    (0x35, "KC_GRV", "`", Basic),
    (0x36, "KC_COMM", ",", Basic),
    (0x37, "KC_DOT", ".", Basic),
    (0x38, "KC_SLSH", "/", Basic),
    (0x39, "KC_CAPS", "Caps Lock", Basic),
    (0x3A, "KC_F1", "F1", Basic),
    (0x3B, "KC_F2", "F2", Basic),
    (0x3C, "KC_F3", "F3", Basic),
    (0x3D, "KC_F4", "F4", Basic),
    (0x3E, "KC_F5", "F5", Basic),
    (0x3F, "KC_F6", "F6", Basic),
    (0x40, "KC_F7", "F7", Basic),
    (0x41, "KC_F8", "F8", Basic),
    (0x42, "KC_F9", "F9", Basic),
    (0x43, "KC_F10", "F10", Basic),
    (0x44, "KC_F11", "F11", Basic),
    (0x45, "KC_F12", "F12", Basic),
    (0x46, "KC_PSCR", "Print Screen", Basic),
    (0x47, "KC_SCRL", "Scroll Lock", Basic),
    (0x48, "KC_PAUS", "Pause", Basic),
    (0x49, "KC_INS", "Insert", Basic),
    (0x4A, "KC_HOME", "Home", Basic),
    (0x4B, "KC_PGUP", "Page Up", Basic),
    (0x4C, "KC_DEL", "Delete", Basic),
    (0x4D, "KC_END", "End", Basic),
    (0x4E, "KC_PGDN", "Page Down", Basic),
    (0x4F, "KC_RGHT", "→", Basic),
    (0x50, "KC_LEFT", "←", Basic),
    (0x51, "KC_DOWN", "↓", Basic),
    (0x52, "KC_UP", "↑", Basic),
    (0x53, "KC_NUM", "Num Lock", Basic),
    (0x54, "KC_PSLS", "Num /", Basic),
    (0x55, "KC_PAST", "Num *", Basic),
    (0x56, "KC_PMNS", "Num -", Basic),
    (0x57, "KC_PPLS", "Num +", Basic),
    (0x58, "KC_PENT", "Num Enter", Basic),
    (0x59, "KC_P1", "Num 1", Basic),
    (0x5A, "KC_P2", "Num 2", Basic),
    (0x5B, "KC_P3", "Num 3", Basic),
    (0x5C, "KC_P4", "Num 4", Basic),
    (0x5D, "KC_P5", "Num 5", Basic),
    (0x5E, "KC_P6", "Num 6", Basic),
    (0x5F, "KC_P7", "Num 7", Basic),
    (0x60, "KC_P8", "Num 8", Basic),
    (0x61, "KC_P9", "Num 9", Basic),
    (0x62, "KC_P0", "Num 0", Basic),
    (0x63, "KC_PDOT", "Num .", Basic),
    (0x64, "KC_NUBS", "ISO \\", Basic),
    (0x65, "KC_APP", "Menu", Basic),
    (0x67, "KC_PEQL", "Num =", Basic),
    (0x68, "KC_F13", "F13", Basic),
    (0x69, "KC_F14", "F14", Basic),
    (0x6A, "KC_F15", "F15", Basic),
    (0x6B, "KC_F16", "F16", Basic),
    (0x6C, "KC_F17", "F17", Basic),
    (0x6D, "KC_F18", "F18", Basic),
    (0x6E, "KC_F19", "F19", Basic),
    (0x6F, "KC_F20", "F20", Basic),
    (0x70, "KC_F21", "F21", Basic),
    (0x71, "KC_F22", "F22", Basic),
    (0x72, "KC_F23", "F23", Basic),
    (0x73, "KC_F24", "F24", Basic),
    (0x85, "KC_PCMM", "Num ,", Basic),
    (0x87, "KC_INT1", "Ro", Basic),
    (0x88, "KC_INT2", "Kana", Basic),
    (0x89, "KC_INT3", "¥", Basic),
    (0x8A, "KC_INT4", "Henkan", Basic),
    (0x8B, "KC_INT5", "Muhenkan", Basic),
    (0x90, "KC_LNG1", "Han/Yeong", Basic),
    (0x91, "KC_LNG2", "Hanja", Basic),
];

const MODIFIER_KEYS: &[Row] = &[
    (0xE0, "KC_LCTL", "Ctrl", Modifiers),
    (0xE1, "KC_LSFT", "Shift", Modifiers),
    (0xE2, "KC_LALT", "Alt", Modifiers),
    (0xE3, "KC_LGUI", "Win", Modifiers),
    (0xE4, "KC_RCTL", "Right Ctrl", Modifiers),
    (0xE5, "KC_RSFT", "Right Shift", Modifiers),
    (0xE6, "KC_RALT", "Right Alt", Modifiers),
    (0xE7, "KC_RGUI", "Right Win", Modifiers),
];

/// `0xA5`–`0xC2`: system and consumer keys (QMK maps them to the right
/// HID pages), the same in every numbering VIA edits.
const MEDIA: &[Row] = &[
    (0xA5, "KC_PWR", "Power", Media),
    (0xA6, "KC_SLEP", "Sleep", Media),
    (0xA7, "KC_WAKE", "Wake", Media),
    (0xA8, "KC_MUTE", "Mute", Media),
    (0xA9, "KC_VOLU", "Volume up", Media),
    (0xAA, "KC_VOLD", "Volume down", Media),
    (0xAB, "KC_MNXT", "Next track", Media),
    (0xAC, "KC_MPRV", "Previous track", Media),
    (0xAD, "KC_MSTP", "Stop", Media),
    (0xAE, "KC_MPLY", "Play/Pause", Media),
    (0xAF, "KC_MSEL", "Media select", Media),
    (0xB0, "KC_EJCT", "Eject", Media),
    (0xB1, "KC_MAIL", "Mail", Media),
    (0xB2, "KC_CALC", "Calculator", Media),
    (0xB3, "KC_MYCM", "This PC", Media),
    (0xB4, "KC_WSCH", "Browser search", Media),
    (0xB5, "KC_WHOM", "Browser home", Media),
    (0xB6, "KC_WBAK", "Browser back", Media),
    (0xB7, "KC_WFWD", "Browser forward", Media),
    (0xB8, "KC_WSTP", "Browser stop", Media),
    (0xB9, "KC_WREF", "Browser refresh", Media),
    (0xBA, "KC_WFAV", "Favourites", Media),
    (0xBB, "KC_MFFD", "Fast forward", Media),
    (0xBC, "KC_MRWD", "Rewind", Media),
    (0xBD, "KC_BRIU", "Brightness up", Media),
    (0xBE, "KC_BRID", "Brightness down", Media),
];

/// Mouse keys: code from protocol 11, code before it (0: none), name.
const MOUSE: &[(u16, u16, &str)] = &[
    (0xCD, 0xF0, "KC_MS_U"),
    (0xCE, 0xF1, "KC_MS_D"),
    (0xCF, 0xF2, "KC_MS_L"),
    (0xD0, 0xF3, "KC_MS_R"),
    (0xD1, 0xF4, "KC_BTN1"),
    (0xD2, 0xF5, "KC_BTN2"),
    (0xD3, 0xF6, "KC_BTN3"),
    (0xD4, 0xF7, "KC_BTN4"),
    (0xD5, 0xF8, "KC_BTN5"),
    (0xD6, 0, "KC_BTN6"),
    (0xD7, 0, "KC_BTN7"),
    (0xD8, 0, "KC_BTN8"),
    (0xD9, 0xF9, "KC_WH_U"),
    (0xDA, 0xFA, "KC_WH_D"),
    (0xDB, 0xFB, "KC_WH_L"),
    (0xDC, 0xFC, "KC_WH_R"),
];

const MOUSE_LABELS: &[(&str, &str)] = &[
    ("KC_MS_U", "Mouse ↑"),
    ("KC_MS_D", "Mouse ↓"),
    ("KC_MS_L", "Mouse ←"),
    ("KC_MS_R", "Mouse →"),
    ("KC_BTN1", "Click 1"),
    ("KC_BTN2", "Click 2"),
    ("KC_BTN3", "Click 3"),
    ("KC_BTN4", "Click 4"),
    ("KC_BTN5", "Click 5"),
    ("KC_BTN6", "Click 6"),
    ("KC_BTN7", "Click 7"),
    ("KC_BTN8", "Click 8"),
    ("KC_WH_U", "Wheel ↑"),
    ("KC_WH_D", "Wheel ↓"),
    ("KC_WH_L", "Wheel ←"),
    ("KC_WH_R", "Wheel →"),
];

/// Other spellings accepted by [`Table::parse`].
const ALIASES: &[(&str, &str)] = &[
    ("KC_ENTER", "KC_ENT"),
    ("KC_ESCAPE", "KC_ESC"),
    ("KC_BACKSPACE", "KC_BSPC"),
    ("KC_SPACE", "KC_SPC"),
    ("KC_TRANSPARENT", "KC_TRNS"),
    ("_______", "KC_TRNS"),
    ("XXXXXXX", "KC_NO"),
    ("KC_DELETE", "KC_DEL"),
    ("KC_SLCK", "KC_SCRL"),
    ("KC_NLCK", "KC_NUM"),
    ("KC_RIGHT", "KC_RGHT"),
    ("KC_APPLICATION", "KC_APP"),
    ("KC_LCTRL", "KC_LCTL"),
    ("KC_RCTRL", "KC_RCTL"),
    ("KC_LSHIFT", "KC_LSFT"),
    ("KC_RSHIFT", "KC_RSFT"),
    ("KC_LWIN", "KC_LGUI"),
    ("KC_RWIN", "KC_RGUI"),
    ("KC_GESC", "QK_GESC"),
    ("RESET", "QK_BOOT"),
];

// Quantum keys per numbering. Bootloader, reboot, debug and EEPROM-clear
// keys are deliberately missing: OpenPeriph never offers them
// ([`Table::is_forbidden`]).

const QUANTUM_V10: &[Row] = &[
    (0x5C16, "QK_GESC", "Esc / `", Special),
    (0x5CD7, "KC_LSPO", "LShift (", Special),
    (0x5CD8, "KC_RSPC", "RShift )", Special),
    (0x5CD9, "KC_SFTENT", "Shift Enter", Special),
    (0x5F10, "FN_MO13", "Fn1 (Fn3)", Layers),
    (0x5F11, "FN_MO23", "Fn2 (Fn3)", Layers),
    (0x5CBB, "BL_ON", "Backlight on", Lighting),
    (0x5CBC, "BL_OFF", "Backlight off", Lighting),
    (0x5CBF, "BL_TOGG", "Backlight toggle", Lighting),
    (0x5CBD, "BL_DOWN", "Backlight −", Lighting),
    (0x5CBE, "BL_UP", "Backlight +", Lighting),
    (0x5CC0, "BL_STEP", "Backlight cycle", Lighting),
    (0x5CC1, "BL_BRTG", "Backlight breathing", Lighting),
    (0x5CC2, "RGB_TOG", "RGB toggle", Lighting),
    (0x5CC3, "RGB_MOD", "RGB mode +", Lighting),
    (0x5CC4, "RGB_RMOD", "RGB mode −", Lighting),
    (0x5CC5, "RGB_HUI", "Hue +", Lighting),
    (0x5CC6, "RGB_HUD", "Hue −", Lighting),
    (0x5CC7, "RGB_SAI", "Saturation +", Lighting),
    (0x5CC8, "RGB_SAD", "Saturation −", Lighting),
    (0x5CC9, "RGB_VAI", "Brightness +", Lighting),
    (0x5CCA, "RGB_VAD", "Brightness −", Lighting),
    (0x5CCB, "RGB_SPI", "Effect speed +", Lighting),
    (0x5CCC, "RGB_SPD", "Effect speed −", Lighting),
];

const QUANTUM_V11: &[Row] = &[
    (0x7C16, "QK_GESC", "Esc / `", Special),
    (0x7C1A, "KC_LSPO", "LShift (", Special),
    (0x7C1B, "KC_RSPC", "RShift )", Special),
    (0x7C1E, "KC_SFTENT", "Shift Enter", Special),
    (0x7013, "NK_TOGG", "NKRO toggle", Special),
    (0x7700, "FN_MO13", "Fn1 (Fn3)", Layers),
    (0x7701, "FN_MO23", "Fn2 (Fn3)", Layers),
    (0x7800, "BL_ON", "Backlight on", Lighting),
    (0x7801, "BL_OFF", "Backlight off", Lighting),
    (0x7802, "BL_TOGG", "Backlight toggle", Lighting),
    (0x7803, "BL_DOWN", "Backlight −", Lighting),
    (0x7804, "BL_UP", "Backlight +", Lighting),
    (0x7805, "BL_STEP", "Backlight cycle", Lighting),
    (0x7806, "BL_BRTG", "Backlight breathing", Lighting),
    (0x7820, "RGB_TOG", "RGB toggle", Lighting),
    (0x7821, "RGB_MOD", "RGB mode +", Lighting),
    (0x7822, "RGB_RMOD", "RGB mode −", Lighting),
    (0x7823, "RGB_HUI", "Hue +", Lighting),
    (0x7824, "RGB_HUD", "Hue −", Lighting),
    (0x7825, "RGB_SAI", "Saturation +", Lighting),
    (0x7826, "RGB_SAD", "Saturation −", Lighting),
    (0x7827, "RGB_VAI", "Brightness +", Lighting),
    (0x7828, "RGB_VAD", "Brightness −", Lighting),
    (0x7829, "RGB_SPI", "Effect speed +", Lighting),
    (0x782A, "RGB_SPD", "Effect speed −", Lighting),
];

const QUANTUM_V12: &[Row] = &[
    (0x7C16, "QK_GESC", "Esc / `", Special),
    (0x7C1A, "KC_LSPO", "LShift (", Special),
    (0x7C1B, "KC_RSPC", "RShift )", Special),
    (0x7C1E, "KC_SFTENT", "Shift Enter", Special),
    (0x7013, "NK_TOGG", "NKRO toggle", Special),
    (0x7C77, "FN_MO13", "Fn1 (Fn3)", Layers),
    (0x7C78, "FN_MO23", "Fn2 (Fn3)", Layers),
    (0x7800, "BL_ON", "Backlight on", Lighting),
    (0x7801, "BL_OFF", "Backlight off", Lighting),
    (0x7802, "BL_TOGG", "Backlight toggle", Lighting),
    (0x7803, "BL_DOWN", "Backlight −", Lighting),
    (0x7804, "BL_UP", "Backlight +", Lighting),
    (0x7805, "BL_STEP", "Backlight cycle", Lighting),
    (0x7806, "BL_BRTG", "Backlight breathing", Lighting),
    (0x7820, "RGB_TOG", "RGB toggle", Lighting),
    (0x7821, "RGB_MOD", "RGB mode +", Lighting),
    (0x7822, "RGB_RMOD", "RGB mode −", Lighting),
    (0x7823, "RGB_HUI", "Hue +", Lighting),
    (0x7824, "RGB_HUD", "Hue −", Lighting),
    (0x7825, "RGB_SAI", "Saturation +", Lighting),
    (0x7826, "RGB_SAD", "Saturation −", Lighting),
    (0x7827, "RGB_VAI", "Brightness +", Lighting),
    (0x7828, "RGB_VAD", "Brightness −", Lighting),
    (0x7829, "RGB_SPI", "Effect speed +", Lighting),
    (0x782A, "RGB_SPD", "Effect speed −", Lighting),
    (0x7842, "RM_TOGG", "Matrix toggle", Lighting),
    (0x7843, "RM_NEXT", "Matrix mode +", Lighting),
    (0x7844, "RM_PREV", "Matrix mode −", Lighting),
    (0x7849, "RM_VALU", "Matrix brightness +", Lighting),
    (0x784A, "RM_VALD", "Matrix brightness −", Lighting),
    (0x784B, "RM_SPDU", "Matrix speed +", Lighting),
    (0x784C, "RM_SPDD", "Matrix speed −", Lighting),
];

const QUANTUM_V13: &[Row] = &[
    (0x7C16, "QK_GESC", "Esc / `", Special),
    (0x7C1A, "KC_LSPO", "LShift (", Special),
    (0x7C1B, "KC_RSPC", "RShift )", Special),
    (0x7C1E, "KC_SFTENT", "Shift Enter", Special),
    (0x7013, "NK_TOGG", "NKRO toggle", Special),
    (0x7C77, "FN_MO13", "Fn1 (Fn3)", Layers),
    (0x7C78, "FN_MO23", "Fn2 (Fn3)", Layers),
    (0x7800, "BL_ON", "Backlight on", Lighting),
    (0x7801, "BL_OFF", "Backlight off", Lighting),
    (0x7802, "BL_TOGG", "Backlight toggle", Lighting),
    (0x7803, "BL_DOWN", "Backlight −", Lighting),
    (0x7804, "BL_UP", "Backlight +", Lighting),
    (0x7805, "BL_STEP", "Backlight cycle", Lighting),
    (0x7806, "BL_BRTG", "Backlight breathing", Lighting),
    (0x7820, "UG_TOGG", "Underglow toggle", Lighting),
    (0x7821, "UG_NEXT", "Underglow mode +", Lighting),
    (0x7822, "UG_PREV", "Underglow mode −", Lighting),
    (0x7827, "UG_VALU", "Underglow brightness +", Lighting),
    (0x7828, "UG_VALD", "Underglow brightness −", Lighting),
    (0x7829, "UG_SPDU", "Underglow speed +", Lighting),
    (0x782A, "UG_SPDD", "Underglow speed −", Lighting),
    (0x7842, "RM_TOGG", "Matrix toggle", Lighting),
    (0x7843, "RM_NEXT", "Matrix mode +", Lighting),
    (0x7844, "RM_PREV", "Matrix mode −", Lighting),
    (0x7849, "RM_VALU", "Matrix brightness +", Lighting),
    (0x784A, "RM_VALD", "Matrix brightness −", Lighting),
    (0x784B, "RM_SPDU", "Matrix speed +", Lighting),
    (0x784C, "RM_SPDD", "Matrix speed −", Lighting),
];

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Table; 4] = [Table::V10, Table::V11, Table::V12, Table::V13];

    #[test]
    fn protocol_picks_the_numbering() {
        assert_eq!(Table::for_protocol(9), None);
        assert_eq!(Table::for_protocol(10), Some(Table::V10));
        assert_eq!(Table::for_protocol(11), Some(Table::V11));
        assert_eq!(Table::for_protocol(12), Some(Table::V12));
        assert_eq!(Table::for_protocol(14), Some(Table::V13));
    }

    #[test]
    fn layer_keys_differ_between_numberings() {
        let mo1 = |t: Table| t.layer_key(LayerKey::Momentary, 1).unwrap();
        assert_eq!(mo1(Table::V10), 0x5101);
        assert_eq!(mo1(Table::V11), 0x5221);
        assert_eq!(mo1(Table::V12), 0x5221);
        assert_eq!(Table::V11.parse("MO(1)", &[]).unwrap(), 0x5221);
        assert_eq!(Table::V10.parse("mo(1)", &[]).unwrap(), 0x5101);
        assert_eq!(Table::V11.macro_key(0).unwrap(), 0x7702);
        assert_eq!(Table::V12.macro_key(0).unwrap(), 0x7700);
        assert_eq!(Table::V10.macro_key(0).unwrap(), 0x5F12);
        assert_eq!(Table::V11.custom_key(10), Some(0x7F0A));
        assert_eq!(Table::V12.custom_key(10), Some(0x7E0A));
        assert_eq!(Table::V10.custom_key(10), Some(0x5F8A));
    }

    #[test]
    fn every_named_code_round_trips() {
        for t in ALL {
            let mut seen = std::collections::HashSet::new();
            for n in t.named() {
                assert!(seen.insert(n.code), "{t:?}: {:#06x} twice", n.code);
                assert_eq!(t.format(n.code), n.name, "{t:?}");
                assert_eq!(t.parse(n.name, &[]).unwrap(), n.code, "{t:?} {}", n.name);
                assert!(!t.is_forbidden(n.code), "{t:?} offers {}", n.name);
            }
        }
    }

    #[test]
    fn every_code_formats_to_something_that_parses_back() {
        let custom: Vec<String> = vec![];
        for t in ALL {
            for code in 0..=0xFFFFu16 {
                let f = t.format(code);
                let back = t.parse(&f, &custom);
                match back {
                    Ok(c) => assert_eq!(c, code, "{t:?} {code:#06x} → {f}"),
                    Err(e) => panic!("{t:?} {code:#06x} → {f}: {e}"),
                }
            }
        }
    }

    #[test]
    fn expressions() {
        let t = Table::V11;
        assert_eq!(t.parse("LCTL(KC_C)", &[]).unwrap(), 0x0106);
        assert_eq!(t.format(0x0106), "LCTL(KC_C)");
        assert_eq!(t.label(0x0106, &[]), "Ctrl+C");
        assert_eq!(t.parse("LCTL(LSFT(KC_ESC))", &[]).unwrap(), 0x0329);
        assert_eq!(t.label(0x0329, &[]), "Ctrl+Shift+Esc");
        assert!(t.parse("LCTL(RSFT(KC_A))", &[]).is_err());
        assert_eq!(t.parse("LT(2,KC_SPC)", &[]).unwrap(), 0x422C);
        assert_eq!(t.label(0x422C, &[]), "LT2 Space");
        assert_eq!(t.parse("MT(LCTL|LSFT,KC_A)", &[]).unwrap(), 0x2304);
        assert_eq!(t.format(0x2304), "MT(LCTL|LSFT,KC_A)");
        assert_eq!(t.parse("OSM(MOD_LSFT)", &[]).unwrap(), 0x52A2);
        assert_eq!(t.parse("LM(1,LALT)", &[]).unwrap(), 0x5024);
        assert_eq!(t.label(0x5221, &[]), "MO 1");
        assert_eq!(t.parse("esc", &[]).unwrap(), 0x29);
        assert_eq!(t.parse("KC_ENTER", &[]).unwrap(), 0x28);
        assert_eq!(t.parse("M3", &[]).unwrap(), 0x7705);
        assert_eq!(t.parse("0x7F05", &[]).unwrap(), 0x7F05);
        assert!(t.parse("KC_NOPE", &[]).is_err());
        assert!(t.parse("MO(40)", &[]).is_err());
    }

    #[test]
    fn custom_keys_use_the_definition_names() {
        let custom = vec!["BT 1".to_string(), "BT 2".to_string()];
        let t = Table::V11;
        assert_eq!(t.parse("bt 2", &custom).unwrap(), 0x7F01);
        assert_eq!(t.label(0x7F01, &custom), "BT 2");
        assert_eq!(t.format(0x7F01), "CUSTOM(1)");
        assert_eq!(t.label(0x7F05, &custom), "CUSTOM(5)");
    }

    #[test]
    fn bootloader_and_eeprom_keys_are_forbidden_and_not_offered() {
        assert!(Table::V11.is_forbidden(0x7C00));
        assert!(Table::V11.is_forbidden(0x7C03));
        assert!(Table::V10.is_forbidden(0x5C00));
        assert!(!Table::V11.is_forbidden(0x29));
        assert!(Table::V11.named().all(|n| n.name != "QK_BOOT"));
        // "RESET" is understood, so it can be refused by name.
        assert!(Table::V11.parse("RESET", &[]).is_err());
    }

    #[test]
    fn mouse_keys_moved_in_protocol_11() {
        assert_eq!(Table::V10.parse("KC_BTN1", &[]).unwrap(), 0xF4);
        assert_eq!(Table::V11.parse("KC_BTN1", &[]).unwrap(), 0xD1);
        assert!(Table::V10.parse("KC_BTN6", &[]).is_err());
    }
}
