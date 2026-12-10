//! Lighting through the normal settings schema (PLAN.md Phase 5b).
//!
//! Each lighting zone of a device (logo, scroll wheel, underglow, keyboard
//! backlight…) is one settings section with up to three settings:
//!
//! - `<zone>_effect`: Choice of the [`Effect`]s the device supports;
//! - `<zone>_color`: Color, used by the effects that take one;
//! - `<zone>_brightness`: Range 0–100 %.
//!
//! Each of these carries a [`LightingRole`] (`SettingDescriptor::lighting`),
//! and the zone is its section. The window uses the roles to offer one
//! "All zones" Effect / Colour / Brightness per device and one lighting for
//! every device (DESIGN.md › Lighting); the rows themselves are ordinary
//! rows, and profiles remember them like any other setting.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::{SettingDescriptor, SettingKind, Value};

/// One lighting zone: its section heading and setting ids.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zone {
    /// Section heading, e.g. "Logo lighting".
    pub section: &'static str,
    pub effect: &'static str,
    pub color: &'static str,
    pub brightness: &'static str,
}

impl Zone {
    /// Which of this zone's settings `id` is, if any.
    pub fn part(&self, id: &str) -> Option<Part> {
        if id == self.effect {
            Some(Part::Effect)
        } else if id == self.color {
            Some(Part::Color)
        } else if id == self.brightness {
            Some(Part::Brightness)
        } else {
            None
        }
    }
}

/// What a lighting setting does for its zone (the zone is its section).
/// Modules set it with [`SettingDescriptor::lighting`]; settings without
/// one are ordinary rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LightingRole {
    /// A Choice of effects.
    Effect,
    /// A Color.
    Color,
    /// A Range.
    Brightness,
}

/// The old name of [`LightingRole`], kept for module code.
pub type Part = LightingRole;

/// A zone with the usual ids: `zone!("logo", "Logo lighting")`.
#[macro_export]
macro_rules! zone {
    ($key:literal, $section:literal) => {
        $crate::lighting::Zone {
            section: $section,
            effect: concat!($key, "_effect"),
            color: concat!($key, "_color"),
            brightness: concat!($key, "_brightness"),
        }
    };
}

/// Lighting effects, in the order the UI lists them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effect {
    Off,
    Static,
    Breathing,
    Spectrum,
}

/// Names of the effects that show the zone's colour ([`Effect::uses_color`]):
/// the Colour row is shown only for these.
pub const COLOR_EFFECTS: &[&str] = &["Static", "Breathing"];

impl Effect {
    pub fn name(self) -> &'static str {
        match self {
            Effect::Off => "Off",
            Effect::Static => "Static",
            Effect::Breathing => "Breathing",
            Effect::Spectrum => "Spectrum",
        }
    }

    /// Whether the effect shows the zone's colour.
    pub fn uses_color(self) -> bool {
        matches!(self, Effect::Static | Effect::Breathing)
    }

    /// Parse a Choice value among the effects a device offers.
    pub fn parse(value: &Value, offered: &[Effect]) -> Result<Effect> {
        if let Value::Text(t) = value {
            if let Some(e) = offered.iter().find(|e| e.name().eq_ignore_ascii_case(t)) {
                return Ok(*e);
            }
        }
        let names: Vec<_> = offered.iter().map(|e| e.name()).collect();
        bail!("expected one of: {}", names.join(", "))
    }
}

/// The common effect an effect option names, for lighting several devices
/// at once: "Static", "Solid", "Solid color" are [`Effect::Static`],
/// "Breathe" is [`Effect::Breathing`], "Cycle all" and "Rainbow" are
/// [`Effect::Spectrum`], "None" and "All off" are [`Effect::Off`]. Anything
/// else is the device's own effect (`None`).
pub fn common_effect(option: &str) -> Option<Effect> {
    let o = option.trim().to_ascii_lowercase().replace(['_', '-'], " ");
    Some(match o.as_str() {
        "off" | "none" | "all off" | "disabled" => Effect::Off,
        "static" | "solid" | "solid color" | "solid colour" | "fixed" => Effect::Static,
        "breathing" | "breathe" | "breath" => Effect::Breathing,
        "spectrum" | "spectrum cycling" | "cycle all" | "rainbow" | "colour cycle"
        | "color cycle" => Effect::Spectrum,
        _ => return None,
    })
}

