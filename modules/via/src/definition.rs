//! VIA keyboard definitions (the JSON files of `the-via/keyboards`, or the
//! one a keyboard's maker provides), reduced to what OpenPeriph uses: the
//! matrix, the key layout, layout options, custom lighting menus and the
//! keyboard's own keycodes.
//!
//! Only v3 definitions are read (VIA protocol 11 and later use them; older
//! boards get keymap editing but no lighting). Both forms are read: the
//! source a maker publishes (`vendorId`/`productId`, a KLE `layouts.keymap`)
//! and the compiled one the VIA library serves (`vendorProductId`,
//! positioned `layouts.keys` and `layouts.optionKeys`). Unknown fields are
//! ignored.

use anyhow::{anyhow, bail, Context, Result};
use openperiph_core::{CustomKey, KeySpec};
use serde_json::Value as Json;

/// Largest definition accepted, in bytes.
pub const MAX_BYTES: usize = 512 * 1024;
pub const MAX_ROWS: u8 = 32;
pub const MAX_COLS: u8 = 32;
const MAX_KEYS: usize = 512;
const MAX_MENU_ITEMS: usize = 256;

#[derive(Debug, Clone, PartialEq)]
pub struct Definition {
    pub name: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub rows: u8,
    pub cols: u8,
    /// Every key of the layout, alternatives of layout options included.
    pub keys: Vec<LayoutKey>,
    /// Layout options (`layouts.labels`), in definition order.
    pub options: Vec<LayoutOption>,
    pub menus: Vec<MenuItem>,
    pub custom_keycodes: Vec<CustomKey>,
    /// The definition lists lighting keycodes (`keycodes: ["qmk_lighting"]`).
    pub lighting_keycodes: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutKey {
    pub key: KeySpec,
    /// `(option, choice)` for keys that belong to a layout option.
    pub option: Option<(usize, usize)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LayoutOption {
    pub name: String,
    /// A toggle (a plain string label) has two choices, "off" and "on".
    pub choices: Vec<String>,
}

/// One control from a custom menu, flattened: `section` is the heading the
/// UI shows ("Backlight").
#[derive(Debug, Clone, PartialEq)]
pub struct MenuItem {
    pub section: String,
    pub label: String,
    /// The definition's id, e.g. `id_qmk_rgb_matrix_brightness`.
    pub id: String,
    /// Channel, value id and any further address bytes.
    pub address: Vec<u8>,
    pub control: Control,
    /// The item's `showIf` (and its groups'), if any.
    pub show_if: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Control {
    Range {
        min: i64,
        max: i64,
    },
    /// Label and the byte stored for it.
    Dropdown(Vec<(String, u8)>),
    Toggle {
        off: u8,
        on: u8,
    },
    /// Hue and saturation bytes.
    Color,
}

impl Control {
    /// Bytes the value takes after the address.
    pub fn width(&self) -> usize {
        match self {
            Control::Range { max, .. } if *max > 255 => 2,
            Control::Color => 2,
            _ => 1,
        }
    }
}

fn hex_or_num(v: &Json, what: &str) -> Result<u16> {
    match v {
        Json::String(s) => {
            let h = s.trim().trim_start_matches("0x").trim_start_matches("0X");
            u16::from_str_radix(h, 16).map_err(|_| anyhow!("{what} '{s}' isn't a hex number"))
        }
        Json::Number(n) => n
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .ok_or_else(|| anyhow!("{what} is out of range")),
        _ => bail!("{what} is missing"),
    }
}

/// Read and check a definition.
pub fn parse(text: &str) -> Result<Definition> {
    if text.len() > MAX_BYTES {
        bail!("the definition is larger than {} KB", MAX_BYTES / 1024);
    }
    let j: Json = serde_json::from_str(text).context("not a valid JSON file")?;
    if j.get("lighting").is_some() && j.get("menus").is_none() {
        bail!("this is a VIA v2 definition; OpenPeriph reads v3 definitions");
    }
    let name = match j.get("name") {
        Some(Json::String(s)) => s.clone(),
        // A few library boards name their variants in a menu-like object:
        // {"options": ["EC65X", "DC65"], "content": [...]}.
        Some(n) => n
            .get("options")
            .and_then(Json::as_array)
            .map(|o| {
                o.iter()
                    .filter_map(Json::as_str)
                    .collect::<Vec<_>>()
                    .join(" / ")
            })
            .filter(|n| !n.is_empty())
            .ok_or_else(|| anyhow!("the definition has no name"))?,
        None => bail!("the definition has no name"),
    };
    let (vendor_id, product_id) = match j.get("vendorProductId").and_then(Json::as_u64) {
        // Compiled: VID << 16 | PID.
        Some(n) if n <= u64::from(u32::MAX) => ((n >> 16) as u16, n as u16),
        Some(_) => bail!("vendorProductId is out of range"),
        None => (
            hex_or_num(j.get("vendorId").unwrap_or(&Json::Null), "vendorId")?,
            hex_or_num(j.get("productId").unwrap_or(&Json::Null), "productId")?,
        ),
    };
    let matrix = j
        .get("matrix")
        .ok_or_else(|| anyhow!("the definition has no matrix"))?;
    let dim = |k: &str, max: u8| -> Result<u8> {
        let n = matrix
            .get(k)
            .and_then(Json::as_u64)
            .ok_or_else(|| anyhow!("matrix.{k} is missing"))?;
        if n == 0 || n > u64::from(max) {
            bail!("matrix.{k} must be 1–{max}");
        }
        Ok(n as u8)
    };
    let rows = dim("rows", MAX_ROWS)?;
    let cols = dim("cols", MAX_COLS)?;

    let layouts = j
        .get("layouts")
        .ok_or_else(|| anyhow!("the definition has no layouts"))?;
    let options = parse_options(layouts.get("labels"))?;
    let keys = match (layouts.get("keymap"), layouts.get("keys")) {
        (Some(kle), _) => parse_kle(kle, rows, cols, &options)?,
        (None, Some(keys)) => {
            parse_compiled(keys, layouts.get("optionKeys"), rows, cols, &options)?
        }
        (None, None) => bail!("layouts.keymap is missing"),
    };

    let mut menus = Vec::new();
    for m in j
        .get("menus")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        match m {
            // Built-in menus by name ("qmk_rgb_matrix"…).
            Json::String(s) => menus.extend(builtin_menu(s)),
            Json::Object(_) => parse_menu(m, &mut menus)?,
            _ => bail!("a menu must be a name or an object"),
        }
    }
    if menus.len() > MAX_MENU_ITEMS {
        bail!("the definition has more than {MAX_MENU_ITEMS} menu items");
    }

    let custom_keycodes = j
        .get("customKeycodes")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
        .map(|c| {
            let s = |k: &str| c.get(k).and_then(Json::as_str).unwrap_or("").to_owned();
            let short = s("shortName");
            CustomKey {
                name: if short.is_empty() { s("name") } else { short },
                title: s("title"),
            }
        })
        .collect();
    // Source: "qmk_lighting"; compiled: "qmk_rgb_matrix_keycodes" and the like.
    let lighting_keycodes = j.get("keycodes").and_then(Json::as_array).is_some_and(|k| {
        k.iter().filter_map(Json::as_str).any(|k| {
            ["lighting", "backlight", "rgb", "led"]
                .iter()
                .any(|w| k.contains(w))
        })
    });

    Ok(Definition {
        name,
        vendor_id,
        product_id,
        rows,
        cols,
        keys,
        options,
        menus,
        custom_keycodes,
        lighting_keycodes,
    })
}

fn parse_options(labels: Option<&Json>) -> Result<Vec<LayoutOption>> {
    let mut out = Vec::new();
    for l in labels.and_then(Json::as_array).into_iter().flatten() {
        out.push(match l {
            Json::String(s) => LayoutOption {
                name: s.clone(),
                choices: vec!["Off".into(), "On".into()],
            },
            Json::Array(a) => {
                let mut it = a.iter().filter_map(Json::as_str).map(str::to_owned);
                let name = it
                    .next()
                    .ok_or_else(|| anyhow!("a layout option has no name"))?;
                let choices: Vec<String> = it.collect();
                if choices.len() < 2 {
                    bail!("layout option '{name}' needs two or more choices");
                }
                LayoutOption { name, choices }
            }
            _ => bail!("layouts.labels must hold names or lists"),
        });
    }
    Ok(out)
}

/// The keys of a KLE (keyboard-layout-editor) layout, as VIA uses it: the
/// first legend is `"row,col"`, the fourth `"option,choice"` for keys of a
/// layout option. Alternatives are moved onto their option's first choice,
/// as VIA draws them.
fn parse_kle(
    rows_json: &Json,
    rows: u8,
    cols: u8,
    options: &[LayoutOption],
) -> Result<Vec<LayoutKey>> {
    let rows_json = rows_json
        .as_array()
        .ok_or_else(|| anyhow!("layouts.keymap must be a list of rows"))?;
    let mut keys = Vec::new();
    let mut y = 0.0f32;
    for row in rows_json {
        let Some(items) = row.as_array() else {
            continue; // KLE's optional metadata object
        };
        let mut x = 0.0f32;
        let (mut w, mut h) = (1.0f32, 1.0f32);
        let mut decal = false;
        for item in items {
            match item {
                Json::Object(p) => {
                    let f = |k: &str| p.get(k).and_then(Json::as_f64).map(|v| v as f32);
                    x += f("x").unwrap_or(0.0);
                    y += f("y").unwrap_or(0.0);
                    w = f("w").unwrap_or(w);
                    h = f("h").unwrap_or(h);
                    decal = p.get("d").and_then(Json::as_bool).unwrap_or(false);
                }
                Json::String(legend) => {
                    if !decal {
                        keys.push(parse_key(legend, x, y, w, h, rows, cols, options)?);
                        if keys.len() > MAX_KEYS {
                            bail!("the layout has more than {MAX_KEYS} keys");
                        }
                    }
                    x += w;
                    w = 1.0;
                    h = 1.0;
                    decal = false;
                }
                _ => bail!("unexpected item in layouts.keymap"),
            }
        }
        y += 1.0;
    }
    if keys.is_empty() {
        bail!("the layout has no keys");
    }
    align_options(&mut keys);
    Ok(keys)
}

/// The keys of a compiled definition: `keys` (always shown) and
/// `optionKeys` (`{option: {choice: [keys]}}`), each `{row, col, x, y, w, h,
/// d}` already placed. Alternatives are moved onto their option's first
/// choice, as with KLE layouts.
fn parse_compiled(
    keys_json: &Json,
    option_keys: Option<&Json>,
    rows: u8,
    cols: u8,
    options: &[LayoutOption],
) -> Result<Vec<LayoutKey>> {
    let mut keys = Vec::new();
    let mut push = |k: &Json, option: Option<(usize, usize)>| -> Result<()> {
        if k.get("d").and_then(Json::as_bool).unwrap_or(false) || k.get("ei").is_some() {
            return Ok(()); // a decal, or a rotary encoder (not in the matrix)
        }
        let n = |f: &str| k.get(f).and_then(Json::as_u64);
        let (Some(row), Some(col)) = (n("row"), n("col")) else {
            bail!("a key in layouts.keys has no row or col");
        };
        if row >= u64::from(rows) || col >= u64::from(cols) {
            bail!("key {row},{col} is outside the {rows} × {cols} matrix");
        }
        let f = |f: &str, d: f32| k.get(f).and_then(Json::as_f64).map_or(d, |v| v as f32);
        keys.push(LayoutKey {
            key: KeySpec {
                x: f("x", 0.0),
                y: f("y", 0.0),
                w: f("w", 1.0),
                h: f("h", 1.0),
                row: row as u8,
                col: col as u8,
                label: None,
            },
            option,
        });
        if keys.len() > MAX_KEYS {
            bail!("the layout has more than {MAX_KEYS} keys");
        }
        Ok(())
    };
    for k in keys_json
        .as_array()
        .ok_or_else(|| anyhow!("layouts.keys must be a list"))?
    {
        push(k, None)?;
    }
    for (o, choices) in option_keys.and_then(Json::as_object).into_iter().flatten() {
        let o: usize = o
            .parse()
            .map_err(|_| anyhow!("layout option '{o}' isn't a number"))?;
        for (c, list) in choices.as_object().into_iter().flatten() {
            let c: usize = c
                .parse()
                .map_err(|_| anyhow!("layout choice '{c}' isn't a number"))?;
            if c >= options.get(o).map_or(0, |o| o.choices.len()) {
                // The library has a few of these; VIA never shows them.
                continue;
            }
            for k in list.as_array().into_iter().flatten() {
                push(k, Some((o, c)))?;
            }
        }
    }
    if keys.is_empty() {
        bail!("the layout has no keys");
    }
    align_options(&mut keys);
    Ok(keys)
}

#[allow(clippy::too_many_arguments)]
fn parse_key(
    legend: &str,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rows: u8,
    cols: u8,
    options: &[LayoutOption],
) -> Result<LayoutKey> {
    let parts: Vec<&str> = legend.split('\n').collect();
    let pair = |s: &str| -> Option<(usize, usize)> {
        let (a, b) = s.split_once(',')?;
        Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
    };
    let (row, col) =
        pair(parts[0]).ok_or_else(|| anyhow!("key legend '{}' isn't \"row,col\"", parts[0]))?;
    if row >= rows as usize || col >= cols as usize {
        bail!("key {row},{col} is outside the {rows} × {cols} matrix");
    }
    let option = match parts.get(3).filter(|s| !s.is_empty()) {
        Some(s) => {
            let (o, c) =
                pair(s).ok_or_else(|| anyhow!("layout option '{s}' isn't \"option,choice\""))?;
            let n = options.get(o).map_or(0, |o| o.choices.len());
            if c >= n {
                bail!("key {row},{col} names layout option {o},{c}, which doesn't exist");
            }
            Some((o, c))
        }
        None => None,
    };
    Ok(LayoutKey {
        key: KeySpec {
            x,
            y,
            w,
            h,
            row: row as u8,
            col: col as u8,
            label: None,
        },
        option,
    })
}

/// Move every choice of a layout option so its top-left key lines up with
/// the option's first choice.
fn align_options(keys: &mut [LayoutKey]) {
    let corner = |keys: &[LayoutKey], o: usize, c: usize| -> Option<(f32, f32)> {
        keys.iter()
            .filter(|k| k.option == Some((o, c)))
            .map(|k| (k.key.x, k.key.y))
            .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1)))
    };
    let groups: Vec<(usize, usize)> = {
        let mut g: Vec<_> = keys.iter().filter_map(|k| k.option).collect();
        g.sort_unstable();
        g.dedup();
        g
    };
    for (o, c) in groups {
        if c == 0 {
            continue;
        }
        let (Some(base), Some(here)) = (corner(keys, o, 0), corner(keys, o, c)) else {
            continue;
        };
        for k in keys.iter_mut().filter(|k| k.option == Some((o, c))) {
            k.key.x += base.0 - here.0;
            k.key.y += base.1 - here.1;
        }
    }
}

