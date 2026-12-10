//! OpenPeriph core: the vendor-neutral device model and the module API.
//!
//! The core knows nothing about specific brands. Modules (built-in Rust today,
//! sandboxed WASM later) discover devices and describe their settings with a
//! generic schema the UI can render without vendor-specific code.

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

pub mod capture;
pub mod clock;
#[cfg(test)]
mod fuzz;
mod hid;
pub mod intern;
pub mod keycodes;
pub mod lighting;
pub use lighting::LightingRole;
pub mod macros;
pub mod testing;

pub use hid::{
    is_busy, is_busy_text, Busy, BusyInterface, HidBackend, HidCandidate, HidHost, HidTransport,
    BUSY_TEXT,
};

// ---------------------------------------------------------------------------
// Device model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DeviceKind {
    Mouse,
    Keyboard,
    Headset,
    Monitor,
    Receiver,
    Other,
}

#[derive(Debug, Clone, Serialize)]
pub struct DeviceInfo {
    /// Stable id, unique across modules, e.g. `via:3434:0141:<serial>`.
    pub id: String,
    pub name: String,
    pub manufacturer: Option<String>,
    pub kind: DeviceKind,
    /// Id of the module that owns this device.
    pub module: &'static str,
    /// USB vendor and product id, for HID devices.
    pub usb_id: Option<(u16, u16)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

// ---------------------------------------------------------------------------
// Generic settings schema: the UI renders these, it never sees vendor code.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SettingKind {
    Range {
        min: i64,
        max: i64,
        step: i64,
    },
    Toggle,
    Choice(Vec<String>),
    /// Read-only information (firmware version, layer count...).
    Info,
    /// An RGB colour ([`Value::Color`]), shown as a swatch and colour picker.
    Color,
    /// Remappable keys or buttons in layers ([`Value::Keymap`]), edited on
    /// their own page. Stored on the device, so profiles leave it alone.
    Keymap(KeymapSpec),
    /// Macro slots sharing one byte budget ([`Value::Macros`]). Stored on
    /// the device, so profiles leave it alone.
    Macro(MacroSpec),
}

impl SettingKind {
    /// Kept by the device itself and edited as a whole (keymaps, macros):
    /// profiles don't record or re-apply these.
    pub fn stored_on_device(&self) -> bool {
        matches!(self, SettingKind::Keymap(_) | SettingKind::Macro(_))
    }
}

/// The keys of a [`SettingKind::Keymap`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeymapSpec {
    pub layers: u8,
    /// Every key, in the order [`Value::Keymap`] lists their codes.
    pub keys: Vec<KeySpec>,
    pub keycodes: KeycodeSet,
}

/// One key or button: where it is drawn (in key units, 1 = one standard
/// key) and its place in the device's matrix.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeySpec {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub row: u8,
    pub col: u8,
    /// A name for a button that isn't a key ("Left button"); keys show
    /// their keycode instead.
    #[serde(default)]
    pub label: Option<String>,
}

/// What can be assigned to a key.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum KeycodeSet {
    /// QMK keycodes in the numbering of this VIA protocol
    /// ([`keycodes::Table::for_protocol`]), plus the keyboard's own keys.
    Qmk {
        protocol: u16,
        #[serde(default)]
        custom: Vec<CustomKey>,
        /// Macros the keyboard has (`M0`…).
        #[serde(default)]
        macros: u8,
        /// The definition asks for lighting keys.
        #[serde(default)]
        lighting: bool,
    },
    /// A fixed list of actions (a mouse's button functions).
    List(Vec<KeyAction>),
}

/// A keyboard-specific keycode from its definition (`customKeycodes`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CustomKey {
    /// Short name shown on the key cap.
    pub name: String,
    /// Longer description.
    #[serde(default)]
    pub title: String,
}

/// One action of a [`KeycodeSet::List`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyAction {
    pub code: u16,
    pub label: String,
}

/// The macro slots of a [`SettingKind::Macro`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MacroSpec {
    pub count: u8,
    /// Bytes all macros share, terminators included.
    pub bytes: u16,
    /// VIA protocol: decides the byte format and keycode numbering.
    pub protocol: u16,
}

