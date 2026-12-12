//! The protocol between `openperiphd` and its clients (the UI, the CLI).
//!
//! # Transport
//!
//! A local socket from the `interprocess` crate: a named pipe on Windows
//! (`\\.\pipe\openperiph-<user>`), a Unix socket elsewhere. One connection
//! per client. `OPENPERIPH_PIPE` overrides the name (tests, portable setups).
//!
//! # Framing
//!
//! JSON lines: one UTF-8 JSON object per `\n`-terminated line, both ways.
//!
//! # Conversation
//!
//! 1. The client sends a [`ClientLine`] with `request: Hello { version, .. }`.
//! 2. The service answers `Hello { version, service }`, or an error if it does
//!    not speak that version, and closes.
//! 3. The client sends any requests, each with its own `id`; replies carry the
//!    same `id` and may arrive out of order (a slow DDC read doesn't hold up a
//!    battery list).
//! 4. If the client asked to `subscribe`, the service also pushes [`Event`]s
//!    as `{"event": ...}` lines at any time.
//!
//! ```text
//! → {"id":1,"request":{"type":"Hello","version":1,"client":"openperiph-ui","subscribe":true}}
//! ← {"reply":{"id":1,"result":{"Ok":{"type":"Hello","version":1,"service":"0.1.0"}}}}
//! → {"id":2,"request":{"type":"Set","device":"razer:1532:00ab","setting":"dpi","value":{"Int":1600}}}
//! ← {"reply":{"id":2,"result":{"Ok":{"type":"Done"}}}}
//! ← {"event":{"type":"SettingChanged","device":"razer:1532:00ab","setting":"dpi","value":{"Int":1600},"source":"Client"}}
//! ```
//!
//! # Versioning
//!
//! [`PROTOCOL_VERSION`] changes only for incompatible changes (a field or
//! variant removed or changing meaning). New optional fields carry
//! `#[serde(default)]`, so older clients and services ignore or default them.

mod client;
mod config;
mod server;

use serde::{Deserialize, Serialize};

pub use client::Client;
pub use config::{AccentChoice, AlertStyle, AllLighting, Config, LookChoice, ThemeChoice};
pub use openperiph_core::macros::MacroStep;
pub use openperiph_core::{
    is_busy_text, parse_color, BackupInfo, Battery, CustomKey, DefinitionStatus, DeviceKind,
    KeyAction, KeySpec, KeycodeSet, KeymapSpec, MacroSpec, SettingKind, Value,
};
/// QMK keycode tables and VIA macro text, for the keymap and macro editors.
pub use openperiph_core::{keycodes, lighting, macros, LightingRole};
pub use server::{bind, Connection, Listener};

/// 2: setting kinds `Keymap` and `Macro` (PLAN.md Phase 8), which a
/// version-1 client couldn't read.
pub const PROTOCOL_VERSION: u32 = 2;

/// The pipe / socket name for this user, so two people logged in at once
/// (fast user switching) each talk to their own service.
pub fn socket_name() -> String {
    if let Ok(n) = std::env::var("OPENPERIPH_PIPE") {
        return n;
    }
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    let user: String = user
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("openperiph-{user}")
}

// ---------------------------------------------------------------------------
// Requests
// ---------------------------------------------------------------------------

/// One line from a client.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientLine {
    pub id: u64,
    pub request: Request,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Request {
    /// Must be the first request on a connection.
    Hello {
        version: u32,
        /// For the log only, e.g. "openperiph-ui".
        client: String,
        /// Push [`Event`]s on this connection.
        #[serde(default)]
        subscribe: bool,
    },
    ListDevices,
    /// Every setting of a device with its current value. Reads the device,
    /// so it can take a moment (DDC/CI monitors).
    GetSettings {
        device: String,
    },
    Get {
        device: String,
        setting: String,
    },
    Set {
        device: String,
        setting: String,
        value: Value,
    },
    ListModules,
    /// Read and check a module package without installing it: a folder
    /// with `module.toml`, `module.wasm` and (from the registry)
    /// `module.minisig`, or a `.wasm` file with `module.toml` next to it.
    InspectModule {
        path: String,
    },
    /// Install (or update) a module from a package as in `InspectModule`.
    /// One the registry didn't sign needs `approve`: the user saw its
    /// permissions and said yes.
    InstallModule {
        path: String,
        #[serde(default)]
        approve: bool,
    },
    RemoveModule {
        id: String,
    },
    GetConfig,
    SetConfig {
        config: Config,
    },
    /// Rescan every device class now ("Scan again" in the UI).
    Rescan,
    /// Every HID interface on this PC (onboarding matches registry modules
    /// against them).
    ListInterfaces,
    /// Make a saved profile the device's active one and apply its values.
    UseProfile {
        device: String,
        name: String,
    },
    /// A new profile with the active profile's values; it becomes active.
    NewProfile {
        device: String,
        name: String,
    },
    RenameProfile {
        device: String,
        from: String,
        to: String,
    },
    /// Delete a profile. Deleting the active one switches to the first left.
    DeleteProfile {
        device: String,
        name: String,
    },
    /// Profiles from a vendor app's export (Razer Synapse `.synapse4`),
    /// added as new profiles; the active one stays. `file_name` helps tell
    /// formats apart.
    ImportProfiles {
        device: String,
        file_name: String,
        text: String,
    },
    /// Store a keyboard definition (VIA JSON text) for the device's
    /// VID:PID; the device is opened again with it. `source` says where it
    /// came from ("file qk75.json 2026-12-03"). The service checks it again.
    SetDefinition {
        device: String,
        json: String,
        source: String,
    },
    RemoveDefinition {
        device: String,
    },
    /// Backups of what the device stores itself (keymap, macros).
    ListBackups {
        device: String,
    },
    /// Take a backup now; answers with the list.
    Backup {
        device: String,
    },
    /// Put a backup back on the device (a backup of the current state is
    /// taken first).
    RestoreBackup {
        device: String,
        name: String,
    },
    /// One setting as a backup holds it (answers with a value), to show
    /// what restoring it would change.
    BackupValue {
        device: String,
        name: String,
        id: String,
    },
}

