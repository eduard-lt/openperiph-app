//! Logitech devices over HID++ 2.0: receivers (Lightspeed, Unifying, Bolt)
//! and devices plugged in directly.
//!
//! All traffic uses 20-byte "long" reports on the vendor collection
//! (usage page 0xFF00, usage 0x0002):
//!
//! ```text
//! 0 report id 0x11   1 device index (1..6 on a receiver, 0xFF direct)
//! 2 feature index    3 function << 4 | software id   4..20 parameters
//! ```
//!
//! A feature is looked up by its 16-bit id through the root feature (index 0);
//! the index it returns is used for every call. Errors come back with
//! feature index 0xFF (HID++ 2.0) or 0x8F (HID++ 1.0, e.g. no device in that
//! slot). Messages with software id 0 are notifications the device pushes.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Result};
use openperiph_core::{
    Battery, Device, DeviceEvent, DeviceInfo, DeviceKind, HidCandidate, HidFilter, HidHost,
    HidTransport, Manifest, Module, SettingDescriptor, SettingKind, Value,
};

const VENDOR: u16 = 0x046D;
const LONG: u8 = 0x11;
const LEN: usize = 20;
const SW_ID: u8 = 0x0A;
const DIRECT: u8 = 0xFF;
const ERR_V2: u8 = 0xFF;
const ERR_V1: u8 = 0x8F;

const PROBE_TIMEOUT: Duration = Duration::from_millis(150);
const CALL_TIMEOUT: Duration = Duration::from_millis(1000);

// Feature ids.
const ROOT: u16 = 0x0000;
const DEVICE_NAME: u16 = 0x0005;
const BATTERY_STATUS: u16 = 0x1000;
const BATTERY_VOLTAGE: u16 = 0x1001;
const UNIFIED_BATTERY: u16 = 0x1004;
const ADJUSTABLE_DPI: u16 = 0x2201;

pub struct HidppModule {
    manifest: Manifest,
}

impl Default for HidppModule {
    fn default() -> Self {
        Self {
            manifest: Manifest {
                id: "logitech-hidpp",
                name: "Logitech",
                description: "Logitech HID++ 2.0 mice and keyboards: battery, DPI",
                hid: vec![
                    HidFilter {
                        vendor_id: Some(VENDOR),
                        usage_page: Some(0xFF00),
                        usage: Some(0x0002),
                        ..Default::default()
                    },
                    // Gaming keyboards (e.g. G610) put the 20-byte HID++ report (id 0x11)
                    // on page 0xFF43 usage 0x0602; 0x0604 is the 64-byte report.
                    HidFilter {
                        vendor_id: Some(VENDOR),
                        usage_page: Some(0xFF43),
                        usage: Some(0x0602),
                        ..Default::default()
                    },
                ],
                ddc: false,
            },
        }
    }
}

impl Module for HidppModule {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn discover(&self, host: &HidHost) -> Result<Vec<Box<dyn Device>>> {
        let mut out: Vec<Box<dyn Device>> = Vec::new();
        for c in host.candidates_for(&self.manifest) {
            let Ok(hid) = host.open_for(&self.manifest, c) else {
                continue;
            };
            let mut probe = Some(hid);
            for index in [DIRECT, 1, 2, 3, 4, 5, 6] {
                // Each device gets its own handle; the probe handle goes to the first.
                let hid = match probe.take() {
                    Some(h) => h,
                    None => match host.open_for(&self.manifest, c) {
                        Ok(h) => h,
                        Err(_) => break,
                    },
                };
                let mut link = Link::new(hid, index);
                if link.ping().is_err() {
                    probe = Some(link.hid);
                    continue;
                }
                match LogiDevice::open(link, c) {
                    Ok(d) => out.push(Box::new(d)),
                    Err(_) => continue,
                }
                if index == DIRECT {
                    break; // a directly connected device is the only one
                }
            }
        }
        Ok(out)
    }
}

/// One device index on one HID handle.
struct Link {
    hid: Box<dyn HidTransport>,
    index: u8,
    /// Notifications read while waiting for a reply.
    pending: VecDeque<[u8; LEN]>,
}

impl Link {
    fn new(hid: Box<dyn HidTransport>, index: u8) -> Self {
        Self {
            hid,
            index,
            pending: VecDeque::new(),
        }
    }