/// One setting of a device. Modules describe *what* a setting is; the UI
/// decides how it looks (DESIGN.md › Components). Build with
/// [`SettingDescriptor::new`] and the chained methods:
///
/// ```
/// # use openperiph_core::{SettingDescriptor, SettingKind};
/// let dpi = SettingDescriptor::new("dpi", "DPI", SettingKind::Range { min: 100, max: 30000, step: 50 })
///     .section("Sensor")
///     .unit("DPI")
///     .describe("Pointer speed of the sensor");
/// ```
#[derive(Debug, Clone, Serialize)]
pub struct SettingDescriptor {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: SettingKind,
    /// Heading the setting is grouped under ("Sensor", "Audio"). Sections
    /// appear in the order their first setting appears.
    pub section: &'static str,
    /// Order within the section; ties keep the module's order.
    pub order: i32,
    /// Shown after the value: "DPI", "Hz", "%".
    pub unit: Option<&'static str>,
    /// One short sentence under the label.
    pub description: Option<&'static str>,
    /// Hidden under "More settings" at the end of its section.
    pub advanced: bool,
    /// A Lucide icon name, for places that show one (the tray).
    pub icon: Option<&'static str>,
    /// Offer it in the tray popup's Quick settings.
    pub quick: bool,
    /// The device can't report it: `get` returns the value last set through
    /// OpenPeriph, and the UI says so.
    pub write_only: bool,
    /// Cheap to write: the UI may apply a Range while the slider is dragged,
    /// not only on release.
    pub live: bool,
    /// Shown only while another setting of the device has one of these
    /// values (a lighting colour only for effects that use one). Hidden,
    /// it keeps its value and is still saved and applied.
    pub shown_when: Option<ShownWhen>,
    /// What this setting does for its lighting zone (the zone is its
    /// `section`). `None` for everything that isn't lighting.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lighting: Option<lighting::LightingRole>,
}

/// See [`SettingDescriptor::shown_when`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ShownWhen {
    /// Id of the other setting.
    pub setting: &'static str,
    /// Its values (Choice options) that show this one.
    pub values: &'static [&'static str],
}

impl SettingDescriptor {
    pub fn new(id: &'static str, label: &'static str, kind: SettingKind) -> Self {
        Self {
            id,
            label,
            kind,
            section: "Settings",
            order: 0,
            unit: None,
            description: None,
            advanced: false,
            icon: None,
            quick: false,
            write_only: false,
            live: false,
            shown_when: None,
            lighting: None,
        }
    }

    /// Mark a lighting setting: effect, colour or brightness of the zone
    /// named by its section.
    pub fn lighting(mut self, role: lighting::LightingRole) -> Self {
        self.lighting = Some(role);
        self
    }

    /// Show only while `setting` is one of `values`.
    pub fn shown_when(mut self, setting: &'static str, values: &'static [&'static str]) -> Self {
        self.shown_when = Some(ShownWhen { setting, values });
        self
    }

    pub fn section(mut self, section: &'static str) -> Self {
        self.section = section;
        self
    }

    pub fn order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }

    pub fn unit(mut self, unit: &'static str) -> Self {
        self.unit = Some(unit);
        self
    }

    pub fn describe(mut self, description: &'static str) -> Self {
        self.description = Some(description);
        self
    }

    pub fn advanced(mut self) -> Self {
        self.advanced = true;
        self
    }

    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }

    pub fn quick(mut self) -> Self {
        self.quick = true;
        self
    }

    pub fn write_only(mut self) -> Self {
        self.write_only = true;
        self
    }

    pub fn live(mut self) -> Self {
        self.live = true;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Value {
    Int(i64),
    Bool(bool),
    Text(String),
    /// Red, green, blue.
    Color([u8; 3]),
    /// Keycodes by layer, then by key ([`KeymapSpec::keys`] order).
    Keymap(Vec<Vec<u16>>),
    /// The steps of each macro slot.
    Macros(Vec<Vec<macros::MacroStep>>),
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Int(v) => write!(f, "{v}"),
            Value::Bool(v) => write!(f, "{v}"),
            Value::Text(v) => write!(f, "{v}"),
            Value::Color([r, g, b]) => write!(f, "#{r:02X}{g:02X}{b:02X}"),
            Value::Keymap(l) => write!(
                f,
                "keymap ({} layers × {} keys)",
                l.len(),
                l.first().map_or(0, Vec::len)
            ),
            Value::Macros(m) => {
                let used = m.iter().filter(|s| !s.is_empty()).count();
                write!(f, "{used} of {} macros", m.len())
            }
        }
    }
}

