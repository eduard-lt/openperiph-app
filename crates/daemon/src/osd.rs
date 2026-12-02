//! What the on-screen overlay shows (DESIGN.md › On-screen overlay), worked
//! out from an [`Alert`] without any drawing, so it can be tested anywhere.
//! The Windows window that draws it lives in `platform::windows::overlay`.

#![cfg_attr(not(windows), allow(dead_code))]

use std::time::Duration;

use openperiph_core::{Battery, DeviceKind, SettingKind, Value};

use crate::service::Alert;

/// Hides this long after the last change (rapid DPI presses restart it).
pub const CHANGE_HOLD: Duration = Duration::from_millis(1600);
/// Low battery stays a little longer.
pub const BATTERY_HOLD: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq)]
pub enum Gauge {
    /// A fill bar with bound labels (Range).
    Bar {
        fraction: f32,
        min: String,
        max: String,
    },
    /// One segment per option, the chosen one filled (Choice).
    Stops {
        count: usize,
        on: usize,
    },
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OsdView {
    /// Which device: clicking the overlay opens it in the window.
    pub device: String,
    pub kind: DeviceKind,
    pub battery: Option<Battery>,
    /// Small caption above the device name ("DPI", "Battery low").
    pub what: String,
    pub name: String,
    /// The big value and its unit.
    pub value: String,
    pub unit: String,
    /// "was 1,600", right-aligned.
    pub was: String,
    pub gauge: Gauge,
    /// One sentence under the value (low battery).
    pub note: String,
    /// The red variant (low battery).
    pub critical: bool,
    pub hold: Duration,
    /// What screen readers announce ("Basilisk V3 Pro DPI 2,200").
    pub spoken: String,
}

/// 30000 → "30,000".
pub fn thousands(v: i64) -> String {
    let s = v.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if v < 0 {
        out.insert(0, '-');
    }
    out
}

fn show(v: &Value) -> String {
    match v {
        Value::Int(i) => thousands(*i),
        Value::Bool(b) => if *b { "On" } else { "Off" }.into(),
        other => other.to_string(),
    }
}

pub fn view(alert: &Alert) -> OsdView {
    match alert {
        Alert::LowBattery {
            device,
            name,
            kind,
            percent,
        } => OsdView {
            device: device.clone(),
            kind: *kind,
            battery: Some(Battery {
                percent: *percent,
                charging: false,
            }),
            what: "Battery low".into(),
            name: name.clone(),
            value: percent.to_string(),
            unit: "%".into(),
            was: String::new(),
            gauge: Gauge::None,
            note: "Charge it soon. OpenPeriph tells you once per discharge.".into(),
            critical: true,
            hold: BATTERY_HOLD,
            spoken: format!("{name} battery low, {percent} %"),
        },
        Alert::Changed {
            device,
            name,
            kind,
            battery,
            setting,
            value,
            previous,
        } => {
            let unit = setting.unit.clone().unwrap_or_default();
            let gauge = match (&setting.kind, value) {
                (SettingKind::Range { min, max, .. }, Value::Int(v)) => Gauge::Bar {
                    fraction: if max > min {
                        ((*v - min) as f32 / (*max - min) as f32).clamp(0.0, 1.0)
                    } else {
                        0.0
                    },
                    min: thousands(*min),
                    max: thousands(*max),
                },
                (SettingKind::Choice(opts), Value::Text(t)) => Gauge::Stops {
                    count: opts.len(),
                    on: opts.iter().position(|o| o == t).unwrap_or(0),
                },
                _ => Gauge::None,
            };
            let value_text = show(value);
            OsdView {
                device: device.clone(),
                kind: *kind,
                battery: *battery,
                what: setting.label.clone(),
                name: name.clone(),
                was: previous
                    .as_ref()
                    .filter(|p| matches!(setting.kind, SettingKind::Range { .. }) && *p != value)
                    .map(|p| format!("was {}", show(p)))
                    .unwrap_or_default(),
                spoken: format!(
                    "{name} {} {value_text}{}",
                    setting.label,
                    if unit.is_empty() {
                        String::new()
                    } else {
                        format!(" {unit}")
                    }
                ),
                value: value_text,
                unit,
                gauge,
                note: String::new(),
                critical: false,
                hold: CHANGE_HOLD,
            }
        }
    }
}

/// The mockups' sample overlays (design/mockups/osd.html).
pub fn demo(kind: &str) -> Alert {
    use openperiph_ipc::Setting;
    let mouse = |setting: Setting, value, previous| Alert::Changed {
        device: "razer:1532:00ab".into(),
        name: "Basilisk V3 Pro".into(),
        kind: DeviceKind::Mouse,
        battery: Some(Battery {
            percent: 71,
            charging: true,
        }),
        setting,
        value,
        previous,
    };
    match kind {
        "battery" => Alert::LowBattery {
            device: "steelseries:1038:22a1".into(),
            name: "Arctis Nova 7".into(),
            kind: DeviceKind::Headset,
            percent: 14,
        },
        "choice" => mouse(
            Setting::new(
                "polling_rate",
                "Polling rate",
                SettingKind::Choice(vec!["125 Hz".into(), "500 Hz".into(), "1000 Hz".into()]),
            ),
            Value::Text("1000 Hz".into()),
            None,
        ),
        _ => mouse(
            Setting {
                unit: Some("DPI".into()),
                ..Setting::new(
                    "dpi",
                    "DPI",
                    SettingKind::Range {
                        min: 100,
                        max: 30000,
                        step: 50,
                    },
                )
            },
            Value::Int(2200),
            Some(Value::Int(1600)),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openperiph_ipc::Setting;

    fn dpi() -> Setting {
        Setting {
            unit: Some("DPI".into()),
            ..Setting::new(
                "dpi",
                "DPI",
                SettingKind::Range {
                    min: 100,
                    max: 30000,
                    step: 50,
                },
            )
        }
    }

    #[test]
    fn dpi_button() {
        let v = view(&Alert::Changed {
            device: "razer:1".into(),
            name: "Basilisk V3 Pro".into(),
            kind: DeviceKind::Mouse,
            battery: None,
            setting: dpi(),
            value: Value::Int(2200),
            previous: Some(Value::Int(1600)),
        });
        assert_eq!(
            (v.what.as_str(), v.value.as_str(), v.unit.as_str()),
            ("DPI", "2,200", "DPI")
        );
        assert_eq!(v.was, "was 1,600");
        let Gauge::Bar { fraction, min, max } = v.gauge else {
            panic!()
        };
        assert!((fraction - 2100.0 / 29900.0).abs() < 1e-4);
        assert_eq!((min.as_str(), max.as_str()), ("100", "30,000"));
        assert_eq!(v.spoken, "Basilisk V3 Pro DPI 2,200 DPI");
        assert_eq!(v.hold, CHANGE_HOLD);
        assert!(!v.critical);
    }

    #[test]
    fn choice_and_toggle() {
        let polling = Setting::new(
            "polling_rate",
            "Polling rate",
            SettingKind::Choice(vec!["125 Hz".into(), "500 Hz".into(), "1000 Hz".into()]),
        );
        let v = view(&Alert::Changed {
            device: "d".into(),
            name: "M".into(),
            kind: DeviceKind::Mouse,
            battery: None,
            setting: polling,
            value: Value::Text("1000 Hz".into()),
            previous: Some(Value::Text("500 Hz".into())),
        });
        assert_eq!(v.gauge, Gauge::Stops { count: 3, on: 2 });
        assert_eq!(v.was, "", "only ranges say what it was");

        let t = view(&Alert::Changed {
            device: "d".into(),
            name: "H".into(),
            kind: DeviceKind::Headset,
            battery: None,
            setting: Setting::new("eq", "Equaliser", SettingKind::Toggle),
            value: Value::Bool(true),
            previous: None,
        });
        assert_eq!((t.value.as_str(), &t.gauge), ("On", &Gauge::None));
    }

    #[test]
    fn low_battery_is_critical_and_stays_longer() {
        let v = view(&Alert::LowBattery {
            device: "d".into(),
            name: "Arctis Nova 7".into(),
            kind: DeviceKind::Headset,
            percent: 14,
        });
        assert!(v.critical);
        assert_eq!((v.value.as_str(), v.unit.as_str()), ("14", "%"));
        assert_eq!(v.hold, BATTERY_HOLD);
        assert_eq!(v.spoken, "Arctis Nova 7 battery low, 14 %");
    }

    #[test]
    fn separators() {
        assert_eq!(thousands(100), "100");
        assert_eq!(thousands(30000), "30,000");
    }
}
