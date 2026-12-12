//! Razer mice: Basilisk V3 Pro (wired and wireless receiver).
//!
//! Razer devices take 90-byte feature reports on the mouse interface:
//!
//! ```text
//! 0 status   1 transaction id   2-3 remaining packets   4 protocol type
//! 5 data size   6 command class   7 command id   8..88 arguments
//! 88 checksum (XOR of bytes 2..88)   89 reserved
//! ```
//!
//! The host sends a request, then reads the same report back with the
//! answer and a status byte. Protocol facts come from openrazer (GPL-2.0),
//! used as documentation only; this code is our own.

use std::time::Duration;

use std::collections::HashMap;

mod buttons;
use buttons::{Button, Record};

use anyhow::{bail, Result};
use openperiph_core::clock;
use openperiph_core::lighting::{self, Effect, Part, Zone};
use openperiph_core::{
    zone, Battery, Device, DeviceInfo, DeviceKind, HidFilter, HidHost, HidTransport, Manifest,
    Module, SettingDescriptor, SettingKind, Value,
};

const VENDOR: u16 = 0x1532;
const REPORT_LEN: usize = 90;

// Status byte of a reply.
const STATUS_BUSY: u8 = 0x01;
const STATUS_OK: u8 = 0x02;
const STATUS_FAILED: u8 = 0x03;
const STATUS_TIMEOUT: u8 = 0x04;
const STATUS_UNSUPPORTED: u8 = 0x05;

/// Store settings in the device's working memory (survives until power off).
/// For DPI and stages this byte is really the on-board profile id, and 1 is
/// the factory profile; see [`Mouse::profile`].
const VARSTORE: u8 = 0x01;
/// The most on-board profiles a Razer mouse keeps.
const MAX_PROFILES: u8 = 5;

struct Model {
    product_id: u16,
    name: &'static str,
    transaction_id: u8,
    dpi_max: i64,
    lights: &'static [Light],
    /// Buttons that can be mapped (on-board, both layers).
    buttons: &'static [Button],
}

const MODELS: &[Model] = &[
    Model {
        product_id: 0x00AA,
        name: "Basilisk V3 Pro (wired)",
        transaction_id: 0x1F,
        dpi_max: 30_000,
        lights: BASILISK_V3_PRO_LIGHTS,
        buttons: buttons::BASILISK_V3_PRO_BUTTONS,
    },
    Model {
        product_id: 0x00AB,
        name: "Basilisk V3 Pro",
        transaction_id: 0x1F,
        dpi_max: 30_000,
        lights: BASILISK_V3_PRO_LIGHTS,
        buttons: buttons::BASILISK_V3_PRO_BUTTONS,
    },
];

/// A lighting zone and the LED id the extended matrix commands (class 0x0F)
/// address it by.
struct Light {
    zone: Zone,
    led: u8,
}

/// Checked on the Basilisk V3 Pro (00ab): these three LED ids answer the
/// brightness and effect reads; 0x00 (the whole mouse, which openrazer
/// uses) and the other ids fail.
const BASILISK_V3_PRO_LIGHTS: &[Light] = &[
    Light {
        zone: zone!("logo", "Logo lighting"),
        led: 0x04,
    },
    Light {
        zone: zone!("scroll_wheel", "Scroll wheel lighting"),
        led: 0x01,
    },
    Light {
        zone: zone!("underglow", "Underglow lighting"),
        led: 0x0A,
    },
];

/// Extended matrix effect codes (0x0F/0x02 sets, 0x0F/0x82 reads back the
/// same layout): `<store> <led> <effect> <a> <b> <colours> <r> <g> <b>`.
/// Breathing works on the Basilisk V3 Pro, though openrazer doesn't offer it.
const EFFECTS: &[(Effect, u8)] = &[
    (Effect::Off, 0x00),
    (Effect::Static, 0x01),
    (Effect::Breathing, 0x02),
    (Effect::Spectrum, 0x03),
];

/// Colour shown for a zone whose effect has none, until one is known.
const DEFAULT_COLOR: [u8; 3] = [0xFF, 0xFF, 0xFF];

/// The DPI button steps through at most this many stored stages.
const MAX_STAGES: usize = 5;
/// "1".."5", for the stage count and current stage choices.
const STAGE_NAMES: [&str; MAX_STAGES] = ["1", "2", "3", "4", "5"];
/// Ids of the stage DPI rows, and the stage counts that show each one.
const STAGE_IDS: [&str; MAX_STAGES] = [
    "dpi_stage_1",
    "dpi_stage_2",
    "dpi_stage_3",
    "dpi_stage_4",
    "dpi_stage_5",
];
const STAGE_LABELS: [&str; MAX_STAGES] = ["Stage 1", "Stage 2", "Stage 3", "Stage 4", "Stage 5"];
/// A value for stages the mouse doesn't use yet (Razer's own defaults),
/// until one is read or set.
const STAGE_DEFAULTS: [u16; MAX_STAGES] = [400, 800, 1600, 3200, 6400];

/// The DPI stages (commands 0x04/0x86 reads, 0x04/0x06 writes, both 0x26
/// bytes): `<store> <current> <count>`, then per stage
/// `<number> <x hi> <x lo> <y hi> <y lo> 00 00`. Stage numbers and the
/// current stage count from 1.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Stages {
    /// 1..=count.
    current: u8,
    /// 1..=MAX_STAGES.
    count: u8,
    /// All five: the ones past `count` keep their value for when the
    /// count goes up again.
    dpi: [u16; MAX_STAGES],
}

impl Stages {
    fn parse(a: &[u8; 80], known: [u16; MAX_STAGES]) -> Result<Self> {
        let count = a[2];
        if count == 0 || count as usize > MAX_STAGES {
            bail!("the mouse reports {count} DPI stages");
        }
        let mut dpi = known;
        for (i, d) in dpi.iter_mut().enumerate().take(count as usize) {
            let at = 3 + 7 * i;
            *d = u16::from_be_bytes([a[at + 1], a[at + 2]]);
        }
        Ok(Self {
            current: a[1].clamp(1, count),
            count,
            dpi,
        })
    }

    fn args(&self, profile: u8) -> Vec<u8> {
        let mut out = vec![profile, self.current, self.count];
        for (i, d) in self.dpi.iter().take(self.count as usize).enumerate() {
            let [hi, lo] = d.to_be_bytes();
            out.extend_from_slice(&[i as u8 + 1, hi, lo, hi, lo, 0, 0]);
        }
        out
    }
}

/// "3" → 3, within 1..=MAX_STAGES.
fn stage_number(v: &Value) -> Result<u8> {
    match v {
        Value::Text(t) => match STAGE_NAMES.iter().position(|n| n == t) {
            Some(i) => Ok(i as u8 + 1),
            None => bail!("expected a stage from 1 to {MAX_STAGES}"),
        },
        v => bail!("expected a stage number, not {v}"),
    }
}

/// Polling rate codes for command 0x00/0x85.
const POLLING: &[(u8, &str)] = &[(0x08, "125 Hz"), (0x02, "500 Hz"), (0x01, "1000 Hz")];

/// Scroll wheel modes (02/94 reads, 02/14 writes `01 <mode>`).
const SCROLL_MODES: &[(u8, &str)] = &[(0x00, "Tactile"), (0x01, "Free-spin")];
const TACTILE: &[&str] = &["Tactile"];

/// The two button layers. Hypershift: what buttons do while the button set
/// to Hypershift is held.
const LAYERS: [&str; 2] = ["Standard", "Hypershift"];
const STANDARD: &[&str] = &["Standard"];
const HYPERSHIFT: &[&str] = &["Hypershift"];

/// The colour the mouse flashes for each on-board profile slot when you
/// switch to it (fixed by the firmware; Synapse shows the same dots).
/// Slot 1 is the factory profile.
const SLOT_COLORS: [&str; MAX_PROFILES as usize] = ["white", "red", "green", "blue", "cyan"];

/// The menu entry of on-board profile `id`: its name (stored in the mouse
/// by Synapse; the factory profile has none) and its colour.
fn profile_label(id: u8, name: &str) -> String {
    let color = SLOT_COLORS[(id.clamp(1, MAX_PROFILES) - 1) as usize];
    if name.is_empty() {
        format!("Profile {id} ({color})")
    } else {
        format!("{name} ({color})")
    }
}

