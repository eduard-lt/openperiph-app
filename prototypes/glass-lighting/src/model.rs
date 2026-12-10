//! Lighting data for the prototype: devices, their zones, and the writes a
//! Basic or Advanced change makes. Same rules as the Slint UI (DESIGN.md ›
//! Lighting): a zone is a section, its rows carry a lighting role, effects
//! are matched by their common names, never by vendor.

use openperiph_ipc::lighting::{common_effect, option_for, Effect};
use openperiph_ipc::{
    DeviceKind, DeviceSummary, LightingRole, Setting, SettingKind, SettingState, Value,
};

/// One device with lighting, as the page shows it.
#[derive(Debug, Clone)]
pub struct Device {
    pub summary: DeviceSummary,
    pub states: Vec<SettingState>,
    /// Advanced (one zone at a time) instead of Basic (the whole device).
    pub advanced: bool,
}

/// One zone: a section with an effect, colour and brightness setting (each
/// optional, a device has only those it supports).
#[derive(Debug, Clone)]
pub struct Zone {
    pub name: String,
    pub effect: Option<usize>,
    pub color: Option<usize>,
    pub brightness: Option<usize>,
}

/// A write to send to the service.
#[derive(Debug, Clone, PartialEq)]
pub struct Write {
    pub setting: String,
    pub value: Value,
}

pub const EFFECTS: [Effect; 4] = [
    Effect::Off,
    Effect::Static,
    Effect::Breathing,
    Effect::Spectrum,
];

impl Device {
    pub fn new(summary: DeviceSummary, states: Vec<SettingState>) -> Self {
        let mut d = Self {
            summary,
            states,
            advanced: false,
        };
        // Start in Advanced when the zones differ, so nothing is overwritten
        // without the user seeing it.
        d.advanced = d.zones().len() > 1 && d.mixed();
        d
    }

    pub fn zones(&self) -> Vec<Zone> {
        let mut out: Vec<Zone> = Vec::new();
        for (i, st) in self.states.iter().enumerate() {
            let Some(role) = st.setting.lighting else {
                continue;
            };
            let name = st.setting.section.clone();
            let z = match out.iter().position(|z| z.name == name) {
                Some(p) => &mut out[p],
                None => {
                    out.push(Zone {
                        name,
                        effect: None,
                        color: None,
                        brightness: None,
                    });
                    out.last_mut().unwrap()
                }
            };
            match role {
                LightingRole::Effect => z.effect = Some(i),
                LightingRole::Color => z.color = Some(i),
                LightingRole::Brightness => z.brightness = Some(i),
            }
        }
        out
    }

    fn state(&self, i: usize) -> &SettingState {
        &self.states[i]
    }

    /// The zone's effect by its common name.
    pub fn effect_of(&self, z: &Zone) -> Option<Effect> {
        let i = z.effect?;
        match &self.state(i).value {
            Some(Value::Text(t)) => common_effect(t),
            _ => None,
        }
    }

    /// The effects a zone offers, by common name, in the usual order.
    pub fn effects_of(&self, z: &Zone) -> Vec<Effect> {
        let Some(i) = z.effect else { return vec![] };
        let SettingKind::Choice(opts) = &self.state(i).setting.kind else {
            return vec![];
        };
        EFFECTS
            .into_iter()
            .filter(|e| option_for(opts, *e).is_some())
            .collect()
    }

    /// Effects every zone has: what Basic offers.
    pub fn common_effects(&self) -> Vec<Effect> {
        let zones = self.zones();
        let with: Vec<&Zone> = zones.iter().filter(|z| z.effect.is_some()).collect();
        EFFECTS
            .into_iter()
            .filter(|e| !with.is_empty() && with.iter().all(|z| self.effects_of(z).contains(e)))
            .collect()
    }

    pub fn color_of(&self, z: &Zone) -> Option<[u8; 3]> {
        match &self.state(z.color?).value {
            Some(Value::Color(c)) => Some(*c),
            _ => None,
        }
    }

    /// Brightness as 0–100 % of the setting's range.
    pub fn brightness_of(&self, z: &Zone) -> Option<f32> {
        let st = self.state(z.brightness?);
        let SettingKind::Range { min, max, .. } = st.setting.kind else {
            return None;
        };
        match st.value {
            Some(Value::Int(v)) if max > min => Some((v - min) as f32 * 100.0 / (max - min) as f32),
            _ => None,
        }
    }

