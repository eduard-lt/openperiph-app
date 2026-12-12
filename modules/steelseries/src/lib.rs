//! SteelSeries headsets: Arctis Nova 7 family.
//!
//! The headset's 2.4 GHz dongle has a vendor interface (usage page 0xFFC0)
//! that takes 64-byte output reports `[0x00 report id, command, args...]`.
//! Protocol facts come from HeadsetControl (GPL-3.0), used as documentation
//! only; this code is our own.
//!
//! Settings are single writes (`[0x00, command, value]`); only the Gen 2 also
//! takes a save command (0x09). Sending it to the 22a1 stopped sidetone from
//! working. The status command (0xB0) answers with battery and charging.
//! On the 22a1 the settings command (0x20) answers `20 <mic level 0–7>
//! <sidetone 0–3> ...` (checked on hardware 2026-12-02), so mic volume and
//! sidetone are read from the dongle there. Everything else (auto-off on
//! every model, all settings on models not checked yet) can be set but not
//! read back: `get` returns the value last set, which the service's profiles
//! set again whenever the headset appears.
//!
//! Mic volume has 8 hardware levels (0 = silent .. 7) and changes what the
//! computer records, not sidetone: sidetone is taken from the mic before the
//! volume stage, so it can't be used to check this setting. Checked on the
//! 22a1 with recordings and in Discord on 2026-12-02. We show it as 0..=100 %
//! and snap to the nearest level.
//!
//! The options SteelSeries GG shows for the headset (equalizer, mute light
//! brightness, Bluetooth on power-up, what a Bluetooth call does to game
//! audio) and the volume limiter are single writes too, also from
//! HeadsetControl, and none of them can be read back.
//!
//! Equalizer: `33` followed by 10 band bytes, each 0x14 (20) + gain in dB,
//! -10..=+10, and a 0 terminator. The presets are GG's Flat, Bass, Focus and
//! Smiley curves rounded to whole dB. The custom curve is kept apart from the
//! presets, so picking a preset and then Custom again brings it back, and a
//! band only goes to the headset while Custom is picked (a profile can then
//! apply the bands in any order without undoing the preset).

use std::collections::HashMap;

use anyhow::{bail, Result};
use openperiph_core::{
    Battery, Device, DeviceEvent, DeviceInfo, DeviceKind, HidFilter, HidHost, HidTransport,
    Manifest, Module, SettingDescriptor, SettingKind, Value,
};

const VENDOR: u16 = 0x1038;
const USAGE_PAGE: u16 = 0xFFC0;
const REPORT_LEN: usize = 64;
const TIMEOUT_MS: i32 = 500;
/// Most queued reports dropped before a query (the OS buffers about 32).
const MAX_BACKLOG: usize = 64;

/// How byte 2 of the status reply encodes the battery.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Scale {
    /// 0..=4 bars (older firmware).
    Bars,
    /// 0..=100 percent (newer firmware, e.g. the dev machine's 22a1).
    Percent,
}

struct Model {
    product_id: u16,
    scale: Scale,
    /// Only the Gen 2 takes the save command after a setting; on other
    /// models it is not part of the protocol.
    save: bool,
    /// Answers the settings command (0x20) with mic level and sidetone.
    readback: bool,
}

const fn model(product_id: u16, scale: Scale, save: bool) -> Model {
    Model {
        product_id,
        scale,
        save,
        readback: false,
    }
}

const fn with_readback(m: Model) -> Model {
    Model {
        readback: true,
        ..m
    }
}

/// The Nova 7 family (product ids and battery scales as listed by
/// HeadsetControl). The Nova 7P (0x220A) is left out: sidetone does not work
/// on it. Only 0x22A1 has been checked on hardware here.
const NOVA_7: &[Model] = &[
    model(0x2202, Scale::Bars, false),                   // Nova 7
    with_readback(model(0x22A1, Scale::Percent, false)), // Nova 7 (newer firmware)
    model(0x227E, Scale::Percent, true),                 // Nova 7 Wireless Gen 2
    model(0x2206, Scale::Bars, false),                   // Nova 7x
    model(0x2258, Scale::Percent, false),                // Nova 7x v2
    model(0x229E, Scale::Percent, false),                // Nova 7x v2
    model(0x22AD, Scale::Percent, false),                // Nova 7x v2
    model(0x223A, Scale::Bars, false),                   // Nova 7 Diablo IV
    model(0x22A9, Scale::Percent, false),                // Nova 7 Diablo IV (newer firmware)
    model(0x227A, Scale::Bars, false),                   // Nova 7 WoW Edition
    model(0x22A4, Scale::Bars, false),                   // Nova 7X
    model(0x22A5, Scale::Percent, false),                // Nova 7X (newer firmware)
];