/// The name in a profile name reply (05/88): `<id> <offset> <size>` then
/// the name area, a 16-byte GUID followed by the name.
fn parse_profile_name(a: &[u8; 80]) -> String {
    let area = &a[5..];
    let size = u16::from_be_bytes([a[3], a[4]]) as usize;
    let bytes: &[u8] = if (17..=area.len()).contains(&size) {
        &area[16..size]
    } else {
        // No size: the name runs to the first zero after the GUID.
        let guid = area[..16].iter().any(|b| !(0x20..=0x7E).contains(b));
        let rest = if guid { &area[16..] } else { area };
        let end = rest.iter().position(|b| *b == 0).unwrap_or(rest.len());
        &rest[..end]
    };
    bytes
        .iter()
        .take_while(|b| **b != 0)
        .filter(|b| (0x20..=0x7E).contains(*b))
        .map(|b| *b as char)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// How long a mapping table read stays good: one UI refresh reads all
/// 25 button rows, which share two table reads.
const MAPPING_FRESH: Duration = Duration::from_secs(2);

pub struct RazerModule {
    manifest: Manifest,
    /// Time the device needs before its answer is ready (0 in tests).
    delay: Duration,
}

impl Default for RazerModule {
    fn default() -> Self {
        Self {
            manifest: Manifest {
                id: "razer",
                name: "Razer",
                description:
                    "Razer mice: battery, DPI and stages, polling rate, scroll modes, Hypershift buttons, power, lighting",
                hid: vec![HidFilter {
                    vendor_id: Some(VENDOR),
                    usage_page: Some(0x0001),
                    usage: Some(0x0002),
                    ..Default::default()
                }],
                ddc: false,
            },
            delay: Duration::from_millis(5),
        }
    }
}

impl Module for RazerModule {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn discover(&self, host: &HidHost) -> Result<Vec<Box<dyn Device>>> {
        let mut out: Vec<Box<dyn Device>> = Vec::new();
        for c in host.candidates_for(&self.manifest) {
            // The control channel is on interface 0; other mouse collections
            // of the same receiver don't declare the 90-byte feature report.
            if c.interface_number != 0 {
                continue;
            }
            let Some(model) = MODELS.iter().find(|m| m.product_id == c.product_id) else {
                continue;
            };
            let Ok(hid) = host.open_for(&self.manifest, c) else {
                continue;
            };
            out.push(Box::new(Mouse {
                info: DeviceInfo {
                    id: format!(
                        "razer:{:04x}:{:04x}:{}",
                        c.vendor_id,
                        c.product_id,
                        c.serial.as_deref().unwrap_or("0")
                    ),
                    name: format!("Razer {}", model.name),
                    manufacturer: Some("Razer".into()),
                    kind: DeviceKind::Mouse,
                    module: "razer",
                    usb_id: Some((c.vendor_id, c.product_id)),
                },
                hid,
                model,
                delay: self.delay,
                colors: HashMap::new(),
                stages: STAGE_DEFAULTS,
                profile: None,
                profiles_supported: true,
                onboard: Vec::new(),
                onboard_stale: true,
                layer: 0,
                mappings: HashMap::new(),
            }));
        }
        Ok(out)
    }
}

struct Mouse {
    info: DeviceInfo,
    hid: Box<dyn HidTransport>,
    model: &'static Model,
    /// Time the device needs before its answer is ready (0 in tests).
    delay: Duration,
    /// Last colour of each zone, by LED id. The mouse reports no colour
    /// while the effect shows none (off, spectrum); the colour is kept for
    /// when Static or Breathing comes back.
    colors: HashMap<u8, [u8; 3]>,
    /// Last known DPI of every stage, also those past the mouse's count.
    stages: [u16; MAX_STAGES],
    /// The active on-board profile, as last read (see [`Mouse::profile`]).
    profile: Option<u8>,
    /// False once the mouse said it has no profile command.
    profiles_supported: bool,
    /// The on-board profiles the mouse has (05/81), with their menu
    /// entries. Empty until read.
    onboard: Vec<(u8, String)>,
    /// Read the list again (a profile we don't know became active).
    onboard_stale: bool,
    /// The button layer shown (0 Standard, 1 Hypershift): only picks which
    /// rows the UI shows, nothing on the mouse.
    layer: u8,
    /// Mapping tables by (profile, layer), with when they were read.
    mappings: HashMap<(u8, u8), (Duration, HashMap<u8, Record>)>,
}

/// Build a request; `buf[0]` is the (unused) report id.
fn request(transaction_id: u8, class: u8, id: u8, size: u8, args: &[u8]) -> [u8; REPORT_LEN + 1] {
    let mut buf = [0u8; REPORT_LEN + 1];
    let r = &mut buf[1..];
    r[1] = transaction_id;
    r[5] = size;
    r[6] = class;
    r[7] = id;
    r[8..8 + args.len()].copy_from_slice(args);
    r[88] = checksum(r);
    buf
}

fn checksum(report: &[u8]) -> u8 {
    report[2..88].iter().fold(0, |a, b| a ^ b)
}

impl Mouse {
    /// Send a command and return the 80 argument bytes of the answer.
    fn command(&mut self, class: u8, id: u8, size: u8, args: &[u8]) -> Result<[u8; 80]> {
        let req = request(self.model.transaction_id, class, id, size, args);
        self.hid.send_feature_report(&req)?;
        for _ in 0..10 {
            clock::sleep(self.delay);
            let mut buf = [0u8; REPORT_LEN + 1];
            let n = self.hid.get_feature_report(&mut buf)?;
            if n < REPORT_LEN {
                bail!("short reply ({n} bytes)");
            }
            let r = &buf[1..];
            match r[0] {
                STATUS_BUSY => continue,
                STATUS_OK => {}
                STATUS_TIMEOUT => bail!("mouse did not answer (asleep or out of range)"),
                STATUS_UNSUPPORTED => bail!("command {class:02x}/{id:02x} not supported"),
                STATUS_FAILED => bail!("command {class:02x}/{id:02x} failed"),
                other => bail!("unexpected status {other:#04x}"),
            }
            if r[6] != class || r[7] != id {
                bail!("reply is for command {:02x}/{:02x}", r[6], r[7]);
            }
            let mut out = [0u8; 80];
            out.copy_from_slice(&r[8..88]);
            return Ok(out);
        }
        bail!("mouse stayed busy")
    }

    /// The active on-board profile (command 0x05/0x84), read again.
    ///
    /// DPI and the stages live in a table per on-board profile, picked by
    /// the first argument of 0x04/0x85, 0x04/0x86, 0x04/0x05 and 0x04/0x06.
    /// Profile 1 is the factory one; Synapse adds more (the dev machine's Basilisk
    /// has 1 and 2) and the mouse's profile button switches between them.
    /// Writing profile 1 while profile 2 is active changes nothing you can
    /// feel, so every DPI command names the active profile. Lighting is
    /// device-wide and keeps [`VARSTORE`]. Mice without the command, or
    /// with an answer outside 1..=5, use profile 1 as before.
    fn refresh_profile(&mut self) -> u8 {
        let mut id = VARSTORE;
        if self.profiles_supported {
            match self.command(0x05, 0x84, 0x01, &[]) {
                Ok(a) if (1..=MAX_PROFILES).contains(&a[0]) => {
                    id = a[0];
                    if !self.onboard.iter().any(|(p, _)| *p == id) {
                        self.onboard_stale = true;
                    }
                }
                Ok(_) => {}
                Err(e) if e.to_string().contains("not supported") => {
                    self.profiles_supported = false
                }
                // Asleep or busy: keep the last one we knew.
                Err(_) => id = self.profile.unwrap_or(VARSTORE),
            }
        }
        self.profile = Some(id);
        id
    }

    /// The active profile as last read; read it if it never was. The DPI
    /// is polled while you're busy, so it reuses the profile that the
    /// stage read (polled with it) refreshed.
    fn profile(&mut self) -> u8 {
        match self.profile {
            Some(p) => p,
            None => self.refresh_profile(),
        }
    }

    /// Read which on-board profiles the mouse has (05/81: `<max> <id>…`)
    /// and their names (05/88). Synapse creates them; a mouse fresh from
    /// the factory has only profile 1.
    fn read_onboard(&mut self) -> Result<()> {
        let a = self.command(0x05, 0x81, 0x50, &[])?;
        let ids: Vec<u8> = a[1..]
            .iter()
            .take_while(|id| **id != 0)
            .copied()
            .filter(|id| (1..=MAX_PROFILES).contains(id))
            .collect();
        if ids.is_empty() {
            bail!("the mouse lists no on-board profiles");
        }
        let mut list = Vec::new();
        for id in ids {
            // Profile 1 has no name area.
            let name = if id == 1 {
                String::new()
            } else {
                self.command(0x05, 0x88, 0x50, &[id, 0, 0, 0, 0xFA])
                    .map(|a| parse_profile_name(&a))
                    .unwrap_or_default()
            };
            list.push((id, profile_label(id, &name)));
        }
        self.onboard = list;
        self.onboard_stale = false;
        Ok(())
    }

    /// The on-board profile list, read if it isn't known or is stale.
    /// Asleep: the last list, or none.
    fn onboard(&mut self) -> &[(u8, String)] {
        if self.onboard_stale && self.profiles_supported {
            if let Err(e) = self.read_onboard() {
                if e.to_string().contains("not supported") {
                    self.onboard_stale = false;
                }
            }
        }
        &self.onboard
    }

    /// The menu entry of profile `id`.
    fn onboard_label(&mut self, id: u8) -> String {
        self.onboard()
            .iter()
            .find(|(p, _)| *p == id)
            .map_or_else(|| profile_label(id, ""), |(_, l)| l.clone())
    }

    fn dpi(&mut self) -> Result<u16> {
        let p = self.profile();
        let a = self.command(0x04, 0x85, 0x07, &[p])?;
        Ok(u16::from_be_bytes([a[1], a[2]]))
    }

    fn read_stages(&mut self) -> Result<Stages> {
        let p = self.refresh_profile();
        let a = self.command(0x04, 0x86, 0x26, &[p])?;
        let s = Stages::parse(&a, self.stages)?;
        self.stages = s.dpi;
        Ok(s)
    }

    fn write_stages(&mut self, s: &Stages) -> Result<()> {
        let p = self.profile();
        self.command(0x04, 0x06, 0x26, &s.args(p))?;
        self.stages = s.dpi;
        Ok(())
    }

    /// Write the stages without moving the current DPI: the mouse sets it
    /// to the current stage's on every stage write (checked on the
    /// Basilisk V3 Pro), and editing stage 4 shouldn't change the pointer
    /// speed someone set.
    fn write_stages_keeping_dpi(&mut self, s: &Stages) -> Result<()> {
        let dpi = self.dpi()?;
        self.write_stages(s)?;
        if self.dpi()? != dpi {
            self.write_dpi(dpi)?;
        }
        Ok(())
    }

    fn write_dpi(&mut self, dpi: u16) -> Result<()> {
        let [hi, lo] = dpi.to_be_bytes();
        let p = self.profile();
        self.command(0x04, 0x05, 0x07, &[p, hi, lo, hi, lo, 0, 0])?;
        Ok(())
    }

    /// The mapping table of one layer of a profile, by button id. Reads
    /// pages until one comes back short of a full page.
    fn mapping_table(&mut self, profile: u8, layer: u8) -> Result<HashMap<u8, Record>> {
        if let Some((at, table)) = self.mappings.get(&(profile, layer)) {
            if clock::now().saturating_sub(*at) < MAPPING_FRESH {
                return Ok(table.clone());
            }
        }
        let mut table = HashMap::new();
        let mut offset = 0u8;
        for _ in 0..4 {
            let a = self.command(0x02, 0x8E, 0x50, &[profile, layer, offset])?;
            let page = buttons::parse_page(&a);
            let n = page.len();
            table.extend(page);
            if n < buttons::PER_PAGE {
                break;
            }
            offset += n as u8;
        }
        self.mappings
            .insert((profile, layer), (clock::now(), table.clone()));
        Ok(table)
    }

    /// A button setting: (button id, layer).
    fn button(&self, id: &str) -> Option<(u8, u8)> {
        self.model.buttons.iter().find_map(|b| {
            if b.standard == Some(id) {
                Some((b.id, 0))
            } else if b.hypershift == id {
                Some((b.id, 1))
            } else {
                None
            }
        })
    }

    fn get_button(&mut self, button: u8, layer: u8) -> Result<Value> {
        let profile = self.refresh_profile();
        let table = self.mapping_table(profile, layer)?;
        let label = match table.get(&button) {
            Some(r) => r.label(),
            // Not listed: the mouse has nothing assigned.
            None => buttons::DISABLED,
        };
        Ok(Value::Text(label.into()))
    }

    fn set_button(&mut self, button: u8, layer: u8, value: Value) -> Result<()> {
        let Value::Text(label) = value else {
            bail!("expected an action, not {value}");
        };
        // The menu entry, or the action's name alone ("Ctrl", as the CLI
        // takes it) when only one category has it.
        let options = buttons::options();
        let label = if options.contains(&label) {
            label
        } else {
            let mut found = options
                .iter()
                .filter(|o| o.split_once(buttons::SEP).is_some_and(|(_, n)| n == label));
            match (found.next(), found.next()) {
                (Some(o), None) => o.clone(),
                _ => bail!("unknown action '{label}'"),
            }
        };
        let profile = self.refresh_profile();
        let Some(args) = buttons::write_args(profile, button, layer, &label) else {
            // Other: keep what is there.
            return Ok(());
        };
        self.command(0x02, 0x0C, args.len() as u8, &args)?;
        // Read the table again next time: the mouse is the reference.
        self.mappings.remove(&(profile, layer));
        Ok(())
    }

    /// The lighting zone a setting belongs to.
    fn light(&self, id: &str) -> Option<(u8, Part)> {
        self.model
            .lights
            .iter()
            .find_map(|l| l.zone.part(id).map(|p| (l.led, p)))
    }

    /// A zone's effect, and its colour if the effect shows one (which is
    /// then remembered).
    fn read_effect(&mut self, led: u8) -> Result<(Effect, Option<[u8; 3]>)> {
        let a = self.command(0x0F, 0x82, 0x0C, &[VARSTORE, led])?;
        let Some(&(effect, _)) = EFFECTS.iter().find(|e| e.1 == a[2]) else {
            bail!(
                "the mouse shows an effect OpenPeriph doesn't know ({:#04x})",
                a[2]
            );
        };
        let color = effect.uses_color().then(|| [a[6], a[7], a[8]]);
        if let Some(c) = color {
            self.colors.insert(led, c);
        }
        Ok((effect, color))
    }

    fn write_effect(&mut self, led: u8, effect: Effect, [r, g, b]: [u8; 3]) -> Result<()> {
        let code = EFFECTS.iter().find(|e| e.0 == effect).map_or(0, |e| e.1);
        match effect {
            Effect::Static => self.command(
                0x0F,
                0x02,
                0x09,
                &[VARSTORE, led, code, 0x00, 0x00, 0x01, r, g, b],
            )?,
            Effect::Breathing => self.command(
                0x0F,
                0x02,
                0x09,
                &[VARSTORE, led, code, 0x01, 0x00, 0x01, r, g, b],
            )?,
            Effect::Off | Effect::Spectrum => {
                self.command(0x0F, 0x02, 0x06, &[VARSTORE, led, code, 0, 0, 0])?
            }
        };
        Ok(())
    }

    /// The colour a zone uses next: the one last seen or set, else the
    /// mouse's own if its effect shows one, else white.
    fn color_of(&mut self, led: u8) -> Result<[u8; 3]> {
        if let Some(c) = self.colors.get(&led) {
            return Ok(*c);
        }
        Ok(self.read_effect(led)?.1.unwrap_or(DEFAULT_COLOR))
    }

    fn get_light(&mut self, led: u8, part: Part) -> Result<Value> {
        Ok(match part {
            Part::Effect => Value::Text(self.read_effect(led)?.0.name().into()),
            Part::Color => Value::Color(match self.read_effect(led)?.1 {
                Some(c) => c,
                None => self.colors.get(&led).copied().unwrap_or(DEFAULT_COLOR),
            }),
            Part::Brightness => {
                let a = self.command(0x0F, 0x84, 0x03, &[VARSTORE, led])?;
                Value::Int(lighting::byte_to_percent(a[2]))
            }
        })
    }

    fn set_light(&mut self, led: u8, part: Part, value: Value) -> Result<()> {
        match (part, value) {
            (Part::Effect, v) => {
                let offered: Vec<Effect> = EFFECTS.iter().map(|e| e.0).collect();
                let effect = Effect::parse(&v, &offered)?;
                let color = self.color_of(led)?;
                self.write_effect(led, effect, color)
            }
            // Shown at once by Static and Breathing; otherwise kept until
            // one of them is picked.
            (Part::Color, Value::Color(c)) => {
                // Read first: the read notes the mouse's current colour,
                // which the new one replaces.
                let (effect, _) = self.read_effect(led)?;
                self.colors.insert(led, c);
                if effect.uses_color() {
                    self.write_effect(led, effect, c)?;
                }
                Ok(())
            }
            (Part::Brightness, Value::Int(p)) => {
                let b = lighting::percent_to_byte(p);
                self.command(0x0F, 0x04, 0x03, &[VARSTORE, led, b])?;
                Ok(())
            }
            (_, v) => bail!("can't set lighting to {v}"),
        }
    }
}

impl Device for Mouse {
    /// The DPI button changes DPI on the mouse. On Windows the mouse says so
    /// only on its keyboard and mouse collections, which the OS keeps to
    /// itself (checked with `openperiph listen 1532:00ab` on the Basilisk V3
    /// Pro: nothing arrives), so the service re-reads DPI while you're active.
    ///
    /// The button also moves the current stage, so that is watched too.
    /// The profile button switches on-board profile on the mouse itself.
    fn watched(&self) -> &'static [&'static str] {
        &["dpi", "dpi_stage", "onboard_profile"]
    }

    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn battery(&mut self) -> Result<Option<Battery>> {
        let level = self.command(0x07, 0x80, 0x02, &[])?[1];
        let charging = self.command(0x07, 0x84, 0x02, &[])?[1] != 0;
        Ok(Some(Battery {
            percent: (level as u16 * 100 / 255) as u8,
            charging,
        }))
    }

    fn settings(&self) -> Vec<SettingDescriptor> {
        let offered: Vec<Effect> = EFFECTS.iter().map(|e| e.0).collect();
        let lights = self
            .model
            .lights
            .iter()
            .flat_map(|l| lighting::settings(l.zone, &offered, true));
        // Profiles are put back in this order, and a current stage write
        // moves the DPI to that stage's: so DPI comes after the stages here,
        // and `order` still shows it first in the window.
        let mut all = vec![
            // First, so applying a saved profile switches on-board profile
            // before it writes button mappings into it.
            SettingDescriptor::new(
                "onboard_profile",
                "On-board profile",
                SettingKind::Choice(if self.onboard.is_empty() {
                    // Not read yet: the active one, once known.
                    self.profile
                        .map(|p| vec![profile_label(p, "")])
                        .unwrap_or_default()
                } else {
                    self.onboard.iter().map(|(_, l)| l.clone()).collect()
                }),
            )
            .section("On-board profiles")
            .describe("Stored in the mouse, with the colour it flashes when you switch. Buttons and DPI follow the profile in use")
            .icon("save"),
            SettingDescriptor::new(
                "dpi_stages",
                "DPI stages",
                SettingKind::Choice(STAGE_NAMES.iter().map(|n| n.to_string()).collect()),
            )
            .section("Sensor")
            .describe("The DPI button steps through these"),
        ];
        for (i, (id, label)) in STAGE_IDS.iter().zip(STAGE_LABELS).enumerate() {
            let mut s = SettingDescriptor::new(
                id,
                label,
                SettingKind::Range {
                    min: 100,
                    max: self.model.dpi_max,
                    step: 50,
                },
            )
            .section("Sensor")
            .unit("DPI");
            if i > 0 {
                // Stage n shows for counts n..=5.
                s = s.shown_when("dpi_stages", &STAGE_NAMES[i..]);
            }
            all.push(s);
        }
        all.extend([
            SettingDescriptor::new(
                "dpi_stage",
                "Current stage",
                SettingKind::Choice(STAGE_NAMES.iter().map(|n| n.to_string()).collect()),
            )
            .section("Sensor")
            .describe("Sets DPI to that stage, like pressing the DPI button"),
            SettingDescriptor::new(
                "dpi",
                "DPI",
                SettingKind::Range {
                    min: 100,
                    max: self.model.dpi_max,
                    step: 50,
                },
            )
            .section("Sensor")
            .order(-1)
            .unit("DPI")
            .describe("Pointer speed of the sensor")
            .icon("gauge"),
            SettingDescriptor::new(
                "polling_rate",
                "Polling rate",
                SettingKind::Choice(POLLING.iter().map(|p| p.1.to_string()).collect()),
            )
            .section("Sensor")
            .describe("Higher is smoother and uses more battery")
            .icon("activity"),
            SettingDescriptor::new(
                "scroll_mode",
                "Scrolling mode",
                SettingKind::Choice(SCROLL_MODES.iter().map(|m| m.1.to_string()).collect()),
            )
            .section("Scroll wheel")
            .describe("Tactile steps for precision, Free-spin for speed")
            .icon("mouse"),
            SettingDescriptor::new("smart_reel", "Smart-Reel", SettingKind::Toggle)
                .section("Scroll wheel")
                .describe("Spins free when you flick the wheel, back to steps when it stops")
                .shown_when("scroll_mode", TACTILE),
            SettingDescriptor::new(
                "scroll_acceleration",
                "Scroll acceleration",
                SettingKind::Toggle,
            )
            .section("Scroll wheel")
            .describe("Scrolls further the faster you turn the wheel"),
            SettingDescriptor::new(
                "button_layer",
                "Layer",
                SettingKind::Choice(LAYERS.iter().map(|l| l.to_string()).collect()),
            )
            .section("Buttons")
            .describe("Hypershift: what buttons do while the Hypershift button is held"),
        ]);
        let actions = buttons::options();
        for b in self.model.buttons {
            if let Some(id) = b.standard {
                all.push(
                    SettingDescriptor::new(id, b.label, SettingKind::Choice(actions.clone()))
                        .section("Buttons")
                        .shown_when("button_layer", STANDARD),
                );
            }
        }
        for b in self.model.buttons {
            all.push(
                SettingDescriptor::new(b.hypershift, b.label, SettingKind::Choice(actions.clone()))
                    .section("Buttons")
                    .shown_when("button_layer", HYPERSHIFT),
            );
        }
        all.extend([
            SettingDescriptor::new(
                "sleep_after",
                "Sleep after",
                SettingKind::Range {
                    min: 1,
                    max: 15,
                    step: 1,
                },
            )
            .section("Power")
            .unit("min")
            .describe("Wireless: the mouse sleeps when idle this long")
            .icon("moon"),
            SettingDescriptor::new(
                "low_power_below",
                "Low power mode below",
                SettingKind::Range {
                    min: 5,
                    max: 100,
                    step: 5,
                },
            )
            .section("Power")
            .unit("%")
            .describe("Wireless: dims and saves power when the battery is under this")
            .icon("battery-low"),
        ]);
        all.extend(lights);
        all
    }

    fn get(&mut self, id: &str) -> Result<Value> {
        if let Some((led, part)) = self.light(id) {
            return self.get_light(led, part);
        }
        if let Some((button, layer)) = self.button(id) {
            return self.get_button(button, layer);
        }
        match id {
            "onboard_profile" => {
                let id = self.refresh_profile();
                Ok(Value::Text(self.onboard_label(id)))
            }
            "scroll_mode" => {
                let code = self.command(0x02, 0x94, 0x02, &[VARSTORE])?[1];
                match SCROLL_MODES.iter().find(|m| m.0 == code) {
                    Some(m) => Ok(Value::Text(m.1.into())),
                    None => bail!("unknown scroll mode {code:#04x}"),
                }
            }
            "smart_reel" => Ok(Value::Bool(
                self.command(0x02, 0x97, 0x02, &[VARSTORE])?[1] != 0,
            )),
            "scroll_acceleration" => Ok(Value::Bool(
                self.command(0x02, 0x96, 0x02, &[VARSTORE])?[1] != 0,
            )),
            "button_layer" => Ok(Value::Text(LAYERS[self.layer as usize].into())),
            "sleep_after" => {
                let a = self.command(0x07, 0x83, 0x02, &[])?;
                let secs = u16::from_be_bytes([a[0], a[1]]) as i64;
                Ok(Value::Int(((secs + 30) / 60).clamp(1, 15)))
            }
            "low_power_below" => {
                let b = self.command(0x07, 0x81, 0x01, &[])?[0] as i64;
                // Nearest 5 %, as the slider steps.
                let p = (b * 100 + 127) / 255;
                Ok(Value::Int(((p + 2) / 5 * 5).clamp(5, 100)))
            }
            "dpi" => Ok(Value::Int(self.dpi()? as i64)),
            "dpi_stages" => Ok(Value::Text(
                STAGE_NAMES[self.read_stages()?.count as usize - 1].into(),
            )),
            "dpi_stage" => Ok(Value::Text(
                STAGE_NAMES[self.read_stages()?.current as usize - 1].into(),
            )),
            id if STAGE_IDS.contains(&id) => {
                let i = STAGE_IDS.iter().position(|s| *s == id).unwrap_or(0);
                Ok(Value::Int(self.read_stages()?.dpi[i] as i64))
            }
            "polling_rate" => {
                let code = self.command(0x00, 0x85, 0x01, &[])?[0];
                match POLLING.iter().find(|p| p.0 == code) {
                    Some(p) => Ok(Value::Text(p.1.into())),
                    None => bail!("unknown polling rate code {code:#04x}"),
                }
            }
            _ => bail!("unknown setting '{id}'"),
        }
    }

    fn set(&mut self, id: &str, value: Value) -> Result<()> {
        if let Some((led, part)) = self.light(id) {
            return self.set_light(led, part, value);
        }
        if let Some((button, layer)) = self.button(id) {
            return self.set_button(button, layer, value);
        }
        match (id, value) {
            ("onboard_profile", Value::Text(t)) => {
                // The menu entry, the name alone, or "Profile 3".
                let list = self.onboard().to_vec();
                let found = list.iter().find(|(id, l)| {
                    *l == t
                        || l.rsplit_once(" (").is_some_and(|(n, _)| n == t)
                        || format!("Profile {id}") == t
                });
                let id = match found {
                    Some((id, _)) => *id,
                    None => match t
                        .strip_prefix("Profile ")
                        .and_then(|n| n.parse::<u8>().ok())
                    {
                        Some(id) if list.is_empty() && (1..=MAX_PROFILES).contains(&id) => id,
                        _ => bail!("the mouse has no on-board profile '{t}'"),
                    },
                };
                self.command(0x05, 0x04, 0x01, &[id])
                    .map_err(|e| anyhow::anyhow!("the mouse has no {t} ({e})"))?;
                self.profile = Some(id);
            }
            ("scroll_mode", Value::Text(t)) => {
                let Some(m) = SCROLL_MODES.iter().find(|m| m.1.eq_ignore_ascii_case(&t)) else {
                    bail!("unknown scroll mode '{t}'");
                };
                self.command(0x02, 0x14, 0x02, &[VARSTORE, m.0])?;
            }
            ("smart_reel", Value::Bool(on)) => {
                self.command(0x02, 0x17, 0x02, &[VARSTORE, on as u8])?;
            }
            ("scroll_acceleration", Value::Bool(on)) => {
                self.command(0x02, 0x16, 0x02, &[VARSTORE, on as u8])?;
            }
            ("button_layer", Value::Text(t)) => {
                let Some(i) = LAYERS.iter().position(|l| *l == t) else {
                    bail!("unknown layer '{t}'");
                };
                self.layer = i as u8;
            }
            ("sleep_after", Value::Int(min)) => {
                let [hi, lo] = ((min.clamp(1, 15) * 60) as u16).to_be_bytes();
                self.command(0x07, 0x03, 0x02, &[hi, lo])?;
            }
            ("low_power_below", Value::Int(p)) => {
                let b = (p.clamp(5, 100) * 255 + 50) / 100;
                self.command(0x07, 0x01, 0x01, &[b as u8])?;
            }
            ("dpi", Value::Int(v)) => {
                self.refresh_profile();
                self.write_dpi(v.clamp(100, self.model.dpi_max) as u16)?;
            }
            ("dpi_stages", v) => {
                let count = stage_number(&v)?;
                let mut s = self.read_stages()?;
                s.count = count;
                s.current = s.current.min(count);
                self.write_stages_keeping_dpi(&s)?;
            }
            // Like the DPI button: DPI becomes that stage's.
            ("dpi_stage", v) => {
                let current = stage_number(&v)?;
                let mut s = self.read_stages()?;
                if current > s.count {
                    bail!("the mouse has {} DPI stages", s.count);
                }
                s.current = current;
                self.write_stages(&s)?;
            }
            (id, Value::Int(v)) if STAGE_IDS.contains(&id) => {
                let i = STAGE_IDS.iter().position(|s| *s == id).unwrap_or(0);
                let dpi = v.clamp(100, self.model.dpi_max) as u16;
                let mut s = self.read_stages()?;
                s.dpi[i] = dpi;
                if i < s.count as usize {
                    self.write_stages_keeping_dpi(&s)?;
                } else {
                    // Not in use: kept for when the count goes up.
                    self.stages[i] = dpi;
                }
            }
            ("polling_rate", Value::Text(t)) => {
                let Some(p) = POLLING.iter().find(|p| p.1.eq_ignore_ascii_case(&t)) else {
                    bail!("unknown polling rate '{t}'");
                };
                self.command(0x00, 0x05, 0x01, &[p.0])?;
            }
            (id, _) => bail!("cannot set '{id}' to that value"),
        }
        Ok(())
    }
}

