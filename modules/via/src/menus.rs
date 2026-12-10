//! A definition's custom menus as ordinary settings (DESIGN.md › Lighting):
//! `range` → Range, `dropdown` → Choice, `toggle` → Toggle, `color` → Color.
//! `showIf` becomes [`SettingDescriptor::shown_when`] when it only tests one
//! dropdown, which covers the lighting menus seen so far; anything else is
//! always shown.

use anyhow::{anyhow, bail, Result};
use openperiph_core::{intern, LightingRole, SettingDescriptor, SettingKind, Value};

use crate::definition::{Control, MenuItem};

/// One menu item, ready to be a setting.
#[derive(Debug, Clone)]
pub struct MenuSetting {
    pub id: &'static str,
    pub item: MenuItem,
    /// Choice labels as shown (tidied), with their bytes.
    pub choices: Vec<(String, u8)>,
    pub descriptor: SettingDescriptor,
}

/// `owner` charges the interned text to one keyboard.
pub fn settings(items: &[MenuItem], owner: &str) -> Result<Vec<MenuSetting>> {
    let i = |s: &str| intern::module(owner, s);
    let mut out: Vec<MenuSetting> = Vec::new();
    for item in items {
        let id_text = format!(
            "ch{}",
            item.address
                .iter()
                .map(u8::to_string)
                .collect::<Vec<_>>()
                .join("_")
        );
        if out.iter().any(|s| s.id == id_text) {
            continue; // the same value twice in a definition
        }
        let id = i(&id_text)?;
        let mut choices = Vec::new();
        let kind = match &item.control {
            Control::Range { min, max } => SettingKind::Range {
                min: *min,
                max: *max,
                step: 1,
            },
            Control::Dropdown(opts) => {
                for (label, byte) in opts {
                    let mut l = tidy(label);
                    let mut n = 2;
                    while choices.iter().any(|(c, _): &(String, u8)| *c == l) {
                        l = format!("{} {n}", tidy(label));
                        n += 1;
                    }
                    choices.push((l, *byte));
                }
                SettingKind::Choice(choices.iter().map(|c| c.0.clone()).collect())
            }
            Control::Toggle { .. } => SettingKind::Toggle,
            Control::Color => SettingKind::Color,
        };
        let label = if item.label.is_empty() {
            "Setting"
        } else {
            &item.label
        };
        let mut d =
            SettingDescriptor::new(id, i(&tidy_label(label))?, kind).section(i(&item.section)?);
        // Never `live`: every change is saved to the keyboard's EEPROM.
        d = match &item.control {
            Control::Range { .. } if item.id.ends_with("brightness") => d.icon("sun"),
            Control::Range { .. } => d,
            Control::Dropdown(_) => d.icon("zap"),
            Control::Color => d.icon("contrast"),
            Control::Toggle { .. } => d,
        };
        if let Some(role) = role(item) {
            d = d.lighting(role);
        }
        out.push(MenuSetting {
            id,
            item: item.clone(),
            choices,
            descriptor: d,
        });
    }
    // showIf needs every item's id and choices, so it goes last.
    for k in 0..out.len() {
        let Some(expr) = out[k].item.show_if.clone() else {
            continue;
        };
        if let Some((setting, labels)) = shown_when(&expr, &out) {
            let labels: Vec<String> = labels;
            out[k].descriptor.shown_when = Some(openperiph_core::ShownWhen {
                setting,
                values: intern::list(owner, &labels)?,
            });
        }
    }
    Ok(out)
}

/// The lighting role of a menu item: the effect dropdown, the brightness
/// range and any colour (QMK's ids end in `_effect`, `_brightness`). A
/// numbered effect (a Range) has no names to share, so it gets none.
fn role(item: &MenuItem) -> Option<LightingRole> {
    match &item.control {
        Control::Dropdown(_) if item.id.ends_with("_effect") => Some(LightingRole::Effect),
        Control::Range { .. } if item.id.ends_with("_brightness") => Some(LightingRole::Brightness),
        Control::Color => Some(LightingRole::Color),
        _ => None,
    }
}