/// Parse `#RRGGBB` or `RRGGBB`.
pub fn parse_color(raw: &str) -> Result<[u8; 3]> {
    let hex = raw.trim().trim_start_matches('#');
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        bail!("expected a colour like #00FF6A");
    }
    let n = u32::from_str_radix(hex, 16)?;
    Ok([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

impl Value {
    /// Parse a CLI/IPC string into a value matching the setting kind.
    pub fn parse_for(kind: &SettingKind, raw: &str) -> Result<Value> {
        Ok(match kind {
            SettingKind::Range { min, max, .. } => {
                let v: i64 = raw.parse()?;
                if v < *min || v > *max {
                    bail!("value {v} out of range {min}..={max}");
                }
                Value::Int(v)
            }
            SettingKind::Toggle => Value::Bool(matches!(raw, "1" | "on" | "true")),
            SettingKind::Choice(opts) => match opts.iter().find(|o| o.eq_ignore_ascii_case(raw)) {
                // Return the option's own spelling, not the user's.
                Some(o) => Value::Text(o.clone()),
                None => bail!("expected one of: {}", opts.join(", ")),
            },
            SettingKind::Info => bail!("setting is read-only"),
            SettingKind::Color => Value::Color(parse_color(raw)?),
            SettingKind::Keymap(_) => bail!("use `openperiph keymap` to change keys"),
            SettingKind::Macro(_) => bail!("use `openperiph macro` to change macros"),
        })
    }

    /// Check a value that arrived already typed (from the UI over IPC)
    /// against the setting's kind. Ranges are clamped to the nearest step;
    /// anything else that doesn't fit is an error, so a module never sees
    /// a value of the wrong shape.
    pub fn check_for(self, kind: &SettingKind) -> Result<Value> {
        Ok(match (kind, self) {
            (SettingKind::Range { min, max, step }, Value::Int(v)) => {
                if min > max {
                    bail!("the setting's range is empty ({min}..={max})");
                }
                // In i128: a range can span all of i64 (Phase 9 fuzzing).
                let (min, max, v) = (*min as i128, *max as i128, v as i128);
                let step = (*step as i128).max(1);
                let v = v.clamp(min, max);
                let mut snapped = min + ((v - min) + step / 2) / step * step;
                if snapped > max {
                    snapped -= step;
                }
                // Between min and max, so it fits back.
                Value::Int(snapped.clamp(min, max) as i64)
            }
            (SettingKind::Toggle, v @ Value::Bool(_)) => v,
            (SettingKind::Color, v @ Value::Color(_)) => v,
            (SettingKind::Choice(opts), Value::Text(t)) => match opts.iter().find(|o| **o == t) {
                Some(o) => Value::Text(o.clone()),
                None => bail!("expected one of: {}", opts.join(", ")),
            },
            (SettingKind::Info, _) => bail!("setting is read-only"),
            (SettingKind::Keymap(spec), Value::Keymap(layers)) => {
                if layers.len() != spec.layers as usize
                    || layers.iter().any(|l| l.len() != spec.keys.len())
                {
                    bail!(
                        "expected {} layers of {} keys",
                        spec.layers,
                        spec.keys.len()
                    );
                }
                if let KeycodeSet::List(actions) = &spec.keycodes {
                    if let Some(c) = layers
                        .iter()
                        .flatten()
                        .find(|c| !actions.iter().any(|a| a.code == **c))
                    {
                        bail!("{c:#06x} isn't one of this device's actions");
                    }
                }
                Value::Keymap(layers)
            }
            (SettingKind::Macro(spec), Value::Macros(m)) => {
                if m.len() != spec.count as usize {
                    bail!("expected {} macros", spec.count);
                }
                let len = macros::encode(&m, spec.protocol)?.len();
                if len > spec.bytes as usize {
                    bail!(
                        "the macros take {len} bytes; the keyboard has room for {}",
                        spec.bytes
                    );
                }
                Value::Macros(m)
            }
            (kind, v) => bail!("value {v:?} doesn't fit a {kind:?} setting"),
        })
    }
}

// ---------------------------------------------------------------------------
// Module API
// ---------------------------------------------------------------------------

/// Which HID interfaces a module is allowed to open. `None` = any.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct HidFilter {
    pub vendor_id: Option<u16>,
    pub product_id: Option<u16>,
    pub usage_page: Option<u16>,
    pub usage: Option<u16>,
}

impl HidFilter {
    pub fn matches(&self, c: &HidCandidate) -> bool {
        self.vendor_id.is_none_or(|v| v == c.vendor_id)
            && self.product_id.is_none_or(|v| v == c.product_id)
            && self.usage_page.is_none_or(|v| v == c.usage_page)
            && self.usage.is_none_or(|v| v == c.usage)
    }
}

/// What a module declares about itself. Mirrors `module.toml` for WASM modules.
#[derive(Debug, Clone)]
pub struct Manifest {
    pub id: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    /// HID permission: the host refuses to open anything outside these filters.
    pub hid: Vec<HidFilter>,
    /// Permission to talk to monitors over DDC/CI.
    pub ddc: bool,
}

pub trait Module {
    fn manifest(&self) -> &Manifest;
    /// Find and open the devices this module supports.
    fn discover(&self, host: &HidHost) -> Result<Vec<Box<dyn Device>>>;
}

/// Something a device reported on its own, without being asked.
#[derive(Debug, Clone, PartialEq)]
pub enum DeviceEvent {
    Battery(Battery),
    /// The device turned off or went to sleep (a headset switched off while
    /// its dongle stays plugged in). Its next [`DeviceEvent::Battery`] or
    /// battery read means it is back.
    Offline,
    /// The device changed a setting itself (a DPI button), with the new value.
    Setting {
        id: &'static str,
        value: Value,
    },
}

/// A device that needs a definition file to be fully usable (a VIA
/// keyboard: its layout, lighting menus and own keycodes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DefinitionStatus {
    /// Name inside the loaded definition; `None` = none loaded yet.
    pub name: Option<String>,
    /// Where it came from: "usevia.app 2026-12-03", "file qk75.json 2026-12-03".
    pub source: Option<String>,
    /// Why a stored definition couldn't be used, if it couldn't.
    #[serde(default)]
    pub error: Option<String>,
}