const CMD_SAVE: u8 = 0x09;
const CMD_SETTINGS: u8 = 0x20;
const CMD_MIC_VOLUME: u8 = 0x37;
const CMD_SIDETONE: u8 = 0x39;
const CMD_EQUALIZER: u8 = 0x33;
const CMD_VOLUME_LIMITER: u8 = 0x3A;
const CMD_AUTO_OFF: u8 = 0xA3;
const CMD_MUTE_LIGHT: u8 = 0xAE;
const CMD_STATUS: u8 = 0xB0;
const CMD_BT_ON_POWER: u8 = 0xB2;
const CMD_BT_CALL: u8 = 0xB3;

/// Status byte 3: 0x00 headset off (other bytes are then stale),
/// 0x01 or 0x02 charging, 0x03 on battery.
const STATUS_OFFLINE: u8 = 0x00;
const BARS_MAX: u16 = 4;

const SIDETONE: &[&str] = &["Off", "Low", "Medium", "High"];
/// Auto-off choices and the minutes sent for each (0 = never).
const AUTO_OFF: &[(&str, u8)] = &[
    ("Never", 0),
    ("1 min", 1),
    ("5 min", 5),
    ("10 min", 10),
    ("15 min", 15),
    ("30 min", 30),
    ("60 min", 60),
];
/// Mute light brightness, sent as its index (0 = off .. 3).
const MUTE_LIGHT: &[&str] = &["Off", "Low", "Medium", "High"];
/// What a Bluetooth call does to game audio, sent as its index.
const BT_CALL: &[&str] = &["Nothing", "Lower by 12 dB", "Mute"];

/// The equalizer bands: setting id, label (centre frequency).
const EQ_BANDS: [(&str, &str); 10] = [
    ("eq_32", "32 Hz"),
    ("eq_64", "64 Hz"),
    ("eq_125", "125 Hz"),
    ("eq_250", "250 Hz"),
    ("eq_500", "500 Hz"),
    ("eq_1k", "1 kHz"),
    ("eq_2k", "2 kHz"),
    ("eq_4k", "4 kHz"),
    ("eq_8k", "8 kHz"),
    ("eq_16k", "16 kHz"),
];
const EQ_MAX_DB: i64 = 10;
/// Band byte for 0 dB.
const EQ_BASELINE: i64 = 0x14;
const EQ_CUSTOM: &str = "Custom";
/// GG's presets, rounded to whole dB (the headset takes whole steps).
const EQ_PRESETS: &[(&str, [i8; 10])] = &[
    ("Flat", [0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
    ("Bass", [4, 6, 4, 1, -2, -2, -1, -1, -1, -1]),
    ("Focus", [-5, -4, -1, -4, -3, 4, 6, -4, 0, 0]),
    ("Smiley", [3, 4, 2, -2, -4, -4, -3, 2, 3, 4]),
];

fn eq_preset_names() -> Vec<String> {
    EQ_PRESETS
        .iter()
        .map(|p| p.0)
        .chain([EQ_CUSTOM])
        .map(String::from)
        .collect()
}

/// The 64-byte-report payload for an equalizer curve.
fn eq_frame(bands: &[i8; 10]) -> [u8; 12] {
    let mut f = [0u8; 12];
    f[0] = CMD_EQUALIZER;
    for (i, g) in bands.iter().enumerate() {
        f[i + 1] = (EQ_BASELINE + (*g as i64).clamp(-EQ_MAX_DB, EQ_MAX_DB)) as u8;
    }
    // f[11] stays 0: the terminator.
    f
}

/// Highest hardware mic level; the setting is shown as a percentage.
const MIC_LEVEL_MAX: i64 = 7;

/// Nearest hardware mic level for a percentage (clamped to 0..=100).
fn mic_level(percent: i64) -> u8 {
    ((percent.clamp(0, 100) * MIC_LEVEL_MAX + 50) / 100) as u8
}

/// The percentage a hardware mic level stands for (0, 14, 29, ... 100).
fn mic_percent(level: u8) -> i64 {
    (level as i64 * 100 + MIC_LEVEL_MAX / 2) / MIC_LEVEL_MAX
}

pub struct SteelSeriesModule {
    manifest: Manifest,
}

impl Default for SteelSeriesModule {
    fn default() -> Self {
        Self {
            manifest: Manifest {
                id: "steelseries",
                name: "SteelSeries",
                description: "Arctis Nova 7 headsets: battery, sidetone, mic volume, equalizer, mute light, Bluetooth, auto-off",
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
            let Some(model) = NOVA_7.iter().find(|m| m.product_id == c.product_id) else {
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
                    usb_id: Some((c.vendor_id, c.product_id)),
                },
                hid,
                model,
                last_set: HashMap::new(),
                custom_eq: [0; 10],
            }));
        }
        Ok(out)
    }
}

