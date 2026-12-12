//! Razer Synapse 4 exports (`.synapse4`).
//!
//! The file is JSON: `{"productId", "category", "profiles": [{"name",
//! "payload", "hash"}], "macros"}`; each `payload` is base64 of the
//! profile's own JSON. Field meanings were checked against real exports of
//! a Basilisk V3 Pro and Synapse's log of what it wrote to the mouse
//! (docs/protocols/razer.md).

use anyhow::{anyhow, bail, Result};
use base64::Engine;
use openperiph_core::Value;
use serde_json::Value as J;

use crate::{Imported, Lighting};

pub fn looks_like(text: &str) -> bool {
    text.trim_start().starts_with('{')
        && text.contains("\"payload\"")
        && text.contains("\"profiles\"")
}

pub fn read(text: &str) -> Result<Vec<Imported>> {
    let file: J = serde_json::from_str(text).map_err(|e| anyhow!("Not a Synapse export: {e}"))?;
    let Some(profiles) = file.get("profiles").and_then(J::as_array) else {
        bail!("Not a Synapse export: it has no profiles");
    };
    if profiles.is_empty() {
        bail!("The export has no profiles");
    }
    let mut out = vec![];
    for p in profiles {
        let name = p
            .get("name")
            .and_then(J::as_str)
            .unwrap_or("Imported")
            .trim()
            .to_owned();
        let payload = p
            .get("payload")
            .and_then(J::as_str)
            .ok_or_else(|| anyhow!("{name}: the profile has no settings"))?;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(payload.trim())
            .map_err(|e| anyhow!("{name}: settings aren't readable ({e})"))?;
        let v: J = serde_json::from_slice(&raw)
            .map_err(|e| anyhow!("{name}: settings aren't readable ({e})"))?;
        out.push(profile(name, &v));
    }
    Ok(out)
}

const STAGE_NAMES: [&str; 5] = ["1", "2", "3", "4", "5"];