/// The option among `options` that names `effect` ([`common_effect`]).
pub fn option_for(options: &[String], effect: Effect) -> Option<&String> {
    options.iter().find(|o| common_effect(o) == Some(effect))
}

/// The settings of one zone. `effects` lists what the device supports; a
/// zone without [`Effect::Static`] or [`Effect::Breathing`] gets no colour,
/// and `brightness: false` leaves brightness out.
pub fn settings(zone: Zone, effects: &[Effect], brightness: bool) -> Vec<SettingDescriptor> {
    let mut out = vec![SettingDescriptor::new(
        zone.effect,
        "Effect",
        SettingKind::Choice(effects.iter().map(|e| e.name().to_string()).collect()),
    )
    .section(zone.section)
    .icon("zap")
    .lighting(LightingRole::Effect)];
    if effects.iter().any(|e| e.uses_color()) {
        out.push(
            SettingDescriptor::new(zone.color, "Colour", SettingKind::Color)
                .section(zone.section)
                .icon("contrast")
                .shown_when(zone.effect, COLOR_EFFECTS)
                .lighting(LightingRole::Color),
        );
    }
    if brightness {
        out.push(
            SettingDescriptor::new(
                zone.brightness,
                "Brightness",
                SettingKind::Range {
                    min: 0,
                    max: 100,
                    step: 1,
                },
            )
            .section(zone.section)
            .unit("%")
            .icon("sun")
            .lighting(LightingRole::Brightness),
        );
    }
    out
}

/// Roles for a module that predates them (no `lighting` export): in each
/// section, a Choice that offers at least two common effects (one of them
/// Off or Static) is the Effect; that section's Colour settings are its
/// Color and its first 0–100 Range is its Brightness. Sections without
/// such a Choice get none.
pub fn infer_roles(settings: &[SettingDescriptor]) -> Vec<(&'static str, LightingRole)> {
    let is_effect = |d: &SettingDescriptor| match &d.kind {
        SettingKind::Choice(o) => {
            let known: Vec<Effect> = o.iter().filter_map(|x| common_effect(x)).collect();
            known.len() >= 2
                && known
                    .iter()
                    .any(|e| matches!(e, Effect::Off | Effect::Static))
        }
        _ => false,
    };
    let mut out = Vec::new();
    let mut sections: Vec<&str> = Vec::new();
    for d in settings.iter().filter(|d| is_effect(d)) {
        if sections.contains(&d.section) {
            continue;
        }
        sections.push(d.section);
        out.push((d.id, LightingRole::Effect));
        let same = settings
            .iter()
            .filter(|x| x.section == d.section && x.id != d.id);
        for x in same
            .clone()
            .filter(|x| matches!(x.kind, SettingKind::Color))
        {
            out.push((x.id, LightingRole::Color));
        }
        let mut same = same;
        if let Some(x) = same.find(|x| {
            matches!(
                x.kind,
                SettingKind::Range {
                    min: 0,
                    max: 100,
                    ..
                }
            )
        }) {
            out.push((x.id, LightingRole::Brightness));
        }
    }
    out
}

/// A device brightness byte (0–255) as a percentage.
pub fn byte_to_percent(b: u8) -> i64 {
    (b as i64 * 100 + 127) / 255
}