// ---------------------------------------------------------------------------
// Replies and events
// ---------------------------------------------------------------------------

/// One line from the service.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ServiceLine {
    Reply {
        id: u64,
        result: Result<Reply, String>,
    },
    Event(Event),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Reply {
    Hello {
        version: u32,
        /// The service's crate version.
        service: String,
    },
    Devices {
        devices: Vec<DeviceSummary>,
        /// HID products no module claimed (the "Unknown device" page).
        #[serde(default)]
        unknown: Vec<UnknownDevice>,
    },
    Settings {
        settings: Vec<SettingState>,
    },
    Value {
        value: Value,
    },
    Modules {
        modules: Vec<ModuleInfo>,
    },
    /// A checked module package (`InspectModule`).
    Package {
        package: PackageInfo,
    },
    Interfaces {
        interfaces: Vec<HidInterface>,
    },
    Config {
        config: Config,
    },
    /// A device's profiles after a profile request.
    Profiles {
        profiles: Profiles,
    },
    /// Profiles added by `ImportProfiles`: the device's profiles after it,
    /// and per imported profile its name (as saved) and what came across.
    Imported {
        profiles: Profiles,
        imported: Vec<ImportedProfile>,
    },
    /// Newest first.
    Backups {
        backups: Vec<BackupInfo>,
    },
    /// The request worked and has nothing to return.
    Done,
}

/// One profile an import added.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImportedProfile {
    pub name: String,
    /// Short phrases: "DPI 1800", "Sensitivity clutch: Ctrl",
    /// "button DKM_SB_99 isn't known yet".
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Event {
    DeviceAdded {
        device: DeviceSummary,
    },
    DeviceRemoved {
        id: String,
    },
    /// `battery: None` = the device stopped answering (off, asleep, out of range).
    BatteryChanged {
        device: String,
        battery: Option<Battery>,
    },
    SettingChanged {
        device: String,
        setting: String,
        value: Value,
        source: ChangeSource,
    },
    ModuleChanged {
        id: String,
    },
    ConfigChanged {
        config: Config,
    },
    /// A device's profiles changed (switched, added, renamed, deleted).
    ProfilesChanged {
        device: String,
        profiles: Profiles,
    },
}

/// Who changed a setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ChangeSource {
    /// A client (UI, CLI, tray popup) through the service.
    Client,
    /// The device itself (a DPI button, a headset's own sidetone button).
    Device,
}

// ---------------------------------------------------------------------------
// Data
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceSummary {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub manufacturer: Option<String>,
    pub kind: DeviceKind,
    pub module: String,
    /// Last known battery; `None` for devices without one, or while `offline`.
    #[serde(default)]
    pub battery: Option<Battery>,
    /// The device has a battery but stopped answering (switched off, asleep).
    #[serde(default)]
    pub offline: bool,
    /// USB vendor and product id, for "About this device".
    #[serde(default)]
    pub usb_id: Option<(u16, u16)>,
    /// The device's quick settings (descriptors only, no values), so the
    /// tray popup can lay itself out before any device is read.
    #[serde(default)]
    pub quick: Vec<Setting>,
    /// Saved profiles; `None` for devices with nothing to change.
    #[serde(default)]
    pub profiles: Option<Profiles>,
    /// For devices that use a definition file (VIA keyboards): which one
    /// is loaded. `None` for the rest.
    #[serde(default)]
    pub definition: Option<DefinitionStatus>,
    /// Another program holds the device (a vendor app opened it for itself),
    /// so it can't be read or changed until that program lets go. Settings
    /// requests answer with an error; a rescan looks again.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub busy: bool,
    /// Its lighting settings (those with a lighting role), descriptors
    /// only: the window's Lighting page writes to them without reading.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lighting: Vec<Setting>,
}