    fn call(
        &mut self,
        feature: u8,
        function: u8,
        params: &[u8],
        timeout: Duration,
    ) -> Result<[u8; 16]> {
        let fs = function << 4 | SW_ID;
        let mut msg = [0u8; LEN];
        msg[..4].copy_from_slice(&[LONG, self.index, feature, fs]);
        msg[4..4 + params.len()].copy_from_slice(params);
        self.hid.write(&msg)?;

        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let mut r = [0u8; LEN];
            let n = self.hid.read_timeout(&mut r, left.as_millis() as i32)?;
            if n == 0 {
                bail!("no answer from device {:#04x}", self.index);
            }
            if r[1] != self.index {
                continue;
            }
            if r[2] == ERR_V1 {
                bail!("no device in slot {:#04x}", self.index);
            }
            if r[2] == ERR_V2 && r[3] == feature && r[4] == fs {
                bail!("HID++ error {:#04x}", r[5]);
            }
            if r[2] == feature && r[3] == fs {
                let mut p = [0u8; 16];
                p.copy_from_slice(&r[4..LEN]);
                return Ok(p);
            }
            if r[3] & 0x0F == 0 {
                self.pending.push_back(r);
            }
        }
    }

    /// Root feature, function 1: answers only for a HID++ 2.0 device.
    fn ping(&mut self) -> Result<()> {
        let r = self.call(0, 1, &[0, 0, 0x5A], PROBE_TIMEOUT)?;
        if r[2] != 0x5A {
            bail!("bad ping reply");
        }
        Ok(())
    }

    fn feature(&mut self, id: u16) -> Result<Option<u8>> {
        let [hi, lo] = id.to_be_bytes();
        let r = self.call(ROOT as u8, 0, &[hi, lo], CALL_TIMEOUT)?;
        Ok((r[0] != 0).then_some(r[0]))
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum BatteryFeature {
    Unified(u8),
    Status(u8),
    Voltage(u8),
}

impl BatteryFeature {
    fn index(self) -> u8 {
        match self {
            Self::Unified(i) | Self::Status(i) | Self::Voltage(i) => i,
        }
    }

    /// The "get" function; battery notifications carry the same payload.
    fn function(self) -> u8 {
        match self {
            Self::Unified(_) => 1,
            Self::Status(_) | Self::Voltage(_) => 0,
        }
    }

    fn parse(self, p: &[u8; 16]) -> Battery {
        match self {
            // state of charge %, level flags, charging status, external power
            Self::Unified(_) => Battery {
                percent: p[0].min(100),
                charging: matches!(p[2], 1 | 2),
            },
            // level %, next level, status
            Self::Status(_) => Battery {
                percent: if p[2] == 3 { 100 } else { p[0].min(100) },
                charging: matches!(p[2], 1 | 2 | 4),
            },
            // millivolts (big-endian), flags (bit 7 = charging)
            Self::Voltage(_) => Battery {
                percent: percent_from_millivolts(u16::from_be_bytes([p[0], p[1]])),
                charging: p[2] & 0x80 != 0,
            },
        }
    }
}

/// A typical single-cell Li-ion discharge curve.
fn percent_from_millivolts(mv: u16) -> u8 {
    const CURVE: [(u16, u8); 11] = [
        (4186, 100),
        (4067, 90),
        (3989, 80),
        (3922, 70),
        (3859, 60),
        (3811, 50),
        (3778, 40),
        (3751, 30),
        (3717, 20),
        (3671, 10),
        (3500, 0),
    ];
    if mv >= CURVE[0].0 {
        return 100;
    }
    for w in CURVE.windows(2) {
        let ((hi_mv, hi_p), (lo_mv, lo_p)) = (w[0], w[1]);
        if mv >= lo_mv {
            let span = (hi_mv - lo_mv) as u32;
            return lo_p + ((mv - lo_mv) as u32 * (hi_p - lo_p) as u32 / span) as u8;
        }
    }
    0
}

#[derive(Debug, Clone, Copy, PartialEq)]
struct Dpi {
    index: u8,
    min: i64,
    max: i64,
    step: i64,
}

/// Parse the sensor DPI list: big-endian values ending with 0. A value with
/// the top three bits set is a step, meaning "every N from the previous value
/// to the next one".
fn parse_dpi_list(p: &[u8]) -> Option<(i64, i64, i64)> {
    let values: Vec<u16> = p
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_be_bytes(c))
        .take_while(|&v| v != 0)
        .collect();
    let dpis: Vec<i64> = values
        .iter()
        .filter(|&&v| v < 0xE000)
        .map(|&v| v as i64)
        .collect();
    let step = values
        .iter()
        .find(|&&v| v >= 0xE000)
        .map(|&v| (v & 0x1FFF) as i64)
        .unwrap_or(50);
    Some((*dpis.first()?, *dpis.last()?, step.max(1)))
}