#[cfg(target_arch = "wasm32")]
openperiph_module_sdk::export_module!(RazerModule);

#[cfg(test)]
mod tests {
    use super::*;
    use openperiph_core::capture::format_bytes;
    use openperiph_core::testing::{candidate, ScriptedBackend, ScriptedHid};

    /// The module under test: native, or its WASM build with `--features wasm-tests`.
    fn module() -> Box<dyn Module> {
        #[cfg(feature = "wasm-tests")]
        return Box::new(openperiph_wasm_host::testing::module(
            env!("CARGO_MANIFEST_DIR"),
            env!("CARGO_PKG_NAME"),
        ));
        #[cfg(not(feature = "wasm-tests"))]
        Box::new(RazerModule {
            delay: Duration::ZERO,
            ..Default::default()
        })
    }

    /// Fixture lines for one command: the request and the device's answer.
    fn exchange(class: u8, id: u8, size: u8, args: &[u8], status: u8, answer: &[u8]) -> String {
        let req = request(0x1F, class, id, size, args);
        let mut rep = req;
        rep[1] = status;
        rep[9..9 + answer.len()].copy_from_slice(answer);
        format!(
            "W {}\nGF 00 -> {}\n",
            format_bytes(&req),
            format_bytes(&rep)
        )
    }

