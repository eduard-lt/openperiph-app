//! Reads profiles exported from Razer Synapse 4 (`.synapse4`).
//!
//! The file is JSON: `{"productId", "category", "profiles": [{"name",
//! "payload", "hash"}], "macros"}`, where each `payload` is base64 of another
//! JSON object with the profile's settings. What is known of that object comes
//! from real exports; fields not read here are kept out of the profile.

use std::collections::BTreeMap;

use base64::Engine;
use serde_json::Value;

use crate::model::{Effect, Profile};

/// A profile from the file, with a line saying what came across.
pub struct Imported {
    pub profile: Profile,
    pub summary: String,
}

pub fn read(text: &str) -> Result<Vec<Imported>, String> {
    let file: Value =
        serde_json::from_str(text).map_err(|e| format!("Not a Synapse export: {e}"))?;
    let profiles = file
        .get("profiles")
        .and_then(Value::as_array)
        .ok_or("Not a Synapse export: it has no profiles")?;
    let mut out = vec![];
    for p in profiles {
        let name = p
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Imported")
            .to_string();
        let payload = p
            .get("payload")
            .and_then(Value::as_str)
            .ok_or("A profile has no settings")?;
        let raw = base64::engine::general_purpose::STANDARD
            .decode(payload)
            .map_err(|e| format!("{name}: settings aren't readable ({e})"))?;
        let v: Value = serde_json::from_slice(&raw)
            .map_err(|e| format!("{name}: settings aren't readable ({e})"))?;
        out.push(profile(name, &v));
    }
    Ok(out)
}

fn profile(name: String, v: &Value) -> Imported {
    let mut p = Profile::default_for_device();
    p.name = name;
    p.slot = None;
    let mut notes = vec![];

    if let Some(stages) = v.pointer("/dpiStages/stages").and_then(Value::as_array) {
        let xs: Vec<u32> = stages
            .iter()
            .filter(|s| s.get("visible").and_then(Value::as_bool).unwrap_or(true))
            .filter_map(|s| s.get("x").and_then(Value::as_u64).map(|x| x as u32))
            .collect();
        if !xs.is_empty() {
            p.stages = xs;
        }
        // 1-based in the file: an export with DPI 1800 has stages
        // 400/800/1600/1800/2200 and active 4.
        let active = v
            .pointer("/dpiStages/active")
            .and_then(Value::as_u64)
            .unwrap_or(1) as usize;
        p.active = active.saturating_sub(1).min(p.stages.len() - 1);
    }
    notes.push(format!("DPI {}", p.dpi()));

    if let Some(b) = v.pointer("/brightness/value").and_then(Value::as_f64) {
        p.brightness = b as f32;
    }
    if let Some(c) = v
        .pointer("/quickEffects/selectedEffectSetting/color1")
        .and_then(Value::as_str)
        .and_then(|s| u32::from_str_radix(s.trim_start_matches('#'), 16).ok())
    {
        p.color = c;
    }
    // Only effect 1 (static, with color1) is confirmed from real exports.
    // Other ids are kept as Spectrum until their meaning is checked in
    // Synapse.
    p.effect = match v
        .pointer("/quickEffects/selectedEffectId")
        .and_then(Value::as_u64)
    {
        Some(1) => Effect::Static,
        Some(_) => Effect::Spectrum,
        None => p.effect,
    };
    if let Some(r) = v
        .get("pollingRateWireless")
        .or(v.get("pollingRate"))
        .and_then(Value::as_u64)
    {
        p.polling = r as u32;
    }
    if let Some(s) = v
        .pointer("/scrollWheel/smartReelEnabled")
        .and_then(Value::as_bool)
    {
        p.smart_reel = s;
        if s {
            notes.push("smart reel on".into());
        }
    }
    if let Some(m) = v.pointer("/scrollWheel/scrollMode").and_then(Value::as_str) {
        p.free_spin = !m.eq_ignore_ascii_case("tactile");
    }
    p.slot = v
        .get("obmSlotId")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_u64)
        .map(|s| s as usize);

    p.map = BTreeMap::new();
    for m in v
        .get("mappings")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(input) = m.get("inputID").and_then(Value::as_str) else {
            continue;
        };
        let Some(button) = button_id(input) else {
            notes.push(format!("{input} not known yet"));
            continue;
        };
        let Some(action) = action(m) else { continue };
        let second = m
            .get("isHyperShift")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let key = if second {
            format!("hs:{button}")
        } else {
            button.to_string()
        };
        notes.push(format!("{} is {}", button_name(button), action));
        p.map.insert(key, action);
    }
    if let Some(s) = p.slot {
        notes.push(format!("on-board slot {s}"));
    }
    Imported {
        profile: p,
        summary: notes.join(", "),
    }
}