/// A saved copy of what a device stores itself (keymap, macros).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackupInfo {
    /// File name without extension: `original`, `before-1764790000`, `manual-…`.
    pub name: String,
    /// "original" (as first found, never overwritten), "before-edit"
    /// (taken before the first change of a session) or "manual".
    pub kind: String,
    /// Seconds since 1970 (UTC).
    pub taken: u64,
}

/// An open device. `Send` because the service gives each device its own
/// worker thread (blocking HID reads never stall the tray).
pub trait Device: Send {
    fn info(&self) -> &DeviceInfo;
    /// Ask the device for its battery state. `None` = no battery.
    /// The service calls this every few minutes, never in a tight loop.
    fn battery(&mut self) -> Result<Option<Battery>> {
        Ok(None)
    }
    /// True if the device pushes reports (e.g. battery changes) that the
    /// service should wait for with [`Device::wait_event`].
    fn has_events(&self) -> bool {
        false
    }
    /// Block for up to `timeout_ms` waiting for a pushed report.
    /// An error means the device is gone or unusable; the worker stops.
    fn wait_event(&mut self, _timeout_ms: i32) -> Result<Option<DeviceEvent>> {
        Ok(None)
    }
    fn settings(&self) -> Vec<SettingDescriptor>;
    /// Settings the device can change on its own (a DPI button) without
    /// reporting it anywhere the host can read. While the user is active,
    /// the service re-reads these every few seconds to notice the change;
    /// an idle PC never triggers a read.
    fn watched(&self) -> &'static [&'static str] {
        &[]
    }
    fn get(&mut self, id: &str) -> Result<Value>;
    fn set(&mut self, id: &str, value: Value) -> Result<()>;
    /// For devices driven by a definition file; `None` for the rest.
    fn definition(&self) -> Option<DefinitionStatus> {
        None
    }
    /// Backups of what the device stores itself, newest first.
    fn backups(&self) -> Result<Vec<BackupInfo>> {
        Ok(Vec::new())
    }
    /// Save a backup now.
    fn backup(&mut self) -> Result<BackupInfo> {
        bail!("this device has nothing to back up")
    }
    /// Put a backup back on the device (only what differs, checked).
    fn restore(&mut self, _name: &str) -> Result<()> {
        bail!("this device has nothing to restore")
    }
    /// One setting as a backup holds it, in the same form [`Device::get`]
    /// gives (so the window can show what a restore would change).
    fn backup_value(&mut self, _name: &str, _id: &str) -> Result<Value> {
        bail!("this device has no backups to look at")
    }
}

// ---------------------------------------------------------------------------
// Onboarding helper: suggest a module for a vendor id.
// Later this comes from the registry's index.json.
// ---------------------------------------------------------------------------