struct Headset {
    info: DeviceInfo,
    model: &'static Model,
    hid: Box<dyn HidTransport>,
    last_set: HashMap<&'static str, Value>,
    /// The Custom equalizer curve, in dB.
    custom_eq: [i8; 10],
}

impl Headset {
    fn send(&mut self, data: &[u8]) -> Result<()> {
        let mut buf = [0u8; REPORT_LEN];
        buf[1..=data.len()].copy_from_slice(data);
        self.hid.write(&buf)?;
        Ok(())
    }

    /// Send a command and wait for the reply that starts with it.
    fn query(&mut self, cmd: u8) -> Result<[u8; 8]> {
        let mut r = [0u8; 8];
        // The dongle pushes reports on its own (a burst when the headset
        // turns on) and nothing else reads them: drop the backlog first, or
        // the reply sits behind it and the query times out.
        for _ in 0..MAX_BACKLOG {
            if self.hid.read_timeout(&mut r, 0)? == 0 {
                break;
            }
        }
        self.send(&[cmd])?;
        // A report may still arrive between the write and the reply; skip it.
        for _ in 0..8 {
            let n = self.hid.read_timeout(&mut r, TIMEOUT_MS)?;
            if n == 0 {
                bail!("headset dongle did not answer");
            }
            if r[0] == cmd {
                return Ok(r);
            }
        }
        bail!("no reply to {cmd:#04x} from the headset dongle")
    }

    fn status(&mut self) -> Result<[u8; 8]> {
        self.query(CMD_STATUS)
    }

    /// Battery state, or `None` while the headset is off.
    fn power(&mut self) -> Result<Option<Battery>> {
        let r = self.status()?;
        if r[3] == STATUS_OFFLINE {
            return Ok(None);
        }
        let percent = match self.model.scale {
            Scale::Bars => (r[2] as u16).min(BARS_MAX) * 100 / BARS_MAX,
            Scale::Percent => (r[2] as u16).min(100),
        } as u8;
        Ok(Some(Battery {
            percent,
            charging: matches!(r[3], 0x01 | 0x02),
        }))
    }

    /// Mic level (0–7) and sidetone (0–3) as the dongle has them.
    fn read_settings(&mut self) -> Result<(u8, u8)> {
        let r = self.query(CMD_SETTINGS)?;
        let (mic, sidetone) = (r[1], r[2]);
        if mic as i64 > MIC_LEVEL_MAX || sidetone as usize >= SIDETONE.len() {
            bail!("unexpected settings reply {:02x?}", &r[..3]);
        }
        Ok((mic, sidetone))
    }

    /// Send a setting (and the save command, on models that use it).
    fn apply(&mut self, cmd: u8, arg: u8) -> Result<()> {
        self.apply_raw(&[cmd, arg])
    }

    fn apply_raw(&mut self, data: &[u8]) -> Result<()> {
        self.send(data)?;
        if self.model.save {
            self.send(&[CMD_SAVE])?;
        }
        Ok(())
    }