fn profile(name: String, v: &J) -> Imported {
    let mut values: Vec<(String, Value)> = vec![];
    let mut notes = vec![];
    let mut set = |id: &str, value: Value| values.push((id.to_owned(), value));

    // The on-board slot first: applying the profile switches to it before
    // the buttons are written into it.
    let slot = v
        .get("obmSlotId")
        .and_then(J::as_array)
        .and_then(|a| a.first())
        .and_then(J::as_u64)
        .filter(|s| (1..=5).contains(s))
        .map(|s| s as u8);
    match slot {
        Some(s) => {
            // The mouse keeps the profile's name in that slot (profile 1
            // has none).
            let label = if s == 1 {
                "Profile 1".to_owned()
            } else {
                name.clone()
            };
            set("onboard_profile", Value::Text(label));
            notes.push(format!("on-board slot {s}"));
        }
        // Not stored in the mouse: like Synapse, it uses the factory
        // profile, so its buttons never overwrite another on-board one.
        None => set("onboard_profile", Value::Text("Profile 1".into())),
    }

    let own_dpi = v
        .pointer("/dpi/X")
        .or(v.pointer("/dpi/x"))
        .and_then(J::as_i64);
    if let Some(stages) = v.pointer("/dpiStages/stages").and_then(J::as_array) {
        let dpi: Vec<i64> = stages
            .iter()
            .filter_map(|s| s.get("x").and_then(J::as_i64))
            .take(5)
            .collect();
        let count = v
            .pointer("/dpiStages/count")
            .and_then(J::as_u64)
            .map_or(dpi.len(), |c| c as usize)
            .clamp(1, 5)
            .min(dpi.len().max(1));
        if !dpi.is_empty() {
            set("dpi_stages", Value::Text(STAGE_NAMES[count - 1].into()));
            for (i, d) in dpi.iter().enumerate() {
                set(&format!("dpi_stage_{}", i + 1), Value::Int(*d));
            }
            // 1-based: stages 400/800/1600/1800/2200 with DPI 1800 say 4.
            let active = v
                .pointer("/dpiStages/active")
                .and_then(J::as_u64)
                .unwrap_or(1)
                .clamp(1, count as u64) as usize;
            set("dpi_stage", Value::Text(STAGE_NAMES[active - 1].into()));
            // The profile's own DPI, which can sit between stages; else
            // the current stage's.
            let now = own_dpi.unwrap_or(dpi[active - 1]);
            set("dpi", Value::Int(now));
            notes.push(format!("DPI {now}"));
        }
    } else if let Some(x) = own_dpi {
        set("dpi", Value::Int(x));
        notes.push(format!("DPI {x}"));
    }

    if let Some(r) = v
        .get("pollingRateWireless")
        .or(v.get("pollingRate"))
        .and_then(J::as_u64)
    {
        if [125, 500, 1000].contains(&r) {
            set("polling_rate", Value::Text(format!("{r} Hz")));
        } else {
            notes.push(format!("polling {r} Hz isn't offered"));
        }
    }
    if let Some(m) = v.pointer("/scrollWheel/scrollMode").and_then(J::as_str) {
        let mode = if m.eq_ignore_ascii_case("tactile") {
            "Tactile"
        } else {
            "Free-spin"
        };
        set("scroll_mode", Value::Text(mode.into()));
    }
    if let Some(b) = v
        .pointer("/scrollWheel/smartReelEnabled")
        .and_then(J::as_bool)
    {
        set("smart_reel", Value::Bool(b));
    }
    if let Some(b) = v
        .pointer("/scrollWheel/accelerationEnabled")
        .and_then(J::as_bool)
    {
        set("scroll_acceleration", Value::Bool(b));
    }

    for m in v
        .get("mappings")
        .and_then(J::as_array)
        .into_iter()
        .flatten()
    {
        let input = m.get("inputID").and_then(J::as_str).unwrap_or("?");
        let Some((button, name)) = button_of(input) else {
            notes.push(format!("button {input} isn't known yet"));
            continue;
        };
        let hypershift = m.get("isHyperShift").and_then(J::as_bool).unwrap_or(false);
        match action_of(m) {
            Ok(a) => {
                let id = if hypershift {
                    format!("hs_{button}")
                } else {
                    format!("btn_{button}")
                };
                // Left click stays left click in the Standard layer.
                if id != "btn_left" {
                    set(&id, Value::Text(a.clone()));
                }
                let layer = if hypershift { " (Hypershift)" } else { "" };
                let short = a.split_once(" › ").map_or(a.as_str(), |x| x.1);
                notes.push(format!("{name}{layer}: {short}"));
            }
            Err(why) => notes.push(format!("{name}: {why}")),
        }
    }

    // Lighting: Synapse's quick effect for the whole mouse.
    let mut lighting = Lighting::default();
    if let Some(b) = v.pointer("/brightness/value").and_then(J::as_i64) {
        lighting.brightness = Some(b.clamp(0, 100));
    }
    match v
        .pointer("/quickEffects/selectedEffectId")
        .and_then(J::as_u64)
    {
        // Static, with its colour.
        Some(1) => {
            lighting.effect = Some("Static");
            lighting.color = v
                .pointer("/quickEffects/selectedEffectSetting/color1")
                .and_then(J::as_str)
                .and_then(hex);
            if let Some(c) = lighting.color {
                notes.push(format!("colour #{:02X}{:02X}{:02X}", c[0], c[1], c[2]));
            }
        }
        // Not checked yet: the lighting is left as it is.
        Some(id) => notes.push(format!("lighting effect {id} isn't known yet")),
        None => {}
    }
    Imported {
        name,
        values,
        lighting,
        slot,
        notes,
    }
}