    fn mouse(fixture: &str) -> Box<dyn Device> {
        let hid = ScriptedHid::from_fixture(fixture).unwrap();
        let mut c0 = candidate("m", VENDOR, 0x00AB, 0x01, 0x02);
        c0.interface_number = 0;
        let mut c1 = candidate("m1", VENDOR, 0x00AB, 0x01, 0x02);
        c1.interface_number = 1;
        let host = ScriptedBackend::new()
            .with_device("m", hid)
            .into_host(vec![c1, c0]);
        let mut devs = module().discover(&host).unwrap();
        assert_eq!(devs.len(), 1, "interface 0 only");
        devs.remove(0)
    }

    #[test]
    fn real_capture() {
        // Recorded with `openperiph capture 1532:00ab` on the dev machine
        // (2026-12-03, with lighting).
        let mut m = mouse(&with_profile_reads(include_str!(
            "../fixtures/basilisk-v3-pro.txt"
        )));
        assert_eq!(
            m.battery().unwrap(),
            Some(Battery {
                percent: 29,
                charging: false
            })
        );
        assert_eq!(m.get("dpi").unwrap(), Value::Int(3200));
        assert_eq!(m.get("polling_rate").unwrap(), Value::Text("500 Hz".into()));
        // Lighting as set from the UI: logo static blue at 85 %, scroll
        // wheel off (its colour is the kept default), underglow static green.
        let lighting = [
            ("logo_effect", Value::Text("Static".into())),
            ("logo_color", Value::Color([0x00, 0x00, 0xFF])),
            ("logo_brightness", Value::Int(85)),
            ("scroll_wheel_effect", Value::Text("Off".into())),
            ("scroll_wheel_color", Value::Color([0xFF, 0xFF, 0xFF])),
            ("scroll_wheel_brightness", Value::Int(100)),
            ("underglow_effect", Value::Text("Static".into())),
            ("underglow_color", Value::Color([0x22, 0xEA, 0x22])),
            ("underglow_brightness", Value::Int(100)),
        ];
        for (id, want) in lighting {
            assert_eq!(m.get(id).unwrap(), want, "{id}");
        }
    }