/// `WAVE_MODE` → `Wave`, `COLOUR_CLOUD_MODE` → `Colour cloud`. Labels with
/// lower-case letters are kept as they are.
pub fn tidy(s: &str) -> String {
    if s.chars().any(|c| c.is_ascii_lowercase()) || s.is_empty() {
        return s.to_owned();
    }
    let s = s.trim_end_matches("_MODE").trim_end_matches("_EFFECT");
    let words = s.replace('_', " ").to_lowercase();
    let mut c = words.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// `Effect Speed` → `Effect speed` (DESIGN.md: sentence case).
fn tidy_label(s: &str) -> String {
    let mut out = String::new();
    for (n, w) in s.split(' ').enumerate() {
        if n > 0 {
            out.push(' ');
            // Keep acronyms ("RGB", "LED") as they are.
            if w.chars().skip(1).any(|c| c.is_ascii_lowercase()) {
                out.push_str(&w.to_lowercase());
                continue;
            }
        }
        out.push_str(w);
    }
    out
}

/// The dropdown a `showIf` depends on and the choices that show the item.
fn shown_when(expr: &str, all: &[MenuSetting]) -> Option<(&'static str, Vec<String>)> {
    let tokens = tokenize(expr).ok()?;
    let mut ids: Vec<&str> = tokens
        .iter()
        .filter_map(|t| match t {
            Tok::Var(v) => Some(v.as_str()),
            _ => None,
        })
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let [var] = ids[..] else {
        return None;
    };
    let dropdown = all
        .iter()
        .find(|s| s.item.id == var && !s.choices.is_empty())?;
    let mut shown = Vec::new();
    for (label, byte) in &dropdown.choices {
        let mut p = Parser {
            toks: &tokens,
            at: 0,
            value: i64::from(*byte),
        };
        let v = p.expr().ok()?;
        if p.at != tokens.len() {
            return None;
        }
        if v != 0 {
            shown.push(label.clone());
        }
    }
    if shown.len() == dropdown.choices.len() {
        return None;
    }
    Some((dropdown.id, shown))
}

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    Var(String),
    Num(i64),
    Op(&'static str),
    Open,
    Close,
    Not,
}

fn tokenize(s: &str) -> Result<Vec<Tok>> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match c {
            b' ' | b'\t' => i += 1,
            b'{' => {
                let end = s[i..].find('}').ok_or_else(|| anyhow!("unclosed {{"))? + i;
                out.push(Tok::Var(s[i + 1..end].trim().to_owned()));
                i = end + 1;
            }
            b'0'..=b'9' => {
                let end = b[i..]
                    .iter()
                    .position(|c| !c.is_ascii_digit())
                    .map_or(b.len(), |p| p + i);
                out.push(Tok::Num(s[i..end].parse()?));
                i = end;
            }
            b'(' => {
                out.push(Tok::Open);
                i += 1;
            }
            b')' => {
                out.push(Tok::Close);
                i += 1;
            }
            _ => {
                let two = s.get(i..i + 2).unwrap_or("");
                let op = ["==", "!=", "<=", ">=", "&&", "||"]
                    .into_iter()
                    .find(|o| *o == two);
                if let Some(op) = op {
                    out.push(Tok::Op(op));
                    i += 2;
                } else if c == b'<' || c == b'>' {
                    out.push(Tok::Op(if c == b'<' { "<" } else { ">" }));
                    i += 1;
                } else if c == b'!' {
                    out.push(Tok::Not);
                    i += 1;
                } else {
                    bail!("unexpected '{}' in showIf", c as char);
                }
            }
        }
    }
    Ok(out)
}

/// Evaluates a showIf with its one variable set to `value`.
struct Parser<'a> {
    toks: &'a [Tok],
    at: usize,
    value: i64,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at)
    }

    fn expr(&mut self) -> Result<i64> {
        let mut v = self.and()?;
        while self.peek() == Some(&Tok::Op("||")) {
            self.at += 1;
            let r = self.and()?;
            v = i64::from(v != 0 || r != 0);
        }
        Ok(v)
    }

    fn and(&mut self) -> Result<i64> {
        let mut v = self.cmp()?;
        while self.peek() == Some(&Tok::Op("&&")) {
            self.at += 1;
            let r = self.cmp()?;
            v = i64::from(v != 0 && r != 0);
        }
        Ok(v)
    }

    fn cmp(&mut self) -> Result<i64> {
        let a = self.atom()?;
        let op = match self.peek() {
            Some(Tok::Op(op)) if !matches!(*op, "&&" | "||") => *op,
            _ => return Ok(a),
        };
        self.at += 1;
        let b = self.atom()?;
        Ok(i64::from(match op {
            "==" => a == b,
            "!=" => a != b,
            "<" => a < b,
            ">" => a > b,
            "<=" => a <= b,
            _ => a >= b,
        }))
    }

    fn atom(&mut self) -> Result<i64> {
        let t = self
            .peek()
            .cloned()
            .ok_or_else(|| anyhow!("showIf ends early"))?;
        self.at += 1;
        Ok(match t {
            Tok::Var(_) => self.value,
            Tok::Num(n) => n,
            Tok::Not => i64::from(self.atom()? == 0),
            Tok::Open => {
                let v = self.expr()?;
                if self.peek() != Some(&Tok::Close) {
                    bail!("missing ')' in showIf");
                }
                self.at += 1;
                v
            }
            t => bail!("unexpected {t:?} in showIf"),
        })
    }
}