impl Definition {
    /// The keys shown for these layout choices (one per option; missing
    /// ones count as 0).
    pub fn visible_keys(&self, choices: &[usize]) -> Vec<KeySpec> {
        self.keys
            .iter()
            .filter(|k| match k.option {
                None => true,
                Some((o, c)) => choices.get(o).copied().unwrap_or(0) == c,
            })
            .map(|k| k.key.clone())
            .collect()
    }

    /// Decode the layout-options value a keyboard reports: options are
    /// packed from the last one up, each in as many bits as its choices need.
    pub fn decode_options(&self, packed: u32) -> Vec<usize> {
        let mut out = vec![0; self.options.len()];
        let mut shift = 0u32;
        for (i, o) in self.options.iter().enumerate().rev() {
            let bits = bits_for(o.choices.len());
            let v = (packed >> shift) & ((1 << bits) - 1);
            out[i] = (v as usize).min(o.choices.len() - 1);
            shift += bits;
        }
        out
    }

    /// Whether a key exists in the layout (some layout option shows it).
    pub fn has_key(&self, row: u8, col: u8) -> bool {
        self.keys
            .iter()
            .any(|k| k.key.row == row && k.key.col == col)
    }
}

fn bits_for(choices: usize) -> u32 {
    usize::BITS - (choices.max(2) - 1).leading_zeros()
}