    #[test]
    fn battery_and_charging() {
        let mut m = mouse(&format!(
            "{}{}",
            exchange(0x07, 0x80, 0x02, &[], STATUS_OK, &[0x00, 0xCC]),
            exchange(0x07, 0x84, 0x02, &[], STATUS_OK, &[0x00, 0x01]),
        ));
        assert_eq!(m.info().name, "Razer Basilisk V3 Pro");
        assert_eq!(
            m.battery().unwrap(),
            Some(Battery {
                percent: 80,
                charging: true
            })
        );
    }

    #[test]
    fn busy_is_retried_and_timeout_is_an_error() {
        let busy = exchange(0x07, 0x80, 0x02, &[], STATUS_BUSY, &[]);
        // The retry reads again without sending again.
        let ok_reply = exchange(0x07, 0x80, 0x02, &[], STATUS_OK, &[0x00, 0xFF]);
        let ok_reply = ok_reply.lines().nth(1).unwrap();
        let charging = exchange(0x07, 0x84, 0x02, &[], STATUS_OK, &[0x00, 0x00]);
        let asleep = exchange(0x07, 0x80, 0x02, &[], STATUS_TIMEOUT, &[]);
        let mut m = mouse(&format!(
            "{busy}{ok_reply}
{charging}{asleep}"
        ));
        assert_eq!(m.battery().unwrap().unwrap().percent, 100);
        let err = m.battery().unwrap_err().to_string();
        assert!(err.contains("asleep"), "{err}");
    }

    #[test]
    fn dpi_and_polling_rate() {
        let mut m = mouse(&format!(
            "{}{}{}{}{}{}{}",
            profile_reply(1),
            dpi_reply(1600),
            profile_reply(1),
            exchange(
                0x04,
                0x05,
                0x07,
                &[VARSTORE, 0x03, 0x20, 0x03, 0x20],
                STATUS_OK,
                &[]
            ),
            exchange(0x00, 0x85, 0x01, &[], STATUS_OK, &[0x01]),
            exchange(0x00, 0x05, 0x01, &[0x02], STATUS_OK, &[]),
            exchange(0x00, 0x85, 0x01, &[], STATUS_UNSUPPORTED, &[]),
        ));
        assert_eq!(m.get("dpi").unwrap(), Value::Int(1600));
        m.set("dpi", Value::Int(800)).unwrap();
        assert_eq!(
            m.get("polling_rate").unwrap(),
            Value::Text("1000 Hz".into())
        );
        m.set("polling_rate", Value::Text("500 hz".into())).unwrap();
        let err = m.get("polling_rate").unwrap_err().to_string();
        assert!(err.contains("not supported"), "{err}");
        assert!(m
            .set("polling_rate", Value::Text("8000 Hz".into()))
            .is_err());
    }