fn hex(s: &str) -> Option<[u8; 3]> {
    let s = s.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(s, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// Synapse's input ids on the Basilisk V3 Pro: the Razer module's button
/// (setting id after `btn_`/`hs_`) and its name. From Synapse's log of the
/// mouse's on-board memory.
fn button_of(input: &str) -> Option<(&'static str, &'static str)> {
    Some(match input {
        "LeftClick" => ("left", "Left click"),
        "RightClick" => ("right", "Right click"),
        "ScrollButton" => ("wheel", "Scroll click"),
        "ScrollUp" => ("scroll_up", "Scroll up"),
        "ScrollDown" => ("scroll_down", "Scroll down"),
        "ScrollLeft" => ("tilt_left", "Wheel tilt left"),
        "ScrollRight" => ("tilt_right", "Wheel tilt right"),
        "Button4" => ("back", "Mouse button 4"),
        "Button5" => ("forward", "Mouse button 5"),
        "DKM_SB_01" => ("profile", "Profile button"),
        "DKM_SB_02" => ("clutch", "Sensitivity clutch"),
        "DKM_SB_03" => ("dpi", "DPI button"),
        "DKM_M_106" => ("scroll_mode", "Scroll mode button"),
        _ => return None,
    })
}

/// The Razer module's menu entry for a mapping, or why there is none.
fn action_of(m: &J) -> std::result::Result<String, String> {
    let out = m.get("outputType").and_then(J::as_str).unwrap_or("");
    let s = |c: &str, a: &str| Ok(format!("{c} › {a}"));
    match out {
        "mouseGroup" => {
            let a = m
                .pointer("/mouseGroup/mouseAssignment")
                .and_then(J::as_str)
                .unwrap_or("");
            match a {
                "Click" | "LeftClick" => s("Mouse", "Left click"),
                "Menu" | "RightClick" => s("Mouse", "Right click"),
                "ScrollButton" => s("Mouse", "Middle click"),
                "Previous" | "MouseButton4" => s("Mouse", "Back (button 4)"),
                "Next" | "MouseButton5" => s("Mouse", "Forward (button 5)"),
                "ScrollUp" => s("Mouse", "Scroll up"),
                "ScrollDown" => s("Mouse", "Scroll down"),
                "ScrollLeft" => s("Mouse", "Scroll left"),
                "ScrollRight" => s("Mouse", "Scroll right"),
                "ScrollModeSwitch" => s("Mouse", "Switch scroll mode"),
                other => Err(format!("mouse action {other} isn't known yet")),
            }
        }
        "sensitivityGroup" => {
            let a = m
                .pointer("/sensitivityGroup/sensitivityAssignment")
                .and_then(J::as_str)
                .unwrap_or("");
            match a {
                "DPI_Clutch" => s("Sensitivity", "Sensitivity clutch (400 DPI while held)"),
                "DPI_CycleUp" => s("Sensitivity", "Cycle up DPI stages"),
                other => Err(format!("{other} isn't known yet")),
            }
        }
        "profileNavigationGroup" => {
            let a = m
                .pointer("/profileNavigationGroup/profileNavigationAssignment")
                .and_then(J::as_str)
                .unwrap_or("");
            match a {
                "CycleUp" | "Next" => s("Switch profile", "Next on-board profile"),
                "CycleDown" | "Previous" => s("Switch profile", "Previous on-board profile"),
                other => Err(format!("{other} isn't known yet")),
            }
        }
        "keyboardGroup" => {
            let mods = m
                .pointer("/keyboardGroup/modifiers")
                .and_then(J::as_array)
                .map_or(0, Vec::len);
            if mods > 0 {
                return Err("key combinations can't be imported yet".into());
            }
            let key = m.pointer("/keyboardGroup/key");
            let name = match key {
                // "KEY_LEFT_CTRL" in exports.
                Some(J::String(k)) => key_name(k),
                // {"HID": "224", "pageID": "7"} in Synapse's own log.
                Some(k) => k
                    .get("HID")
                    .and_then(|h| h.as_str().and_then(|s| s.parse().ok()).or(h.as_u64()))
                    .and_then(|u| usage_name(u as u8)),
                None => None,
            };
            match name {
                Some(n) => s("Keyboard", &n),
                None => Err(format!(
                    "key {} isn't known yet",
                    key.map_or("?".into(), |k| k.to_string())
                )),
            }
        }
        other => Err(format!("{other} actions can't be imported yet")),
    }
}

/// `KEY_LEFT_CTRL` → `Ctrl`, `KEY_A` → `A`, `KEY_F5` → `F5`: the Razer
/// module's names for keys.
fn key_name(k: &str) -> Option<String> {
    let k = k.trim_start_matches("KEY_");
    let named = match k {
        "LEFT_CTRL" | "CTRL" | "LCTRL" => "Ctrl",
        "LEFT_SHIFT" | "SHIFT" | "LSHIFT" => "Shift",
        "LEFT_ALT" | "ALT" | "LALT" => "Alt",
        "LEFT_WIN" | "LEFT_GUI" | "WIN" | "LWIN" => "Win",
        "RIGHT_CTRL" | "RCTRL" => "Right Ctrl",
        "RIGHT_SHIFT" | "RSHIFT" => "Right Shift",
        "RIGHT_ALT" | "RALT" => "Right Alt",
        "SPACE" | "SPACEBAR" => "Space",
        "ENTER" | "RETURN" => "Enter",
        "ESC" | "ESCAPE" => "Esc",
        "TAB" => "Tab",
        "BACKSPACE" => "Backspace",
        "DELETE" => "Delete",
        "INSERT" => "Insert",
        "HOME" => "Home",
        "END" => "End",
        "PAGE_UP" | "PAGEUP" => "Page up",
        "PAGE_DOWN" | "PAGEDOWN" => "Page down",
        "UP" | "UP_ARROW" => "Up",
        "DOWN" | "DOWN_ARROW" => "Down",
        "LEFT" | "LEFT_ARROW" => "Left",
        "RIGHT" | "RIGHT_ARROW" => "Right",
        "CAPS_LOCK" | "CAPSLOCK" => "Caps lock",
        _ => "",
    };
    if !named.is_empty() {
        return Some(named.into());
    }
    let one = k.len() == 1 && k.chars().all(|c| c.is_ascii_alphanumeric());
    let f = k
        .strip_prefix('F')
        .and_then(|n| n.parse::<u8>().ok())
        .filter(|n| (1..=24).contains(n));
    if one || f.is_some() {
        Some(k.to_owned())
    } else {
        k.strip_prefix("NUM_")
            .or(k.strip_prefix("NUMPAD_"))
            .filter(|n| n.len() == 1 && n.chars().all(|c| c.is_ascii_digit()))
            .map(|n| format!("Numpad {n}"))
    }
}

/// A HID keyboard usage → the Razer module's key name.
fn usage_name(u: u8) -> Option<String> {
    Some(match u {
        0x04..=0x1D => ((b'A' + (u - 0x04)) as char).to_string(),
        0x1E..=0x26 => ((b'1' + (u - 0x1E)) as char).to_string(),
        0x27 => "0".into(),
        0x3A..=0x45 => format!("F{}", u - 0x39),
        0x68..=0x73 => format!("F{}", u - 0x5B),
        0xE0 => "Ctrl".into(),
        0xE1 => "Shift".into(),
        0xE2 => "Alt".into(),
        0xE3 => "Win".into(),
        0xE4 => "Right Ctrl".into(),
        0xE5 => "Right Shift".into(),
        0xE6 => "Right Alt".into(),
        0x28 => "Enter".into(),
        0x29 => "Esc".into(),
        0x2B => "Tab".into(),
        0x2C => "Space".into(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real export (2026-12-12, names and ids changed): three profiles, two
    /// of them on-board.
    const EXPORT: &str = include_str!("../tests/desktop.synapse4");

    fn get<'a>(p: &'a Imported, id: &str) -> Option<&'a Value> {
        p.values.iter().find(|(k, _)| k == id).map(|(_, v)| v)
    }

    #[test]
    fn reads_a_real_export() {
        let got = crate::read("razer", "profiles - 1.synapse4", EXPORT).unwrap();
        let names: Vec<&str> = got.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Desktop-Default", "League", "POE2"]);

        let d = &got[0];
        assert_eq!(d.slot, Some(2));
        assert_eq!(
            get(d, "onboard_profile"),
            Some(&Value::Text("Desktop-Default".into()))
        );
        assert_eq!(get(d, "dpi"), Some(&Value::Int(1800)));
        assert_eq!(get(d, "dpi_stage"), Some(&Value::Text("4".into())));
        assert_eq!(get(d, "dpi_stage_4"), Some(&Value::Int(1800)));
        assert_eq!(get(d, "smart_reel"), Some(&Value::Bool(true)));
        assert_eq!(d.lighting.color, Some([0xFF, 0x00, 0xFF]));
        assert_eq!(d.lighting.effect, Some("Static"));
        assert_eq!(d.lighting.brightness, Some(30));
        // "onboard_profile" goes first, so the buttons land in that slot.
        assert_eq!(d.values[0].0, "onboard_profile");

        let league = &got[1];
        assert_eq!(league.slot, None);
        assert_eq!(
            get(league, "onboard_profile"),
            Some(&Value::Text("Profile 1".into()))
        );
        assert_eq!(
            get(league, "btn_clutch"),
            Some(&Value::Text("Mouse › Middle click".into()))
        );
        assert_eq!(get(league, "dpi"), Some(&Value::Int(1800)));

        let poe = &got[2];
        assert_eq!(poe.slot, Some(3));
        assert_eq!(
            get(poe, "btn_clutch"),
            Some(&Value::Text("Keyboard › Ctrl".into()))
        );
        assert!(poe.notes.iter().any(|n| n == "Sensitivity clutch: Ctrl"));
    }

    #[test]
    fn every_action_is_one_the_razer_module_offers() {
        let options = openperiph_module_razer::button_options();
        let all = [
            "Click",
            "Menu",
            "ScrollButton",
            "Previous",
            "Next",
            "ScrollUp",
            "ScrollDown",
            "ScrollLeft",
            "ScrollRight",
            "ScrollModeSwitch",
        ];
        for a in all {
            let m = serde_json::json!({"outputType": "mouseGroup", "mouseGroup": {"mouseAssignment": a}});
            let got = action_of(&m).unwrap();
            assert!(options.contains(&got), "{got}");
        }
        for (g, k, a) in [
            ("sensitivityGroup", "sensitivityAssignment", "DPI_Clutch"),
            ("sensitivityGroup", "sensitivityAssignment", "DPI_CycleUp"),
            (
                "profileNavigationGroup",
                "profileNavigationAssignment",
                "CycleUp",
            ),
            (
                "profileNavigationGroup",
                "profileNavigationAssignment",
                "CycleDown",
            ),
        ] {
            let m = serde_json::json!({"outputType": g, g: {k: a}});
            let got = action_of(&m).unwrap();
            assert!(options.contains(&got), "{got}");
        }
        for k in [
            "KEY_LEFT_CTRL",
            "KEY_A",
            "KEY_7",
            "KEY_F13",
            "KEY_SPACE",
            "KEY_PAGE_UP",
            "KEY_NUM_4",
        ] {
            let m = serde_json::json!({"outputType": "keyboardGroup", "keyboardGroup": {"key": k, "modifiers": []}});
            let got = action_of(&m).unwrap();
            assert!(options.contains(&got), "{k}: {got}");
        }
        for u in [0x04u8, 0x27, 0x3A, 0x73, 0xE0, 0xE6, 0x2C] {
            let m = serde_json::json!({"outputType": "keyboardGroup", "keyboardGroup": {"key": {"HID": u.to_string(), "pageID": "7"}, "modifiers": []}});
            let got = action_of(&m).unwrap();
            assert!(options.contains(&got), "{u}: {got}");
        }
    }

    #[test]
    fn unknown_things_are_named_not_dropped() {
        let p = profile(
            "X".into(),
            &serde_json::json!({
                "mappings": [
                    {"inputID": "DKM_SB_99", "outputType": "mouseGroup", "mouseGroup": {"mouseAssignment": "Click"}},
                    {"inputID": "Button4", "outputType": "macroGroup"},
                    {"inputID": "Button5", "outputType": "keyboardGroup", "keyboardGroup": {"key": "KEY_C", "modifiers": ["CTRL"]}}
                ],
                "quickEffects": {"selectedEffectId": 3}
            }),
        );
        assert_eq!(
            p.values,
            [(
                "onboard_profile".to_owned(),
                Value::Text("Profile 1".into())
            )]
        );
        assert_eq!(
            p.notes,
            [
                "button DKM_SB_99 isn't known yet",
                "Mouse button 4: macroGroup actions can't be imported yet",
                "Mouse button 5: key combinations can't be imported yet",
                "lighting effect 3 isn't known yet",
            ]
        );
    }

    #[test]
    fn other_files_are_refused() {
        assert!(crate::read("razer", "x.json", "{}").is_err());
        assert!(crate::read("razer", "x.synapse4", "not json").is_err());
        let e = crate::read("logitech-hidpp", "x.synapse4", EXPORT).unwrap_err();
        assert!(e.to_string().contains("Razer device"), "{e}");
    }
}