/// Built-in VIA menus a definition can name instead of spelling out. Effects
/// are numbered: which effects a board has depends on its firmware.
fn builtin_menu(name: &str) -> Vec<MenuItem> {
    let (section, channel, prefix, effect, speed, color) = match name {
        "qmk_backlight" => ("Backlight", 1, "id_qmk_backlight", false, false, false),
        "qmk_rgblight" => ("Underglow", 2, "id_qmk_rgblight", true, true, true),
        "qmk_rgb_matrix" => ("Lighting", 3, "id_qmk_rgb_matrix", true, true, true),
        "qmk_led_matrix" => ("Lighting", 5, "id_qmk_led_matrix", true, true, false),
        "qmk_backlight_rgblight" => {
            let mut v = builtin_menu("qmk_backlight");
            v.extend(builtin_menu("qmk_rgblight"));
            return v;
        }
        _ => return vec![],
    };
    let item = |label: &str, suffix: &str, value: u8, control: Control| MenuItem {
        section: section.into(),
        label: label.into(),
        id: format!("{prefix}_{suffix}"),
        address: vec![channel, value],
        control,
        show_if: None,
    };
    let mut v = vec![item(
        "Brightness",
        "brightness",
        1,
        Control::Range { min: 0, max: 255 },
    )];
    if channel == 1 {
        v.push(item(
            "Breathing",
            "effect",
            2,
            Control::Toggle { off: 0, on: 1 },
        ));
    }
    if effect {
        v.push(item(
            "Effect",
            "effect",
            2,
            Control::Range { min: 0, max: 255 },
        ));
    }
    if speed {
        v.push(item(
            "Effect speed",
            "effect_speed",
            3,
            Control::Range { min: 0, max: 255 },
        ));
    }
    if color {
        v.push(item("Colour", "color", 4, Control::Color));
    }
    v
}