/// A percentage as a device brightness byte (0–255), clamped.
pub fn percent_to_byte(p: i64) -> u8 {
    ((p.clamp(0, 100) * 255 + 50) / 100) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_are_inferred_for_modules_without_them() {
        let zone = |section: &'static str, effect, color, bright| Zone {
            section,
            effect,
            color,
            brightness: bright,
        };
        let effects = [
            Effect::Off,
            Effect::Static,
            Effect::Breathing,
            Effect::Spectrum,
        ];
        let mut all: Vec<SettingDescriptor> = Vec::new();
        for z in [
            zone(
                "Logo lighting",
                "logo_effect",
                "logo_color",
                "logo_brightness",
            ),
            zone(
                "Underglow lighting",
                "ug_effect",
                "ug_color",
                "ug_brightness",
            ),
        ] {
            all.extend(settings(z, &effects, true));
        }
        let want: Vec<(&str, LightingRole)> =
            all.iter().map(|d| (d.id, d.lighting.unwrap())).collect();
        for d in &mut all {
            d.lighting = None;
        }
        // Not lighting: a choice of sizes, a range elsewhere.
        all.push(SettingDescriptor::new(
            "polling",
            "Polling rate",
            SettingKind::Choice(vec!["125 Hz".into(), "1000 Hz".into()]),
        ));
        all.push(SettingDescriptor::new(
            "volume",
            "Volume",
            SettingKind::Range {
                min: 0,
                max: 100,
                step: 1,
            },
        ));
        let mut got = infer_roles(&all);
        got.sort_by_key(|x| x.0);
        let mut want = want;
        want.sort_by_key(|x| x.0);
        assert_eq!(got, want);
    }

    #[test]
    fn brightness_round_trips_every_percentage() {
        for p in 0..=100 {
            assert_eq!(byte_to_percent(percent_to_byte(p)), p);
        }
        assert_eq!(percent_to_byte(100), 255);
        assert_eq!(percent_to_byte(150), 255);
        assert_eq!(byte_to_percent(0x4C), 30);
    }

    #[test]
    fn zone_settings_follow_what_the_device_supports() {
        let z = zone!("logo", "Logo lighting");
        assert_eq!(z.effect, "logo_effect");
        assert_eq!(z.part("logo_color"), Some(Part::Color));
        assert_eq!(z.part("dpi"), None);

        let all = settings(
            z,
            &[
                Effect::Off,
                Effect::Static,
                Effect::Breathing,
                Effect::Spectrum,
            ],
            true,
        );
        let ids: Vec<_> = all.iter().map(|s| s.id).collect();
        assert_eq!(ids, ["logo_effect", "logo_color", "logo_brightness"]);
        assert!(all.iter().all(|s| s.section == "Logo lighting"));

        let mono = settings(z, &[Effect::Off, Effect::Spectrum], false);
        assert_eq!(mono.len(), 1, "no colour, no brightness");
    }

    #[test]
    fn colour_is_shown_only_for_effects_that_use_it() {
        let all = [
            Effect::Off,
            Effect::Static,
            Effect::Breathing,
            Effect::Spectrum,
        ];
        let named: Vec<&str> = all
            .iter()
            .filter(|e| e.uses_color())
            .map(|e| e.name())
            .collect();
        assert_eq!(named, COLOR_EFFECTS);
        let s = settings(zone!("logo", "Logo lighting"), &all, false);
        let w = s[1].shown_when.as_ref().unwrap();
        assert_eq!((w.setting, w.values), ("logo_effect", COLOR_EFFECTS));
    }

    #[test]
    fn zone_settings_carry_their_lighting_role() {
        let all = [Effect::Off, Effect::Static, Effect::Spectrum];
        let s = settings(zone!("logo", "Logo lighting"), &all, true);
        let roles: Vec<_> = s.iter().map(|s| s.lighting).collect();
        assert_eq!(
            roles,
            [
                Some(LightingRole::Effect),
                Some(LightingRole::Color),
                Some(LightingRole::Brightness)
            ]
        );
        assert!(SettingDescriptor::new("dpi", "DPI", SettingKind::Toggle)
            .lighting
            .is_none());
    }

    #[test]
    fn common_effects_match_the_usual_names() {
        assert_eq!(common_effect("Solid"), Some(Effect::Static));
        assert_eq!(common_effect("SOLID_COLOR"), Some(Effect::Static));
        assert_eq!(common_effect("Breathe"), Some(Effect::Breathing));
        assert_eq!(common_effect("Cycle all"), Some(Effect::Spectrum));
        assert_eq!(common_effect("Off"), Some(Effect::Off));
        assert_eq!(common_effect("Wave"), None);
        let opts: Vec<String> = ["Off", "Wave", "Breathe", "Solid"].map(String::from).into();
        assert_eq!(
            option_for(&opts, Effect::Static).map(String::as_str),
            Some("Solid")
        );
        assert_eq!(option_for(&opts, Effect::Spectrum), None);
    }

    #[test]
    fn effects_parse_case_insensitively_among_those_offered() {
        let offered = [Effect::Off, Effect::Static];
        assert_eq!(
            Effect::parse(&Value::Text("static".into()), &offered).unwrap(),
            Effect::Static
        );
        let err = Effect::parse(&Value::Text("Spectrum".into()), &offered).unwrap_err();
        assert!(err.to_string().contains("Off, Static"), "{err}");
    }
}
