//! SteelSeries headsets: Arctis Nova 7 family.
//!
//! The headset's 2.4 GHz dongle has a vendor interface (usage page 0xFFC0)
//! that takes 64-byte output reports `[0x00 report id, command, args...]`.
//! Protocol facts come from HeadsetControl (GPL-3.0), used as documentation
//! only; this code is our own.
//!
//! Only the status command (battery, charging) answers. Sidetone, mic volume
//! and the auto-off timer can be set but not read back, so `get` returns the
//! value last set in this session.

use std::collections::HashMap;

use anyhow::{bail, Result};
use openperiph_core::{
    Battery, Device, DeviceInfo, DeviceKind, HidFilter, HidHost, HidTransport, Manifest, Module,
    SettingDescriptor, SettingKind, Value,
};

const VENDOR: u16 = 0x1038;
const USAGE_PAGE: u16 = 0xFFC0;
const REPORT_LEN: usize = 64;
const TIMEOUT_MS: i32 = 500;

/// How byte 2 of the status reply encodes the battery.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Scale {
    /// 0..=4 bars (original firmware, per HeadsetControl).
    Bars,
    /// 0..=100 percent (seen on the dev machine's 22a1 dongle).
    Percent,
}

/// Product ids of the Nova 7 family that share this protocol.
const NOVA_7: &[(u16, Scale)] = &[
    (0x2202, Scale::Bars),    // Arctis Nova 7
    (0x22A1, Scale::Percent), // Arctis Nova 7 (dev machine)
];

const CMD_SAVE: u8 = 0x09;
const CMD_MIC_VOLUME: u8 = 0x37;
const CMD_SIDETONE: u8 = 0x39;
const CMD_AUTO_OFF: u8 = 0xA3;
const CMD_STATUS: u8 = 0xB0;

/// Status byte 3: 0x00 headset off (other bytes are then stale),
/// 0x01 charging, 0x03 on battery.
const STATUS_OFFLINE: u8 = 0x00;
const STATUS_CHARGING: u8 = 0x01;
const BARS_MAX: u16 = 4;

const SIDETONE: &[&str] = &["Off", "Low", "Medium", "High"];
const AUTO_OFF: &[&str] = &[
    "Never", "1 min", "5 min", "10 min", "15 min", "30 min", "60 min",
];
const MIC_VOLUME_MAX: i64 = 7;

pub struct SteelSeriesModule {
    manifest: Manifest,
}

impl Default for SteelSeriesModule {
    fn default() -> Self {
        Self {
            manifest: Manifest {
                id: "steelseries",
                name: "SteelSeries",
                description: "Arctis Nova 7 headsets: battery, sidetone, mic volume, auto-off",
                hid: vec![HidFilter {
                    vendor_id: Some(VENDOR),
                    usage_page: Some(USAGE_PAGE),
                    ..Default::default()
                }],
                ddc: false,
            },
        }
    }
}

impl Module for SteelSeriesModule {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn discover(&self, host: &HidHost) -> Result<Vec<Box<dyn Device>>> {
        let mut out: Vec<Box<dyn Device>> = Vec::new();
        for c in host.candidates_for(&self.manifest) {
            let Some(&(_, scale)) = NOVA_7.iter().find(|m| m.0 == c.product_id) else {
                continue;
            };
            let Ok(hid) = host.open_for(&self.manifest, c) else {
                continue;
            };
            out.push(Box::new(Headset {
                info: DeviceInfo {
                    id: format!(
                        "steelseries:{:04x}:{:04x}:{}",
                        c.vendor_id,
                        c.product_id,
                        c.serial.as_deref().unwrap_or("0")
                    ),
                    name: c.product.clone().unwrap_or_else(|| "Arctis Nova 7".into()),
                    manufacturer: c.manufacturer.clone(),
                    kind: DeviceKind::Headset,
                    module: "steelseries",
                },
                hid,
                scale,
                last_set: HashMap::new(),
            }));
        }
        Ok(out)
    }
}

struct Headset {
    info: DeviceInfo,
    scale: Scale,
    hid: Box<dyn HidTransport>,
    last_set: HashMap<&'static str, Value>,
}

impl Headset {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        let mut buf = [0u8; REPORT_LEN];
        buf[1..=data.len()].copy_from_slice(data);
        self.hid.write(&buf)?;
        Ok(())
    }

    fn status(&mut self) -> Result<[u8; 8]> {
        self.send(&[CMD_STATUS])?;
        let mut r = [0u8; 8];
        // The dongle may still have an unrelated report queued; skip it.
        for _ in 0..4 {
            let n = self.hid.read_timeout(&mut r, TIMEOUT_MS)?;
            if n == 0 {
                bail!("headset dongle did not answer");
            }
            if r[0] == CMD_STATUS {
                return Ok(r);
            }
        }
        bail!("no status reply from the headset dongle")
    }

    /// Send a setting and make the headset keep it.
    fn apply(&mut self, cmd: u8, arg: u8) -> Result<()> {
        self.send(&[cmd, arg])?;
        self.send(&[CMD_SAVE])
    }
}

fn choice_index(options: &[&str], v: &Value) -> Result<u8> {
    match v {
        Value::Text(t) => match options.iter().position(|o| o.eq_ignore_ascii_case(t)) {
            Some(i) => Ok(i as u8),
            None => bail!("expected one of: {}", options.join(", ")),
        },
        _ => bail!("expected one of: {}", options.join(", ")),
    }
}

fn choice(options: &[&str]) -> SettingKind {
    SettingKind::Choice(options.iter().map(|s| s.to_string()).collect())
}