impl MenuSetting {
    /// The value from the bytes a keyboard answered (after the address).
    pub fn decode(&self, data: &[u8]) -> Result<Value> {
        let byte = |i: usize| data.get(i).copied().ok_or_else(|| anyhow!("short reply"));
        Ok(match &self.item.control {
            Control::Range { .. } if self.item.control.width() == 2 => {
                Value::Int(i64::from(u16::from_be_bytes([byte(0)?, byte(1)?])))
            }
            Control::Range { .. } => Value::Int(i64::from(byte(0)?)),
            Control::Toggle { on, .. } => Value::Bool(byte(0)? == *on),
            Control::Dropdown(_) => {
                let b = byte(0)?;
                match self.choices.iter().find(|c| c.1 == b) {
                    Some(c) => Value::Text(c.0.clone()),
                    None => bail!(
                        "the keyboard reports {} {b}, which its definition doesn't list",
                        self.item.label.to_lowercase()
                    ),
                }
            }
            Control::Color => Value::Color(hs_to_rgb(byte(0)?, byte(1)?)),
        })
    }

    /// The bytes to send for a value (already checked against the kind).
    pub fn encode(&self, v: &Value) -> Result<Vec<u8>> {
        Ok(match (&self.item.control, v) {
            (Control::Range { .. }, Value::Int(n)) if self.item.control.width() == 2 => {
                (*n as u16).to_be_bytes().to_vec()
            }
            (Control::Range { .. }, Value::Int(n)) => vec![*n as u8],
            (Control::Toggle { off, on }, Value::Bool(b)) => vec![if *b { *on } else { *off }],
            (Control::Dropdown(_), Value::Text(t)) => vec![
                self.choices
                    .iter()
                    .find(|c| c.0 == *t)
                    .ok_or_else(|| anyhow!("unknown choice '{t}'"))?
                    .1,
            ],
            (Control::Color, Value::Color(rgb)) => {
                let (h, s) = rgb_to_hs(*rgb);
                vec![h, s]
            }
            (_, v) => bail!("{v:?} doesn't fit '{}'", self.item.label),
        })
    }
}

/// VIA colours are hue and saturation (0–255 each); brightness is its own
/// setting, so the colour is shown at full value.
pub fn hs_to_rgb(h: u8, s: u8) -> [u8; 3] {
    let h = f32::from(h) / 256.0 * 6.0;
    let s = f32::from(s) / 255.0;
    let sector = h.floor();
    let f = h - sector;
    let (p, q, t) = (1.0 - s, 1.0 - s * f, 1.0 - s * (1.0 - f));
    let (r, g, b) = match sector as u8 {
        0 => (1.0, t, p),
        1 => (q, 1.0, p),
        2 => (p, 1.0, t),
        3 => (p, q, 1.0),
        4 => (t, p, 1.0),
        _ => (1.0, p, q),
    };
    let c = |v: f32| (v * 255.0).round() as u8;
    [c(r), c(g), c(b)]
}