/// A custom menu: `{label, content: [sections]}`, each section
/// `{label, content: [items or groups]}`.
fn parse_menu(menu: &Json, out: &mut Vec<MenuItem>) -> Result<()> {
    let top = menu
        .get("label")
        .and_then(Json::as_str)
        .unwrap_or("Settings");
    for section in menu
        .get("content")
        .and_then(Json::as_array)
        .into_iter()
        .flatten()
    {
        let label = section.get("label").and_then(Json::as_str).unwrap_or(top);
        let show = section
            .get("showIf")
            .and_then(Json::as_str)
            .map(str::to_owned);
        if section.get("type").is_some() {
            // An item straight under the menu.
            parse_items(std::slice::from_ref(section), top, None, out)?;
        } else if let Some(items) = section.get("content").and_then(Json::as_array) {
            parse_items(items, label, show, out)?;
        }
    }
    Ok(())
}

fn and(a: Option<String>, b: Option<&str>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("({a}) && ({b})")),
        (a, b) => a.or(b.map(str::to_owned)),
    }
}

fn parse_items(
    items: &[Json],
    section: &str,
    show: Option<String>,
    out: &mut Vec<MenuItem>,
) -> Result<()> {
    for it in items {
        let show_here = and(show.clone(), it.get("showIf").and_then(Json::as_str));
        let Some(kind) = it.get("type").and_then(Json::as_str) else {
            // A group of items sharing a showIf.
            if let Some(inner) = it.get("content").and_then(Json::as_array) {
                parse_items(inner, section, show_here, out)?;
            }
            continue;
        };
        if !matches!(kind, "range" | "dropdown" | "toggle" | "color") {
            // Keycode pickers, buttons and text labels: not offered yet.
            continue;
        }
        let label = it
            .get("label")
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_owned();
        let content = it
            .get("content")
            .and_then(Json::as_array)
            .ok_or_else(|| anyhow!("menu item '{label}' has no content"))?;
        let id = content
            .first()
            .and_then(Json::as_str)
            .ok_or_else(|| anyhow!("menu item '{label}' has no id"))?
            .to_owned();
        let address = content[1..]
            .iter()
            .map(|b| {
                b.as_u64()
                    .and_then(|b| u8::try_from(b).ok())
                    .ok_or_else(|| anyhow!("menu item '{label}' has a bad address"))
            })
            .collect::<Result<Vec<u8>>>()?;
        if address.len() < 2 {
            bail!("menu item '{label}' needs a channel and a value id");
        }
        if address.len() > 4 {
            // Longer addresses (per-key settings of Hall-effect boards):
            // not offered, like keycode pickers below.
            continue;
        }
        let opts = it.get("options").and_then(Json::as_array);
        let control = match kind {
            "range" => {
                let n = |i: usize| opts.and_then(|o| o.get(i)).and_then(Json::as_i64);
                let (min, max) = (n(0).unwrap_or(0), n(1).unwrap_or(255));
                if min < 0 || max > 0xFFFF || min >= max {
                    bail!("menu item '{label}' has a bad range");
                }
                Control::Range { min, max }
            }
            "dropdown" => {
                let mut v = Vec::new();
                for (i, o) in opts.into_iter().flatten().enumerate() {
                    v.push(match o {
                        Json::String(s) => (s.clone(), i as u8),
                        Json::Array(p) => (
                            p.first().and_then(Json::as_str).unwrap_or("").to_owned(),
                            p.get(1)
                                .and_then(Json::as_u64)
                                .and_then(|b| u8::try_from(b).ok())
                                .ok_or_else(|| anyhow!("dropdown '{label}' has a bad value"))?,
                        ),
                        _ => bail!("dropdown '{label}' has a bad option"),
                    });
                }
                if v.is_empty() {
                    bail!("dropdown '{label}' has no options");
                }
                Control::Dropdown(v)
            }
            "toggle" => {
                let n = |i: usize, d: u8| {
                    opts.and_then(|o| o.get(i))
                        .and_then(Json::as_u64)
                        .and_then(|b| u8::try_from(b).ok())
                        .unwrap_or(d)
                };
                Control::Toggle {
                    off: n(0, 0),
                    on: n(1, 1),
                }
            }
            "color" => Control::Color,
            // Keycode pickers and buttons in menus: not offered yet.
            _ => continue,
        };
        out.push(MenuItem {
            section: section.to_owned(),
            label,
            id,
            address,
            control,
            show_if: show_here,
        });
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Shaped like the QwertyKey75's definition (written for these tests):
    /// an 8 × 16 matrix, a custom channel-3 lighting menu with `showIf`, the
    /// keyboard's own keycodes and one layout option.
    pub const QK75: &str = r##"{
      "name": "Test75",
      "vendorId": "0x320F",
      "productId": "0x5055",
      "keycodes": ["qmk_lighting"],
      "matrix": {"rows": 8, "cols": 16},
      "customKeycodes": [
        {"name": "BT 1", "title": "Bluetooth 1", "shortName": "BT1"},
        {"name": "USB", "title": "USB mode"}
      ],
      "menus": [{
        "label": "Lighting",
        "content": [{
          "label": "Backlight",
          "content": [
            {"label": "Brightness", "type": "range", "options": [0, 9],
             "content": ["id_qmk_rgb_matrix_brightness", 3, 1]},
            {"label": "Effect", "type": "dropdown",
             "content": ["id_qmk_rgb_matrix_effect", 3, 2],
             "options": [["OFF_MODE", 0], ["WAVE_MODE", 1], ["BREATHE_MODE", 5]]},
            {"showIf": "{id_qmk_rgb_matrix_effect} != 0", "label": "Effect Speed",
             "type": "range", "options": [0, 4],
             "content": ["id_qmk_rgb_matrix_effect_speed", 3, 3]},
            {"showIf": "{id_qmk_rgb_matrix_effect} != 0 && {id_qmk_rgb_matrix_effect} != 24",
             "label": "Color", "type": "color",
             "content": ["id_qmk_rgb_matrix_color", 3, 4]}
          ]
        }]
      }],
      "layouts": {
        "labels": [["Bottom row", "6.25u", "7u"]],
        "keymap": [
          [{"c": "#777777"}, "0,0", {"x": 0.25}, "0,1", "0,2"],
          [{"w": 1.5}, "1,0", "1,1", {"w": 2}, "1,2"],
          ["2,0\n\n\n0,0", {"w": 6.25}, "2,1\n\n\n0,0", {"x": 1, "w": 7}, "2,1\n\n\n0,1"],
          [{"d": true}, "decal", "7,15"]
        ]
      }
    }"##;

    #[test]
    fn reads_a_qwertykey75_shaped_definition() {
        let d = parse(QK75).unwrap();
        assert_eq!(
            (d.vendor_id, d.product_id, d.rows, d.cols),
            (0x320F, 0x5055, 8, 16)
        );
        assert_eq!(d.name, "Test75");
        assert!(d.lighting_keycodes);
        assert_eq!(
            d.custom_keycodes,
            [
                CustomKey {
                    name: "BT1".into(),
                    title: "Bluetooth 1".into()
                },
                CustomKey {
                    name: "USB".into(),
                    title: "USB mode".into()
                },
            ]
        );
        assert_eq!(d.options[0].choices, ["6.25u", "7u"]);
        // 3 + 3 + 3 (one alternative) + 1 (the decal isn't a key)
        assert_eq!(d.keys.len(), 10);
        let k = |r, c| {
            d.keys
                .iter()
                .find(|k| (k.key.row, k.key.col) == (r, c))
                .unwrap()
        };
        assert_eq!((k(0, 1).key.x, k(0, 2).key.x), (1.25, 2.25));
        assert_eq!((k(1, 2).key.x, k(1, 2).key.w), (2.5, 2.0));
        assert_eq!(k(7, 15).key.x, 1.0);
        // The 7u alternative is moved onto the 6.25u key's place.
        let alt = d.keys.iter().find(|k| k.option == Some((0, 1))).unwrap();
        assert_eq!((alt.key.x, alt.key.y, alt.key.w), (0.0, 2.0, 7.0));
        assert_eq!(d.visible_keys(&[0]).len(), 9);
        assert_eq!(d.visible_keys(&[1]).len(), 8);
        assert!(d.has_key(2, 1) && !d.has_key(5, 5));

        assert_eq!(d.menus.len(), 4);
        assert_eq!(d.menus[0].section, "Backlight");
        assert_eq!(d.menus[0].address, [3, 1]);
        assert_eq!(d.menus[0].control, Control::Range { min: 0, max: 9 });
        assert_eq!(
            d.menus[1].control,
            Control::Dropdown(vec![
                ("OFF_MODE".into(), 0),
                ("WAVE_MODE".into(), 1),
                ("BREATHE_MODE".into(), 5)
            ])
        );
        assert_eq!(d.menus[3].control, Control::Color);
        assert!(d.menus[3].show_if.as_deref().unwrap().contains("!= 24"));
    }

    /// The compiled form the VIA library serves (usevia.app/definitions/v3/).
    const COMPILED: &str = r##"{
      "name": "Lib75",
      "vendorProductId": 839864405,
      "keycodes": ["qmk_rgblight_keycodes", "qmk_rgb_matrix_keycodes"],
      "menus": ["qmk_rgb_matrix"],
      "matrix": {"rows": 3, "cols": 3},
      "layouts": {
        "labels": [["Bottom row", "6.25u", "7u"]],
        "width": 7, "height": 3,
        "keys": [
          {"row": 0, "col": 0, "x": 0, "y": 0, "w": 1, "h": 1, "d": false},
          {"row": 0, "col": 1, "x": 1.25, "y": 0, "w": 1.5, "h": 1},
          {"row": 1, "col": 0, "x": 0, "y": 1, "d": true}
        ],
        "optionKeys": {"0": {
          "0": [{"row": 2, "col": 1, "x": 0, "y": 2, "w": 6.25, "h": 1}],
          "1": [{"row": 2, "col": 1, "x": 1, "y": 2.5, "w": 7, "h": 1}]
        }}
      }
    }"##;

    #[test]
    fn reads_the_compiled_form_of_the_via_library() {
        let d = parse(COMPILED).unwrap();
        assert_eq!((d.vendor_id, d.product_id), (0x320F, 0x5055));
        assert_eq!((d.rows, d.cols), (3, 3));
        assert!(d.lighting_keycodes);
        assert_eq!(d.menus[0].section, "Lighting");
        // Two keys (the decal isn't one) and two alternatives.
        assert_eq!(d.keys.len(), 4);
        assert_eq!(d.keys[1].key.x, 1.25);
        assert_eq!(d.keys[1].key.w, 1.5);
        // The 7u alternative is moved onto the 6.25u key's place.
        let alt = d.keys.iter().find(|k| k.option == Some((0, 1))).unwrap();
        assert_eq!((alt.key.x, alt.key.y, alt.key.w), (0.0, 2.0, 7.0));
        assert_eq!(d.visible_keys(&[1]).len(), 3);

        // Choices a layout option doesn't have are skipped, as VIA does.
        let extra = COMPILED.replace(r#""1": [{"row""#, r#""5": [{"row""#);
        assert_eq!(parse(&extra).unwrap().keys.len(), 3);
        // Encoders aren't matrix keys; a name can be a variant list.
        let more = COMPILED
            .replace(
                r#""name": "Lib75""#,
                r#""name": {"options": ["A", "B"], "content": ["id", 0, 1]}"#,
            )
            .replace(
                r#""keys": ["#,
                r#""keys": [{"ei": 0, "row": -1, "col": -1, "x": 9, "y": 0},"#,
            );
        let d = parse(&more).unwrap();
        assert_eq!((d.name.as_str(), d.keys.len()), ("A / B", 4));
    }

    #[test]
    fn layout_options_unpack_from_the_last_one() {
        let mut d = parse(QK75).unwrap();
        d.options = vec![
            LayoutOption {
                name: "a".into(),
                choices: vec!["Off".into(), "On".into()],
            },
            LayoutOption {
                name: "b".into(),
                choices: vec!["1".into(), "2".into(), "3".into()],
            },
        ];
        // b takes the low 2 bits, a the next one.
        assert_eq!(d.decode_options(0b1_10), [1, 2]);
        assert_eq!(
            d.decode_options(0b0_11),
            [0, 2],
            "clamped to the last choice"
        );
    }

    #[test]
    fn built_in_menus_by_name() {
        let text = QK75.replace(r#""menus": [{"#, r#""menus": ["qmk_rgblight", {"#);
        let d = parse(&text).unwrap();
        let ids: Vec<_> = d
            .menus
            .iter()
            .take(4)
            .map(|m| (m.address.clone(), m.label.as_str()))
            .collect();
        assert_eq!(
            ids,
            [
                (vec![2, 1], "Brightness"),
                (vec![2, 2], "Effect"),
                (vec![2, 3], "Effect speed"),
                (vec![2, 4], "Colour")
            ]
        );
    }

    #[test]
    fn bad_definitions_are_refused_with_a_reason() {
        let cases = [
            ("{", "JSON"),
            (
                r#"{"name":"x","lighting":"qmk_rgblight","vendorId":"0x1","productId":"0x2"}"#,
                "v2",
            ),
            (&QK75.replace("\"0x320F\"", "\"zz\""), "hex"),
            (&QK75.replace("\"rows\": 8", "\"rows\": 40"), "matrix.rows"),
            (
                &QK75.replace("\"0,0\", {\"x\"", "\"9,0\", {\"x\""),
                "outside",
            ),
            (&QK75.replace("\"0,2\"", "\"02\""), "row,col"),
            (&QK75.replace("[0, 9]", "[9, 0]"), "range"),
            (
                &QK75.replace("\"0,0\", {\"x\"", "\"0,0\\n\\n\\n3,0\", {\"x\""),
                "layout option",
            ),
        ];
        for (text, why) in cases {
            let e = format!("{:#}", parse(text).unwrap_err());
            assert!(e.contains(why), "{why}: {e}");
        }
        assert!(parse(&" ".repeat(MAX_BYTES + 1)).is_err());
    }
}