fn kind_from_type(t: u8) -> DeviceKind {
    match t {
        0 | 2 => DeviceKind::Keyboard,
        3..=5 => DeviceKind::Mouse,
        7 => DeviceKind::Receiver,
        8 => DeviceKind::Headset,
        _ => DeviceKind::Other,
    }
}

struct LogiDevice {
    info: DeviceInfo,
    link: Link,
    battery: Option<BatteryFeature>,
    dpi: Option<Dpi>,
}

impl LogiDevice {
    fn open(mut link: Link, c: &HidCandidate) -> Result<Self> {
        let name_feature = link.feature(DEVICE_NAME)?;
        let battery = if let Some(i) = link.feature(UNIFIED_BATTERY)? {
            Some(BatteryFeature::Unified(i))
        } else if let Some(i) = link.feature(BATTERY_STATUS)? {
            Some(BatteryFeature::Status(i))
        } else {
            link.feature(BATTERY_VOLTAGE)?.map(BatteryFeature::Voltage)
        };
        let dpi_index = link.feature(ADJUSTABLE_DPI)?;

        let (mut name, mut kind) = (None, DeviceKind::Other);
        if let Some(f) = name_feature {
            let len = link.call(f, 0, &[], CALL_TIMEOUT)?[0] as usize;
            let mut bytes = Vec::with_capacity(len);
            while bytes.len() < len {
                let chunk = link.call(f, 1, &[bytes.len() as u8], CALL_TIMEOUT)?;
                let take = (len - bytes.len()).min(16);
                bytes.extend_from_slice(&chunk[..take]);
            }
            name = Some(
                String::from_utf8_lossy(&bytes)
                    .trim_end_matches('\0')
                    .to_owned(),
            );
            kind = kind_from_type(link.call(f, 2, &[], CALL_TIMEOUT)?[0]);
        }
        let dpi = match dpi_index {
            Some(i) => {
                let list = link.call(i, 1, &[0], CALL_TIMEOUT)?;
                parse_dpi_list(&list[1..]).map(|(min, max, step)| Dpi {
                    index: i,
                    min,
                    max,
                    step,
                })
            }
            None => None,
        };

        let index = link.index;
        Ok(Self {
            info: DeviceInfo {
                id: format!(
                    "logitech:{:04x}:{:04x}:{}:{index:02x}",
                    c.vendor_id,
                    c.product_id,
                    c.serial.as_deref().unwrap_or("0")
                ),
                name: name
                    .filter(|n| !n.is_empty())
                    .or_else(|| c.product.clone())
                    .unwrap_or_else(|| "Logitech device".into()),
                manufacturer: Some("Logitech".into()),
                kind,
                module: "logitech-hidpp",
                usb_id: Some((c.vendor_id, c.product_id)),
            },
            link,
            battery,
            dpi,
        })
    }

    fn dpi(&self) -> Result<Dpi> {
        self.dpi
            .ok_or_else(|| anyhow!("device has no adjustable DPI"))
    }
}

impl Device for LogiDevice {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn battery(&mut self) -> Result<Option<Battery>> {
        let Some(b) = self.battery else {
            return Ok(None);
        };
        let p = self.link.call(b.index(), b.function(), &[], CALL_TIMEOUT)?;
        Ok(Some(b.parse(&p)))
    }

    fn has_events(&self) -> bool {
        self.battery.is_some()
    }

    fn wait_event(&mut self, timeout_ms: i32) -> Result<Option<DeviceEvent>> {
        let Some(b) = self.battery else {
            return Ok(None);
        };
        let r = match self.link.pending.pop_front() {
            Some(r) => r,
            None => {
                let mut r = [0u8; LEN];
                if self.link.hid.read_timeout(&mut r, timeout_ms)? == 0 {
                    return Ok(None);
                }
                r
            }
        };
        // Battery notification: our device, the battery feature, event 0.
        if r[0] == LONG && r[1] == self.link.index && r[2] == b.index() && r[3] == 0 {
            let mut p = [0u8; 16];
            p.copy_from_slice(&r[4..LEN]);
            return Ok(Some(DeviceEvent::Battery(b.parse(&p))));
        }
        Ok(None)
    }

    fn settings(&self) -> Vec<SettingDescriptor> {
        match self.dpi {
            Some(d) => vec![SettingDescriptor::new(
                "dpi",
                "DPI",
                SettingKind::Range {
                    min: d.min,
                    max: d.max,
                    step: d.step,
                },
            )
            .section("Sensor")
            .unit("DPI")
            .describe("Pointer speed of the sensor")
            .icon("gauge")],
            None => Vec::new(),
        }
    }