    /// Whether the zones differ in effect, colour (where shown) or brightness.
    pub fn mixed(&self) -> bool {
        let zones = self.zones();
        let eff: Vec<_> = zones
            .iter()
            .filter(|z| z.effect.is_some())
            .map(|z| self.effect_of(z))
            .collect();
        let col: Vec<_> = zones
            .iter()
            .filter(|z| self.effect_of(z).is_none_or(Effect::uses_color))
            .filter_map(|z| self.color_of(z))
            .collect();
        let bri: Vec<_> = zones
            .iter()
            .filter_map(|z| self.brightness_of(z).map(|b| b.round() as i64))
            .collect();
        fn differ<T: PartialEq>(v: &[T]) -> bool {
            v.windows(2).any(|w| w[0] != w[1])
        }
        differ(&eff) || differ(&col) || differ(&bri)
    }

    /// The writes that set `zone` (or every zone with `None`) to `effect`.
    pub fn set_effect(&mut self, zone: Option<&str>, effect: Effect) -> Vec<Write> {
        let mut out = vec![];
        for z in self
            .zones()
            .into_iter()
            .filter(|z| zone.is_none_or(|n| n == z.name))
        {
            let Some(i) = z.effect else { continue };
            let SettingKind::Choice(opts) = &self.states[i].setting.kind else {
                continue;
            };
            let Some(opt) = option_for(opts, effect).cloned() else {
                continue;
            };
            out.push(self.put(i, Value::Text(opt)));
        }
        out
    }

    pub fn set_color(&mut self, zone: Option<&str>, rgb: [u8; 3]) -> Vec<Write> {
        let mut out = vec![];
        for z in self
            .zones()
            .into_iter()
            .filter(|z| zone.is_none_or(|n| n == z.name))
        {
            if let Some(i) = z.color {
                out.push(self.put(i, Value::Color(rgb)));
            }
        }
        out
    }

    pub fn set_brightness(&mut self, zone: Option<&str>, percent: f32) -> Vec<Write> {
        let mut out = vec![];
        for z in self
            .zones()
            .into_iter()
            .filter(|z| zone.is_none_or(|n| n == z.name))
        {
            let Some(i) = z.brightness else { continue };
            let SettingKind::Range { min, max, step } = self.states[i].setting.kind else {
                continue;
            };
            let raw = min as f32 + percent.clamp(0.0, 100.0) / 100.0 * (max - min) as f32;
            let step = step.max(1);
            let v =
                (min + ((raw - min as f32) / step as f32).round() as i64 * step).clamp(min, max);
            if self.states[i].value != Some(Value::Int(v)) {
                out.push(self.put(i, Value::Int(v)));
            }
        }
        out
    }

    fn put(&mut self, i: usize, value: Value) -> Write {
        self.states[i].value = Some(value.clone());
        Write {
            setting: self.states[i].setting.id.clone(),
            value,
        }
    }

    /// A change the service reported.
    pub fn apply(&mut self, setting: &str, value: Value) {
        if let Some(st) = self.states.iter_mut().find(|s| s.setting.id == setting) {
            st.value = Some(value);
        }
    }

    /// The colour the page glows in: the first zone that shows one.
    pub fn glow(&self) -> Option<[u8; 3]> {
        let zones = self.zones();
        zones
            .iter()
            .filter(|z| self.effect_of(z) != Some(Effect::Off))
            .find_map(|z| match self.effect_of(z) {
                Some(Effect::Spectrum) => Some([100, 210, 255]),
                _ => self.color_of(z),
            })
    }
}

// ---------------------------------------------------------------------------
// Demo devices, used when the service isn't running (or with --demo).
// ---------------------------------------------------------------------------