    /// Settings added after the fixtures were recorded.
    const NEWER: &[&str] = &[
        "onboard_profile",
        "scroll_mode",
        "smart_reel",
        "scroll_acceleration",
        "button_layer",
        "sleep_after",
        "low_power_below",
    ];

    #[test]
    fn real_capture_with_dpi_stages() {
        // `openperiph capture 1532:00ab` (2026-12-09): five stages, the
        // third current, while DPI was set to 2200 from OpenPeriph. The
        // first stage read answers busy once. Captured when DPI was the
        // first setting, so it is read first here too.
        let mut m = mouse(&with_profile_reads(include_str!(
            "../fixtures/basilisk-v3-pro-stages.txt"
        )));
        m.battery().unwrap();
        let mut ids: Vec<_> = m.settings().iter().map(|s| s.id).collect();
        ids.retain(|id| *id != "dpi");
        ids.insert(0, "dpi");
        for id in ids {
            // Recorded before these settings existed.
            if NEWER.contains(&id) || id.starts_with("btn_") || id.starts_with("hs_") {
                continue;
            }
            let v = m.get(id).unwrap();
            let want = match id {
                "dpi" => Value::Int(2200),
                "dpi_stages" => Value::Text("5".into()),
                "dpi_stage" => Value::Text("3".into()),
                "dpi_stage_1" => Value::Int(400),
                "dpi_stage_2" => Value::Int(800),
                "dpi_stage_3" => Value::Int(1600),
                "dpi_stage_4" => Value::Int(1800),
                "dpi_stage_5" => Value::Int(2200),
                _ => continue,
            };
            assert_eq!(v, want, "{id}");
        }
    }

    /// The active profile read (0x05/0x84) answering `p`.
    fn profile_reply(p: u8) -> String {
        exchange(0x05, 0x84, 0x01, &[], STATUS_OK, &[p])
    }

    /// The stage read's answer in profile 1, after the profile read that
    /// comes before every stage read: current stage, then the stages in use.
    fn stages_reply(current: u8, dpi: &[u16]) -> String {
        stages_reply_in(1, current, dpi)
    }

    fn stages_reply_in(p: u8, current: u8, dpi: &[u16]) -> String {
        profile_reply(p)
            + &exchange(
                0x04,
                0x86,
                0x26,
                &[p],
                STATUS_OK,
                &stage_bytes(p, current, dpi),
            )
    }

    fn stage_bytes(p: u8, current: u8, dpi: &[u16]) -> Vec<u8> {
        let mut a = vec![p, current, dpi.len() as u8];
        for (i, d) in dpi.iter().enumerate() {
            let [hi, lo] = d.to_be_bytes();
            a.extend_from_slice(&[i as u8 + 1, hi, lo, hi, lo, 0, 0]);
        }
        a
    }

    fn stages_write(current: u8, dpi: &[u16]) -> String {
        stages_write_in(1, current, dpi)
    }

    fn stages_write_in(p: u8, current: u8, dpi: &[u16]) -> String {
        exchange(
            0x04,
            0x06,
            0x26,
            &stage_bytes(p, current, dpi),
            STATUS_OK,
            &[],
        )
    }

    fn dpi_reply(dpi: u16) -> String {
        dpi_reply_in(1, dpi)
    }

    fn dpi_reply_in(p: u8, dpi: u16) -> String {
        let [hi, lo] = dpi.to_be_bytes();
        exchange(0x04, 0x85, 0x07, &[p], STATUS_OK, &[p, hi, lo, hi, lo])
    }

    fn dpi_write(dpi: u16) -> String {
        dpi_write_in(1, dpi)
    }

    fn dpi_write_in(p: u8, dpi: u16) -> String {
        let [hi, lo] = dpi.to_be_bytes();
        exchange(0x04, 0x05, 0x07, &[p, hi, lo, hi, lo, 0, 0], STATUS_OK, &[])
    }

    /// A capture made before the module read the active profile, with the
    /// profile reads it makes now (answering profile 1) put in: before
    /// every stage read, and before the first DPI command if no stage read
    /// came first.
    fn with_profile_reads(capture: &str) -> String {
        let profile = profile_reply(1);
        let mut known = false;
        let mut out = String::new();
        for line in capture.lines() {
            let t: Vec<&str> = line.split_whitespace().collect();
            let dpi_command = t.first() == Some(&"W") && t.len() > 9 && t[8] == "04";
            if dpi_command && (t[9] == "86" || (!known && matches!(t[9], "85" | "05" | "06"))) {
                out += &profile;
                known = true;
            }
            out += line;
            out.push('\n');
        }
        out
    }

    #[test]
    fn dpi_commands_name_the_active_profile() {
        // Synapse left profile 2 active: reads and writes go to its table,
        // not the factory profile 1.
        let mut m = mouse(
            &[
                stages_reply_in(2, 1, &[400, 800]),
                dpi_reply_in(2, 400),
                stages_write_in(2, 1, &[400, 900]),
                dpi_reply_in(2, 400),
                profile_reply(2),
                dpi_write_in(2, 1200),
                dpi_reply_in(2, 1200),
            ]
            .concat(),
        );
        m.set("dpi_stage_2", Value::Int(900)).unwrap();
        m.set("dpi", Value::Int(1200)).unwrap();
        assert_eq!(m.get("dpi").unwrap(), Value::Int(1200));
    }

    #[test]
    fn mice_without_profiles_use_profile_1_and_stop_asking() {
        let mut m = mouse(
            &[
                exchange(0x05, 0x84, 0x01, &[], STATUS_UNSUPPORTED, &[]),
                dpi_reply(800),
                // No second profile read before the stage read.
                exchange(
                    0x04,
                    0x86,
                    0x26,
                    &[1],
                    STATUS_OK,
                    &stage_bytes(1, 1, &[800]),
                ),
            ]
            .concat(),
        );
        assert_eq!(m.get("dpi").unwrap(), Value::Int(800));
        assert_eq!(m.get("dpi_stage_1").unwrap(), Value::Int(800));
    }

    #[test]
    fn editing_a_stage_keeps_the_current_dpi() {
        let three = [400, 800, 1600];
        let mut m = mouse(
            &[
                // Stage 2 → 1000 while DPI is 2200 (not a stage): the mouse
                // jumps to stage 3's 1600, so 2200 goes back.
                stages_reply(3, &three),
                dpi_reply(2200),
                stages_write(3, &[400, 1000, 1600]),
                dpi_reply(1600),
                dpi_write(2200),
                // Picking stage 1 moves DPI, like the button.
                stages_reply(3, &[400, 1000, 1600]),
                stages_write(1, &[400, 1000, 1600]),
            ]
            .concat(),
        );
        m.set("dpi_stage_2", Value::Int(1000)).unwrap();
        m.set("dpi_stage", Value::Text("1".into())).unwrap();
    }

    #[test]
    fn hidden_stages_keep_their_value_for_when_the_count_goes_up() {
        let mut m = mouse(
            &[
                // Stage 4 set while only 3 are used: nothing written.
                stages_reply(3, &[400, 800, 1600]),
                // Count 4: stage 4 is the value set, current stage kept.
                stages_reply(3, &[400, 800, 1600]),
                dpi_reply(1600),
                stages_write(3, &[400, 800, 1600, 5000]),
                dpi_reply(1600),
                // Count 2: the current stage follows.
                stages_reply(3, &[400, 800, 1600, 5000]),
                dpi_reply(1600),
                stages_write(2, &[400, 800]),
                dpi_reply(800),
                dpi_write(1600),
                // Stage 3 isn't on the mouse any more, but is remembered.
                stages_reply(2, &[400, 800]),
            ]
            .concat(),
        );
        m.set("dpi_stage_4", Value::Int(5000)).unwrap();
        m.set("dpi_stages", Value::Text("4".into())).unwrap();
        m.set("dpi_stages", Value::Text("2".into())).unwrap();
        assert_eq!(m.get("dpi_stage_3").unwrap(), Value::Int(1600));
    }

    #[test]
    fn stage_rows_show_up_to_the_count() {
        let m = mouse("");
        let all = m.settings();
        let row = |id: &str| all.iter().find(|s| s.id == id).unwrap().clone();
        assert!(row("dpi_stage_1").shown_when.is_none());
        let w = row("dpi_stage_3").shown_when.unwrap();
        assert_eq!((w.setting, w.values), ("dpi_stages", &["3", "4", "5"][..]));
        assert_eq!(row("dpi_stage_5").shown_when.unwrap().values, ["5"]);
    }

