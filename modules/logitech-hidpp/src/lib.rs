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

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use anyhow::{anyhow, bail, Result};
use openperiph_core::clock;
use openperiph_core::lighting::{self, Effect, Part, Zone};
use openperiph_core::{
    zone, Battery, Device, DeviceEvent, DeviceInfo, DeviceKind, HidCandidate, HidFilter, HidHost,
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
const COLOR_LED_EFFECTS: u16 = 0x8070;

// 0x8070 effect ids we offer (Solaar's table, checked on the G502 HERO):
// 0x00 off, 0x01 static {colour @0}, 0x0A breathe {colour @0, period @3,
// form @5, intensity @6}, 0x03 cycle {period @5, intensity @7}. Others
// (wave, ripple, pulse…) aren't offered.
const LED_EFFECTS: &[(Effect, u16)] = &[
    (Effect::Off, 0x00),
    (Effect::Static, 0x01),
    (Effect::Breathing, 0x0A),
    (Effect::Spectrum, 0x03),
];
const BREATHING_PERIOD_MS: u16 = 4000;
const SPECTRUM_PERIOD_MS: u16 = 10_000;

/// White-only keyboards: the colour is the white level, offered as
/// brightness instead of a colour.
const WHITE_ONLY: &[u16] = &[0xC333, 0xC338];

pub struct HidppModule {
    manifest: Manifest,
}

impl Default for HidppModule {
    fn default() -> Self {
        Self {
            manifest: Manifest {
                id: "logitech-hidpp",
                name: "Logitech",
                description: "Logitech HID++ 2.0 mice and keyboards: battery, DPI, lighting",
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

        let deadline = clock::now() + timeout;
        loop {
            let left = deadline.saturating_sub(clock::now());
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

/// Lighting through 0x8070 (colour LED effects).
struct Lights {
    index: u8,
    zones: Vec<LightZone>,
    /// The device reports its current effect (function 14). The G610
    /// doesn't (error 0x07): its lighting is "last set".
    readable: bool,
    /// White-only: brightness instead of a colour.
    white: bool,
}

struct LightZone {
    zone: Zone,
    number: u8,
    /// Effect ids in the device's order; writes take the position.
    ids: Vec<u16>,
    offered: Vec<Effect>,
}

impl LightZone {
    fn position(&self, effect: Effect) -> Option<u8> {
        let id = LED_EFFECTS.iter().find(|e| e.0 == effect)?.1;
        self.ids.iter().position(|&i| i == id).map(|p| p as u8)
    }

    /// The effect a current-effect reply names. Its byte holds whatever was
    /// written last: an effect id when the device's own profile set it, the
    /// position in the zone's list when the host did (seen on the G502).
    fn effect_of(&self, v: u8) -> Option<Effect> {
        let id = match self.ids.get(v as usize) {
            Some(&id) => id,
            None => v as u16,
        };
        LED_EFFECTS.iter().find(|e| e.1 == id).map(|e| e.0)
    }
}

/// What was last set on a zone (all a write-only device can report), and
/// the colour kept while the effect shows none.
#[derive(Default, Clone, Copy)]
struct ZoneState {
    effect: Option<Effect>,
    color: Option<[u8; 3]>,
    brightness: Option<i64>,
}

/// Zones are named by their 0x8070 location (Solaar: 1 Primary, 2 Logo).
fn light_zone(location: u16, kind: DeviceKind) -> Option<Zone> {
    match (location, kind) {
        (1, DeviceKind::Keyboard) => Some(zone!("backlight", "Backlight")),
        (1, _) => Some(zone!("main", "Main lighting")),
        (2, _) => Some(zone!("logo", "Logo lighting")),
        _ => None,
    }
}

/// Read the zones of 0x8070: getInfo (fn 0) gives the zone count,
/// getZoneInfo (fn 1) each zone's location and effect count,
/// getZoneEffectInfo (fn 2) each effect's id.
fn open_lights(link: &mut Link, index: u8, kind: DeviceKind, pid: u16) -> Result<Lights> {
    let count = link.call(index, 0, &[], CALL_TIMEOUT)?[0];
    let mut zones = Vec::new();
    for number in 0..count {
        let z = link.call(index, 1, &[number, 0xFF, 0x00], CALL_TIMEOUT)?;
        let location = u16::from_be_bytes([z[1], z[2]]);
        let Some(zone) = light_zone(location, kind) else {
            continue;
        };
        let mut ids = Vec::new();
        for e in 0..z[3] {
            let r = link.call(index, 2, &[number, e, 0x00], CALL_TIMEOUT)?;
            ids.push(u16::from_be_bytes([r[2], r[3]]));
        }
        let offered: Vec<Effect> = LED_EFFECTS
            .iter()
            .filter(|e| ids.contains(&e.1))
            .map(|e| e.0)
            .collect();
        if offered.len() > 1 {
            zones.push(LightZone {
                zone,
                number,
                ids,
                offered,
            });
        }
    }
    let readable = match zones.first() {
        Some(z) => link.call(index, 14, &[z.number], CALL_TIMEOUT).is_ok(),
        None => false,
    };
    Ok(Lights {
        index,
        zones,
        readable,
        white: WHITE_ONLY.contains(&pid),
    })
}

struct LogiDevice {
    info: DeviceInfo,
    link: Link,
    battery: Option<BatteryFeature>,
    dpi: Option<Dpi>,
    lights: Option<Lights>,
    lit: HashMap<u8, ZoneState>,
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

        let lights = match link.feature(COLOR_LED_EFFECTS)? {
            Some(i) => Some(open_lights(&mut link, i, kind, c.product_id)?),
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
            lights,
            lit: HashMap::new(),
        })
    }

    fn dpi(&self) -> Result<Dpi> {
        self.dpi
            .ok_or_else(|| anyhow!("device has no adjustable DPI"))
    }

    /// The lighting zone (position in `lights.zones`) a setting belongs to.
    fn light(&self, id: &str) -> Option<(usize, Part)> {
        let lights = self.lights.as_ref()?;
        lights
            .zones
            .iter()
            .enumerate()
            .find_map(|(i, z)| z.zone.part(id).map(|p| (i, p)))
    }

    /// A zone's effect and colour as the device reports them (function 14:
    /// `zone, effect, 10 parameter bytes`); the colour is remembered.
    fn read_light(&mut self, zi: usize) -> Result<(Effect, Option<[u8; 3]>)> {
        let lights = self.lights.as_ref().expect("lights");
        let (index, z) = (lights.index, &lights.zones[zi]);
        let number = z.number;
        let r = self.link.call(index, 14, &[number], CALL_TIMEOUT)?;
        let Some(effect) = z.effect_of(r[1]) else {
            bail!(
                "the device shows an effect OpenPeriph doesn't know ({:#04x})",
                r[1]
            );
        };
        let color = effect.uses_color().then(|| [r[2], r[3], r[4]]);
        let state = self.lit.entry(number).or_default();
        state.effect = Some(effect);
        if color.is_some() {
            state.color = color;
        }
        Ok((effect, color))
    }

    /// Set a zone's effect (function 3: `zone, position, 10 parameter bytes,
    /// persistence`; position in the zone's effect list, not the effect id).
    fn write_light(&mut self, zi: usize, effect: Effect, [r, g, b]: [u8; 3]) -> Result<()> {
        let lights = self.lights.as_ref().expect("lights");
        let (index, z) = (lights.index, &lights.zones[zi]);
        let Some(position) = z.position(effect) else {
            bail!("this zone has no {} effect", effect.name());
        };
        let mut p = [0u8; 13];
        p[0] = z.number;
        p[1] = position;
        let params = &mut p[2..12];
        match effect {
            Effect::Off => {}
            Effect::Static => params[..3].copy_from_slice(&[r, g, b]),
            Effect::Breathing => {
                params[..3].copy_from_slice(&[r, g, b]);
                params[3..5].copy_from_slice(&BREATHING_PERIOD_MS.to_be_bytes());
                params[6] = 100;
            }
            Effect::Spectrum => {
                params[5..7].copy_from_slice(&SPECTRUM_PERIOD_MS.to_be_bytes());
                params[7] = 100;
            }
        }
        p[12] = 0x01;
        let number = z.number;
        self.link.call(index, 3, &p, CALL_TIMEOUT)?;
        let state = self.lit.entry(number).or_default();
        state.effect = Some(effect);
        Ok(())
    }

    /// The colour a zone's effect is drawn in: on a white-only device, the
    /// white level of its brightness; otherwise the colour last seen or set,
    /// else white.
    fn color_of(&mut self, zi: usize) -> Result<[u8; 3]> {
        let lights = self.lights.as_ref().expect("lights");
        let (white, readable, number) = (lights.white, lights.readable, lights.zones[zi].number);
        let state = self.lit.get(&number).copied().unwrap_or_default();
        if white {
            let level = lighting::percent_to_byte(state.brightness.unwrap_or(100));
            return Ok([level; 3]);
        }
        if let Some(c) = state.color {
            return Ok(c);
        }
        if readable {
            if let (_, Some(c)) = self.read_light(zi)? {
                return Ok(c);
            }
        }
        Ok([0xFF; 3])
    }

    fn get_light(&mut self, zi: usize, part: Part) -> Result<Value> {
        let lights = self.lights.as_ref().expect("lights");
        let number = lights.zones[zi].number;
        if lights.readable && part != Part::Brightness {
            let (effect, color) = self.read_light(zi)?;
            return Ok(match part {
                Part::Effect => Value::Text(effect.name().into()),
                _ => Value::Color(
                    color
                        .or(self.lit.get(&number).and_then(|s| s.color))
                        .unwrap_or([0xFF; 3]),
                ),
            });
        }
        // Write-only: what was last set.
        let state = self.lit.get(&number).copied().unwrap_or_default();
        let value = match part {
            Part::Effect => state.effect.map(|e| Value::Text(e.name().into())),
            Part::Color => state.color.map(Value::Color),
            Part::Brightness => state.brightness.map(Value::Int),
        };
        value.ok_or_else(|| anyhow!("the device does not report this; set it once"))
    }

    fn set_light(&mut self, zi: usize, part: Part, value: Value) -> Result<()> {
        let lights = self.lights.as_ref().expect("lights");
        let readable = lights.readable;
        let offered = lights.zones[zi].offered.clone();
        match (part, value) {
            (Part::Effect, v) => {
                let effect = Effect::parse(&v, &offered)?;
                let color = self.color_of(zi)?;
                self.write_light(zi, effect, color)
            }
            (Part::Color, Value::Color(c)) => self.redraw(zi, readable, |s| s.color = Some(c)),
            (Part::Brightness, Value::Int(p)) => {
                self.redraw(zi, readable, |s| s.brightness = Some(p.clamp(0, 100)))
            }
            (_, v) => bail!("can't set lighting to {v}"),
        }
    }

    /// Store a new colour or brightness and show it at once if the current
    /// effect uses it; otherwise it is kept for when one that does is
    /// picked. The effect is read first: the read also notes the device's
    /// colour, which the new one must replace.
    fn redraw(
        &mut self,
        zi: usize,
        readable: bool,
        update: impl FnOnce(&mut ZoneState),
    ) -> Result<()> {
        let number = self.lights.as_ref().expect("lights").zones[zi].number;
        let effect = if readable {
            Some(self.read_light(zi)?.0)
        } else {
            self.lit.get(&number).and_then(|s| s.effect)
        };
        update(self.lit.entry(number).or_default());
        match effect {
            Some(e) if e.uses_color() => {
                let color = self.color_of(zi)?;
                self.write_light(zi, e, color)
            }
            _ => Ok(()),
        }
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
        let mut all = self.dpi_settings();
        if let Some(l) = &self.lights {
            for z in &l.zones {
                // White-only: brightness (the white level), no colour.
                // Colour devices: colour, and no brightness of their own.
                let rows = lighting::settings(z.zone, &z.offered, l.white)
                    .into_iter()
                    .filter(|d| !(l.white && d.id == z.zone.color));
                all.extend(rows.map(|d| if l.readable { d } else { d.write_only() }));
            }
        }
        all
    }

    fn get(&mut self, id: &str) -> Result<Value> {
        if let Some((zi, part)) = self.light(id) {
            return self.get_light(zi, part);
        }
        self.get_dpi(id)
    }

    fn set(&mut self, id: &str, value: Value) -> Result<()> {
        if let Some((zi, part)) = self.light(id) {
            return self.set_light(zi, part, value);
        }
        self.set_dpi(id, value)
    }
}

impl LogiDevice {
    fn dpi_settings(&self) -> Vec<SettingDescriptor> {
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

    fn get_dpi(&mut self, id: &str) -> Result<Value> {
        match id {
            "dpi" => {
                let d = self.dpi()?;
                let r = self.link.call(d.index, 2, &[0], CALL_TIMEOUT)?;
                Ok(Value::Int(u16::from_be_bytes([r[1], r[2]]) as i64))
            }
            _ => bail!("unknown setting '{id}'"),
        }
    }

    fn set_dpi(&mut self, id: &str, value: Value) -> Result<()> {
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

#[cfg(target_arch = "wasm32")]
openperiph_module_sdk::export_module!(HidppModule);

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
        Box::new(HidppModule::default())
    }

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
W 11 01 00 0a 80 70 -> 11 01 00 0a 00 ..20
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
        module().discover(&host).unwrap()
    }

    /// Replay a real capture on one candidate interface.
    fn discover_real(fixture: &str, pid: u16, page: u16, usage: u16) -> Vec<Box<dyn Device>> {
        let host = ScriptedBackend::new()
            .with_device("d", ScriptedHid::from_fixture(fixture).unwrap())
            .into_host(vec![candidate("d", VENDOR, pid, page, usage)]);
        module().discover(&host).unwrap()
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
        // Two lighting zones (location 1 main, 2 logo), read back. Zone 0
        // was set by the mouse's own profile (effect id 0x0A), zone 1 by
        // OpenPeriph (position 2 in its list): both are breathing.
        let ids: Vec<_> = m.settings().iter().map(|s| (s.id, s.write_only)).collect();
        assert_eq!(
            ids,
            [
                ("dpi", false),
                ("main_effect", false),
                ("main_color", false),
                ("logo_effect", false),
                ("logo_color", false),
            ]
        );
        let breathing = Value::Text("Breathing".into());
        let cyan = Value::Color([0x00, 0xDC, 0xFF]);
        assert_eq!(m.get("main_effect").unwrap(), breathing);
        assert_eq!(m.get("main_color").unwrap(), cyan);
        assert_eq!(m.get("logo_effect").unwrap(), breathing);
        assert_eq!(m.get("logo_color").unwrap(), cyan);
    }

    fn g502(more: &str) -> Box<dyn Device> {
        // The capture without its reads after discovery.
        let fixture = include_str!("../fixtures/g502-hero-wired.txt");
        let discovery: String = fixture
            .lines()
            .take_while(|l| !l.starts_with("W 11 ff 0a 2a"))
            .map(|l| format!("{l}\n"))
            .collect();
        discover_real(&format!("{discovery}{more}"), 0xC08B, 0xFF00, 0x0002).remove(0)
    }

    #[test]
    fn g502_colour_change_redraws_the_breathing_effect() {
        // Breathing logo: a new colour is written at once, with the
        // breathing period (4000 ms) and intensity 100.
        let mut m = g502(
            "\
W 11 ff 02 ea 01 -> 11 ff 02 ea 01 02 00 dc ff 1f 40 ..20
W 11 ff 02 3a 01 02 ff 00 00 0f a0 00 64 00 00 00 01 -> 11 ff 02 3a ..20
W 11 ff 02 3a 01 03 00 00 00 00 00 27 10 64 00 00 01 -> 11 ff 02 3a ..20
",
        );
        m.set("logo_color", Value::Color([0xFF, 0, 0])).unwrap();
        // Spectrum is position 3 in the zone's list.
        m.set("logo_effect", Value::Text("Spectrum".into()))
            .unwrap();
    }

    #[test]
    fn real_capture_g610_keyboard_on_ff43() {
        // Recorded with `openperiph capture 046d:c333`: HID++ on page 0xFF43.
        // The keyboard can't report its lighting (function 14 → error 7),
        // and is white-only: brightness instead of colour.
        let mut devs = discover_real(
            include_str!("../fixtures/g610-keyboard.txt"),
            0xC333,
            0xFF43,
            0x0602,
        );
        assert_eq!(devs.len(), 1);
        let k = &mut devs[0];
        assert_eq!(k.info().name, "Logitech Gaming Keyboard G610");
        assert_eq!(k.info().kind, DeviceKind::Keyboard);
        let ids: Vec<_> = k.settings().iter().map(|s| (s.id, s.write_only)).collect();
        assert_eq!(
            ids,
            [
                ("backlight_effect", true),
                ("backlight_brightness", true),
                ("logo_effect", true),
                ("logo_brightness", true),
            ]
        );
        match &k.settings()[0].kind {
            SettingKind::Choice(o) => assert_eq!(o, &["Off", "Static", "Breathing"]),
            other => panic!("{other:?}"),
        }
        assert!(k.get("backlight_effect").is_err(), "unknown until set");
    }

    #[test]
    fn g610_brightness_is_the_white_level() {
        let fixture = format!(
            "{}{}",
            include_str!("../fixtures/g610-keyboard.txt"),
            // 19 % = white level 0x30 (as tried on the dev machine)
            "W 11 ff 0d 3a 00 01 30 30 30 00 00 00 00 00 00 00 01 -> 11 ff 0d 3a ..20\n\
             W 11 ff 0d 3a 00 01 ff ff ff 00 00 00 00 00 00 00 01 -> 11 ff 0d 3a ..20\n",
        );
        let mut k = discover_real(&fixture, 0xC333, 0xFF43, 0x0602).remove(0);
        // No effect known yet: brightness is kept, nothing written.
        k.set("backlight_brightness", Value::Int(19)).unwrap();
        k.set("backlight_effect", Value::Text("Static".into()))
            .unwrap();
        assert_eq!(k.get("backlight_brightness").unwrap(), Value::Int(19));
        assert_eq!(
            k.get("backlight_effect").unwrap(),
            Value::Text("Static".into())
        );
        // Changing brightness under Static redraws it.
        k.set("backlight_brightness", Value::Int(100)).unwrap();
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
