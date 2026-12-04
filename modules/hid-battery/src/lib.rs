//! Built-in module: battery level from devices that report it the standard
//! way, through the HID Battery Strength usage (page 0x06, usage 0x20) or the
//! Battery System page (0x85). Covers many Bluetooth and some 2.4 GHz devices
//! with no vendor module at all.
//!
//! Vendor-defined interfaces (usage page >= 0xFF00) are left to vendor modules.

use std::collections::HashSet;

use anyhow::{bail, Result};
use openperiph_core::{
    Battery, Device, DeviceEvent, DeviceInfo, DeviceKind, HidCandidate, HidFilter, HidHost,
    HidTransport, Manifest, Module, SettingDescriptor, Value,
};

mod descriptor;

use descriptor::{find_battery, Field, ReportKind};

const MAX_DESCRIPTOR: usize = 4096;
const MAX_REPORT: usize = 256;

pub struct HidBatteryModule {
    manifest: Manifest,
}

impl Default for HidBatteryModule {
    fn default() -> Self {
        Self {
            manifest: Manifest {
                id: "hid-battery",
                name: "Standard HID battery",
                description: "Battery level from devices using the standard HID battery usages",
                // Built-in and read-only: may look at any interface.
                hid: vec![HidFilter::default()],
                ddc: false,
            },
        }
    }
}

impl Module for HidBatteryModule {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn discover(&self, host: &HidHost) -> Result<Vec<Box<dyn Device>>> {
        let mut out: Vec<Box<dyn Device>> = Vec::new();
        // One device per physical product, even if several interfaces report a battery.
        let mut seen: HashSet<(u16, u16, String)> = HashSet::new();
        for c in host.candidates_for(&self.manifest) {
            if c.usage_page >= 0xFF00 {
                continue;
            }
            let key = (
                c.vendor_id,
                c.product_id,
                c.serial.clone().unwrap_or_default(),
            );
            if seen.contains(&key) {
                continue;
            }
            let Ok(hid) = host.open_for(&self.manifest, c) else {
                continue;
            };
            if let Some(dev) = BatteryDevice::probe(hid, c, host.candidates()) {
                seen.insert(key);
                out.push(Box::new(dev));
            }
        }
        Ok(out)
    }
}

struct BatteryDevice {
    info: DeviceInfo,
    hid: Box<dyn HidTransport>,
    level: Field,
    charging: Option<Field>,
    /// False if the device only pushes its battery report (no Get_Report).
    can_get: bool,
    last_charging: bool,
}

impl BatteryDevice {
    fn probe(
        mut hid: Box<dyn HidTransport>,
        c: &HidCandidate,
        all: &[HidCandidate],
    ) -> Option<Self> {
        let mut buf = vec![0u8; MAX_DESCRIPTOR];
        let n = hid.get_report_descriptor(&mut buf).ok()?;
        let fields = find_battery(&buf[..n]);
        let mut dev = BatteryDevice {
            info: DeviceInfo {
                id: format!(
                    "hid-battery:{:04x}:{:04x}:{}",
                    c.vendor_id,
                    c.product_id,
                    c.serial.as_deref().unwrap_or("0")
                ),
                name: c.product.clone().unwrap_or_else(|| {
                    format!("HID device {:04x}:{:04x}", c.vendor_id, c.product_id)
                }),
                manufacturer: c.manufacturer.clone(),
                kind: guess_kind(c, all),
                module: "hid-battery",
                usb_id: Some((c.vendor_id, c.product_id)),
            },
            hid,
            level: fields.level?,
            charging: fields.charging,
            can_get: true,
            last_charging: false,
        };
        if dev.read_battery().is_ok() {
            return Some(dev);
        }
        // Input-only batteries may still arrive as pushed reports, if the OS
        // lets us read this interface at all (keyboards and mice are
        // usually exclusive to the OS on Windows).
        if dev.level.kind == ReportKind::Input && dev.hid.read_timeout(&mut buf, 0).is_ok() {
            dev.can_get = false;
            return Some(dev);
        }
        None
    }

    /// Report data after the report id byte.
    fn get_report(&mut self, kind: ReportKind, id: u8) -> Result<Vec<u8>> {
        let mut buf = [0u8; MAX_REPORT];
        buf[0] = id;
        let n = match kind {
            ReportKind::Feature => self.hid.get_feature_report(&mut buf)?,
            ReportKind::Input => self.hid.get_input_report(&mut buf)?,
        };
        if n < 2 {
            bail!("empty battery report");
        }
        Ok(buf[1..n].to_vec())
    }