    fn get(&mut self, id: &str) -> Result<Value> {
        match id {
            "dpi" => {
                let d = self.dpi()?;
                let r = self.link.call(d.index, 2, &[0], CALL_TIMEOUT)?;
                Ok(Value::Int(u16::from_be_bytes([r[1], r[2]]) as i64))
            }
            _ => bail!("unknown setting '{id}'"),
        }
    }

    fn set(&mut self, id: &str, value: Value) -> Result<()> {
        match (id, value) {
            ("dpi", Value::Int(v)) => {
                let d = self.dpi()?;
                let [hi, lo] = (v.clamp(d.min, d.max) as u16).to_be_bytes();
                self.link.call(d.index, 3, &[0, hi, lo], CALL_TIMEOUT)?;
                Ok(())
            }
            (id, _) => bail!("cannot set '{id}' to that value"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use openperiph_core::testing::{candidate, ScriptedBackend, ScriptedHid};

    /// A receiver with one mouse in slot 1: G-series style, unified battery,
    /// adjustable DPI 100..25600 in steps of 50.
    const MOUSE_ON_RECEIVER: &str = "\
# slot 0xff (direct) does not answer on a receiver
W 11 ff 00 1a 00 00 5a -> 10 ff 8f 00 1a 09
# slot 1: a HID++ 2.0 mouse
W 11 01 00 1a 00 00 5a -> 11 01 00 1a 04 05 5a ..20
W 11 01 00 0a 00 05 -> 11 01 00 0a 03 ..20
W 11 01 00 0a 10 04 -> 11 01 00 0a 08 ..20
W 11 01 00 0a 22 01 -> 11 01 00 0a 0b ..20
W 11 01 03 0a -> 11 01 03 0a 0f ..20
W 11 01 03 1a 00 -> 11 01 03 1a 47 33 30 32 20 4c 49 47 48 54 53 50 45 45 44 00 ..20
W 11 01 03 2a -> 11 01 03 2a 03 ..20
W 11 01 0b 1a 00 -> 11 01 0b 1a 00 00 64 e0 32 64 00 ..20
# slots 2..6 are empty
W 11 02 00 1a 00 00 5a -> 10 02 8f 00 1a 09
W 11 03 00 1a 00 00 5a -> 10 03 8f 00 1a 09
W 11 04 00 1a 00 00 5a -> 10 04 8f 00 1a 09
W 11 05 00 1a 00 00 5a -> 10 05 8f 00 1a 09
W 11 06 00 1a 00 00 5a -> 10 06 8f 00 1a 09
";

    fn discover(fixture: &str) -> Vec<Box<dyn Device>> {
        let host = ScriptedBackend::new()
            .with_device("r", ScriptedHid::from_fixture(fixture).unwrap())
            .into_host(vec![
                candidate("r", VENDOR, 0xC539, 0xFF00, 0x0002),
                // The short-report collection is not used.
                candidate("short", VENDOR, 0xC539, 0xFF00, 0x0001),
            ]);
        HidppModule::default().discover(&host).unwrap()
    }

    /// Replay a real capture on one candidate interface.
    fn discover_real(fixture: &str, pid: u16, page: u16, usage: u16) -> Vec<Box<dyn Device>> {
        let host = ScriptedBackend::new()
            .with_device("d", ScriptedHid::from_fixture(fixture).unwrap())
            .into_host(vec![candidate("d", VENDOR, pid, page, usage)]);
        HidppModule::default().discover(&host).unwrap()
    }

    #[test]
    fn real_capture_g502_hero_wired() {
        // Recorded with `openperiph capture 046d:c08b` on the dev machine:
        // a directly connected mouse answers in slot 0xFF, has no battery.
        let mut devs = discover_real(
            include_str!("../fixtures/g502-hero-wired.txt"),
            0xC08B,
            0xFF00,
            0x0002,
        );
        assert_eq!(devs.len(), 1);
        let m = &mut devs[0];
        assert_eq!(m.info().name, "G502 HERO Gaming Mouse");
        assert_eq!(m.info().kind, DeviceKind::Mouse);
        assert_eq!(m.battery().unwrap(), None);
        assert!(!m.has_events());
        match &m.settings()[0].kind {
            SettingKind::Range { min, max, step } => {
                assert_eq!((*min, *max, *step), (100, 25600, 50))
            }
            k => panic!("{k:?}"),
        }
        assert_eq!(m.get("dpi").unwrap(), Value::Int(1600));
    }

    #[test]
    fn real_capture_g610_keyboard_on_ff43() {
        // Recorded with `openperiph capture 046d:c333`: HID++ on page 0xFF43.
        let devs = discover_real(
            include_str!("../fixtures/g610-keyboard.txt"),
            0xC333,
            0xFF43,
            0x0602,
        );
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].info().name, "Logitech Gaming Keyboard G610");
        assert_eq!(devs[0].info().kind, DeviceKind::Keyboard);
        assert!(devs[0].settings().is_empty());
    }

    #[test]
    fn finds_the_mouse_on_a_receiver() {
        // Slots 2..6 each need their own handle; the scripted backend only
        // opens a path once, so probing stops after slot 1's device.
        let fixture: String = MOUSE_ON_RECEIVER
            .lines()
            .filter(|l| !l.starts_with("W 11 0") || l.starts_with("W 11 01"))
            .map(|l| format!("{l}\n"))
            .collect();
        let devs = discover(&fixture);
        assert_eq!(devs.len(), 1);
        let d = &devs[0];
        assert_eq!(d.info().name, "G302 LIGHTSPEED");
        assert_eq!(d.info().kind, DeviceKind::Mouse);
        assert_eq!(d.info().id, "logitech:046d:c539:0:01");
        assert!(d.has_events());
        match &d.settings()[0].kind {
            SettingKind::Range { min, max, step } => {
                assert_eq!((*min, *max, *step), (100, 25600, 50))
            }
            k => panic!("{k:?}"),
        }
    }

    /// Discover one mouse, then replay more exchanges on it.
    fn mouse(more: &str) -> Box<dyn Device> {
        let base: String = MOUSE_ON_RECEIVER
            .lines()
            .filter(|l| !l.starts_with("W 11 0") || l.starts_with("W 11 01"))
            .map(|l| format!("{l}\n"))
            .collect();
        discover(&format!("{base}{more}")).remove(0)
    }

    #[test]
    fn battery_dpi_and_notifications() {
        let mut m = mouse(
            "\
W 11 01 08 1a -> 11 01 08 1a 37 04 00 00 ..20
W 11 01 0b 2a 00 -> 11 01 0b 2a 00 06 40 03 20 ..20
W 11 01 0b 3a 00 03 20 -> 11 01 0b 3a 00 03 20 ..20
P 11 01 08 00 32 04 01 01 ..20
W 11 01 08 1a -> 11 01 08 1a 50 04 01 01 ..20
",
        );
        assert_eq!(
            m.battery().unwrap(),
            Some(Battery {
                percent: 55,
                charging: false
            })
        );
        assert_eq!(m.get("dpi").unwrap(), Value::Int(1600));
        m.set("dpi", Value::Int(800)).unwrap();
        // The pushed notification is queued ahead of this reply, so the call
        // sets it aside for wait_event.
        assert_eq!(m.battery().unwrap().unwrap().percent, 80);
        assert_eq!(
            m.wait_event(0).unwrap(),
            Some(DeviceEvent::Battery(Battery {
                percent: 50,
                charging: true
            }))
        );
        assert_eq!(m.wait_event(0).unwrap(), None);
    }

    #[test]
    fn asleep_device_is_an_error() {
        let mut m = mouse("W 11 01 08 1a\n");
        assert!(m.battery().is_err());
    }

    #[test]
    fn hidpp_errors_are_reported() {
        let mut m = mouse("W 11 01 0b 3a 00 00 64 -> 11 01 ff 0b 3a 02 ..20\n");
        let err = m.set("dpi", Value::Int(50)).unwrap_err().to_string();
        assert!(err.contains("0x02"), "{err}");
    }

    #[test]
    fn voltage_curve() {
        assert_eq!(percent_from_millivolts(4200), 100);
        assert_eq!(percent_from_millivolts(3811), 50);
        assert_eq!(percent_from_millivolts(3835), 55);
        assert_eq!(percent_from_millivolts(3400), 0);
        let b = BatteryFeature::Voltage(5)
            .parse(&[0x0e, 0xe3, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            b,
            Battery {
                percent: 50,
                charging: true
            }
        );
    }

    #[test]
    fn battery_status_feature() {
        let full =
            BatteryFeature::Status(1).parse(&[90, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            full,
            Battery {
                percent: 100,
                charging: false
            }
        );
    }

    #[test]
    fn dpi_list_parsing() {
        assert_eq!(
            parse_dpi_list(&[0x00, 0x64, 0xe0, 0x32, 0x64, 0x00, 0, 0]),
            Some((100, 25600, 50))
        );
        assert_eq!(
            parse_dpi_list(&[0x01, 0x90, 0x03, 0x20, 0x06, 0x40, 0, 0]),
            Some((400, 1600, 50))
        );
        assert_eq!(parse_dpi_list(&[0, 0]), None);
    }
}