    fn eq_is_custom(&self) -> bool {
        matches!(self.last_set.get("eq_preset"), Some(Value::Text(t)) if t == EQ_CUSTOM)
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
        match self.power()? {
            Some(b) => Ok(Some(b)),
            None => bail!("headset is off"),
        }
    }

    // The dongle pushes reports when the headset turns on or off (and
    // others we don't decode): any of them is a cue to ask for the status.
    fn has_events(&self) -> bool {
        true
    }

    fn wait_event(&mut self, timeout_ms: i32) -> Result<Option<DeviceEvent>> {
        let mut r = [0u8; 8];
        if self.hid.read_timeout(&mut r, timeout_ms)? == 0 {
            return Ok(None);
        }
        Ok(Some(match self.power()? {
            Some(b) => DeviceEvent::Battery(b),
            None => DeviceEvent::Offline,
        }))
    }

    fn settings(&self) -> Vec<SettingDescriptor> {
        // Without the settings command none of these can be read: `get`
        // returns what was last set. Auto-off is never reported.
        let readable = |d: SettingDescriptor| {
            if self.model.readback {
                d
            } else {
                d.write_only()
            }
        };
        let mut out = vec![
            readable(
                SettingDescriptor::new("sidetone", "Sidetone", choice(SIDETONE))
                    .section("Audio")
                    .describe("How much of your own voice you hear")
                    .icon("ear")
                    .quick(),
            ),
            readable(
                SettingDescriptor::new(
                    "mic_volume",
                    "Microphone volume",
                    SettingKind::Range {
                        min: 0,
                        max: 100,
                        step: 1,
                    },
                )
                .section("Audio")
                .unit("%")
                .describe("How loud you sound to others; 0 mutes the mic")
                .icon("mic"),
            ),
            SettingDescriptor::new("mute_light", "Mute light brightness", choice(MUTE_LIGHT))
                .section("Audio")
                .describe("The light on the mic while it's muted")
                .icon("lightbulb")
                .write_only(),
            SettingDescriptor::new("volume_limiter", "Volume limiter", SettingKind::Toggle)
                .section("Audio")
                .describe("Caps the headset's loudest volume")
                .icon("volume-1")
                .advanced()
                .write_only(),
            SettingDescriptor::new(
                "auto_off",
                "Turn off when idle",
                SettingKind::Choice(AUTO_OFF.iter().map(|a| a.0.to_string()).collect()),
            )
            .section("Power")
            .icon("power")
            .write_only(),
            SettingDescriptor::new(
                "bt_on_power",
                "Bluetooth on at power-up",
                SettingKind::Toggle,
            )
            .section("Bluetooth")
            .describe("Turns Bluetooth on when the headset turns on")
            .icon("bluetooth")
            .write_only(),
            SettingDescriptor::new("bt_call", "During a Bluetooth call", choice(BT_CALL))
                .section("Bluetooth")
                .describe("What happens to game audio while you take a phone call")
                .icon("phone")
                .write_only(),
        ];
        out.push(
            SettingDescriptor::new(
                "eq_preset",
                "Equalizer",
                SettingKind::Choice(eq_preset_names()),
            )
            .section("Equalizer")
            .describe("Sound profile in the headset; pick Custom to set each band")
            .icon("sliders-horizontal")
            .write_only(),
        );
        for (id, label) in EQ_BANDS {
            out.push(
                SettingDescriptor::new(
                    id,
                    label,
                    SettingKind::Range {
                        min: -EQ_MAX_DB,
                        max: EQ_MAX_DB,
                        step: 1,
                    },
                )
                .section("Equalizer")
                .unit("dB")
                .shown_when("eq_preset", &[EQ_CUSTOM])
                .write_only(),
            );
        }
        out
    }

