//! Built-in module: QMK keyboards with VIA support, over raw HID
//! (usage page 0xFF60, usage 0x61, 32-byte reports). Works for any vendor.

use anyhow::{bail, Result};
use openperiph_core::{
    Device, DeviceInfo, DeviceKind, HidFilter, HidHost, HidTransport, Manifest, Module,
    SettingDescriptor, SettingKind, Value,
};

const REPORT_LEN: usize = 32;
const TIMEOUT_MS: i32 = 500;

// VIA protocol command ids.
const ID_GET_PROTOCOL_VERSION: u8 = 0x01;
const ID_CUSTOM_SET_VALUE: u8 = 0x07;
const ID_CUSTOM_GET_VALUE: u8 = 0x08;
const ID_CUSTOM_SAVE: u8 = 0x09;
const ID_DYNAMIC_KEYMAP_GET_LAYER_COUNT: u8 = 0x11;
const ID_UNHANDLED: u8 = 0xFF;

// Protocol 12+ (VIA v3): lighting goes through "custom value" channels.
const PROTOCOL_V3: u16 = 12;
const CHANNEL_QMK_BACKLIGHT: u8 = 1;
const CHANNEL_QMK_RGBLIGHT: u8 = 2;
const CHANNEL_QMK_RGB_MATRIX: u8 = 3;
const CHANNEL_QMK_LED_MATRIX: u8 = 5;
const VALUE_BRIGHTNESS: u8 = 1;

/// How this keyboard's lighting brightness is addressed, if it has any.
///
/// Protocol < 12 (VIA v2) has no reliable way to detect lighting: firmware
/// often echoes unknown lighting ids instead of answering 0xFF, and many
/// boards (e.g. the QwertyKey75) use custom menus from their VIA definition
/// file. v2 lighting therefore waits for definition-file support (PLAN.md
/// Phase 8) instead of guessing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Lighting {
    None,
    /// v3: `[cmd, channel, VALUE_BRIGHTNESS, value]`
    Channel(u8),
}

pub struct ViaModule {
    manifest: Manifest,
}

impl Default for ViaModule {
    fn default() -> Self {
        Self {
            manifest: Manifest {
                id: "via",
                name: "VIA keyboards",
                description: "QMK keyboards with VIA enabled, any brand",
                hid: vec![HidFilter {
                    usage_page: Some(0xFF60),
                    usage: Some(0x61),
                    ..Default::default()
                }],
                ddc: false,
            },
        }
    }
}

impl Module for ViaModule {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn discover(&self, host: &HidHost) -> Result<Vec<Box<dyn Device>>> {
        let mut out: Vec<Box<dyn Device>> = Vec::new();
        for c in host.candidates_for(&self.manifest) {
            let Ok(hid) = host.open_for(&self.manifest, c) else {
                continue;
            };
            let mut kb = ViaKeyboard {
                info: DeviceInfo {
                    id: format!(
                        "via:{:04x}:{:04x}:{}",
                        c.vendor_id,
                        c.product_id,
                        c.serial.as_deref().unwrap_or("0")
                    ),
                    name: c.product.clone().unwrap_or_else(|| "VIA keyboard".into()),
                    manufacturer: c.manufacturer.clone(),
                    kind: DeviceKind::Keyboard,
                    module: "via",
                    usb_id: Some((c.vendor_id, c.product_id)),
                },
                hid,
                protocol: 0,
                lighting: Lighting::None,
            };
            // Not a VIA device if it doesn't answer the version query.
            let Ok(r) = kb.command(&[ID_GET_PROTOCOL_VERSION]) else {
                continue;
            };
            kb.protocol = u16::from_be_bytes([r[1], r[2]]);
            kb.lighting = kb.probe_lighting();
            out.push(Box::new(kb));
        }
        Ok(out)
    }
}

struct ViaKeyboard {
    info: DeviceInfo,
    hid: Box<dyn HidTransport>,
    protocol: u16,
    lighting: Lighting,
}

impl ViaKeyboard {
    fn command(&mut self, data: &[u8]) -> Result<[u8; REPORT_LEN]> {
        let mut buf = [0u8; REPORT_LEN + 1]; // byte 0 = report id
        buf[1..=data.len()].copy_from_slice(data);
        self.hid.write(&buf)?;
        let mut resp = [0u8; REPORT_LEN];
        let n = self.hid.read_timeout(&mut resp, TIMEOUT_MS)?;
        if n == 0 {
            bail!("VIA: no response");
        }
        // VIA echoes the command id, or answers 0xFF for unknown commands.
        if resp[0] != data[0] && resp[0] != ID_UNHANDLED {
            bail!(
                "VIA: reply {:#04x} does not match command {:#04x}",
                resp[0],
                data[0]
            );
        }
        Ok(resp)
    }