    fn read_battery(&mut self) -> Result<Battery> {
        let data = self.get_report(self.level.kind, self.level.report_id)?;
        let Some(percent) = self.level.percent(&data) else {
            bail!("battery report too short");
        };
        if let Some(ch) = self.charging {
            let ch_data = if (ch.kind, ch.report_id) == (self.level.kind, self.level.report_id) {
                data
            } else {
                self.get_report(ch.kind, ch.report_id)?
            };
            self.last_charging = ch.raw(&ch_data).is_some_and(|v| v != 0);
        }
        Ok(Battery {
            percent,
            charging: self.last_charging,
        })
    }

    /// Battery from a pushed input report (`buf` as returned by `read`).
    fn parse_pushed(&mut self, report: &[u8]) -> Option<Battery> {
        let id = self.level.report_id;
        let data = if id == 0 {
            report // unnumbered reports come without the id byte
        } else if report.first() == Some(&id) {
            &report[1..]
        } else {
            return None;
        };
        let percent = self.level.percent(data)?;
        if let Some(ch) = self.charging {
            if ch.kind == ReportKind::Input && ch.report_id == id {
                self.last_charging = ch.raw(data).is_some_and(|v| v != 0);
            }
        }
        Some(Battery {
            percent,
            charging: self.last_charging,
        })
    }
}

/// Kind from the product's top-level collections (any of its interfaces).
fn guess_kind(c: &HidCandidate, all: &[HidCandidate]) -> DeviceKind {
    let usages: Vec<(u16, u16)> = all
        .iter()
        .filter(|o| {
            (o.vendor_id, o.product_id, &o.serial) == (c.vendor_id, c.product_id, &c.serial)
        })
        .map(|o| (o.usage_page, o.usage))
        .collect();
    if usages.contains(&(0x01, 0x02)) {
        DeviceKind::Mouse
    } else if usages.contains(&(0x01, 0x06)) {
        DeviceKind::Keyboard
    } else if usages.iter().any(|&(page, _)| page == 0x0B) {
        DeviceKind::Headset // Telephony page: headsets with call controls
    } else {
        DeviceKind::Other
    }
}

impl Device for BatteryDevice {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn battery(&mut self) -> Result<Option<Battery>> {
        if !self.can_get {
            return Ok(None); // arrives through wait_event
        }
        self.read_battery().map(Some)
    }

    fn has_events(&self) -> bool {
        self.level.kind == ReportKind::Input
    }

    fn wait_event(&mut self, timeout_ms: i32) -> Result<Option<DeviceEvent>> {
        let mut buf = [0u8; MAX_REPORT];
        let n = self.hid.read_timeout(&mut buf, timeout_ms)?;
        if n == 0 {
            return Ok(None);
        }
        Ok(self.parse_pushed(&buf[..n]).map(DeviceEvent::Battery))
    }

    fn settings(&self) -> Vec<SettingDescriptor> {
        Vec::new()
    }

    fn get(&mut self, id: &str) -> Result<Value> {
        bail!("unknown setting '{id}'")
    }

    fn set(&mut self, id: &str, _value: Value) -> Result<()> {
        bail!("unknown setting '{id}'")
    }
}

#[cfg(test)]
mod tests {
    use super::descriptor::tests::{BATTERY_SYSTEM_INPUT, MOUSE_WITH_FEATURE_BATTERY};
    use super::*;
    use openperiph_core::testing::{candidate, Exchange, ScriptedBackend, ScriptedHid};

    fn discover(backend: ScriptedBackend, candidates: Vec<HidCandidate>) -> Vec<Box<dyn Device>> {
        HidBatteryModule::default()
            .discover(&backend.into_host(candidates))
            .unwrap()
    }

    #[test]
    fn feature_battery_is_polled() {
        let hid = ScriptedHid::new(vec![
            // probe, then one poll
            Exchange::get_feature(5, &[5, 0x00, 80]),
            Exchange::get_feature(5, &[5, 0x00, 79]),
        ])
        .with_descriptor(MOUSE_WITH_FEATURE_BATTERY);
        let mut devs = discover(
            ScriptedBackend::new().with_device("m", hid),
            vec![candidate("m", 0x1234, 0x0001, 0x01, 0x02)],
        );
        assert_eq!(devs.len(), 1);
        let d = &mut devs[0];
        assert_eq!(d.info().kind, DeviceKind::Mouse);
        assert_eq!(d.info().id, "hid-battery:1234:0001:0");
        assert!(!d.has_events());
        assert_eq!(
            d.battery().unwrap(),
            Some(Battery {
                percent: 79,
                charging: false
            })
        );
    }