fn zone(
    section: &str,
    prefix: &str,
    effects: &[&str],
    effect: &str,
    rgb: Option<[u8; 3]>,
    bri: Option<i64>,
) -> Vec<SettingState> {
    let mut out = vec![];
    let mut s = Setting::new(
        &format!("{prefix}_effect"),
        "Effect",
        SettingKind::Choice(effects.iter().map(|e| e.to_string()).collect()),
    );
    s.section = section.into();
    s.lighting = Some(LightingRole::Effect);
    out.push(SettingState {
        setting: s,
        value: Some(Value::Text(effect.into())),
        error: None,
    });
    if let Some(c) = rgb {
        let mut s = Setting::new(&format!("{prefix}_color"), "Colour", SettingKind::Color);
        s.section = section.into();
        s.lighting = Some(LightingRole::Color);
        out.push(SettingState {
            setting: s,
            value: Some(Value::Color(c)),
            error: None,
        });
    }
    if let Some(b) = bri {
        let mut s = Setting::new(
            &format!("{prefix}_brightness"),
            "Brightness",
            SettingKind::Range {
                min: 0,
                max: 100,
                step: 1,
            },
        );
        s.section = section.into();
        s.lighting = Some(LightingRole::Brightness);
        out.push(SettingState {
            setting: s,
            value: Some(Value::Int(b)),
            error: None,
        });
    }
    out
}

fn summary(
    id: &str,
    name: &str,
    maker: &str,
    kind: DeviceKind,
    battery: Option<(u8, bool)>,
) -> DeviceSummary {
    DeviceSummary {
        id: id.into(),
        name: name.into(),
        manufacturer: Some(maker.into()),
        kind,
        module: "demo".into(),
        battery: battery.map(|(percent, charging)| openperiph_ipc::Battery { percent, charging }),
        offline: false,
        usb_id: None,
        quick: vec![],
        profiles: None,
        definition: None,
        busy: false,
        lighting: vec![],
    }
}

pub fn demo() -> Vec<Device> {
    let razer = ["Off", "Static", "Breathing", "Spectrum"];
    let mut basilisk = zone(
        "Logo lighting",
        "logo",
        &razer,
        "Breathing",
        Some([0xBF, 0x5A, 0xF2]),
        Some(85),
    );
    basilisk.extend(zone(
        "Scroll wheel lighting",
        "wheel",
        &razer,
        "Static",
        Some([0x0A, 0x84, 0xFF]),
        Some(100),
    ));
    basilisk.extend(zone(
        "Underglow lighting",
        "under",
        &razer,
        "Spectrum",
        Some([0x64, 0xD2, 0xFF]),
        Some(60),
    ));
    let via = ["All Off", "Solid Color", "Breathing", "Cycle All"];
    let qk = zone(
        "Backlight",
        "rgb",
        &via,
        "Solid Color",
        Some([0xFF, 0x9F, 0x0A]),
        Some(70),
    );
    let g502 = zone(
        "Lighting",
        "g502",
        &["Off", "Static", "Breathing", "Color cycle"],
        "Static",
        Some([0x30, 0xD1, 0x58]),
        None,
    );
    vec![
        Device::new(
            summary(
                "demo:basilisk",
                "Basilisk V3 Pro",
                "Razer",
                DeviceKind::Mouse,
                Some((71, true)),
            ),
            basilisk,
        ),
        Device::new(
            summary(
                "demo:qk75",
                "QwertyKey75",
                "RDR",
                DeviceKind::Keyboard,
                None,
            ),
            qk,
        ),
        Device::new(
            summary(
                "demo:g502",
                "G502 HERO",
                "Logitech",
                DeviceKind::Mouse,
                None,
            ),
            g502,
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn demo_basilisk_starts_advanced_because_zones_differ() {
        let d = &demo()[0];
        assert_eq!(d.zones().len(), 3);
        assert!(d.mixed());
        assert!(d.advanced);
    }

    #[test]
    fn basic_writes_every_zone_with_its_own_option_names() {
        let mut d = demo().remove(0);
        let w = d.set_effect(None, Effect::Static);
        assert_eq!(w.len(), 3);
        let w = d.set_color(None, [1, 2, 3]);
        assert_eq!(w.len(), 3);
        let w = d.set_brightness(None, 40.0);
        assert_eq!(w.len(), 3);
        assert!(!d.mixed());

        let mut qk = demo().remove(1);
        let w = qk.set_effect(None, Effect::Static);
        assert_eq!(
            w,
            vec![Write {
                setting: "rgb_effect".into(),
                value: Value::Text("Solid Color".into())
            }]
        );
        assert_eq!(qk.common_effects(), EFFECTS.to_vec());
    }

    #[test]
    fn advanced_writes_one_zone() {
        let mut d = demo().remove(0);
        let w = d.set_brightness(Some("Logo lighting"), 10.0);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].setting, "logo_brightness");
    }
}