/// Synapse's input ids for the Basilisk V3 Pro. Only the ones seen in real
/// exports, checked against what Synapse shows.
fn button_id(input: &str) -> Option<&'static str> {
    Some(match input {
        "DKM_SB_02" => "clutch",
        _ => return None,
    })
}

fn button_name(id: &str) -> &'static str {
    crate::model::BASILISK
        .iter()
        .find(|b| b.id == id)
        .map_or("A button", |b| b.name)
}

fn action(m: &Value) -> Option<String> {
    match m.get("outputType").and_then(Value::as_str)? {
        "keyboardGroup" => {
            let key = m.pointer("/keyboardGroup/key").and_then(Value::as_str)?;
            Some(key_name(key))
        }
        "mouseGroup" => {
            let a = m
                .pointer("/mouseGroup/mouseAssignment")
                .and_then(Value::as_str)?;
            Some(
                match a {
                    "LeftClick" => "Left click",
                    "RightClick" => "Right click",
                    "ScrollButton" => "Middle click",
                    "ScrollUp" => "Scroll up",
                    "ScrollDown" => "Scroll down",
                    "MouseButton4" => "Back",
                    "MouseButton5" => "Forward",
                    other => return Some(other.to_string()),
                }
                .to_string(),
            )
        }
        _ => None,
    }
}

/// `KEY_LEFT_CTRL` → `Left Ctrl`.
fn key_name(key: &str) -> String {
    key.trim_start_matches("KEY_")
        .split('_')
        .map(|w| {
            let w = w.to_lowercase();
            match w.as_str() {
                "ctrl" => "Ctrl".to_string(),
                _ => {
                    let mut c = w.chars();
                    c.next()
                        .map(|f| f.to_uppercase().chain(c).collect())
                        .unwrap_or_default()
                }
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn export(profiles: &[(&str, serde_json::Value)]) -> String {
        let ps: Vec<_> = profiles
            .iter()
            .map(|(n, v)| {
                let payload = base64::engine::general_purpose::STANDARD.encode(v.to_string());
                serde_json::json!({ "name": n, "payload": payload, "hash": "" })
            })
            .collect();
        serde_json::json!({ "productId": 170, "category": "MOUSE", "profiles": ps, "macros": [] })
            .to_string()
    }

    #[test]
    fn reads_stages_color_slot_and_buttons() {
        let text = export(&[(
            "Game",
            serde_json::json!({
                "brightness": { "isEnabled": true, "value": 30 },
                "quickEffects": { "selectedEffectId": 1, "selectedEffectSetting": { "color1": "#ff00ff" } },
                "scrollWheel": { "smartReelEnabled": true, "scrollMode": "Tactile" },
                "dpiStages": { "stages": [
                    { "x": 400, "y": 400, "visible": true },
                    { "x": 800, "y": 800, "visible": true },
                    { "x": 1800, "y": 1800, "visible": true }
                ], "active": 3, "count": 3 },
                "pollingRateWireless": 1000,
                "mappings": [{
                    "inputID": "DKM_SB_02", "inputType": "DKMInput", "outputType": "keyboardGroup",
                    "keyboardGroup": { "key": "KEY_LEFT_CTRL", "keyGroup": 0, "modifiers": [] },
                    "isHyperShift": false
                }],
                "obmSlotId": [3]
            }),
        )]);
        let got = read(&text).unwrap();
        assert_eq!(got.len(), 1);
        let p = &got[0].profile;
        assert_eq!(p.name, "Game");
        assert_eq!(p.dpi(), 1800);
        assert_eq!(p.color, 0xFF00FF);
        assert_eq!(p.effect, Effect::Static);
        assert_eq!(p.brightness, 30.0);
        assert!(p.smart_reel && !p.free_spin);
        assert_eq!(p.slot, Some(3));
        assert_eq!(p.map.get("clutch").map(String::as_str), Some("Left Ctrl"));
        assert!(
            got[0].summary.contains("Sensitivity clutch is Left Ctrl"),
            "{}",
            got[0].summary
        );
    }

    #[test]
    fn unknown_buttons_are_named_not_dropped_silently() {
        let text = export(&[(
            "X",
            serde_json::json!({ "mappings": [{
                "inputID": "DKM_SB_99", "outputType": "mouseGroup",
                "mouseGroup": { "mouseAssignment": "ScrollButton" }
            }]}),
        )]);
        let got = read(&text).unwrap();
        assert!(got[0].profile.map.is_empty());
        assert!(got[0].summary.contains("DKM_SB_99 not known yet"));
    }

    #[test]
    fn rejects_other_files() {
        assert!(read("{}").is_err());
        assert!(read("not json").is_err());
    }
}