pub fn rgb_to_hs([r, g, b]: [u8; 3]) -> (u8, u8) {
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    if max == 0.0 || d == 0.0 {
        return (0, 0);
    }
    let s = d / max;
    let mut h = if max == r {
        (g - b) / d
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    if h < 0.0 {
        h += 6.0;
    }
    let hue = ((h / 6.0 * 256.0).round() as u32 % 256) as u8;
    (hue, (s * 255.0).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::definition::{parse, tests::QK75};

    fn qk75() -> Vec<MenuSetting> {
        settings(&parse(QK75).unwrap().menus, "via-test").unwrap()
    }

    #[test]
    fn menu_items_become_settings() {
        let s = qk75();
        let ids: Vec<_> = s.iter().map(|s| s.id).collect();
        assert_eq!(ids, ["ch3_1", "ch3_2", "ch3_3", "ch3_4"]);
        let d: Vec<_> = s.iter().map(|s| &s.descriptor).collect();
        assert!(d.iter().all(|d| d.section == "Backlight"));
        assert_eq!(
            d[0].kind,
            SettingKind::Range {
                min: 0,
                max: 9,
                step: 1
            }
        );
        assert_eq!(
            d[1].kind,
            SettingKind::Choice(vec!["Off".into(), "Wave".into(), "Breathe".into()])
        );
        assert_eq!(d[2].label, "Effect speed");
        assert_eq!(d[3].kind, SettingKind::Color);
    }

    #[test]
    fn lighting_menus_carry_their_roles() {
        let s = qk75();
        let roles: Vec<_> = s.iter().map(|m| m.descriptor.lighting).collect();
        assert_eq!(
            roles,
            [
                Some(LightingRole::Brightness),
                Some(LightingRole::Effect),
                None, // effect speed
                Some(LightingRole::Color),
            ]
        );
    }

    #[test]
    fn show_if_on_one_dropdown_becomes_shown_when() {
        let s = qk75();
        let w = s[2].descriptor.shown_when.as_ref().unwrap();
        assert_eq!(w.setting, "ch3_2");
        assert_eq!(w.values, ["Wave", "Breathe"]);
        // "!= 0 && != 24": 24 isn't an option here, so the same.
        assert_eq!(
            s[3].descriptor.shown_when.as_ref().unwrap().values,
            ["Wave", "Breathe"]
        );
    }

    #[test]
    fn show_if_expressions() {
        let s = qk75();
        let when = |e: &str| shown_when(e, &s).map(|(_, v)| v);
        let v = |l: &[&str]| Some(l.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(when("{id_qmk_rgb_matrix_effect} == 5"), v(&["Breathe"]));
        assert_eq!(
            when("{id_qmk_rgb_matrix_effect} > 0 && {id_qmk_rgb_matrix_effect} < 5"),
            v(&["Wave"])
        );
        assert_eq!(
            when("({id_qmk_rgb_matrix_effect} == 0) || !{id_qmk_rgb_matrix_effect}"),
            v(&["Off"])
        );
        assert_eq!(
            when("{id_qmk_rgb_matrix_effect} >= 0"),
            None,
            "always shown"
        );
        assert_eq!(
            when("{id_qmk_rgb_matrix_brightness} > 2"),
            None,
            "not a dropdown"
        );
        assert_eq!(when("{a} == 1 && {b} == 2"), None, "two settings");
        assert_eq!(when("{id_qmk_rgb_matrix_effect} == "), None, "malformed");
    }

    #[test]
    fn values_to_and_from_bytes() {
        let s = qk75();
        assert_eq!(s[0].decode(&[7]).unwrap(), Value::Int(7));
        assert_eq!(s[0].encode(&Value::Int(7)).unwrap(), [7]);
        assert_eq!(s[1].decode(&[5]).unwrap(), Value::Text("Breathe".into()));
        assert_eq!(s[1].encode(&Value::Text("Breathe".into())).unwrap(), [5]);
        assert!(s[1]
            .decode(&[9])
            .unwrap_err()
            .to_string()
            .contains("doesn't list"));
        assert_eq!(s[3].decode(&[0, 255]).unwrap(), Value::Color([255, 0, 0]));
        assert_eq!(s[3].encode(&Value::Color([255, 0, 0])).unwrap(), [0, 255]);
    }

    #[test]
    fn hue_and_saturation_round_trip() {
        for h in 0..=255u8 {
            for s in [0u8, 64, 128, 255] {
                let (h2, s2) = rgb_to_hs(hs_to_rgb(h, s));
                assert!(s.abs_diff(s2) <= 1, "s {s} → {s2}");
                if s >= 64 {
                    let d = u16::from(h.abs_diff(h2));
                    let dh = d.min(256 - d);
                    assert!(dh <= 2, "h {h} s {s} → {h2}");
                }
            }
        }
        assert_eq!(rgb_to_hs([255, 255, 255]), (0, 0));
    }

    #[test]
    fn labels_are_tidied() {
        assert_eq!(tidy("COLOUR_CLOUD_MODE"), "Colour cloud");
        assert_eq!(tidy("Solid Color"), "Solid Color");
        assert_eq!(tidy_label("Effect Speed"), "Effect speed");
        assert_eq!(tidy_label("RGB Mode"), "RGB mode");
    }
}