/// A device's named profiles (PLAN.md Phase 5). Every change to a setting is
/// saved to the active one, and it is applied again when the device returns.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profiles {
    pub active: String,
    /// In the order they were made.
    pub names: Vec<String>,
}

/// A HID product with no module.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct UnknownDevice {
    pub vendor_id: u16,
    pub product_id: u16,
    pub name: String,
    /// "if0 ff00/0001" per interface.
    pub interfaces: Vec<String>,
    /// A module known to support this vendor that isn't installed.
    #[serde(default)]
    pub suggested_module: Option<String>,
}

/// A setting as the UI sees it: the module's descriptor (owned, so it can
/// travel) plus the current value or why it couldn't be read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingState {
    pub setting: Setting,
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub error: Option<String>,
}

/// Owned copy of [`openperiph_core::SettingDescriptor`]; see there for what
/// each field means.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    pub id: String,
    pub label: String,
    pub kind: SettingKind,
    #[serde(default = "default_section")]
    pub section: String,
    #[serde(default)]
    pub order: i32,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub advanced: bool,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub quick: bool,
    #[serde(default)]
    pub write_only: bool,
    #[serde(default)]
    pub live: bool,
    #[serde(default)]
    pub shown_when: Option<ShownWhen>,
    /// Lighting role in its zone (the section); absent for other settings
    /// and from services that predate it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lighting: Option<LightingRole>,
}

/// Owned copy of [`openperiph_core::ShownWhen`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShownWhen {
    pub setting: String,
    pub values: Vec<String>,
}

impl ShownWhen {
    /// Whether a setting with this condition shows, given the other
    /// setting's value (`None`: unknown, so shown).
    pub fn shows(&self, value: Option<&Value>) -> bool {
        match value {
            Some(Value::Text(v)) => self.values.iter().any(|x| x == v),
            _ => true,
        }
    }
}

fn default_section() -> String {
    "Settings".into()
}

impl Setting {
    /// A setting with only the required fields (tests, simple callers).
    pub fn new(id: &str, label: &str, kind: SettingKind) -> Self {
        Self::from(&openperiph_core::SettingDescriptor::new("", "", kind)).with(id, label)
    }

    fn with(mut self, id: &str, label: &str) -> Self {
        self.id = id.into();
        self.label = label.into();
        self
    }
}

impl From<&openperiph_core::SettingDescriptor> for Setting {
    fn from(d: &openperiph_core::SettingDescriptor) -> Self {
        Self {
            id: d.id.to_owned(),
            label: d.label.to_owned(),
            kind: d.kind.clone(),
            section: d.section.to_owned(),
            order: d.order,
            unit: d.unit.map(str::to_owned),
            description: d.description.map(str::to_owned),
            advanced: d.advanced,
            icon: d.icon.map(str::to_owned),
            quick: d.quick,
            write_only: d.write_only,
            live: d.live,
            shown_when: d.shown_when.as_ref().map(|w| ShownWhen {
                setting: w.setting.to_owned(),
                values: w.values.iter().map(|v| (*v).to_owned()).collect(),
            }),
            lighting: d.lighting,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModuleInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Compiled into OpenPeriph (can't be removed).
    pub builtin: bool,
    /// What the module may talk to, in words ("SteelSeries devices (1038)").
    pub permissions: Vec<String>,
    /// How many connected devices it drives.
    pub devices: usize,
    #[serde(default)]
    pub version: String,
    /// "built-in", "bundled", "verified", "community" or "file".
    #[serde(default)]
    pub origin: String,
}

/// A module package, read and checked but not installed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PackageInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    /// "verified" or "community" (signed by the registry), or "file".
    pub origin: String,
    pub permissions: Vec<String>,
    /// The version installed now, if any.
    #[serde(default)]
    pub installed: Option<String>,
}

/// One HID interface on this PC.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HidInterface {
    pub vendor_id: u16,
    pub product_id: u16,
    pub usage_page: u16,
    pub usage: u16,
    /// The product name the device reports, if any.
    #[serde(default)]
    pub product: String,
}

// ---------------------------------------------------------------------------
// Framing
// ---------------------------------------------------------------------------

/// Serialize one message as a line (with the trailing `\n`).
pub fn encode<T: Serialize>(msg: &T) -> String {
    let mut s = serde_json::to_string(msg).expect("protocol types always serialize");
    s.push('\n');
    s
}

/// Parse one line (with or without the trailing newline).
pub fn decode<'a, T: Deserialize<'a>>(line: &'a str) -> anyhow::Result<T> {
    Ok(serde_json::from_str(line.trim_end())?)
}

#[cfg(test)]
mod fuzz;
#[cfg(test)]
mod tests;