    fn get(&mut self, id: &str) -> Result<Value> {
        if !self.settings().iter().any(|s| s.id == id) {
            bail!("unknown setting '{id}'");
        }
        if self.model.readback && matches!(id, "sidetone" | "mic_volume") {
            // With the headset off the dongle drops writes and keeps
            // answering with its own values: report what was set instead,
            // so it is saved and sent again when the headset turns on.
            if let Some(v) = self.last_set.get(id).cloned() {
                if self.status()?[3] == STATUS_OFFLINE {
                    return Ok(v);
                }
            }
            let (mic, sidetone) = self.read_settings()?;
            return Ok(match id {
                "sidetone" => Value::Text(SIDETONE[sidetone as usize].into()),
                _ => Value::Int(mic_percent(mic)),
            });
        }
        if let Some(i) = EQ_BANDS.iter().position(|b| b.0 == id) {
            return Ok(Value::Int(self.custom_eq[i] as i64));
        }
        match self.last_set.get(id) {
            Some(v) => Ok(v.clone()),
            None => bail!("the headset does not report this; set it once"),
        }
    }

    fn set(&mut self, id: &str, mut value: Value) -> Result<()> {
        let key = match id {
            "sidetone" => {
                let i = choice_index(SIDETONE, &value)?;
                self.apply(CMD_SIDETONE, i)?;
                "sidetone"
            }
            "auto_off" => {
                let names: Vec<&str> = AUTO_OFF.iter().map(|a| a.0).collect();
                let minutes = AUTO_OFF[choice_index(&names, &value)? as usize].1;
                self.apply(CMD_AUTO_OFF, minutes)?;
                "auto_off"
            }
            "mic_volume" => {
                let Value::Int(v) = value else {
                    bail!("expected a number")
                };
                let level = mic_level(v);
                self.apply(CMD_MIC_VOLUME, level)?;
                // Report the level actually set, not the slider position.
                value = Value::Int(mic_percent(level));
                "mic_volume"
            }
            "mute_light" => {
                let i = choice_index(MUTE_LIGHT, &value)?;
                self.apply(CMD_MUTE_LIGHT, i)?;
                "mute_light"
            }
            "bt_call" => {
                let i = choice_index(BT_CALL, &value)?;
                self.apply(CMD_BT_CALL, i)?;
                "bt_call"
            }
            "volume_limiter" | "bt_on_power" => {
                let Value::Bool(on) = value else {
                    bail!("expected on or off")
                };
                let cmd = if id == "bt_on_power" {
                    CMD_BT_ON_POWER
                } else {
                    CMD_VOLUME_LIMITER
                };
                self.apply(cmd, on as u8)?;
                if id == "bt_on_power" {
                    "bt_on_power"
                } else {
                    "volume_limiter"
                }
            }
            "eq_preset" => {
                let names = eq_preset_names();
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let i = choice_index(&names, &value)? as usize;
                let bands = match EQ_PRESETS.get(i) {
                    Some(p) => p.1,
                    None => self.custom_eq,
                };
                self.apply_raw(&eq_frame(&bands))?;
                value = Value::Text(names[i].into());
                "eq_preset"
            }
            _ => {
                let Some(i) = EQ_BANDS.iter().position(|b| b.0 == id) else {
                    bail!("unknown setting '{id}'")
                };
                let Value::Int(db) = value else {
                    bail!("expected a number")
                };
                self.custom_eq[i] = db.clamp(-EQ_MAX_DB, EQ_MAX_DB) as i8;
                if self.eq_is_custom() {
                    let bands = self.custom_eq;
                    self.apply_raw(&eq_frame(&bands))?;
                }
                return Ok(());
            }
        };
        self.last_set.insert(key, value);
        Ok(())
    }
}

#[cfg(target_arch = "wasm32")]
openperiph_module_sdk::export_module!(SteelSeriesModule);

#[cfg(test)]
mod tests {
    use super::*;
    use openperiph_core::testing::{candidate, ScriptedBackend, ScriptedHid};

    /// The module under test: native, or its WASM build with `--features wasm-tests`.
    fn module() -> Box<dyn Module> {
        #[cfg(feature = "wasm-tests")]
        return Box::new(openperiph_wasm_host::testing::module(
            env!("CARGO_MANIFEST_DIR"),
            env!("CARGO_PKG_NAME"),
        ));
        #[cfg(not(feature = "wasm-tests"))]
        Box::new(SteelSeriesModule::default())
    }

