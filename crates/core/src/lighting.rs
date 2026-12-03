//! Lighting through the normal settings schema (PLAN.md Phase 5b).
//!
//! Each lighting zone of a device (logo, scroll wheel, underglow, keyboard
//! backlight…) is one settings section with up to three settings:
//!
//! - `<zone>_effect`: Choice of the [`Effect`]s the device supports;
//! - `<zone>_color`: Color, used by the effects that take one;
//! - `<zone>_brightness`: Range 0–100 %.
//!
//! The UI has no lighting-specific code: these are ordinary rows, and
//! profiles remember them like any other setting.

use anyhow::{bail, Result};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Effect,
    Color,
    Brightness,
}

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
    .icon("zap")];
    if effects.iter().any(|e| e.uses_color()) {
        out.push(
            SettingDescriptor::new(zone.color, "Colour", SettingKind::Color)
                .section(zone.section)
                .icon("contrast")
                .shown_when(zone.effect, COLOR_EFFECTS),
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
            .icon("sun"),
        );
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