    /// Find the first lighting system the firmware answers for.
    fn probe_lighting(&mut self) -> Lighting {
        if self.protocol < PROTOCOL_V3 {
            return Lighting::None;
        }
        for ch in [
            CHANNEL_QMK_RGB_MATRIX,
            CHANNEL_QMK_RGBLIGHT,
            CHANNEL_QMK_LED_MATRIX,
            CHANNEL_QMK_BACKLIGHT,
        ] {
            if matches!(self.read_brightness(Lighting::Channel(ch)), Ok(Some(_))) {
                return Lighting::Channel(ch);
            }
        }
        Lighting::None
    }

    /// `Ok(None)` if the firmware does not support this lighting system.
    fn read_brightness(&mut self, l: Lighting) -> Result<Option<u8>> {
        let (r, at) = match l {
            Lighting::None => return Ok(None),
            Lighting::Channel(ch) => (
                self.command(&[ID_CUSTOM_GET_VALUE, ch, VALUE_BRIGHTNESS])?,
                3,
            ),
        };
        Ok((r[0] != ID_UNHANDLED).then_some(r[at]))
    }

    fn write_brightness(&mut self, v: u8) -> Result<()> {
        match self.lighting {
            Lighting::None => bail!("keyboard has no lighting"),
            Lighting::Channel(ch) => {
                self.command(&[ID_CUSTOM_SET_VALUE, ch, VALUE_BRIGHTNESS, v])?;
                self.command(&[ID_CUSTOM_SAVE, ch])?;
            }
        }
        Ok(())
    }
}

impl Device for ViaKeyboard {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn settings(&self) -> Vec<SettingDescriptor> {
        let mut s = vec![
            SettingDescriptor::new("protocol", "VIA protocol", SettingKind::Info)
                .section("Keyboard"),
            SettingDescriptor::new("layers", "Keymap layers", SettingKind::Info)
                .section("Keyboard"),
        ];
        if self.lighting != Lighting::None {
            s.push(
                SettingDescriptor::new(
                    "rgb_brightness",
                    "Brightness",
                    SettingKind::Range {
                        min: 0,
                        max: 255,
                        step: 1,
                    },
                )
                .section("Lighting")
                .icon("sun")
                .live(),
            );
        }
        s
    }

    fn get(&mut self, id: &str) -> Result<Value> {
        Ok(match id {
            "protocol" => Value::Int(self.protocol as i64),
            "layers" => Value::Int(self.command(&[ID_DYNAMIC_KEYMAP_GET_LAYER_COUNT])?[1] as i64),
            "rgb_brightness" if self.lighting != Lighting::None => {
                match self.read_brightness(self.lighting)? {
                    Some(v) => Value::Int(v as i64),
                    None => bail!("keyboard stopped answering lighting requests"),
                }
            }
            _ => bail!("unknown setting '{id}'"),
        })
    }