impl Device for Headset {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn battery(&mut self) -> Result<Option<Battery>> {
        let r = self.status()?;
        if r[3] == STATUS_OFFLINE {
            bail!("headset is off");
        }
        let percent = match self.scale {
            Scale::Bars => (r[2] as u16).min(BARS_MAX) * 100 / BARS_MAX,
            Scale::Percent => (r[2] as u16).min(100),
        } as u8;
        Ok(Some(Battery {
            percent,
            charging: r[3] == STATUS_CHARGING,
        }))
    }

    fn settings(&self) -> Vec<SettingDescriptor> {
        vec![
            SettingDescriptor {
                id: "sidetone",
                label: "Sidetone",
                kind: choice(SIDETONE),
            },
            SettingDescriptor {
                id: "mic_volume",
                label: "Microphone volume",
                kind: SettingKind::Range {
                    min: 0,
                    max: MIC_VOLUME_MAX,
                    step: 1,
                },
            },
            SettingDescriptor {
                id: "auto_off",
                label: "Turn off when idle",
                kind: choice(AUTO_OFF),
            },
        ]
    }

    fn get(&mut self, id: &str) -> Result<Value> {
        if !self.settings().iter().any(|s| s.id == id) {
            bail!("unknown setting '{id}'");
        }
        match self.last_set.get(id) {
            Some(v) => Ok(v.clone()),
            None => bail!("the headset does not report this; set it once"),
        }
    }

    fn set(&mut self, id: &str, value: Value) -> Result<()> {
        let key = match id {
            "sidetone" => {
                let i = choice_index(SIDETONE, &value)?;
                self.apply(CMD_SIDETONE, i)?;
                "sidetone"
            }
            "auto_off" => {
                let i = choice_index(AUTO_OFF, &value)?;
                self.apply(CMD_AUTO_OFF, i)?;
                "auto_off"
            }
            "mic_volume" => {
                let Value::Int(v) = value else {
                    bail!("expected a number")
                };
                self.apply(CMD_MIC_VOLUME, v.clamp(0, MIC_VOLUME_MAX) as u8)?;
                "mic_volume"
            }
            _ => bail!("unknown setting '{id}'"),
        };
        self.last_set.insert(key, value);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openperiph_core::testing::{candidate, ScriptedBackend, ScriptedHid};

    fn headset_with_pid(pid: u16, fixture: &str) -> Box<dyn Device> {
        let host = ScriptedBackend::new()
            .with_device("h", ScriptedHid::from_fixture(fixture).unwrap())
            .into_host(vec![
                candidate("h", VENDOR, pid, USAGE_PAGE, 0x01),
                // Same product's audio-control interface: not ours.
                candidate("cc", VENDOR, pid, 0x000C, 0x01),
            ]);
        let mut devs = SteelSeriesModule::default().discover(&host).unwrap();
        assert_eq!(devs.len(), 1);
        devs.remove(0)
    }

    fn headset(fixture: &str) -> Box<dyn Device> {
        headset_with_pid(0x22A1, fixture)
    }

    fn bat(percent: u8, charging: bool) -> Option<Battery> {
        Some(Battery { percent, charging })
    }

    #[test]
    fn real_captures() {
        // Recorded with `openperiph capture 1038:22a1` on the dev machine,
        // with the headset on (53 %), charging (52 %) and switched off.
        let mut on = headset(include_str!("../fixtures/nova7-on.txt"));
        assert_eq!(on.info().kind, DeviceKind::Headset);
        assert_eq!(on.battery().unwrap(), bat(53, false));

        let mut charging = headset(include_str!("../fixtures/nova7-charging.txt"));
        assert_eq!(charging.battery().unwrap(), bat(52, true));

        let mut off = headset(include_str!("../fixtures/nova7-off.txt"));
        let err = off.battery().unwrap_err().to_string();
        assert!(err.contains("off"), "{err}");
    }

    #[test]
    fn percent_scale_and_charging() {
        let mut h = headset(
            "W 00 b0 -> b0 03 64 03
W 00 b0 -> b0 03 32 01
",
        );
        assert_eq!(h.battery().unwrap(), bat(100, false));
        assert_eq!(h.battery().unwrap(), bat(50, true));
    }

    #[test]
    fn bars_scale_on_the_original_model() {
        let mut h = headset_with_pid(
            0x2202,
            "W 00 b0 -> b0 03 04 03
W 00 b0 -> b0 03 02 01
",
        );
        assert_eq!(h.battery().unwrap(), bat(100, false));
        assert_eq!(h.battery().unwrap(), bat(50, true));
    }

    #[test]
    fn stale_reports_are_skipped() {
        // A pushed report sits in the queue before the status reply.
        let mut h = headset(
            "P 07 01
W 00 b0 -> b0 03 4b 03
",
        );
        assert_eq!(h.battery().unwrap(), bat(75, false));
    }

    #[test]
    fn settings_are_sent_and_saved() {
        let mut h = headset(
            "W 00 39 02\nW 00 09\n\
             W 00 37 07\nW 00 09\n\
             W 00 a3 03\nW 00 09\n",
        );
        assert!(h.get("sidetone").is_err(), "unknown until set");
        h.set("sidetone", Value::Text("Medium".into())).unwrap();
        h.set("mic_volume", Value::Int(9)).unwrap(); // clamped to 7
        h.set("auto_off", Value::Text("10 min".into())).unwrap();
        assert_eq!(h.get("sidetone").unwrap(), Value::Text("Medium".into()));
        assert!(h.set("sidetone", Value::Text("Loud".into())).is_err());
        assert!(h.set("eq", Value::Int(1)).is_err());
        assert!(h.get("eq").is_err());
    }
}