    fn headset_with_pid(pid: u16, fixture: &str) -> Box<dyn Device> {
        let host = ScriptedBackend::new()
            .with_device("h", ScriptedHid::from_fixture(fixture).unwrap())
            .into_host(vec![
                candidate("h", VENDOR, pid, USAGE_PAGE, 0x01),
                // Same product's audio-control interface: not ours.
                candidate("cc", VENDOR, pid, 0x000C, 0x01),
            ]);
        let mut devs = module().discover(&host).unwrap();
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
    fn gen2_saves_after_each_setting() {
        let mut h = headset_with_pid(0x227E, "W 00 39 03\nW 00 09\n");
        h.set("sidetone", Value::Text("High".into())).unwrap();
    }

    #[test]
    fn settings_are_sent() {
        // No save command on 0x22A1: sending it stopped sidetone from taking
        // effect on the dev machine. Auto-off is sent in minutes.
        let mut h = headset("W 00 39 02\nW 00 37 07\nW 00 a3 0a\n");
        assert!(h.get("auto_off").is_err(), "unknown until set");
        h.set("sidetone", Value::Text("Medium".into())).unwrap();
        h.set("mic_volume", Value::Int(100)).unwrap(); // top level, 7
        h.set("auto_off", Value::Text("10 min".into())).unwrap();
        assert_eq!(h.get("auto_off").unwrap(), Value::Text("10 min".into()));
        assert!(h.set("sidetone", Value::Text("Loud".into())).is_err());
        assert!(h.set("eq", Value::Int(1)).is_err());
        assert!(h.get("eq").is_err());
    }

    #[test]
    fn the_22a1_reports_mic_and_sidetone() {
        // `20 <mic level> <sidetone>`: level 6 = 86 %, sidetone 2 = Medium.
        // A stale status report ahead of the reply is skipped.
        let mut h = headset(
            "W 00 20 -> 20 06 02 00
W 00 20 -> b0 03 35 03
P 20 00 03 00
W 00 20 -> 20 09 00 00
",
        );
        let readable: Vec<_> = h
            .settings()
            .iter()
            .filter(|s| !s.write_only)
            .map(|s| s.id)
            .collect();
        assert_eq!(readable, ["sidetone", "mic_volume"]);
        assert_eq!(h.get("mic_volume").unwrap(), Value::Int(86));
        assert_eq!(h.get("sidetone").unwrap(), Value::Text("High".into()));
        let err = h.get("sidetone").unwrap_err().to_string();
        assert!(err.contains("unexpected"), "{err}");
    }

    #[test]
    fn a_pushed_report_asks_whether_the_headset_turned_on_or_off() {
        let mut h = headset(
            "P 00 01
W 00 b0 -> b0 02 34 00
P 00 02
W 00 b0 -> b0 03 35 03
",
        );
        assert!(h.has_events());
        assert_eq!(h.wait_event(0).unwrap(), Some(DeviceEvent::Offline));
        assert_eq!(
            h.wait_event(0).unwrap(),
            Some(DeviceEvent::Battery(Battery {
                percent: 53,
                charging: false
            }))
        );
        assert_eq!(h.wait_event(0).unwrap(), None);
    }

    #[test]
    fn a_backlog_of_pushed_reports_is_dropped_before_a_query() {
        // Seen on hardware: after the headset turned on, every query timed
        // out behind the reports the dongle had pushed meanwhile.
        let backlog = "P b0 03 3f 03\n".repeat(12);
        let mut h = headset(&format!("{backlog}W 00 20 -> 20 03 00 00\n"));
        assert_eq!(h.get("sidetone").unwrap(), Value::Text("Off".into()));
    }

    #[test]
    fn the_22a1_keeps_values_set_while_the_headset_is_off() {
        // Seen on hardware: with the headset off the dongle accepts the
        // write but still answers 0x20 with its old values.
        let mut h = headset(
            "W 00 39 02
W 00 b0 -> b0 02 34 00
W 00 b0 -> b0 03 35 03
W 00 20 -> 20 06 02 00
",
        );
        h.set("sidetone", Value::Text("Medium".into())).unwrap();
        assert_eq!(h.get("sidetone").unwrap(), Value::Text("Medium".into()));
        // Once it is on, the dongle is asked again.
        assert_eq!(h.get("sidetone").unwrap(), Value::Text("Medium".into()));
    }

    #[test]
    fn other_models_stay_write_only() {
        let mut h = headset_with_pid(0x2202, "W 00 39 03\n");
        assert!(h.settings().iter().all(|s| s.write_only));
        assert!(h.get("sidetone").is_err(), "unknown until set");
        h.set("sidetone", Value::Text("High".into())).unwrap();
        assert_eq!(h.get("sidetone").unwrap(), Value::Text("High".into()));
    }

    #[test]
    fn mic_volume_percent_snaps_to_eight_levels() {
        // The headset has levels 0..=7 (0 = silent); byte 2 of `37` is the level.
        let mut h = headset(
            "W 00 37 00
W 00 37 00
W 00 37 01
W 00 37 04
W 00 37 06
W 00 37 07
W 00 37 07
",
        );
        for (percent, shown) in [
            (-5, 0),
            (7, 0),
            (8, 14),
            (50, 57),
            (80, 86),
            (93, 100),
            (250, 100),
        ] {
            h.set("mic_volume", Value::Int(percent)).unwrap();
            assert_eq!(mic_percent(mic_level(percent)), shown, "{percent}");
        }
        let percents: Vec<i64> = (0..=7).map(mic_percent).collect();
        assert_eq!(percents, [0, 14, 29, 43, 57, 71, 86, 100]);
        assert!((0..=7).all(|l| mic_level(mic_percent(l)) == l));
    }

    #[test]
    fn gg_options_are_sent() {
        // Mute light 0xAE, Bluetooth call 0xB3 (index), Bluetooth at
        // power-up 0xB2 and volume limiter 0x3A (0/1).
        let mut h = headset(
            "W 00 ae 02
W 00 b3 01
W 00 b2 01
W 00 3a 00
",
        );
        h.set("mute_light", Value::Text("Medium".into())).unwrap();
        h.set("bt_call", Value::Text("Lower by 12 dB".into()))
            .unwrap();
        h.set("bt_on_power", Value::Bool(true)).unwrap();
        h.set("volume_limiter", Value::Bool(false)).unwrap();
        assert_eq!(
            h.get("bt_call").unwrap(),
            Value::Text("Lower by 12 dB".into())
        );
        assert_eq!(h.get("bt_on_power").unwrap(), Value::Bool(true));
        assert!(h.set("mute_light", Value::Text("Blinding".into())).is_err());
        assert!(h.set("bt_on_power", Value::Int(1)).is_err());
    }

    #[test]
    fn equalizer_presets_and_custom_curve() {
        // `33` + 10 bands at 0x14 + dB + a 0 terminator.
        let mut h = headset(
            "W 00 33 18 1a 18 15 12 12 13 13 13 13 00
W 00 33 14 14 14 14 14 14 14 14 14 14 00
W 00 33 1e 14 14 14 14 14 14 14 14 0a 00
W 00 33 1e 14 14 14 14 14 14 14 14 0a 00
",
        );
        h.set("eq_preset", Value::Text("Bass".into())).unwrap();
        // Bands set while a preset is picked are kept, not sent.
        h.set("eq_32", Value::Int(10)).unwrap();
        h.set("eq_16k", Value::Int(-25)).unwrap(); // clamped to -10
        assert_eq!(h.get("eq_16k").unwrap(), Value::Int(-10));
        h.set("eq_preset", Value::Text("Flat".into())).unwrap();
        // Custom brings the kept curve back; then each band is sent.
        h.set("eq_preset", Value::Text("custom".into())).unwrap();
        assert_eq!(h.get("eq_preset").unwrap(), Value::Text("Custom".into()));
        h.set("eq_32", Value::Int(10)).unwrap();
        assert!(h.set("eq_preset", Value::Text("Loud".into())).is_err());
    }

    #[test]
    fn equalizer_bands_show_only_for_custom() {
        let h = headset("");
        let s = h.settings();
        let band = s.iter().find(|s| s.id == "eq_1k").unwrap();
        assert_eq!(band.shown_when.as_ref().unwrap().values, ["Custom"]);
        assert_eq!(s.iter().filter(|s| s.section == "Equalizer").count(), 11);
        // Every preset curve stays inside what the headset takes.
        assert!(EQ_PRESETS
            .iter()
            .all(|p| p.1.iter().all(|g| (*g as i64).abs() <= EQ_MAX_DB)));
    }
}