    #[test]
    fn a_profile_puts_dpi_back_after_the_current_stage() {
        // Picking a stage moves the DPI, so a profile's own DPI must be
        // written after it; the window still shows DPI first.
        let m = mouse("");
        let all = m.settings();
        let at = |id: &str| all.iter().position(|s| s.id == id).unwrap();
        assert!(at("dpi") > at("dpi_stage"));
        let sensor: Vec<_> = all.iter().filter(|s| s.section == "Sensor").collect();
        let min = sensor.iter().map(|s| s.order).min().unwrap();
        let first: Vec<_> = sensor.iter().filter(|s| s.order == min).collect();
        assert_eq!(first.len(), 1);
        assert_eq!(first[0].id, "dpi");
    }

    #[test]
    fn a_current_stage_past_the_count_is_refused() {
        let mut m = mouse(&stages_reply(1, &[400, 800]));
        let err = m.set("dpi_stage", Value::Text("4".into())).unwrap_err();
        assert!(err.to_string().contains("2 DPI stages"), "{err}");
    }

    /// The effect read's answer, as the Basilisk V3 Pro gives it.
    fn effect_reply(led: u8, effect: u8, rgb: [u8; 3]) -> String {
        let colours = if matches!(effect, 1 | 2) { 1 } else { 0 };
        let a = u8::from(effect == 2);
        let mut answer = vec![0x00, led, effect, a, 0x00, colours];
        if colours == 1 {
            answer.extend_from_slice(&rgb);
        }
        exchange(0x0F, 0x82, 0x0C, &[VARSTORE, led], STATUS_OK, &answer)
    }

    #[test]
    fn three_lighting_zones_with_effect_colour_and_brightness() {
        let m = mouse("");
        let ids: Vec<_> = m
            .settings()
            .iter()
            .map(|s| s.id)
            .filter(|id| !id.starts_with("btn_") && !id.starts_with("hs_"))
            .collect();
        assert_eq!(
            ids,
            [
                "onboard_profile",
                "dpi_stages",
                "dpi_stage_1",
                "dpi_stage_2",
                "dpi_stage_3",
                "dpi_stage_4",
                "dpi_stage_5",
                "dpi_stage",
                "dpi",
                "polling_rate",
                "scroll_mode",
                "smart_reel",
                "scroll_acceleration",
                "button_layer",
                "sleep_after",
                "low_power_below",
                "logo_effect",
                "logo_color",
                "logo_brightness",
                "scroll_wheel_effect",
                "scroll_wheel_color",
                "scroll_wheel_brightness",
                "underglow_effect",
                "underglow_color",
                "underglow_brightness",
            ]
        );
        assert!(m.settings().iter().all(|s| !s.write_only));
    }

    #[test]
    fn lighting_reads_and_writes() {
        // Layouts as checked on the dev machine's Basilisk V3 Pro.
        let mut m = mouse(&format!(
            "{}{}{}{}{}{}{}{}{}",
            // logo: static #FF1020
            effect_reply(0x04, 0x01, [0xFF, 0x10, 0x20]),
            effect_reply(0x04, 0x01, [0xFF, 0x10, 0x20]),
            // new colour while static: shown at once
            effect_reply(0x04, 0x01, [0xFF, 0x10, 0x20]),
            exchange(
                0x0F,
                0x02,
                0x09,
                &[VARSTORE, 0x04, 0x01, 0x00, 0x00, 0x01, 0x00, 0xFF, 0x00],
                STATUS_OK,
                &[]
            ),
            // scroll wheel: spectrum, so no colour known yet
            effect_reply(0x01, 0x03, [0; 3]),
            // breathing picked: white until a colour is set
            effect_reply(0x01, 0x03, [0; 3]),
            exchange(
                0x0F,
                0x02,
                0x09,
                &[VARSTORE, 0x01, 0x02, 0x01, 0x00, 0x01, 0xFF, 0xFF, 0xFF],
                STATUS_OK,
                &[]
            ),
            exchange(
                0x0F,
                0x84,
                0x03,
                &[VARSTORE, 0x0A],
                STATUS_OK,
                &[0x01, 0x0A, 0x4C]
            ),
            exchange(0x0F, 0x04, 0x03, &[VARSTORE, 0x0A, 0x80], STATUS_OK, &[]),
        ));
        assert_eq!(m.get("logo_effect").unwrap(), Value::Text("Static".into()));
        assert_eq!(
            m.get("logo_color").unwrap(),
            Value::Color([0xFF, 0x10, 0x20])
        );
        m.set("logo_color", Value::Color([0x00, 0xFF, 0x00]))
            .unwrap();
        assert_eq!(
            m.get("scroll_wheel_color").unwrap(),
            Value::Color([0xFF, 0xFF, 0xFF])
        );
        m.set("scroll_wheel_effect", Value::Text("breathing".into()))
            .unwrap();
        assert_eq!(m.get("underglow_brightness").unwrap(), Value::Int(30));
        m.set("underglow_brightness", Value::Int(50)).unwrap();
    }

    #[test]
    fn a_colour_set_while_the_effect_shows_none_waits_for_static() {
        let mut m = mouse(&format!(
            "{}{}",
            // colour while off: nothing written
            effect_reply(0x04, 0x00, [0; 3]),
            // static picked later uses it
            exchange(
                0x0F,
                0x02,
                0x09,
                &[VARSTORE, 0x04, 0x01, 0x00, 0x00, 0x01, 0x12, 0x34, 0x56],
                STATUS_OK,
                &[]
            ),
        ));
        m.set("logo_color", Value::Color([0x12, 0x34, 0x56]))
            .unwrap();
        m.set("logo_effect", Value::Text("Static".into())).unwrap();
    }

    #[test]
    fn scroll_wheel_settings() {
        let mut m = mouse(
            &[
                exchange(0x02, 0x94, 0x02, &[VARSTORE], STATUS_OK, &[VARSTORE, 0x00]),
                exchange(0x02, 0x14, 0x02, &[VARSTORE, 0x01], STATUS_OK, &[]),
                exchange(0x02, 0x97, 0x02, &[VARSTORE], STATUS_OK, &[VARSTORE, 0x01]),
                exchange(0x02, 0x17, 0x02, &[VARSTORE, 0x00], STATUS_OK, &[]),
                exchange(0x02, 0x96, 0x02, &[VARSTORE], STATUS_OK, &[VARSTORE, 0x00]),
                exchange(0x02, 0x16, 0x02, &[VARSTORE, 0x01], STATUS_OK, &[]),
            ]
            .concat(),
        );
        assert_eq!(m.get("scroll_mode").unwrap(), Value::Text("Tactile".into()));
        m.set("scroll_mode", Value::Text("Free-spin".into()))
            .unwrap();
        assert_eq!(m.get("smart_reel").unwrap(), Value::Bool(true));
        m.set("smart_reel", Value::Bool(false)).unwrap();
        assert_eq!(m.get("scroll_acceleration").unwrap(), Value::Bool(false));
        m.set("scroll_acceleration", Value::Bool(true)).unwrap();
        // Smart-Reel only matters in Tactile.
        let s = m.settings();
        let reel = s.iter().find(|s| s.id == "smart_reel").unwrap();
        assert_eq!(reel.shown_when.as_ref().unwrap().values, TACTILE);
    }

    #[test]
    fn power_settings() {
        let mut m = mouse(
            &[
                // 300 s = 5 min.
                exchange(0x07, 0x83, 0x02, &[], STATUS_OK, &[0x01, 0x2C]),
                exchange(0x07, 0x03, 0x02, &[0x03, 0x84], STATUS_OK, &[]),
                // 0x4D = 30 %.
                exchange(0x07, 0x81, 0x01, &[], STATUS_OK, &[0x4D]),
                exchange(0x07, 0x01, 0x01, &[0x73], STATUS_OK, &[]),
            ]
            .concat(),
        );
        assert_eq!(m.get("sleep_after").unwrap(), Value::Int(5));
        m.set("sleep_after", Value::Int(15)).unwrap();
        assert_eq!(m.get("low_power_below").unwrap(), Value::Int(30));
        // 45 % = 0x73.
        m.set("low_power_below", Value::Int(45)).unwrap();
    }

    /// A profile name reply (05/88): the request echoed, then a GUID and
    /// the name, as Synapse stores it.
    fn name_reply(id: u8, name: &str) -> String {
        let mut a = vec![id, 0, 0];
        a.extend(((16 + name.len()) as u16).to_be_bytes());
        a.extend([0x9C, 0x00, 0x24, 0xF9, 0x20, 0x69, 0xD7, 0x4C]);
        a.extend([0x85, 0xBE, 0x20, 0x19, 0x9E, 0x4B, 0x7C, 0x6A]);
        a.extend(name.bytes());
        exchange(0x05, 0x88, 0x50, &[id, 0, 0, 0, 0xFA], STATUS_OK, &a)
    }