    fn set(&mut self, id: &str, value: Value) -> Result<()> {
        match (id, value) {
            ("rgb_brightness", Value::Int(v)) if self.lighting != Lighting::None => {
                self.write_brightness(v.clamp(0, 255) as u8)
            }
            (id, _) => bail!("setting '{id}' is not writable"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openperiph_core::testing::{candidate, Exchange, ScriptedBackend, ScriptedHid};

    const VIA_PAGE: u16 = 0xFF60;
    const VIA_USAGE: u16 = 0x61;

    fn discover_one(script: Vec<Exchange>) -> Vec<Box<dyn Device>> {
        let host = ScriptedBackend::new()
            .with_device("kb", ScriptedHid::new(script))
            .into_host(vec![candidate("kb", 0x320f, 0x5055, VIA_PAGE, VIA_USAGE)]);
        ViaModule::default().discover(&host).unwrap()
    }

    #[test]
    fn v3_keyboard_with_rgb_matrix() {
        let mut devices = discover_one(vec![
            // discover: protocol version 12, then RGB matrix probe
            Exchange::new(&[0x00, 0x01], &[0x01, 0x00, 0x0c]),
            Exchange::new(&[0x00, 0x08, 0x03, 0x01], &[0x08, 0x03, 0x01, 0x80]),
            // get layers
            Exchange::new(&[0x00, 0x11], &[0x11, 0x04]),
            // get + set brightness (set is followed by save)
            Exchange::new(&[0x00, 0x08, 0x03, 0x01], &[0x08, 0x03, 0x01, 0x80]),
            Exchange::new(&[0x00, 0x07, 0x03, 0x01, 200], &[0x07, 0x03, 0x01, 200]),
            Exchange::new(&[0x00, 0x09, 0x03], &[0x09, 0x03]),
        ]);
        assert_eq!(devices.len(), 1);
        let kb = &mut devices[0];
        assert_eq!(kb.info().kind, DeviceKind::Keyboard);
        assert_eq!(kb.info().id, "via:320f:5055:0");

        let ids: Vec<_> = kb.settings().iter().map(|s| s.id).collect();
        assert_eq!(ids, ["protocol", "layers", "rgb_brightness"]);

        assert_eq!(kb.get("protocol").unwrap(), Value::Int(12));
        assert_eq!(kb.get("layers").unwrap(), Value::Int(4));
        assert_eq!(kb.get("rgb_brightness").unwrap(), Value::Int(128));
        kb.set("rgb_brightness", Value::Int(200)).unwrap();
    }

    #[test]
    fn v3_keyboard_without_lighting() {
        let mut devices = discover_one(vec![
            Exchange::new(&[0x00, 0x01], &[0x01, 0x00, 0x0c]),
            Exchange::new(&[0x00, 0x08, 0x03, 0x01], &[ID_UNHANDLED]),
            Exchange::new(&[0x00, 0x08, 0x02, 0x01], &[ID_UNHANDLED]),
            Exchange::new(&[0x00, 0x08, 0x05, 0x01], &[ID_UNHANDLED]),
            Exchange::new(&[0x00, 0x08, 0x01, 0x01], &[ID_UNHANDLED]),
        ]);
        let kb = &mut devices[0];
        assert!(kb.settings().iter().all(|s| s.id != "rgb_brightness"));
        assert!(kb.set("rgb_brightness", Value::Int(10)).is_err());
        assert!(kb.set("layers", Value::Int(2)).is_err());
    }

    #[test]
    fn v3_falls_back_to_rgblight_channel() {
        let mut devices = discover_one(vec![
            Exchange::new(&[0x00, 0x01], &[0x01, 0x00, 0x0c]),
            Exchange::new(&[0x00, 0x08, 0x03, 0x01], &[ID_UNHANDLED]),
            Exchange::new(&[0x00, 0x08, 0x02, 0x01], &[0x08, 0x02, 0x01, 0x40]),
            Exchange::new(&[0x00, 0x07, 0x02, 0x01, 10], &[0x07, 0x02, 0x01, 10]),
            Exchange::new(&[0x00, 0x09, 0x02], &[0x09, 0x02]),
        ]);
        devices[0].set("rgb_brightness", Value::Int(10)).unwrap();
    }

    #[test]
    fn v2_keyboard_sends_no_lighting_requests() {
        // Protocol 11 (the QwertyKey75): only the version query, no lighting
        // probes, and no lighting setting until definition files are supported.
        let mut devices = discover_one(vec![Exchange::new(&[0x00, 0x01], &[0x01, 0x00, 0x0b])]);
        assert!(devices[0].set("rgb_brightness", Value::Int(10)).is_err());
        assert!(devices[0]
            .settings()
            .iter()
            .all(|s| s.id != "rgb_brightness"));
    }

    #[test]
    fn silent_interface_is_not_a_via_keyboard() {
        let devices = discover_one(vec![Exchange::new(&[0x00, 0x01], &[])]);
        assert!(devices.is_empty());
    }

    #[test]
    fn mismatched_reply_is_rejected() {
        let devices = discover_one(vec![Exchange::new(&[0x00, 0x01], &[0x42, 0x00, 0x0b])]);
        assert!(devices.is_empty());
    }

    #[test]
    fn other_interfaces_are_not_visible() {
        let host = ScriptedBackend::new().into_host(vec![
            candidate("kbd", 0x320f, 0x5055, 0x0001, 0x0006),
            candidate("vendor", 0x320f, 0x5055, 0xFF1C, 0x92),
        ]);
        assert!(ViaModule::default().discover(&host).unwrap().is_empty());
    }
}