pub fn suggest_module_for_vendor(vendor_id: u16) -> Option<(&'static str, &'static str)> {
    Some(match vendor_id {
        0x046D => ("logitech-hidpp", "Logitech"),
        0x1532 => ("razer", "Razer"),
        0x1038 => ("steelseries", "SteelSeries"),
        0x1B1C => ("corsair", "Corsair"),
        0x0951 | 0x03F0 => ("hyperx", "HyperX"),
        0x1E7D => ("roccat", "ROCCAT/Turtle Beach"),
        0x258A | 0x3434 => ("via", "QMK/VIA keyboard"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{candidate, ScriptedBackend, ScriptedHid};

    fn manifest(hid: Vec<HidFilter>) -> Manifest {
        Manifest {
            id: "test",
            name: "Test",
            description: "",
            hid,
            ddc: false,
        }
    }

    #[test]
    fn filter_matches_only_given_fields() {
        let c = candidate("p", 0x1038, 0x22a1, 0xffc0, 0x01);
        assert!(HidFilter::default().matches(&c));
        assert!(HidFilter {
            vendor_id: Some(0x1038),
            ..Default::default()
        }
        .matches(&c));
        assert!(!HidFilter {
            vendor_id: Some(0x1532),
            ..Default::default()
        }
        .matches(&c));
        assert!(!HidFilter {
            vendor_id: Some(0x1038),
            usage_page: Some(0xff00),
            ..Default::default()
        }
        .matches(&c));
    }

    #[test]
    fn host_refuses_devices_outside_manifest() {
        let allowed = candidate("ok", 0x1038, 0x22a1, 0xffc0, 0x01);
        let other = candidate("no", 0x1532, 0x00ab, 0x0001, 0x02);
        let host = ScriptedBackend::new()
            .with_device("ok", ScriptedHid::default())
            .with_device("no", ScriptedHid::default())
            .into_host(vec![allowed.clone(), other.clone()]);
        let m = manifest(vec![HidFilter {
            vendor_id: Some(0x1038),
            ..Default::default()
        }]);

        let visible: Vec<_> = host.candidates_for(&m).map(|c| c.vendor_id).collect();
        assert_eq!(visible, [0x1038]);
        assert!(host.open_for(&m, &allowed).is_ok());
        let err = host.open_for(&m, &other).err().unwrap().to_string();
        assert!(err.contains("no permission"), "{err}");
    }

    #[test]
    fn busy_interfaces_are_noted_once_and_only_vendor_ones() {
        use crate::testing::BusyHid;
        let vendor = candidate("v", 0x1038, 0x22a1, 0xffc0, 0x01);
        let mouse = candidate("m", 0x1038, 0x22a1, 0x0001, 0x02);
        let host = ScriptedBackend::new()
            .with_transport("v", Box::new(BusyHid))
            .with_transport("m", Box::new(BusyHid))
            .into_host(vec![vendor.clone(), mouse.clone()]);
        let m = manifest(vec![HidFilter {
            vendor_id: Some(0x1038),
            ..Default::default()
        }]);
        let mut v = host.open_for(&m, &vendor).unwrap();
        let mut buf = [0u8; 8];
        for _ in 0..3 {
            let e = v.write(&[0, 1]).unwrap_err();
            assert!(is_busy(&e), "{e:#}");
            assert!(format!("{e:#}").contains(BUSY_TEXT));
        }
        // The system's own mouse collection isn't "another app".
        let mut ms = host.open_for(&m, &mouse).unwrap();
        assert!(ms.read_timeout(&mut buf, 0).is_err());

        let busy = host.take_busy();
        assert_eq!(busy.len(), 1);
        assert_eq!(busy[0].module, "test");
        assert_eq!(busy[0].candidate.usage_page, 0xffc0);
        assert!(host.take_busy().is_empty(), "taken");
    }

    #[test]
    fn busy_text_covers_each_os() {
        for m in [
            "hid_write/WriteFile: (0x00000005) Access is denied.",
            "The process cannot access the file because it is being used by another process.",
            "hid_open_path: (0x00000020) sharing violation",
            "Device or resource busy (os error 16)",
            "IOHIDDeviceOpen failed: (0xE00002C5) exclusive access and device already open",
            "Arctis Nova 7: in use by another app (x)",
        ] {
            assert!(is_busy_text(m), "{m}");
        }
        for m in ["timed out", "no reply", "unexpected report", "device off"] {
            assert!(!is_busy_text(m), "{m}");
        }
        assert!(is_busy(&anyhow::Error::new(Busy("x".into()))));
        assert!(is_busy(
            &anyhow::Error::new(Busy("x".into())).context("reading battery")
        ));
    }

    #[test]
    fn module_without_hid_filters_sees_nothing() {
        let c = candidate("p", 0x046d, 0xc232, 0x0001, 0x06);
        let host = ScriptedBackend::new().into_host(vec![c.clone()]);
        let m = manifest(vec![]);
        assert_eq!(host.candidates_for(&m).count(), 0);
        assert!(host.open_for(&m, &c).is_err());
    }

    #[test]
    fn parse_values_by_kind() {
        let range = SettingKind::Range {
            min: 0,
            max: 100,
            step: 1,
        };
        assert_eq!(Value::parse_for(&range, "40").unwrap(), Value::Int(40));
        assert!(Value::parse_for(&range, "101").is_err());
        assert!(Value::parse_for(&range, "abc").is_err());

        assert_eq!(
            Value::parse_for(&SettingKind::Toggle, "on").unwrap(),
            Value::Bool(true)
        );
        assert_eq!(
            Value::parse_for(&SettingKind::Toggle, "off").unwrap(),
            Value::Bool(false)
        );

        let choice = SettingKind::Choice(vec!["HDMI 1".into(), "DisplayPort".into()]);
        assert_eq!(
            Value::parse_for(&choice, "displayport").unwrap(),
            Value::Text("DisplayPort".into())
        );
        assert!(Value::parse_for(&choice, "VGA").is_err());

        assert!(Value::parse_for(&SettingKind::Info, "1").is_err());

        assert_eq!(
            Value::parse_for(&SettingKind::Color, "#00ff6a").unwrap(),
            Value::Color([0, 0xff, 0x6a])
        );
        assert_eq!(
            Value::parse_for(&SettingKind::Color, "FF0000").unwrap(),
            Value::Color([0xff, 0, 0])
        );
        assert!(Value::parse_for(&SettingKind::Color, "#fff").is_err());
        assert!(Value::parse_for(&SettingKind::Color, "#gg0000").is_err());
        assert_eq!(Value::Color([0, 0xff, 0x6a]).to_string(), "#00FF6A");
        assert!(Value::Color([1, 2, 3])
            .check_for(&SettingKind::Color)
            .is_ok());
        assert!(Value::Text("#010203".into())
            .check_for(&SettingKind::Color)
            .is_err());
    }

    #[test]
    fn descriptor_builder_defaults() {
        let s = SettingDescriptor::new("x", "X", SettingKind::Toggle);
        assert_eq!(s.section, "Settings");
        assert!(!s.quick && !s.advanced && !s.write_only && !s.live);
        let s = s.section("Audio").unit("%").quick().write_only().order(2);
        assert_eq!((s.section, s.unit, s.order), ("Audio", Some("%"), 2));
        assert!(s.quick && s.write_only);
    }

    #[test]
    fn typed_values_are_checked_against_the_kind() {
        let dpi = SettingKind::Range {
            min: 100,
            max: 30000,
            step: 50,
        };
        assert_eq!(Value::Int(1600).check_for(&dpi).unwrap(), Value::Int(1600));
        assert_eq!(Value::Int(1624).check_for(&dpi).unwrap(), Value::Int(1600));
        assert_eq!(Value::Int(1625).check_for(&dpi).unwrap(), Value::Int(1650));
        assert_eq!(Value::Int(5).check_for(&dpi).unwrap(), Value::Int(100));
        assert_eq!(
            Value::Int(99999).check_for(&dpi).unwrap(),
            Value::Int(30000)
        );
        // A step that doesn't divide the range never rounds past max.
        let odd = SettingKind::Range {
            min: 0,
            max: 7,
            step: 3,
        };
        assert_eq!(Value::Int(7).check_for(&odd).unwrap(), Value::Int(6));
        assert!(Value::Text("1600".into()).check_for(&dpi).is_err());

        let choice = SettingKind::Choice(vec!["Off".into(), "High".into()]);
        assert!(Value::Text("High".into()).check_for(&choice).is_ok());
        assert!(Value::Text("high".into()).check_for(&choice).is_err());
        assert!(Value::Bool(true).check_for(&SettingKind::Toggle).is_ok());
        assert!(Value::Int(1).check_for(&SettingKind::Toggle).is_err());
        assert!(Value::Int(1).check_for(&SettingKind::Info).is_err());
    }

    #[test]
    fn vendor_suggestions() {
        assert_eq!(suggest_module_for_vendor(0x1532).unwrap().0, "razer");
        assert_eq!(suggest_module_for_vendor(0x1038).unwrap().0, "steelseries");
        assert!(suggest_module_for_vendor(0xFFFF).is_none());
    }
}