    #[test]
    fn onboard_profiles_are_the_ones_the_mouse_has() {
        // Eduard's Basilisk: the factory profile and two from Synapse.
        let mut m = mouse(
            &[
                exchange(0x05, 0x84, 0x01, &[0], STATUS_OK, &[0x03]),
                exchange(0x05, 0x81, 0x50, &[], STATUS_OK, &[5, 1, 2, 3]),
                name_reply(2, "EDUARD-PC-Default"),
                name_reply(3, "POE2"),
                exchange(0x05, 0x04, 0x01, &[0x02], STATUS_OK, &[]),
                exchange(0x05, 0x04, 0x01, &[0x01], STATUS_OK, &[]),
            ]
            .concat(),
        );
        assert_eq!(
            m.get("onboard_profile").unwrap(),
            Value::Text("POE2 (green)".into())
        );
        let s = m.settings();
        let d = s.iter().find(|d| d.id == "onboard_profile").unwrap();
        assert_eq!(
            d.kind,
            SettingKind::Choice(vec![
                "Profile 1 (white)".into(),
                "EDUARD-PC-Default (red)".into(),
                "POE2 (green)".into(),
            ])
        );
        m.set(
            "onboard_profile",
            Value::Text("EDUARD-PC-Default (red)".into()),
        )
        .unwrap();
        // The name alone, as the CLI takes it.
        m.set("onboard_profile", Value::Text("Profile 1".into()))
            .unwrap();
        let err = m
            .set("onboard_profile", Value::Text("Profile 4".into()))
            .unwrap_err()
            .to_string();
        assert!(err.contains("no on-board profile 'Profile 4'"), "{err}");
    }

    #[test]
    fn profile_names() {
        let reply = |name: &str| {
            let mut a = [0u8; 80];
            a[..3].copy_from_slice(&[2, 0, 0]);
            a[3..5].copy_from_slice(&((16 + name.len()) as u16).to_be_bytes());
            // A GUID with a zero byte in it.
            a[5..21].copy_from_slice(&[
                0x9C, 0, 0x24, 0xF9, 0x20, 0x69, 0xD7, 0x4C, 0x85, 0xBE, 0x20, 0x19, 0x9E, 0x4B,
                0x7C, 0x6A,
            ]);
            a[21..21 + name.len()].copy_from_slice(name.as_bytes());
            parse_profile_name(&a)
        };
        assert_eq!(reply("POE2"), "POE2");
        assert_eq!(reply(""), "");
        assert_eq!(profile_label(1, ""), "Profile 1 (white)");
        assert_eq!(profile_label(5, "x"), "x (cyan)");
    }

    /// One mapping page: header, then records 8 bytes apart.
    fn mapping_page(profile: u8, layer: u8, offset: u8, recs: &[&[u8]]) -> Vec<u8> {
        let mut p = vec![profile, layer, offset];
        for r in recs {
            let mut r = r.to_vec();
            r.resize(r.len().max(8), 0);
            p.extend(r);
        }
        p
    }

    #[test]
    fn buttons_in_both_layers() {
        // Profile 2, as Synapse left it: nine records on the first page,
        // four on the second.
        let standard_1: &[&[u8]] = &[
            &[0x01, 0x01, 0x01, 0x01],
            &[0x02, 0x01, 0x01, 0x02],
            &[0x03, 0x01, 0x01, 0x03],
            &[0x04, 0x01, 0x01, 0x04],
            &[0x05, 0x01, 0x01, 0x05],
            &[0x09, 0x01, 0x01, 0x09],
            &[0x0A, 0x01, 0x01, 0x0A],
            &[0x0E, 0x07, 0x01, 0x04],
            &[0x0F, 0x06, 0x05, 0x05, 0x01, 0x90, 0x01, 0x90],
        ];
        let standard_2: &[&[u8]] = &[
            &[0x34, 0x0E, 0x03, 0x68, 0x00, 0x14],
            &[0x35, 0x0E, 0x03, 0x69, 0x00, 0x14],
            &[0x60, 0x06, 0x01, 0x06],
            &[0x6A, 0x12, 0x01, 0x01],
        ];
        let p1 = mapping_page(2, 0, 0, standard_1);
        let p2 = mapping_page(2, 0, 9, standard_2);
        let h1 = mapping_page(2, 1, 0, &[&[0x05, 0x02, 0x02, 0x08, 0x07]]);
        let mut req = [0u8; 80];
        req[..3].copy_from_slice(&[2, 0, 0]);
        let fixture = [
            exchange(0x05, 0x84, 0x01, &[0], STATUS_OK, &[0x02]),
            exchange(0x02, 0x8E, 0x50, &[2, 0, 0], STATUS_OK, &p1),
            exchange(0x02, 0x8E, 0x50, &[2, 0, 9], STATUS_OK, &p2),
            // Later reads come from the table read just now.
            exchange(0x05, 0x84, 0x01, &[0], STATUS_OK, &[0x02]),
            exchange(0x05, 0x84, 0x01, &[0], STATUS_OK, &[0x02]),
            // Hypershift layer: only button 5 is set (Win+D).
            exchange(0x05, 0x84, 0x01, &[0], STATUS_OK, &[0x02]),
            exchange(0x02, 0x8E, 0x50, &[2, 1, 0], STATUS_OK, &h1),
            exchange(0x05, 0x84, 0x01, &[0], STATUS_OK, &[0x02]),
            // Hypershift + DPI button = next track.
            exchange(0x05, 0x84, 0x01, &[0], STATUS_OK, &[0x02]),
            exchange(
                0x02,
                0x0C,
                0x07,
                &[2, 0x60, 1, 0x0A, 0x02, 0x00, 0xB5],
                STATUS_OK,
                &[],
            ),
            // Disable the profile button in the Standard layer.
            exchange(0x05, 0x84, 0x01, &[0], STATUS_OK, &[0x02]),
            exchange(0x02, 0x0C, 0x03, &[2, 0x0E, 0], STATUS_OK, &[]),
        ]
        .concat();
        let mut m = mouse(&fixture);
        assert_eq!(
            m.get("btn_tilt_left").unwrap(),
            Value::Text("Mouse › Scroll left".into())
        );
        assert_eq!(
            m.get("btn_scroll_mode").unwrap(),
            Value::Text("Mouse › Switch scroll mode".into())
        );
        assert_eq!(
            m.get("btn_clutch").unwrap(),
            Value::Text("Sensitivity › Sensitivity clutch (400 DPI while held)".into())
        );
        assert_eq!(
            m.get("hs_forward").unwrap(),
            Value::Text("Windows shortcuts › Show desktop (Win+D)".into())
        );
        assert_eq!(
            m.get("hs_dpi").unwrap(),
            Value::Text(buttons::DISABLED.into())
        );
        m.set("hs_dpi", Value::Text("Multimedia › Next track".into()))
            .unwrap();
        // The name alone, as typed in the CLI.
        m.set("btn_profile", Value::Text("Disabled".into()))
            .unwrap();
        assert!(m.set("btn_profile", Value::Text("Fly".into())).is_err());
    }

    #[test]
    fn layer_picks_which_button_rows_show() {
        let mut m = mouse("");
        let s = m.settings();
        let shown = |layer: &str| -> Vec<&str> {
            s.iter()
                .filter(|d| {
                    d.shown_when
                        .as_ref()
                        .is_some_and(|w| w.setting == "button_layer" && w.values.contains(&layer))
                })
                .map(|d| d.id)
                .collect()
        };
        // Left click can't be changed in the Standard layer.
        assert_eq!(shown("Standard").len(), 12);
        assert!(!shown("Standard").contains(&"btn_left"));
        assert_eq!(shown("Hypershift").len(), 13);
        assert_eq!(
            m.get("button_layer").unwrap(),
            Value::Text("Standard".into())
        );
        m.set("button_layer", Value::Text("Hypershift".into()))
            .unwrap();
        assert_eq!(
            m.get("button_layer").unwrap(),
            Value::Text("Hypershift".into())
        );
    }

    #[test]
    fn reply_for_another_command_is_rejected() {
        let request_line = exchange(0x07, 0x80, 0x02, &[], STATUS_OK, &[]);
        let request_line = request_line.lines().next().unwrap();
        let mut reply = request(0x1F, 0x07, 0x81, 0x02, &[]);
        reply[1] = STATUS_OK;
        let mut m = mouse(&format!(
            "{request_line}\nGF 00 -> {}\n",
            format_bytes(&reply)
        ));
        assert!(m.battery().unwrap_err().to_string().contains("07/81"));
    }

    #[test]
    fn request_layout_and_checksum() {
        let r = request(0x1F, 0x07, 0x80, 0x02, &[]);
        assert_eq!(r.len(), 91);
        assert_eq!(
            &r[..9],
            &[0x00, 0x00, 0x1F, 0x00, 0x00, 0x00, 0x02, 0x07, 0x80]
        );
        assert_eq!(r[89], 0x02 ^ 0x07 ^ 0x80);
    }
}