    #[test]
    fn input_battery_with_get_report() {
        let hid = ScriptedHid::new(vec![
            Exchange::get_input(7, &[7, 0x80, 0x01]),
            Exchange::get_input(7, &[7, 0xFF, 0x00]),
        ])
        .with_descriptor(BATTERY_SYSTEM_INPUT);
        let mut devs = discover(
            ScriptedBackend::new().with_device("b", hid),
            vec![candidate("b", 0x1234, 0x0002, 0x85, 0x01)],
        );
        let d = &mut devs[0];
        assert!(d.has_events());
        assert_eq!(
            d.battery().unwrap(),
            Some(Battery {
                percent: 100,
                charging: false
            })
        );
    }

    #[test]
    fn push_only_battery() {
        // Get_Report fails, so the battery only arrives in pushed reports.
        let hid = ScriptedHid::new(vec![Exchange::get_input(7, &[])])
            .with_descriptor(BATTERY_SYSTEM_INPUT)
            .with_pushed(&[&[3, 0x10], &[7, 0x80, 0x01]]);
        let mut devs = discover(
            ScriptedBackend::new().with_device("b", hid),
            vec![candidate("b", 0x1234, 0x0002, 0x85, 0x01)],
        );
        let d = &mut devs[0];
        assert_eq!(d.battery().unwrap(), None);
        // The probe read consumed the first push (a different report id).
        assert_eq!(
            d.wait_event(0).unwrap(),
            Some(DeviceEvent::Battery(Battery {
                percent: 50,
                charging: true
            }))
        );
        assert_eq!(d.wait_event(0).unwrap(), None);
    }

    #[test]
    fn skips_vendor_pages_plain_devices_and_duplicates() {
        let plain = ScriptedHid::default().with_descriptor(&[0x05, 0x01, 0x09, 0x06]);
        let first = ScriptedHid::new(vec![Exchange::get_feature(5, &[5, 0, 50])])
            .with_descriptor(MOUSE_WITH_FEATURE_BATTERY);
        // Second interface of the same product is never opened.
        let devs = discover(
            ScriptedBackend::new()
                .with_device("kbd", plain)
                .with_device("if0", first),
            vec![
                candidate("vendor", 0x1234, 0x0003, 0xFF00, 0x01),
                candidate("kbd", 0x1234, 0x0004, 0x01, 0x06),
                candidate("if0", 0x1234, 0x0005, 0x01, 0x02),
                candidate("if1", 0x1234, 0x0005, 0x0C, 0x01),
            ],
        );
        assert_eq!(devs.len(), 1);
        assert_eq!(devs[0].info().id, "hid-battery:1234:0005:0");
    }

    #[test]
    fn unreadable_battery_is_skipped() {
        let hid = ScriptedHid::new(vec![Exchange::get_feature(5, &[])])
            .with_descriptor(MOUSE_WITH_FEATURE_BATTERY);
        let devs = discover(
            ScriptedBackend::new().with_device("m", hid),
            vec![candidate("m", 0x1234, 0x0001, 0x01, 0x02)],
        );
        assert!(devs.is_empty());
    }
}

/// Fixtures in `fixtures/` (PLAN.md Phase 9): real captures of interfaces
/// that must be skipped, and a constructed one with a battery.
#[cfg(test)]
mod fixture_tests {
    use super::*;
    use openperiph_core::testing::{candidate, ScriptedBackend, ScriptedHid};

    /// The candidate described by a fixture's header line:
    /// `# openperiph capture: vvvv:pppp ifN pppp/uuuu Name`.
    fn header(text: &str) -> HidCandidate {
        let line = text.lines().next().unwrap();
        let mut f = line
            .strip_prefix("# openperiph capture: ")
            .unwrap()
            .split_whitespace();
        let (vid, pid) = f.next().unwrap().split_once(':').unwrap();
        let _iface = f.next();
        let (page, usage) = f.next().unwrap().split_once('/').unwrap();
        let hex = |s: &str| u16::from_str_radix(s, 16).unwrap();
        candidate("d", hex(vid), hex(pid), hex(page), hex(usage))
    }

    fn replay(text: &str) -> Vec<Box<dyn Device>> {
        let host = ScriptedBackend::new()
            .with_device("d", ScriptedHid::from_fixture(text).unwrap())
            .into_host(vec![header(text)]);
        HidBatteryModule::default().discover(&host).unwrap()
    }

    #[test]
    fn every_fixture_replays() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/fixtures");
        let mut seen = 0;
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let text = std::fs::read_to_string(&path).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let mut devices = replay(&text);
            if name.starts_with("constructed-") {
                assert_eq!(devices.len(), 1, "{name}");
                let b = devices[0].battery().unwrap().unwrap();
                assert_eq!((b.percent, b.charging), (79, false), "{name}");
            } else {
                // Real interfaces without a battery: looked at, then left.
                assert!(devices.is_empty(), "{name}");
            }
            seen += 1;
        }
        assert!(seen >= 6, "{seen} fixtures");
    }
}
