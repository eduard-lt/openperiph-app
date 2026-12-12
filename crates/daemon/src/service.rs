//! The service's state, independent of the tray and the OS: which devices are
//! open, their battery, low-battery alerts, hotplug rescans, and the saved
//! profiles that are put back on devices when they appear.
//!
//! The platform loop feeds it [`Event`]s and calls [`Service::on_timer`] at
//! [`Service::deadline`]; it never polls.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use openperiph_core::{suggest_module_for_vendor, HidCandidate, HidFilter};
use openperiph_core::{Battery, DeviceInfo, DeviceKind, HidHost, Manifest, Module, Value};
use openperiph_ipc::{
    ChangeSource, DeviceSummary, Event as Notice, HidInterface, ModuleInfo, PackageInfo, Reply,
    Request, ServiceLine, UnknownDevice,
};
use tracing::{info, warn};

use crate::ipc::{ClientEvent, Responder};
use crate::profiles::{Saved, Store};
use crate::worker::{Apply, Command, Watch, Worker};
use openperiph_ipc::{AlertStyle, Setting};

/// How long to wait after the last hotplug notification before rescanning.
/// One USB device announces each of its interfaces separately.
pub const HOTPLUG_SETTLE: Duration = Duration::from_millis(800);
/// Battery level must rise this far above the threshold to re-arm the alert.
const ALERT_HYSTERESIS: u8 = 5;
/// After the PC wakes, wait this long for USB devices and monitors to come
/// back, then reopen everything and put saved settings back.
pub const RESUME_SETTLE: Duration = Duration::from_secs(3);
/// Screens can take longer than that to wake, and they never leave Windows'
/// device list, so no hotplug says when they answer DDC/CI again. After a
/// resume, monitors that were there before are looked for again this often...
const MONITOR_RETRY: Duration = Duration::from_secs(5);
/// ...this many times (about 30 s in all).
const MONITOR_RETRIES: u8 = 6;
/// Pause between writes when putting saved values back on a device.
const APPLY_GAP_HID: Duration = Duration::from_millis(20);
/// DDC/CI monitors need time between commands and dislike bursts.
const APPLY_GAP_MONITOR: Duration = Duration::from_millis(150);

/// Which modules a hotplug notification concerns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceClass {
    Hid,
    Monitor,
}

impl DeviceClass {
    fn of(m: &Manifest) -> Self {
        if m.ddc {
            DeviceClass::Monitor
        } else {
            DeviceClass::Hid
        }
    }

    fn apply_gap(self) -> Duration {
        match self {
            DeviceClass::Hid => APPLY_GAP_HID,
            DeviceClass::Monitor => APPLY_GAP_MONITOR,
        }
    }
}

#[derive(Debug)]
pub enum Event {
    /// Only Windows reports hotplug so far (udev/IOKit come later).
    #[cfg_attr(not(windows), allow(dead_code))]
    Hotplug(DeviceClass),
    Battery {
        worker: u64,
        battery: Battery,
    },
    /// The device stopped answering battery requests (off, asleep, out of range).
    BatteryUnknown {
        worker: u64,
    },
    /// A setting changed, through a client or on the device itself.
    SettingChanged {
        worker: u64,
        setting: String,
        value: Value,
        source: ChangeSource,
        /// The value before, when known (device changes).
        previous: Option<Value>,
        /// The setting's descriptor, for the overlay.
        descriptor: Option<Box<Setting>>,
    },
    /// A worker finished putting saved values back ([`Command::Apply`]).
    Applied {
        worker: u64,
        /// Current values of settings the profile had no value for.
        baseline: Vec<(String, Value)>,
        /// Some setting couldn't be read or written (device off, asleep):
        /// try again when it next answers.
        incomplete: bool,
    },
    /// The PC woke from sleep or hibernation.
    #[cfg_attr(not(windows), allow(dead_code))]
    Resumed,
    /// This user's session got the screen, keyboard and mouse (`true`), or
    /// another user's session took them (`false`: fast user switching).
    #[cfg_attr(not(windows), allow(dead_code))]
    Session {
        active: bool,
    },
    /// A device's worker found the device held by another program and
    /// stopped using it.
    Busy {
        worker: u64,
    },
    /// A client connected, sent a request or left.
    Client(ClientEvent),
    /// A tray menu item, handled by the platform loop.
    #[cfg_attr(not(windows), allow(dead_code))]
    Menu(String),
}

/// Wakes the platform loop after an [`Event`] is sent from another thread.
#[derive(Clone)]
pub struct Waker(Arc<dyn Fn() + Send + Sync>);

impl Waker {
    pub fn new(f: impl Fn() + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    pub fn wake(&self) {
        (self.0)()
    }
}

/// Something worth telling the user about right away.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant)] // one at a time, rarely
pub enum Alert {
    LowBattery {
        device: String,
        name: String,
        kind: DeviceKind,
        percent: u8,
    },
    /// The device changed a setting itself (a DPI button).
    Changed {
        device: String,
        name: String,
        kind: DeviceKind,
        battery: Option<Battery>,
        setting: Setting,
        value: Value,
        previous: Option<Value>,
    },
}

impl Alert {
    /// Title and body for a Windows notification.
    pub fn text(&self) -> (String, String) {
        match self {
            Alert::LowBattery { name, percent, .. } => (
                format!("{name}: battery low"),
                format!("{percent}% left. Charge it soon."),
            ),
            Alert::Changed {
                name,
                setting,
                value,
                ..
            } => (format!("{name}: {}", setting.label), value.to_string()),
        }
    }
}

pub trait Notifier {
    /// A Windows notification (notification centre).
    fn toast(&mut self, title: &str, body: &str);
    /// The on-screen overlay. Platforms without one fall back to a toast.
    fn overlay(&mut self, alert: &Alert) {
        let (title, body) = alert.text();
        self.toast(&title, &body);
    }
    /// The app's settings changed (theme for the overlay).
    fn configure(&mut self, _config: &crate::config::Config) {}
}

#[derive(Debug, Clone)]
pub struct Settings {
    /// 0 disables low-battery alerts.
    pub low_battery_percent: u8,
    pub notifications: bool,
    pub alert_style: AlertStyle,
    pub battery_poll: Duration,
    /// Settings devices change themselves; `enabled` is "Show changes made
    /// on the device".
    pub watch: Watch,
    /// Where `<device-id>.toml` profiles live; `None` keeps them in memory.
    pub profiles_dir: Option<PathBuf>,
}

/// What the tray shows for one device.
#[derive(Debug, Clone, PartialEq)]
pub struct DeviceView {
    pub name: String,
    pub kind: DeviceKind,
    pub battery: Option<Battery>,
}

struct Entry {
    info: DeviceInfo,
    class: DeviceClass,
    worker: Worker,
    battery: Option<Battery>,
    /// Had a battery, then stopped answering.
    offline: bool,
    /// Descriptors of the device's quick settings (asked once, at open).
    quick: Vec<openperiph_ipc::Setting>,
    /// Descriptors of its lighting settings (asked once, at open).
    lighting: Vec<openperiph_ipc::Setting>,
    /// Has settings that can be changed, so it has profiles.
    profiles: bool,
    /// The last apply couldn't finish; try again when the device answers.
    retry_apply: bool,
    /// Which definition file the device uses (VIA keyboards), at open.
    definition: Option<openperiph_core::DefinitionStatus>,
}

impl Entry {
    fn summary(&self, store: &Store) -> DeviceSummary {
        DeviceSummary {
            id: self.info.id.clone(),
            name: self.info.name.clone(),
            manufacturer: self.info.manufacturer.clone(),
            kind: self.info.kind,
            module: self.info.module.into(),
            battery: self.battery,
            offline: self.offline,
            usb_id: self.info.usb_id,
            quick: self.quick.clone(),
            profiles: if self.profiles {
                store.get(&self.info.id).map(|p| p.summary())
            } else {
                None
            },
            definition: self.definition.clone(),
            busy: false,
            lighting: self.lighting.clone(),
        }
    }

    fn apply(&self, values: Vec<(String, Saved)>, force: bool) {
        let a = Apply {
            values,
            force,
            gap: self.class.apply_gap(),
        };
        let _ = self.worker.send(Command::Apply(a));
    }
}

/// A request the service itself doesn't answer (config, rescan): the
/// platform loop handles it.
pub type Unhandled = (Request, Responder);

/// Installed (WASM) modules: listing, checking, installing, removing.
/// `openperiph_builtin::store::Store` in the service; a fake in tests.
pub trait ModuleStore: Send {
    /// Every installed module, read and checked again.
    fn load(&self) -> Vec<Installed>;
    fn inspect(&self, path: &Path) -> anyhow::Result<PackageInfo>;
    /// Install; returns the module's id.
    fn install(&self, path: &Path, approve: bool) -> anyhow::Result<String>;
    fn remove(&self, id: &str) -> anyhow::Result<()>;
}

/// Keyboard definition files (VIA JSON), kept per VID:PID. The VIA
/// module's store in the service; a fake in tests.
pub trait DefinitionStore: Send {
    /// Check and keep a definition; refuses one for another VID:PID.
    fn save(&self, vid: u16, pid: u16, json: &str, source: &str) -> anyhow::Result<()>;
    fn remove(&self, vid: u16, pid: u16) -> anyhow::Result<()>;
}

/// An installed module and where it came from.
pub struct Installed {
    pub module: Box<dyn Module>,
    pub version: String,
    /// "bundled", "verified", "community" or "file".
    pub origin: &'static str,
    pub removable: bool,
}

pub struct Service {
    /// Built-in modules, after the installed ones in discovery order.
    modules: Vec<Box<dyn Module>>,
    installed: Vec<Installed>,
    store: Option<Box<dyn ModuleStore>>,
    hid: HidHost,
    entries: Vec<Entry>,
    /// Device ids already warned about in this discharge. Kept across
    /// rescans so a replug doesn't repeat the warning.
    warned: HashSet<String>,
    settings: Settings,
    notifier: Box<dyn Notifier>,
    events: Sender<Event>,
    waker: Waker,
    rescan: Option<(Instant, Vec<DeviceClass>)>,
    /// After a resume: the monitors that were there before, and how many
    /// more times to look for the ones that haven't answered yet.
    awaiting_monitors: Option<(Vec<String>, u8)>,
    next_worker: u64,
    /// Clients that subscribed to events, by connection.
    subscribers: HashMap<u64, Sender<ServiceLine>>,
    /// HID products with a vendor-defined interface that no module claimed.
    unknown: Vec<UnknownDevice>,
    profiles: Store,
    definitions: Option<Box<dyn DefinitionStore>>,
    /// HID devices another program holds (a vendor app): listed, but not
    /// opened until a rescan finds them free.
    busy: Vec<DeviceSummary>,
    /// False while another user's session has the console: devices are
    /// left to that user's service until this session gets it back.
    active: bool,
    /// The change the overlay shows now, while it shows.
    burst: Option<Burst>,
}

/// Rapid changes made on a device (DPI button pressed three times) show as
/// one overlay, updated in place: it keeps the setting that started it, and
/// "was" is the value from before the first press.
#[derive(Debug)]
struct Burst {
    device: String,
    setting: String,
    first: Option<Value>,
    /// The overlay hides at this time unless another change comes.
    until: Instant,
}

impl Service {
    pub fn new(
        modules: Vec<Box<dyn Module>>,
        hid: HidHost,
        settings: Settings,
        notifier: Box<dyn Notifier>,
        events: Sender<Event>,
        waker: Waker,
    ) -> Self {
        let profiles = Store::new(settings.profiles_dir.clone());
        Self {
            profiles,
            modules,
            installed: Vec::new(),
            store: None,
            hid,
            entries: Vec::new(),
            warned: HashSet::new(),
            settings,
            notifier,
            events,
            waker,
            rescan: None,
            burst: None,
            awaiting_monitors: None,
            next_worker: 0,
            subscribers: HashMap::new(),
            unknown: Vec::new(),
            definitions: None,
            busy: Vec::new(),
            active: true,
        }
    }

    /// Keep keyboard definitions in `definitions`.
    pub fn with_definitions(mut self, definitions: Box<dyn DefinitionStore>) -> Self {
        self.definitions = Some(definitions);
        self
    }

    /// Use installed modules from `store` (loaded now).
    pub fn with_store(mut self, store: Box<dyn ModuleStore>) -> Self {
        self.installed = store.load();
        self.store = Some(store);
        self
    }

    pub fn scan_all(&mut self) {
        self.rescan(&[DeviceClass::Hid, DeviceClass::Monitor]);
    }

    /// Close every device of these classes and discover them again.
    pub fn rescan(&mut self, classes: &[DeviceClass]) {
        if !self.active {
            return;
        }
        // Each device id, and whether it was busy.
        let before: Vec<(String, bool)> = self
            .entries
            .iter()
            .map(|e| (e.info.id.clone(), false))
            .chain(self.busy.iter().map(|b| (b.id.clone(), true)))
            .collect();
        if classes.contains(&DeviceClass::Hid) {
            self.busy.clear();
            // Notes from running devices belong to the scan before.
            let _ = self.hid.take_busy();
        }
        let (mut stopping, keep): (Vec<_>, Vec<_>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| classes.contains(&e.class));
        self.entries = keep;
        // Signal all first, then join (on drop), so slow workers overlap.
        for e in &mut stopping {
            e.worker.signal_stop();
        }
        drop(stopping);

        if classes.contains(&DeviceClass::Hid) {
            if let Err(e) = self.hid.refresh() {
                warn!("HID enumeration failed: {e:#}");
            }
        }
        let modules = self
            .installed
            .iter()
            .map(|i| i.module.as_ref())
            .chain(self.modules.iter().map(|m| m.as_ref()));
        let mut found = Vec::new();
        for m in modules {
            let class = DeviceClass::of(m.manifest());
            if !classes.contains(&class) {
                continue;
            }
            let devices = match m.discover(&self.hid) {
                Ok(d) => d,
                Err(e) => {
                    warn!(module = m.manifest().id, "discovery failed: {e:#}");
                    continue;
                }
            };
            found.extend(devices.into_iter().map(|d| (d, class)));
        }
        for (device, class) in found {
            self.start(device, class);
        }
        info!(
            devices = self.entries.len(),
            ?classes,
            "scan finished: {}",
            self.entries
                .iter()
                .map(|e| e.info.id.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        );

        if classes.contains(&DeviceClass::Hid) {
            let mut claimed: Vec<(u16, u16)> =
                self.entries.iter().filter_map(|e| e.info.usb_id).collect();
            self.busy = busy_devices(self.hid.take_busy(), &claimed, self.hid.candidates());
            for b in &self.busy {
                warn!(device = %b.id, "in use by another program; not opened");
            }
            claimed.extend(self.busy.iter().filter_map(|b| b.usb_id));
            let installed: Vec<&str> = self
                .installed
                .iter()
                .map(|i| i.module.manifest().id)
                .chain(self.modules.iter().map(|m| m.manifest().id))
                .collect();
            self.unknown = unknown_devices(self.hid.candidates(), &claimed, &installed);
        }

        if classes.contains(&DeviceClass::Monitor) {
            self.retry_missing_monitors();
        }

        // Tell clients what really came and went (a rescan reopens devices
        // that stayed plugged in; those aren't news).
        // A device that turned busy, or free, is news too: clients read it
        // again.
        for (id, _) in &before {
            let here = self.entries.iter().any(|e| &e.info.id == id)
                || self.busy.iter().any(|b| &b.id == id);
            if !here {
                self.broadcast(Notice::DeviceRemoved { id: id.clone() });
            }
        }
        let added: Vec<DeviceSummary> = self
            .summaries()
            .into_iter()
            .filter(|d| !before.contains(&(d.id.clone(), d.busy)))
            .collect();
        for device in added {
            self.broadcast(Notice::DeviceAdded { device });
        }
    }

    /// Start a worker for a device that was just discovered.
    fn start(&mut self, device: Box<dyn openperiph_core::Device>, class: DeviceClass) {
        let info = device.info().clone();
        // Descriptors need no I/O; values do, and the worker reads those.
        let descriptors = device.settings();
        let definition = device.definition();
        let quick = descriptors
            .iter()
            .filter(|s| s.quick)
            .map(openperiph_ipc::Setting::from)
            .collect();
        let lighting = descriptors
            .iter()
            .filter(|s| s.lighting.is_some())
            .map(openperiph_ipc::Setting::from)
            .collect();
        let has_profiles = descriptors
            .iter()
            .any(|s| s.kind != openperiph_core::SettingKind::Info && !s.kind.stored_on_device());
        self.next_worker += 1;
        match Worker::spawn(
            self.next_worker,
            device,
            self.settings.battery_poll,
            self.settings.watch.clone(),
            class == DeviceClass::Monitor,
            self.events.clone(),
            self.waker.clone(),
        ) {
            Ok(worker) => {
                let entry = Entry {
                    info,
                    class,
                    worker,
                    battery: None,
                    offline: false,
                    quick,
                    lighting,
                    profiles: has_profiles,
                    retry_apply: false,
                    definition,
                };
                if has_profiles {
                    // The first thing the worker does: put the active
                    // profile back.
                    let values = self
                        .profiles
                        .open(&entry.info.id, &entry.info.name)
                        .active_values();
                    entry.apply(values, false);
                }
                self.entries.push(entry);
            }
            Err(e) => warn!(device = %info.id, "could not start worker: {e}"),
        }
    }

    /// A device's definition changed: save or remove it, then open HID
    /// devices again so the device picks it up. Clients see the device
    /// go and come back, so they read it afresh.
    fn definition_request(
        &mut self,
        device: &str,
        json: Option<(String, String)>,
        reply: Responder,
    ) {
        let Some(e) = self.entries.iter().find(|e| e.info.id == device) else {
            return reply.err(format!("no device '{device}'"));
        };
        if e.definition.is_none() {
            return reply.err(format!(
                "'{}' doesn't use keyboard definitions",
                e.info.name
            ));
        }
        let Some((vid, pid)) = e.info.usb_id else {
            return reply.err("this device has no USB id");
        };
        let Some(store) = &self.definitions else {
            return reply.err("this OpenPeriph can't keep keyboard definitions");
        };
        let result = match &json {
            Some((json, source)) => store.save(vid, pid, json, source),
            None => store.remove(vid, pid),
        };
        if let Err(e) = result {
            return reply.err(format!("{e:#}"));
        }
        info!(
            device,
            removed = json.is_none(),
            "keyboard definition changed"
        );
        self.rescan(&[DeviceClass::Hid]);
        let again: Vec<DeviceSummary> = self
            .entries
            .iter()
            .filter(|e| e.info.usb_id == Some((vid, pid)))
            .map(|e| e.summary(&self.profiles))
            .collect();
        for d in again {
            self.broadcast(Notice::DeviceRemoved { id: d.id.clone() });
            self.broadcast(Notice::DeviceAdded { device: d });
        }
        reply.ok(Reply::Done);
    }

    fn broadcast(&mut self, event: Notice) {
        if self.subscribers.is_empty() {
            return;
        }
        let line = ServiceLine::Event(event);
        self.subscribers
            .retain(|_, sink| sink.send(line.clone()).is_ok());
    }

    /// Returns true if what the tray shows may have changed.
    pub fn handle(&mut self, event: Event) -> bool {
        match event {
            Event::Hotplug(_) if !self.active => false,
            Event::Hotplug(class) => {
                self.schedule_rescan(HOTPLUG_SETTLE, &[class]);
                false
            }
            Event::Battery { worker, battery } => {
                let Some(e) = self.entries.iter_mut().find(|e| e.worker.id() == worker) else {
                    return false; // from a worker stopped by a rescan
                };
                e.battery = Some(battery);
                let was_offline = std::mem::replace(&mut e.offline, false);
                info!(device = %e.info.id, percent = battery.percent, charging = battery.charging, "battery");
                // Back on (a headset off its stand): it may have forgotten
                // what was set while it was off, so write everything again.
                if e.profiles && (was_offline || e.retry_apply) {
                    e.retry_apply = false;
                    if let Some(p) = self.profiles.get(&e.info.id) {
                        e.apply(p.active_values(), was_offline);
                    }
                }
                let (id, name, kind) = (e.info.id.clone(), e.info.name.clone(), e.info.kind);
                self.check_low(&id, &name, kind, battery);
                self.broadcast(Notice::BatteryChanged {
                    device: id,
                    battery: Some(battery),
                });
                true
            }
            Event::BatteryUnknown { worker } => {
                let Some(e) = self.entries.iter_mut().find(|e| e.worker.id() == worker) else {
                    return false;
                };
                if e.battery.take().is_none() {
                    return false;
                }
                e.offline = true;
                let device = e.info.id.clone();
                self.broadcast(Notice::BatteryChanged {
                    device,
                    battery: None,
                });
                true
            }
            Event::SettingChanged {
                worker,
                setting,
                value,
                source,
                previous,
                descriptor,
            } => {
                let Some(e) = self.entries.iter().find(|e| e.worker.id() == worker) else {
                    return false;
                };
                let device = e.info.id.clone();
                // The mouse's profile button switched its on-board profile:
                // the OpenPeriph profile that names that one follows
                // (DESIGN.md › Profiles), with its lighting and the rest.
                let linked = (e.profiles && source == ChangeSource::Device && setting == ONBOARD)
                    .then(|| self.profiles.linked(&device, &setting, &value))
                    .flatten();
                if let Some(name) = linked {
                    self.switch_profile(&device, &name);
                } else if e.profiles {
                    self.profiles.record(&device, &setting, &value);
                }
                let Some(e) = self.entries.iter().find(|e| e.worker.id() == worker) else {
                    return false;
                };
                // Changes made through OpenPeriph never show the overlay.
                let watching = self
                    .settings
                    .watch
                    .enabled
                    .load(std::sync::atomic::Ordering::Relaxed);
                if source == ChangeSource::Device && watching {
                    let now = Instant::now();
                    let shown = self
                        .burst
                        .as_ref()
                        .filter(|b| b.device == device && now < b.until);
                    let (show, previous) = match shown {
                        // The next press: same overlay, first "was".
                        Some(b) if b.setting == setting => (true, b.first.clone()),
                        // Another watched setting of the same device moved
                        // with it (the DPI stage with the DPI): the UI hears
                        // of it, the overlay keeps showing the first.
                        Some(_) => (false, previous),
                        None => {
                            self.burst = Some(Burst {
                                device: device.clone(),
                                setting: setting.clone(),
                                first: previous.clone(),
                                until: now,
                            });
                            (true, previous)
                        }
                    };
                    if let (true, Some(b)) = (show, self.burst.as_mut()) {
                        b.until = now + crate::osd::CHANGE_HOLD;
                    }
                    if let (true, Some(descriptor)) = (show, descriptor) {
                        let alert = Alert::Changed {
                            device: device.clone(),
                            name: e.info.name.clone(),
                            kind: e.info.kind,
                            battery: e.battery,
                            setting: *descriptor,
                            value: value.clone(),
                            previous,
                        };
                        self.notifier.overlay(&alert);
                    }
                }
                self.broadcast(Notice::SettingChanged {
                    device,
                    setting,
                    value,
                    source,
                });
                false
            }
            Event::Applied {
                worker,
                baseline,
                incomplete,
            } => {
                let Some(e) = self.entries.iter_mut().find(|e| e.worker.id() == worker) else {
                    return false;
                };
                e.retry_apply = incomplete;
                self.profiles.fill_missing(&e.info.id, &baseline);
                false
            }
            Event::Session { active } => {
                if active == self.active {
                    return false;
                }
                self.active = active;
                if active {
                    // The other user's service may have changed settings:
                    // reopen everything, which puts the profiles back.
                    info!("this session has the console again; reopening devices");
                    self.schedule_rescan(RESUME_SETTLE, &[DeviceClass::Hid, DeviceClass::Monitor]);
                } else {
                    info!("another session has the console; letting go of devices");
                    self.release_all();
                }
                true
            }
            Event::Busy { worker } => {
                let Some(i) = self.entries.iter().position(|e| e.worker.id() == worker) else {
                    return false;
                };
                let e = self.entries.remove(i);
                let mut summary = e.summary(&self.profiles);
                drop(e); // joins the worker, which has stopped
                warn!(device = %summary.id, "in use by another program; let go of it");
                summary.busy = true;
                summary.battery = None;
                summary.quick.clear();
                self.busy.push(summary.clone());
                self.broadcast(Notice::DeviceAdded { device: summary });
                true
            }
            Event::Resumed if !self.active => false,
            Event::Resumed => {
                info!("resumed from sleep; reopening devices");
                let monitors: Vec<String> = self
                    .entries
                    .iter()
                    .filter(|e| e.class == DeviceClass::Monitor)
                    .map(|e| e.info.id.clone())
                    .collect();
                if !monitors.is_empty() {
                    // A second sleep before they woke keeps the first list.
                    let (expected, _) = self
                        .awaiting_monitors
                        .take()
                        .unwrap_or((monitors, MONITOR_RETRIES));
                    self.awaiting_monitors = Some((expected, MONITOR_RETRIES));
                }
                self.schedule_rescan(RESUME_SETTLE, &[DeviceClass::Hid, DeviceClass::Monitor]);
                false
            }
            Event::Client(ClientEvent::Subscribed { conn, sink }) => {
                self.subscribers.insert(conn, sink);
                false
            }
            Event::Client(ClientEvent::Disconnected { conn }) => {
                self.subscribers.remove(&conn);
                false
            }
            // The platform loop routes requests through `request`.
            Event::Client(ClientEvent::Request { reply, .. }) => {
                reply.0.err("not handled");
                false
            }
            Event::Menu(_) => false,
        }
    }

    /// After a resume, look for monitors again while some that were there
    /// before still don't answer.
    fn retry_missing_monitors(&mut self) {
        let Some((expected, left)) = self.awaiting_monitors.take() else {
            return;
        };
        let missing = expected
            .iter()
            .filter(|id| !self.entries.iter().any(|e| &e.info.id == *id))
            .count();
        if missing == 0 {
            return;
        }
        if left == 0 {
            warn!(
                missing,
                "monitors still not answering after resume; giving up"
            );
            return;
        }
        info!(missing, "monitors not answering yet; looking again");
        self.awaiting_monitors = Some((expected, left - 1));
        self.schedule_rescan(MONITOR_RETRY, &[DeviceClass::Monitor]);
    }

    /// Rescan these classes after `settle`, merged with a rescan already
    /// planned (the later time wins, so a burst of notifications waits for
    /// the last one).
    fn schedule_rescan(&mut self, settle: Duration, add: &[DeviceClass]) {
        let due = Instant::now() + settle;
        let (due, mut classes) = match self.rescan.take() {
            Some((d, c)) => (d.max(due), c),
            None => (due, Vec::new()),
        };
        for c in add {
            if !classes.contains(c) {
                classes.push(*c);
            }
        }
        self.rescan = Some((due, classes));
    }

    /// Profile requests: change the store, apply values if the active
    /// profile changed, tell everyone.
    fn profile_request(&mut self, request: Request, reply: Responder) {
        let device = match &request {
            Request::UseProfile { device, .. }
            | Request::NewProfile { device, .. }
            | Request::RenameProfile { device, .. }
            | Request::DeleteProfile { device, .. } => device.clone(),
            _ => return reply.err("not a profile request"),
        };
        let Some(i) = self
            .entries
            .iter()
            .position(|e| e.info.id == device && e.profiles)
        else {
            return reply.err(format!("no device '{device}' with settings"));
        };
        let result = match request {
            Request::UseProfile { name, .. } => self.profiles.use_profile(&device, &name).map(Some),
            Request::NewProfile { name, .. } => self.profiles.create(&device, &name).map(|_| None),
            Request::RenameProfile { from, to, .. } => {
                self.profiles.rename(&device, &from, &to).map(|_| None)
            }
            Request::DeleteProfile { name, .. } => self.profiles.delete(&device, &name),
            _ => unreachable!(),
        };
        let values = match result {
            Ok(v) => v,
            Err(e) => return reply.err(e),
        };
        if let Some(values) = values {
            self.entries[i].apply(values, false);
        }
        let profiles = self
            .profiles
            .get(&device)
            .map(|p| p.summary())
            .expect("opened at scan");
        info!(%device, active = %profiles.active, "profiles changed");
        reply.ok(Reply::Profiles {
            profiles: profiles.clone(),
        });
        self.broadcast(Notice::ProfilesChanged { device, profiles });
    }

    /// Make `name` the device's active profile and apply it, as
    /// `UseProfile` does, without a client asking.
    fn switch_profile(&mut self, device: &str, name: &str) {
        let Some(i) = self.entries.iter().position(|e| e.info.id == device) else {
            return;
        };
        match self.profiles.use_profile(device, name) {
            Ok(values) => self.entries[i].apply(values, false),
            Err(e) => return warn!(%device, "could not switch to profile {name}: {e:#}"),
        }
        let Some(profiles) = self.profiles.get(device).map(|p| p.summary()) else {
            return;
        };
        info!(%device, active = %profiles.active, "profile follows the on-board profile");
        self.broadcast(Notice::ProfilesChanged {
            device: device.to_owned(),
            profiles,
        });
    }

    /// `ImportProfiles`: read the export, add each profile, tell everyone.
    fn import_request(&mut self, device: &str, file_name: &str, text: &str, reply: Responder) {
        let Some(e) = self
            .entries
            .iter()
            .find(|e| e.info.id == device && e.profiles)
        else {
            return reply.err(format!("no device '{device}' with settings"));
        };
        let read = match openperiph_import::read(e.info.module, file_name, text) {
            Ok(r) => r,
            Err(err) => return reply.err(format!("{err:#}")),
        };
        let lighting = e.lighting.clone();
        let mut imported = vec![];
        for p in read {
            let mut values = p.values.clone();
            values.extend(lighting_values(&lighting, &p.lighting));
            match self.profiles.add(device, &p.name, &values) {
                Ok(name) => imported.push(openperiph_ipc::ImportedProfile {
                    name,
                    notes: p.notes,
                }),
                Err(err) => {
                    if imported.is_empty() {
                        return reply.err(format!("{err:#}"));
                    }
                    warn!(%device, "import stopped: {err:#}");
                    break;
                }
            }
        }
        let Some(profiles) = self.profiles.get(device).map(|p| p.summary()) else {
            return reply.err("no profiles");
        };
        info!(%device, count = imported.len(), "profiles imported");
        reply.ok(Reply::Imported {
            profiles: profiles.clone(),
            imported,
        });
        self.broadcast(Notice::ProfilesChanged {
            device: device.to_owned(),
            profiles,
        });
    }

    /// Answer a client request, or hand it back if it's the platform's
    /// business (config, rescan). Device reads and writes go to the device's
    /// worker, which replies itself.
    pub fn request(&mut self, request: Request, reply: Responder) -> Option<Unhandled> {
        match request {
            Request::ListDevices => reply.ok(Reply::Devices {
                devices: self.summaries(),
                unknown: self.unknown.clone(),
            }),
            Request::GetSettings { device } => self.to_worker(&device, reply, Command::Settings),
            Request::Get { device, setting } => {
                self.to_worker(&device, reply, |r| Command::Get(setting, r))
            }
            Request::Set {
                device,
                setting,
                value,
            } => self.to_worker(&device, reply, |r| Command::Set(setting, value, r)),
            Request::ListModules => reply.ok(Reply::Modules {
                modules: self.module_infos(),
            }),
            Request::ListInterfaces => reply.ok(Reply::Interfaces {
                interfaces: self
                    .hid
                    .candidates()
                    .iter()
                    .map(|c| HidInterface {
                        vendor_id: c.vendor_id,
                        product_id: c.product_id,
                        usage_page: c.usage_page,
                        usage: c.usage,
                        product: c.product.clone().unwrap_or_default(),
                    })
                    .collect(),
            }),
            Request::InspectModule { path } => match &self.store {
                None => reply.err("this OpenPeriph can't install modules"),
                Some(store) => match store.inspect(Path::new(&path)) {
                    Ok(mut package) => {
                        package.installed = self
                            .installed
                            .iter()
                            .find(|i| i.module.manifest().id == package.id)
                            .map(|i| i.version.clone());
                        reply.ok(Reply::Package { package })
                    }
                    Err(e) => reply.err(format!("{e:#}")),
                },
            },
            Request::InstallModule { path, approve } => {
                let result = match &self.store {
                    None => Err(anyhow::anyhow!("this OpenPeriph can't install modules")),
                    Some(store) => store.install(Path::new(&path), approve),
                };
                match result {
                    Ok(id) => {
                        info!(module = %id, "module installed");
                        self.modules_changed(&id);
                        reply.ok(Reply::Done)
                    }
                    Err(e) => {
                        warn!("installing a module failed: {e:#}");
                        reply.err(format!("{e:#}"))
                    }
                }
            }
            Request::RemoveModule { id } => {
                if self.modules.iter().any(|m| m.manifest().id == id) {
                    return {
                        reply.err(format!("'{id}' is built in and can't be removed."));
                        None
                    };
                }
                let result = match &self.store {
                    None => Err(anyhow::anyhow!("no module '{id}'")),
                    Some(store) => store.remove(&id),
                };
                match result {
                    Ok(()) => {
                        info!(module = %id, "module removed");
                        self.modules_changed(&id);
                        reply.ok(Reply::Done)
                    }
                    Err(e) => reply.err(format!("{e:#}")),
                }
            }
            Request::Hello { .. } => reply.err("already connected"),
            r @ (Request::UseProfile { .. }
            | Request::NewProfile { .. }
            | Request::RenameProfile { .. }
            | Request::DeleteProfile { .. }) => self.profile_request(r, reply),
            Request::ImportProfiles {
                device,
                file_name,
                text,
            } => self.import_request(&device, &file_name, &text, reply),
            Request::SetDefinition {
                device,
                json,
                source,
            } => self.definition_request(&device, Some((json, source)), reply),
            Request::RemoveDefinition { device } => self.definition_request(&device, None, reply),
            Request::ListBackups { device } => self.to_worker(&device, reply, Command::Backups),
            Request::Backup { device } => self.to_worker(&device, reply, Command::Backup),
            Request::RestoreBackup { device, name } => {
                self.to_worker(&device, reply, |r| Command::Restore(name, r))
            }
            Request::BackupValue { device, name, id } => {
                self.to_worker(&device, reply, |r| Command::BackupValue(name, id, r))
            }
            other => return Some((other, reply)),
        }
        None
    }

    fn to_worker(&self, device: &str, reply: Responder, cmd: impl FnOnce(Responder) -> Command) {
        if let Some(b) = self.busy.iter().find(|b| b.id == device) {
            return reply.err(format!(
                "{} is {} (another program has it open)",
                b.name,
                openperiph_core::BUSY_TEXT
            ));
        }
        let Some(e) = self.entries.iter().find(|e| e.info.id == device) else {
            return reply.err(format!("no device '{device}'"));
        };
        if let Err(cmd) = e.worker.send(cmd(reply)) {
            let reply = match cmd {
                Command::Settings(r)
                | Command::Get(_, r)
                | Command::Set(_, _, r)
                | Command::Backups(r)
                | Command::Backup(r)
                | Command::Restore(_, r)
                | Command::BackupValue(_, _, r) => r,
                Command::Apply(_) => return,
            };
            reply.err(format!("'{device}' is not available"));
        }
    }

    /// Devices for clients, in display order.
    pub fn summaries(&self) -> Vec<DeviceSummary> {
        let mut v: Vec<DeviceSummary> = self
            .entries
            .iter()
            .map(|e| e.summary(&self.profiles))
            .chain(self.busy.iter().cloned())
            .collect();
        v.sort_by(|a, b| (kind_order(a.kind), &a.name).cmp(&(kind_order(b.kind), &b.name)));
        v
    }

    /// Stop every worker and wait for them, closing every device; forget
    /// pending rescans. Profiles are saved.
    fn release_all(&mut self) {
        let ids: Vec<String> = self.summaries().into_iter().map(|d| d.id).collect();
        self.rescan = None;
        self.awaiting_monitors = None;
        for e in &mut self.entries {
            e.worker.signal_stop();
        }
        self.entries.clear();
        self.busy.clear();
        self.profiles.flush();
        for id in ids {
            self.broadcast(Notice::DeviceRemoved { id });
        }
    }

    /// Installed modules changed: load them again and reopen HID devices,
    /// so a new module finds its devices and a removed one lets go of them.
    /// (Devices hold what they need of their module, so the old module
    /// objects can go before the rescan closes those devices.)
    fn modules_changed(&mut self, id: &str) {
        if let Some(store) = &self.store {
            self.installed = store.load();
        }
        self.rescan(&[DeviceClass::Hid]);
        self.broadcast(Notice::ModuleChanged { id: id.to_owned() });
    }

    fn module_infos(&self) -> Vec<ModuleInfo> {
        let info = |m: &dyn Module, builtin: bool, version: &str, origin: &str| {
            let mf = m.manifest();
            ModuleInfo {
                id: mf.id.into(),
                name: mf.name.into(),
                description: mf.description.into(),
                builtin,
                permissions: permissions(mf),
                devices: self
                    .entries
                    .iter()
                    .filter(|e| e.info.module == mf.id)
                    .count(),
                version: version.into(),
                origin: origin.into(),
            }
        };
        self.installed
            .iter()
            .map(|i| info(i.module.as_ref(), !i.removable, &i.version, i.origin))
            .chain(
                self.modules
                    .iter()
                    .map(|m| info(m.as_ref(), true, env!("CARGO_PKG_VERSION"), "built-in")),
            )
            .collect()
    }

    /// Change the alert settings (from the app's Settings page).
    pub fn set_alerts(&mut self, c: &crate::config::Config) {
        self.settings.low_battery_percent = c.low_battery_percent.min(100);
        self.settings.notifications = c.notifications;
        self.settings.alert_style = c.alert_style;
        self.settings
            .watch
            .enabled
            .store(c.show_device_changes, std::sync::atomic::Ordering::Relaxed);
        self.notifier.configure(c);
    }

    /// Tell subscribers the config changed (after `SetConfig`).
    pub fn config_changed(&mut self, config: &crate::config::Config) {
        self.broadcast(Notice::ConfigChanged {
            config: config.clone(),
        });
    }

    fn check_low(&mut self, id: &str, name: &str, kind: DeviceKind, b: Battery) {
        let threshold = self.settings.low_battery_percent;
        if threshold == 0 {
            return;
        }
        if b.charging || b.percent > threshold.saturating_add(ALERT_HYSTERESIS) {
            self.warned.remove(id);
        } else if b.percent <= threshold && self.warned.insert(id.to_owned()) {
            warn!(device = %id, percent = b.percent, "low battery");
            if self.settings.notifications {
                let alert = Alert::LowBattery {
                    device: id.to_owned(),
                    name: name.to_owned(),
                    kind,
                    percent: b.percent,
                };
                match self.settings.alert_style {
                    AlertStyle::OnScreen => self.notifier.overlay(&alert),
                    AlertStyle::Windows => {
                        let (title, body) = alert.text();
                        self.notifier.toast(&title, &body);
                    }
                }
            }
        }
    }

    /// When the platform loop should call [`Service::on_timer`].
    pub fn deadline(&self) -> Option<Instant> {
        let rescan = self.rescan.as_ref().map(|r| r.0);
        match (rescan, self.profiles.deadline()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Returns true if what the tray shows may have changed.
    pub fn on_timer(&mut self, now: Instant) -> bool {
        if self.profiles.deadline().is_some_and(|d| now >= d) {
            self.profiles.flush();
        }
        match self.rescan.take() {
            Some((due, classes)) if now >= due => {
                self.rescan(&classes);
                true
            }
            other => {
                self.rescan = other;
                false
            }
        }
    }

    /// Devices sorted for display: by kind, then name.
    pub fn devices(&self) -> Vec<DeviceView> {
        let mut v: Vec<DeviceView> = self
            .entries
            .iter()
            .map(|e| DeviceView {
                name: e.info.name.clone(),
                kind: e.info.kind,
                battery: e.battery,
            })
            .chain(self.busy.iter().map(|b| DeviceView {
                name: b.name.clone(),
                kind: b.kind,
                battery: None,
            }))
            .collect();
        v.sort_by(|a, b| (kind_order(a.kind), &a.name).cmp(&(kind_order(b.kind), &b.name)));
        v
    }

    pub fn low_battery_percent(&self) -> u8 {
        self.settings.low_battery_percent
    }

    /// Stop every worker and wait for them, then save profiles.
    pub fn shutdown(&mut self) {
        for e in &mut self.entries {
            e.worker.signal_stop();
        }
        self.entries.clear();
        self.profiles.flush();
    }
}

/// Devices a module couldn't use because another program holds them, one
/// per product, unless a module opened the product anyway. The id is what
/// the module would have given it (`<module>:<vid>:<pid>:<serial>`, the
/// pattern every built-in and vendor module uses), so a device page stays
/// on it when it frees up.
fn busy_devices(
    busy: Vec<openperiph_core::BusyInterface>,
    claimed: &[(u16, u16)],
    candidates: &[HidCandidate],
) -> Vec<DeviceSummary> {
    let mut out: Vec<DeviceSummary> = Vec::new();
    for b in busy {
        let c = &b.candidate;
        let usb = (c.vendor_id, c.product_id);
        if claimed.contains(&usb) || out.iter().any(|d| d.usb_id == Some(usb)) {
            continue;
        }
        // The product's other interfaces say what it is.
        let siblings = candidates
            .iter()
            .filter(|s| (s.vendor_id, s.product_id) == usb && s.usage_page == 0x01);
        let mut kind = DeviceKind::Other;
        for s in siblings {
            match s.usage {
                0x02 => kind = DeviceKind::Mouse,
                0x06 if kind != DeviceKind::Mouse => kind = DeviceKind::Keyboard,
                _ => {}
            }
        }
        if b.module == "via" {
            kind = DeviceKind::Keyboard;
        }
        out.push(DeviceSummary {
            id: format!(
                "{}:{:04x}:{:04x}:{}",
                b.module,
                c.vendor_id,
                c.product_id,
                c.serial.as_deref().unwrap_or("0")
            ),
            name: c
                .product
                .clone()
                .filter(|p| !p.trim().is_empty())
                .unwrap_or_else(|| format!("USB device {:04x}:{:04x}", c.vendor_id, c.product_id)),
            manufacturer: c.manufacturer.clone(),
            kind,
            module: b.module,
            battery: None,
            offline: false,
            usb_id: Some(usb),
            quick: Vec::new(),
            profiles: None,
            definition: None,
            busy: true,
            lighting: Vec::new(),
        });
    }
    out
}

/// HID products no module claimed that look configurable: they have a
/// vendor-defined interface (usage page `ff00`–`ffff`), which is where vendor
/// protocols live. Plain keyboards and mice without one are left out; they
/// work without OpenPeriph.
fn unknown_devices(
    candidates: &[HidCandidate],
    claimed: &[(u16, u16)],
    installed: &[&str],
) -> Vec<UnknownDevice> {
    let mut out: Vec<UnknownDevice> = Vec::new();
    for c in candidates {
        let key = (c.vendor_id, c.product_id);
        if c.vendor_id == 0 || claimed.contains(&key) {
            continue;
        }
        let iface = format!(
            "if{} {:04x}/{:04x}",
            c.interface_number, c.usage_page, c.usage
        );
        match out.iter_mut().find(|u| (u.vendor_id, u.product_id) == key) {
            Some(u) => u.interfaces.push(iface),
            None => out.push(UnknownDevice {
                vendor_id: c.vendor_id,
                product_id: c.product_id,
                name: format!(
                    "{} {}",
                    c.manufacturer.as_deref().unwrap_or(""),
                    c.product.as_deref().unwrap_or("")
                )
                .trim()
                .to_owned(),
                interfaces: vec![iface],
                suggested_module: suggest_module_for_vendor(c.vendor_id)
                    .map(|(id, _)| id)
                    .filter(|id| !installed.contains(id))
                    .map(str::to_owned),
            }),
        }
    }
    out.retain(|u| {
        candidates.iter().any(|c| {
            (c.vendor_id, c.product_id) == (u.vendor_id, u.product_id) && c.usage_page >= 0xff00
        })
    });
    out
}

/// A module's HID and DDC permissions in words, for the Modules page.
fn permissions(m: &Manifest) -> Vec<String> {
    permission_words(&m.hid, m.ddc)
}

/// The setting a mouse's on-board profile is in (Razer). An OpenPeriph
/// profile that names one is linked to it.
const ONBOARD: &str = "onboard_profile";

/// An imported profile's lighting as values of the device's lighting
/// settings: every zone gets the effect, colour and brightness.
fn lighting_values(
    settings: &[openperiph_ipc::Setting],
    l: &openperiph_import::Lighting,
) -> Vec<(String, openperiph_core::Value)> {
    use openperiph_core::{LightingRole, SettingKind, Value};
    let mut out = vec![];
    for s in settings {
        let v = match (s.lighting, &s.kind) {
            (Some(LightingRole::Effect), SettingKind::Choice(o)) => l
                .effect
                .and_then(|e| o.iter().find(|x| x.eq_ignore_ascii_case(e)))
                .map(|x| Value::Text(x.clone())),
            (Some(LightingRole::Color), _) => l.color.map(Value::Color),
            (Some(LightingRole::Brightness), SettingKind::Range { min, max, .. }) => l
                .brightness
                .map(|b| Value::Int(min + (max - min) * b / 100)),
            _ => None,
        };
        if let Some(v) = v {
            out.push((s.id.clone(), v));
        }
    }
    out
}

pub fn permission_words(hid: &[HidFilter], ddc: bool) -> Vec<String> {
    let mut v: Vec<String> = hid
        .iter()
        .map(|f| {
            let mut parts = Vec::new();
            match f.vendor_id {
                Some(vid) => parts.push(format!("vendor {vid:04x}")),
                None => parts.push("any vendor".into()),
            }
            if let Some(pid) = f.product_id {
                parts.push(format!("product {pid:04x}"));
            }
            if let Some(page) = f.usage_page {
                parts.push(format!("page {page:04x}"));
            }
            if let Some(u) = f.usage {
                parts.push(format!("usage {u:04x}"));
            }
            format!("HID: {}", parts.join(", "))
        })
        .collect();
    if ddc {
        v.push("Monitors over DDC/CI".into());
    }
    v
}

fn kind_order(k: DeviceKind) -> u8 {
    match k {
        DeviceKind::Mouse => 0,
        DeviceKind::Keyboard => 1,
        DeviceKind::Headset => 2,
        DeviceKind::Receiver => 3,
        DeviceKind::Other => 4,
        DeviceKind::Monitor => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::Responder;
    use anyhow::{bail, Result};
    use openperiph_core::testing::ScriptedBackend;
    use openperiph_core::{Device, HidFilter, SettingDescriptor, SettingKind, Value};
    use openperiph_ipc::{Event as Notice, Reply, Request, ServiceLine};
    use std::sync::mpsc::{self, Receiver};
    use std::sync::Mutex;

    type Shared<T> = Arc<Mutex<T>>;

    /// Devices currently "plugged in": (id, battery), and every write any
    /// of them received ("m1 dpi=1600").
    #[derive(Clone, Default)]
    /// Devices whose id starts with "kb" are keyboards that use a
    /// definition: the third field is the stored one's name.
    struct Plugged(
        Shared<Vec<(String, Shared<Option<Battery>>)>>,
        Shared<Vec<String>>,
        Shared<Option<String>>,
    );

    /// Keeps a "definition" (its text is its name) in a `Plugged`;
    /// refuses the text "bad".
    struct FakeDefinitions(Shared<Option<String>>);

    impl DefinitionStore for FakeDefinitions {
        fn save(&self, vid: u16, pid: u16, json: &str, _source: &str) -> Result<()> {
            assert_eq!((vid, pid), (0x320F, 0x5055));
            if json == "bad" {
                bail!("not a VIA definition");
            }
            *self.0.lock().unwrap() = Some(json.into());
            Ok(())
        }
        fn remove(&self, _vid: u16, _pid: u16) -> Result<()> {
            *self.0.lock().unwrap() = None;
            Ok(())
        }
    }

    impl Plugged {
        fn plug(&self, id: &str, battery: Option<Battery>) -> Shared<Option<Battery>> {
            let b = Arc::new(Mutex::new(battery));
            self.0.lock().unwrap().push((id.into(), b.clone()));
            b
        }
        fn unplug(&self, id: &str) {
            self.0.lock().unwrap().retain(|(i, _)| i != id);
        }
        /// Writes since the last call.
        fn writes(&self) -> Vec<String> {
            std::mem::take(&mut *self.1.lock().unwrap())
        }
    }

    struct FakeModule {
        manifest: Manifest,
        plugged: Plugged,
    }

    impl FakeModule {
        fn boxed(id: &'static str, ddc: bool, plugged: Plugged) -> Box<dyn Module> {
            Box::new(Self {
                manifest: Manifest {
                    id,
                    name: id,
                    description: "",
                    hid: if ddc {
                        vec![]
                    } else {
                        vec![HidFilter::default()]
                    },
                    ddc,
                },
                plugged,
            })
        }
    }

    impl Module for FakeModule {
        fn manifest(&self) -> &Manifest {
            &self.manifest
        }
        fn discover(&self, _host: &HidHost) -> Result<Vec<Box<dyn Device>>> {
            Ok(self
                .plugged
                .0
                .lock()
                .unwrap()
                .iter()
                .map(|(id, battery)| {
                    let kb = id.starts_with("kb");
                    Box::new(FakeDevice {
                        definition: kb.then(|| openperiph_core::DefinitionStatus {
                            name: self.plugged.2.lock().unwrap().clone(),
                            source: None,
                            error: None,
                        }),
                        info: DeviceInfo {
                            id: id.clone(),
                            name: format!("Device {id}"),
                            manufacturer: None,
                            kind: if self.manifest.ddc {
                                DeviceKind::Monitor
                            } else {
                                DeviceKind::Mouse
                            },
                            module: self.manifest.id,
                            usb_id: kb.then_some((0x320F, 0x5055)),
                        },
                        battery: battery.clone(),
                        dpi: 800,
                        mode: None,
                        writes: self.plugged.1.clone(),
                    }) as Box<dyn Device>
                })
                .collect())
        }
    }

    /// A fresh one forgets everything: DPI back to 800, `mode` (write-only)
    /// unknown until set.
    struct FakeDevice {
        definition: Option<openperiph_core::DefinitionStatus>,
        info: DeviceInfo,
        battery: Shared<Option<Battery>>,
        dpi: i64,
        mode: Option<Value>,
        writes: Shared<Vec<String>>,
    }

    impl Device for FakeDevice {
        fn info(&self) -> &DeviceInfo {
            &self.info
        }
        fn definition(&self) -> Option<openperiph_core::DefinitionStatus> {
            self.definition.clone()
        }
        fn battery(&mut self) -> Result<Option<Battery>> {
            match *self.battery.lock().unwrap() {
                Some(b) if b == OFF => bail!("device is off"),
                Some(b) if b == TAKEN => {
                    Err(openperiph_core::Busy("(0x00000005) Access is denied.".into()).into())
                }
                other => Ok(other),
            }
        }
        fn settings(&self) -> Vec<SettingDescriptor> {
            vec![
                SettingDescriptor::new(
                    "dpi",
                    "DPI",
                    SettingKind::Range {
                        min: 100,
                        max: 3200,
                        step: 100,
                    },
                ),
                SettingDescriptor::new(
                    "mode",
                    "Mode",
                    SettingKind::Choice(vec!["A".into(), "B".into()]),
                )
                .write_only(),
                SettingDescriptor::new("fw", "Firmware", SettingKind::Info),
            ]
        }
        fn watched(&self) -> &'static [&'static str] {
            &["dpi"]
        }
        fn get(&mut self, id: &str) -> Result<Value> {
            match id {
                // Switched off, it loses what was set: back to 800 after.
                "dpi" if self.battery.lock().unwrap().is_some_and(|b| b == OFF) => {
                    self.dpi = 800;
                    bail!("device is off")
                }
                "dpi" => Ok(Value::Int(self.dpi)),
                "mode" => self
                    .mode
                    .clone()
                    .ok_or_else(|| anyhow::anyhow!("set it once")),
                "fw" => Ok(Value::Text("1.0".into())),
                _ => bail!("no setting {id}"),
            }
        }
        fn set(&mut self, id: &str, v: Value) -> Result<()> {
            if self.battery.lock().unwrap().is_some_and(|b| b == OFF) {
                bail!("device is off");
            }
            self.writes
                .lock()
                .unwrap()
                .push(format!("{} {id}={v}", self.info.id));
            match (id, v) {
                ("dpi", Value::Int(3200)) => bail!("the mouse didn't accept it"),
                ("dpi", Value::Int(v)) => {
                    self.dpi = v;
                    Ok(())
                }
                ("mode", v) => {
                    self.mode = Some(v);
                    Ok(())
                }
                ("fw", _) => panic!("an Info setting was written"),
                _ => bail!("bad set"),
            }
        }
    }

    #[derive(Clone, Default)]
    struct Recorder(Shared<Vec<String>>);

    impl Notifier for Recorder {
        fn toast(&mut self, title: &str, body: &str) {
            self.0.lock().unwrap().push(format!("{title} | {body}"));
        }
        fn overlay(&mut self, alert: &Alert) {
            let (title, mut body) = alert.text();
            if let Alert::Changed {
                previous: Some(p), ..
            } = alert
            {
                body = format!("{body} (was {p})");
            }
            self.0
                .lock()
                .unwrap()
                .push(format!("overlay: {title} | {body}"));
        }
    }

    struct Harness {
        service: Service,
        rx: Receiver<Event>,
        notes: Recorder,
        mice: Plugged,
        monitors: Plugged,
    }

    fn harness(poll: Duration) -> Harness {
        harness_with(poll, Watch::off())
    }

    fn harness_with(poll: Duration, watch: Watch) -> Harness {
        let (tx, rx) = mpsc::channel();
        let (mice, monitors, notes) = (Plugged::default(), Plugged::default(), Recorder::default());
        let service = Service::new(
            vec![
                FakeModule::boxed("mice", false, mice.clone()),
                FakeModule::boxed("monitors", true, monitors.clone()),
            ],
            ScriptedBackend::new().into_host(vec![]),
            Settings {
                low_battery_percent: 15,
                notifications: true,
                alert_style: AlertStyle::Windows,
                battery_poll: poll,
                watch,
                profiles_dir: None,
            },
            Box::new(notes.clone()),
            tx,
            Waker::new(|| {}),
        )
        .with_definitions(Box::new(FakeDefinitions(mice.2.clone())));
        Harness {
            service,
            rx,
            notes,
            mice,
            monitors,
        }
    }

    impl Harness {
        /// The next worker event, after handling any profile applies
        /// (every new worker starts with one).
        fn next(&mut self) -> Event {
            loop {
                let ev = self
                    .rx
                    .recv_timeout(Duration::from_secs(5))
                    .expect("worker event");
                if matches!(ev, Event::Applied { .. }) {
                    self.service.handle(ev);
                    continue;
                }
                return ev;
            }
        }
        /// Feed the next worker event to the service.
        fn pump(&mut self) -> bool {
            let ev = self.next();
            self.service.handle(ev)
        }
        /// Pump until the service accepts this battery reading (skipping
        /// stale events and intermediate readings).
        fn expect(&mut self, battery: Option<Battery>) {
            loop {
                let ev = self
                    .rx
                    .recv_timeout(Duration::from_secs(5))
                    .expect("worker event");
                let matches =
                    matches!(&ev, Event::Battery { battery: b, .. } if Some(*b) == battery);
                if self.service.handle(ev) && matches {
                    return;
                }
            }
        }
        fn notes(&self) -> Vec<String> {
            self.notes.0.lock().unwrap().clone()
        }
        fn battery_of(&self, name: &str) -> Option<Battery> {
            self.service
                .devices()
                .into_iter()
                .find(|d| d.name == name)
                .unwrap()
                .battery
        }
    }

    fn bat(percent: u8, charging: bool) -> Option<Battery> {
        Some(Battery { percent, charging })
    }

    const SLOW: Duration = Duration::from_secs(3600);

    #[test]
    fn scan_lists_devices_and_reports_battery() {
        let mut h = harness(SLOW);
        h.mice.plug("m1", bat(80, false));
        h.monitors.plug("d1", None);
        h.service.scan_all();

        let names: Vec<_> = h.service.devices().into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["Device m1", "Device d1"]); // mice before monitors

        assert!(h.pump());
        assert_eq!(h.battery_of("Device m1"), bat(80, false));
        assert_eq!(h.battery_of("Device d1"), None);
        assert!(h.notes().is_empty());
    }

    #[test]
    fn battery_is_polled_and_low_alert_fires_once_per_discharge() {
        let mut h = harness(Duration::from_millis(20));
        let level = h.mice.plug("m1", bat(16, false));
        h.service.scan_all();
        h.expect(bat(16, false));
        assert!(h.notes().is_empty());

        *level.lock().unwrap() = bat(15, false);
        h.expect(bat(15, false));
        assert_eq!(
            h.notes(),
            ["Device m1: battery low | 15% left. Charge it soon."]
        );

        *level.lock().unwrap() = bat(9, false);
        h.expect(bat(9, false));
        assert_eq!(h.notes().len(), 1, "only once per discharge");

        // A replug (rescan) must not repeat it either.
        h.service.rescan(&[DeviceClass::Hid]);
        h.expect(bat(9, false));
        assert_eq!(h.notes().len(), 1);

        // Charging re-arms it.
        *level.lock().unwrap() = bat(10, true);
        h.expect(bat(10, true));
        *level.lock().unwrap() = bat(8, false);
        h.expect(bat(8, false));
        assert_eq!(h.notes().len(), 2);
    }

    #[test]
    fn hotplug_waits_to_settle_then_rescans_only_that_class() {
        let mut h = harness(SLOW);
        h.mice.plug("m1", None);
        h.monitors.plug("d1", None);
        h.service.scan_all();
        let monitor_worker = h.service.entries[1].worker.id();
        assert_eq!(h.service.deadline(), None);

        h.mice.unplug("m1");
        h.mice.plug("m2", None);
        let before = Instant::now();
        assert!(!h.service.handle(Event::Hotplug(DeviceClass::Hid)));
        h.service.handle(Event::Hotplug(DeviceClass::Hid));
        let due = h.service.deadline().unwrap();
        assert!(due >= before + HOTPLUG_SETTLE);

        assert!(!h.service.on_timer(before), "too early");
        assert_eq!(h.service.devices().len(), 2);
        assert!(h.service.on_timer(due));
        assert_eq!(h.service.deadline(), None);

        let names: Vec<_> = h.service.devices().into_iter().map(|d| d.name).collect();
        assert_eq!(names, ["Device m2", "Device d1"]);
        let monitor = h
            .service
            .entries
            .iter()
            .find(|e| e.class == DeviceClass::Monitor);
        assert_eq!(
            monitor.unwrap().worker.id(),
            monitor_worker,
            "monitor untouched"
        );
    }

    #[test]
    fn events_from_stopped_workers_are_ignored() {
        let mut h = harness(SLOW);
        h.mice.plug("m1", bat(50, false));
        h.service.scan_all();
        let stale = h.next();
        h.service.rescan(&[DeviceClass::Hid]);
        assert!(!h.service.handle(stale));
        assert!(h.pump(), "new worker reports again");
    }

    /// A reading the fake device turns into an error ("switched off").
    const OFF: Battery = Battery {
        percent: 255,
        charging: false,
    };
    /// Another program took the device.
    const TAKEN: Battery = Battery {
        percent: 254,
        charging: false,
    };

    #[test]
    fn battery_is_cleared_while_the_device_is_off() {
        let mut h = harness(Duration::from_millis(20));
        let level = h.mice.plug("m1", bat(60, false));
        h.service.scan_all();
        h.expect(bat(60, false));

        *level.lock().unwrap() = Some(OFF);
        let ev = h.next();
        assert!(matches!(ev, Event::BatteryUnknown { .. }));
        assert!(h.service.handle(ev));
        assert_eq!(h.battery_of("Device m1"), None);

        *level.lock().unwrap() = bat(59, false);
        h.expect(bat(59, false));
    }

    #[test]
    fn alerts_can_be_disabled() {
        let mut h = harness(SLOW);
        h.service.settings.low_battery_percent = 0;
        h.mice.plug("m1", bat(1, false));
        h.service.scan_all();
        h.pump();
        assert!(h.notes().is_empty());
    }

    fn ask(h: &mut Harness, request: Request) -> Result<Reply, String> {
        let (reply, rx) = Responder::channel(7);
        assert!(h.service.request(request, reply).is_none());
        match rx.recv_timeout(Duration::from_secs(5)).expect("a reply") {
            ServiceLine::Reply { id: 7, result } => result,
            other => panic!("unexpected {other:?}"),
        }
    }

    /// Feed worker events to the service until one matches.
    fn pump_until(h: &mut Harness, f: impl Fn(&Event) -> bool) {
        loop {
            let ev = h.rx.recv_timeout(Duration::from_secs(5)).expect("event");
            let hit = f(&ev);
            h.service.handle(ev);
            if hit {
                return;
            }
        }
    }

    fn subscribe(h: &mut Harness, conn: u64) -> Receiver<ServiceLine> {
        let (tx, rx) = mpsc::channel();
        h.service
            .handle(Event::Client(ClientEvent::Subscribed { conn, sink: tx }));
        rx
    }

    fn events(rx: &Receiver<ServiceLine>) -> Vec<Notice> {
        rx.try_iter()
            .map(|l| match l {
                ServiceLine::Event(e) => e,
                other => panic!("not an event: {other:?}"),
            })
            .collect()
    }

    #[test]
    fn a_new_definition_reopens_the_keyboard() {
        let mut h = harness(SLOW);
        h.mice.plug("kb1", None);
        h.mice.plug("m1", None);
        h.service.scan_all();
        let rx = subscribe(&mut h, 1);
        let definition = |h: &mut Harness| {
            let Ok(Reply::Devices { devices, .. }) = ask(h, Request::ListDevices) else {
                panic!()
            };
            let kb = devices.iter().find(|d| d.id == "kb1").unwrap();
            assert!(devices
                .iter()
                .find(|d| d.id == "m1")
                .unwrap()
                .definition
                .is_none());
            kb.definition.clone().unwrap().name
        };
        assert_eq!(definition(&mut h), None);

        let load = |json: &str| Request::SetDefinition {
            device: "kb1".into(),
            json: json.into(),
            source: "file qk75.json".into(),
        };
        let err = ask(&mut h, load("bad")).unwrap_err();
        assert!(err.contains("not a VIA definition"), "{err}");
        assert!(events(&rx).is_empty());

        assert!(matches!(ask(&mut h, load("Test75")), Ok(Reply::Done)));
        assert_eq!(definition(&mut h).as_deref(), Some("Test75"));
        // Clients see the keyboard go and come back, and nothing else.
        let seen: Vec<String> = events(&rx)
            .into_iter()
            .map(|e| match e {
                Notice::DeviceRemoved { id } => format!("- {id}"),
                Notice::DeviceAdded { device } => format!(
                    "+ {} {}",
                    device.id,
                    device.definition.and_then(|d| d.name).unwrap_or_default()
                ),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(seen, ["- kb1", "+ kb1 Test75"]);

        let remove = Request::RemoveDefinition {
            device: "kb1".into(),
        };
        assert!(matches!(ask(&mut h, remove), Ok(Reply::Done)));
        assert_eq!(definition(&mut h), None);

        let err = ask(
            &mut h,
            Request::SetDefinition {
                device: "m1".into(),
                json: "Test75".into(),
                source: String::new(),
            },
        )
        .unwrap_err();
        assert!(err.contains("doesn't use keyboard definitions"), "{err}");
    }

    #[test]
    fn backups_go_to_the_device() {
        let mut h = harness(SLOW);
        h.mice.plug("m1", None);
        h.service.scan_all();
        let Ok(Reply::Backups { backups }) = ask(
            &mut h,
            Request::ListBackups {
                device: "m1".into(),
            },
        ) else {
            panic!()
        };
        assert!(backups.is_empty());
        let err = ask(
            &mut h,
            Request::RestoreBackup {
                device: "m1".into(),
                name: "original".into(),
            },
        )
        .unwrap_err();
        assert!(err.contains("nothing to restore"), "{err}");
        let err = ask(
            &mut h,
            Request::Backup {
                device: "m1".into(),
            },
        )
        .unwrap_err();
        assert!(err.contains("nothing to back up"), "{err}");
    }

    #[test]
    fn clients_list_read_and_write_settings() {
        let mut h = harness(SLOW);
        h.mice.plug("m1", None);
        h.monitors.plug("d1", None);
        h.service.scan_all();

        let Ok(Reply::Devices { devices, .. }) = ask(&mut h, Request::ListDevices) else {
            panic!()
        };
        let ids: Vec<_> = devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["m1", "d1"]);
        assert_eq!(devices[0].module, "mice");

        let Ok(Reply::Settings { settings }) = ask(
            &mut h,
            Request::GetSettings {
                device: "m1".into(),
            },
        ) else {
            panic!()
        };
        assert_eq!(settings.len(), 3);
        assert_eq!(settings[0].setting.id, "dpi");
        assert_eq!(settings[0].value, Some(Value::Int(800)));

        let watcher = subscribe(&mut h, 1);
        // Off-step values are snapped before the module sees them.
        let set = Request::Set {
            device: "m1".into(),
            setting: "dpi".into(),
            value: Value::Int(1640),
        };
        assert_eq!(ask(&mut h, set), Ok(Reply::Done));
        pump_until(&mut h, |e| matches!(e, Event::SettingChanged { .. }));
        assert_eq!(
            events(&watcher),
            [Notice::SettingChanged {
                device: "m1".into(),
                setting: "dpi".into(),
                value: Value::Int(1600),
                source: ChangeSource::Client,
            }]
        );
        assert_eq!(
            ask(
                &mut h,
                Request::Get {
                    device: "m1".into(),
                    setting: "dpi".into()
                }
            ),
            Ok(Reply::Value {
                value: Value::Int(1600)
            })
        );
    }

    #[test]
    fn bad_requests_get_errors_not_panics() {
        let mut h = harness(SLOW);
        h.mice.plug("m1", None);
        h.service.scan_all();
        let set = |setting: &str, value: Value| Request::Set {
            device: "m1".into(),
            setting: setting.into(),
            value,
        };

        let err = ask(&mut h, Request::GetSettings { device: "x".into() }).unwrap_err();
        assert_eq!(err, "no device 'x'");
        let err = ask(&mut h, set("dpi", Value::Text("fast".into()))).unwrap_err();
        assert!(err.contains("doesn't fit"), "{err}");
        let err = ask(&mut h, set("nope", Value::Int(1))).unwrap_err();
        assert_eq!(err, "no setting 'nope'");
        // The module refusing a write is reported, and nobody is told it changed.
        let watcher = subscribe(&mut h, 1);
        let err = ask(&mut h, set("dpi", Value::Int(3200))).unwrap_err();
        assert_eq!(err, "the mouse didn't accept it");
        assert!(events(&watcher).is_empty());

        assert!(ask(&mut h, Request::RemoveModule { id: "mice".into() })
            .unwrap_err()
            .contains("built in"));
        assert!(ask(
            &mut h,
            Request::InstallModule {
                path: "x".into(),
                approve: false
            }
        )
        .is_err());

        // Config requests are the platform's business.
        let (reply, _rx) = Responder::channel(1);
        assert!(matches!(
            h.service.request(Request::GetConfig, reply),
            Some((Request::GetConfig, _))
        ));
    }

    #[test]
    fn subscribers_hear_about_devices_and_batteries() {
        let mut h = harness(Duration::from_millis(20));
        let watcher = subscribe(&mut h, 1);
        let level = h.mice.plug("m1", bat(50, false));
        h.service.scan_all();
        h.expect(bat(50, false));

        let seen = events(&watcher);
        assert!(matches!(&seen[0], Notice::DeviceAdded { device } if device.id == "m1"));
        assert_eq!(
            seen[1],
            Notice::BatteryChanged {
                device: "m1".into(),
                battery: bat(50, false)
            }
        );

        // Rescanning a device that stayed plugged in isn't news.
        h.service.rescan(&[DeviceClass::Hid]);
        h.expect(bat(50, false));
        assert!(!events(&watcher)
            .iter()
            .any(|e| matches!(e, Notice::DeviceAdded { .. } | Notice::DeviceRemoved { .. })));

        *level.lock().unwrap() = Some(OFF);
        pump_until(&mut h, |e| matches!(e, Event::BatteryUnknown { .. }));
        let Ok(Reply::Devices { devices, .. }) = ask(&mut h, Request::ListDevices) else {
            panic!()
        };
        assert!(devices[0].offline);
        assert_eq!(devices[0].battery, None);

        h.mice.unplug("m1");
        h.service.rescan(&[DeviceClass::Hid]);
        let seen = events(&watcher);
        assert!(seen.contains(&Notice::DeviceRemoved { id: "m1".into() }));

        // A client that went away is dropped, not written to forever.
        drop(watcher);
        h.service.rescan(&[DeviceClass::Hid]);
        h.mice.plug("m2", None);
        h.service.rescan(&[DeviceClass::Hid]);
        assert!(h.service.subscribers.is_empty());
    }

    #[test]
    fn unknown_devices_are_unclaimed_vendor_interfaces() {
        use openperiph_core::testing::candidate;
        let mut msi = candidate("a", 0x1462, 0x7d77, 0xff00, 0x01);
        msi.product = Some("MYSTIC LIGHT".into());
        msi.manufacturer = Some("MSI".into());
        let cands = [
            msi,
            candidate("b", 0x1462, 0x7d77, 0x0001, 0x00),
            // A plain office mouse: no vendor interface, not listed.
            candidate("c", 0x093a, 0x2510, 0x0001, 0x02),
            // Claimed by a module.
            candidate("d", 0x1532, 0x00ab, 0xff00, 0x01),
            // Corsair: a module exists but isn't installed.
            candidate("e", 0x1b1c, 0x1b2e, 0xffc2, 0x04),
        ];
        let u = unknown_devices(&cands, &[(0x1532, 0x00ab)], &["razer"]);
        assert_eq!(u.len(), 2);
        assert_eq!(u[0].name, "MSI MYSTIC LIGHT");
        assert_eq!(u[0].interfaces.len(), 2);
        assert_eq!(u[0].suggested_module, None);
        assert_eq!(u[1].suggested_module.as_deref(), Some("corsair"));
    }

    #[test]
    fn device_changes_show_the_overlay_but_our_own_dont() {
        let mut h = harness(SLOW);
        h.mice.plug("m1", None);
        h.service.scan_all();
        let worker = h.service.entries[0].worker.id();
        let changed = |source, previous| Event::SettingChanged {
            worker,
            setting: "dpi".into(),
            value: Value::Int(2200),
            source,
            previous,
            descriptor: Some(Box::new(openperiph_ipc::Setting::new(
                "dpi",
                "DPI",
                SettingKind::Toggle,
            ))),
        };
        // "Show changes made on the device" off: nothing.
        h.service
            .handle(changed(ChangeSource::Device, Some(Value::Int(1600))));
        assert!(h.notes().is_empty());

        h.service
            .settings
            .watch
            .enabled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        h.service.handle(changed(ChangeSource::Client, None));
        assert!(
            h.notes().is_empty(),
            "changes made in OpenPeriph never show it"
        );
        h.service
            .handle(changed(ChangeSource::Device, Some(Value::Int(1600))));
        assert_eq!(h.notes(), ["overlay: Device m1: DPI | 2200 (was 1600)"]);
    }

    #[test]
    fn rapid_presses_update_one_overlay_that_says_what_it_was_first() {
        let mut h = harness(SLOW);
        h.mice.plug("m1", None);
        h.service.scan_all();
        h.service
            .settings
            .watch
            .enabled
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let worker = h.service.entries[0].worker.id();
        let changed = |setting: &str, value, previous| Event::SettingChanged {
            worker,
            setting: setting.into(),
            value,
            source: ChangeSource::Device,
            previous: Some(previous),
            descriptor: Some(Box::new(openperiph_ipc::Setting::new(
                setting,
                if setting == "dpi" {
                    "DPI"
                } else {
                    "Current stage"
                },
                SettingKind::Toggle,
            ))),
        };
        h.service
            .handle(changed("dpi", Value::Int(800), Value::Int(400)));
        // The stage moved with it: not shown over the DPI.
        h.service.handle(changed(
            "dpi_stage",
            Value::Text("2".into()),
            Value::Text("1".into()),
        ));
        h.service
            .handle(changed("dpi", Value::Int(1600), Value::Int(800)));
        assert_eq!(
            h.notes(),
            [
                "overlay: Device m1: DPI | 800 (was 400)",
                "overlay: Device m1: DPI | 1600 (was 400)",
            ]
        );
        // Once the overlay has hidden, the next press starts again.
        h.service.burst.as_mut().unwrap().until = Instant::now();
        h.service.handle(changed(
            "dpi_stage",
            Value::Text("3".into()),
            Value::Text("2".into()),
        ));
        assert_eq!(
            h.notes().last().unwrap(),
            "overlay: Device m1: Current stage | 3 (was 2)"
        );
    }

    #[test]
    fn low_battery_alert_follows_the_chosen_style() {
        let mut h = harness(SLOW);
        h.service.settings.alert_style = AlertStyle::OnScreen;
        h.mice.plug("m1", bat(10, false));
        h.service.scan_all();
        h.pump();
        assert_eq!(
            h.notes(),
            ["overlay: Device m1: battery low | 10% left. Charge it soon."]
        );
    }

    fn set(h: &mut Harness, device: &str, setting: &str, value: Value) {
        let r = ask(
            h,
            Request::Set {
                device: device.into(),
                setting: setting.into(),
                value,
            },
        );
        assert_eq!(r, Ok(Reply::Done));
        pump_until(h, |e| matches!(e, Event::SettingChanged { .. }));
    }

    fn get(h: &mut Harness, device: &str, setting: &str) -> Result<Value, String> {
        match ask(
            h,
            Request::Get {
                device: device.into(),
                setting: setting.into(),
            },
        ) {
            Ok(Reply::Value { value }) => Ok(value),
            Ok(other) => panic!("{other:?}"),
            Err(e) => Err(e),
        }
    }

    fn applied(h: &mut Harness) {
        pump_until(h, |e| matches!(e, Event::Applied { .. }));
    }

    fn profiles(h: &mut Harness, device: &str) -> openperiph_ipc::Profiles {
        let Ok(Reply::Devices { devices, .. }) = ask(h, Request::ListDevices) else {
            panic!()
        };
        devices
            .into_iter()
            .find(|d| d.id == device)
            .and_then(|d| d.profiles)
            .expect("profiles")
    }

    #[test]
    fn settings_come_back_after_a_replug() {
        let mut h = harness(SLOW);
        h.mice.plug("m1", None);
        h.service.scan_all();
        applied(&mut h);
        // A device's first appearance changes nothing on it.
        assert_eq!(h.mice.writes(), Vec::<String>::new());

        set(&mut h, "m1", "dpi", Value::Int(1600));
        set(&mut h, "m1", "mode", Value::Text("B".into()));
        h.mice.writes();

        // Replugged: a fresh device with its defaults (DPI 800, mode unknown).
        h.mice.unplug("m1");
        h.service.rescan(&[DeviceClass::Hid]);
        h.mice.plug("m1", None);
        h.service.rescan(&[DeviceClass::Hid]);
        applied(&mut h);
        assert_eq!(h.mice.writes(), ["m1 dpi=1600", "m1 mode=B"]);
        assert_eq!(get(&mut h, "m1", "dpi"), Ok(Value::Int(1600)));
        assert_eq!(
            get(&mut h, "m1", "mode"),
            Ok(Value::Text("B".into())),
            "a write-only setting reads as its saved value"
        );

        // Applying to a device that still has its settings writes only the
        // write-only one (it can't be checked), never the Info one.
        ask(
            &mut h,
            Request::UseProfile {
                device: "m1".into(),
                name: "Default".into(),
            },
        )
        .unwrap();
        applied(&mut h);
        assert_eq!(h.mice.writes(), ["m1 mode=B"]);
    }

    #[test]
    fn profiles_are_saved_to_disk_and_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("openperiph-svc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut h = harness(SLOW);
        h.service.profiles = Store::new(Some(dir.clone()));
        h.mice.plug("m1", None);
        h.service.scan_all();
        applied(&mut h);
        set(&mut h, "m1", "dpi", Value::Int(2400));
        h.service.shutdown();
        let text = std::fs::read_to_string(dir.join("m1.toml")).unwrap();
        assert!(text.contains("dpi = 2400"), "{text}");

        // A new service (reboot) puts it back.
        let mut h = harness(SLOW);
        h.service.profiles = Store::new(Some(dir.clone()));
        h.mice.plug("m1", None);
        h.service.scan_all();
        applied(&mut h);
        assert_eq!(h.mice.writes(), ["m1 dpi=2400"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn switching_profiles_applies_them() {
        let mut h = harness(SLOW);
        h.mice.plug("m1", None);
        h.service.scan_all();
        applied(&mut h);
        let watcher = subscribe(&mut h, 1);

        let r = ask(
            &mut h,
            Request::NewProfile {
                device: "m1".into(),
                name: "Game".into(),
            },
        );
        let want = openperiph_ipc::Profiles {
            active: "Game".into(),
            names: vec!["Default".into(), "Game".into()],
        };
        assert_eq!(
            r,
            Ok(Reply::Profiles {
                profiles: want.clone()
            })
        );
        assert!(events(&watcher).contains(&Notice::ProfilesChanged {
            device: "m1".into(),
            profiles: want
        }));
        set(&mut h, "m1", "dpi", Value::Int(2400));
        h.mice.writes();

        // Back to Default (DPI 800, as the mouse had it at first).
        ask(
            &mut h,
            Request::UseProfile {
                device: "m1".into(),
                name: "Default".into(),
            },
        )
        .unwrap();
        applied(&mut h);
        assert_eq!(h.mice.writes(), ["m1 dpi=800"]);
        assert_eq!(profiles(&mut h, "m1").active, "Default");
        events(&watcher);

        // Deleting the active profile switches to the one left.
        ask(
            &mut h,
            Request::DeleteProfile {
                device: "m1".into(),
                name: "Default".into(),
            },
        )
        .unwrap();
        applied(&mut h);
        assert_eq!(h.mice.writes(), ["m1 dpi=2400"]);
        assert!(events(&watcher).contains(&Notice::SettingChanged {
            device: "m1".into(),
            setting: "dpi".into(),
            value: Value::Int(2400),
            source: ChangeSource::Client,
        }));

        let err = ask(
            &mut h,
            Request::UseProfile {
                device: "nope".into(),
                name: "Game".into(),
            },
        )
        .unwrap_err();
        assert!(err.contains("no device"), "{err}");
    }

    #[test]
    fn a_device_coming_back_on_gets_everything_again() {
        let mut h = harness(Duration::from_millis(20));
        let level = h.mice.plug("m1", bat(60, false));
        h.service.scan_all();
        h.expect(bat(60, false));
        set(&mut h, "m1", "dpi", Value::Int(1600));
        h.mice.writes();

        *level.lock().unwrap() = Some(OFF);
        pump_until(&mut h, |e| matches!(e, Event::BatteryUnknown { .. }));
        *level.lock().unwrap() = bat(59, false);
        h.expect(bat(59, false));
        applied(&mut h);
        // Forced: even the DPI the mouse still reports is written again.
        assert_eq!(h.mice.writes(), ["m1 dpi=1600"]);
    }

    #[test]
    fn a_mouse_switched_off_and_on_keeps_its_profile() {
        // Seen on hardware: switched off under its belly, the mouse came
        // back with its stored DPI, the watch took that for a DPI button
        // press and saved it over the profile. The battery poll is too slow
        // to notice here; only the watch can.
        let watch = Watch {
            enabled: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            active: Arc::new(|_| true),
            fast: Duration::from_millis(10),
            every: Duration::from_millis(10),
        };
        let mut h = harness_with(SLOW, watch);
        let level = h.mice.plug("m1", bat(60, false));
        h.service.scan_all();
        h.expect(bat(60, false));
        set(&mut h, "m1", "dpi", Value::Int(1600));
        h.mice.writes();

        *level.lock().unwrap() = Some(OFF);
        pump_until(&mut h, |e| matches!(e, Event::BatteryUnknown { .. }));
        *level.lock().unwrap() = bat(59, false);
        pump_until(&mut h, |e| matches!(e, Event::Battery { .. }));
        applied(&mut h);
        assert_eq!(h.mice.writes(), ["m1 dpi=1600"]);
        assert_eq!(get(&mut h, "m1", "dpi"), Ok(Value::Int(1600)));
    }

    #[test]
    fn a_mouse_waking_up_shows_at_the_next_watch() {
        // Seen on hardware: the Razer took seconds to show it was back. The
        // watch reads it every 2 s while the PC is in use; a read that works
        // again checks the battery at once.
        let watch = Watch {
            enabled: Arc::new(std::sync::atomic::AtomicBool::new(true)),
            active: Arc::new(|_| true),
            fast: Duration::from_millis(10),
            every: Duration::from_millis(10),
        };
        let mut h = harness_with(SLOW, watch);
        let level = h.mice.plug("m1", bat(60, false));
        h.service.scan_all();
        h.expect(bat(60, false));

        *level.lock().unwrap() = Some(OFF);
        pump_until(&mut h, |e| matches!(e, Event::BatteryUnknown { .. }));
        *level.lock().unwrap() = bat(59, false);
        let woke = Instant::now();
        pump_until(&mut h, |e| matches!(e, Event::Battery { .. }));
        // Not the 2 s offline poll.
        assert!(
            woke.elapsed() < Duration::from_secs(1),
            "{:?}",
            woke.elapsed()
        );
    }

    #[test]
    fn an_asleep_mouse_is_checked_as_soon_as_someone_uses_the_pc() {
        // It fell asleep while nobody was using the PC: checked rarely, but
        // the moment someone is (waking it), it is checked again.
        use std::sync::atomic::{AtomicBool, Ordering};
        let active = Arc::new(AtomicBool::new(true));
        let enabled = Arc::new(AtomicBool::new(true));
        let flag = active.clone();
        let watch = Watch {
            enabled: enabled.clone(),
            active: Arc::new(move |_| flag.load(Ordering::Relaxed)),
            fast: Duration::from_millis(10),
            every: Duration::from_millis(10),
        };
        // A poll longer than the 2 s offline check.
        let mut h = harness_with(Duration::from_secs(10), watch);
        let level = h.mice.plug("m1", bat(60, false));
        h.service.scan_all();
        h.expect(bat(60, false));

        *level.lock().unwrap() = Some(OFF);
        pump_until(&mut h, |e| matches!(e, Event::BatteryUnknown { .. }));
        // From here only the battery poll can see it (no DPI watch).
        enabled.store(false, Ordering::Relaxed);
        active.store(false, Ordering::Relaxed);
        *level.lock().unwrap() = bat(59, false);
        // Nobody about: not looked at for a while.
        assert!(h.rx.recv_timeout(Duration::from_millis(2500)).is_err());
        active.store(true, Ordering::Relaxed);
        let woke = Instant::now();
        h.expect(bat(59, false));
        // At the next 2 s check, not 10 s after it fell asleep.
        assert!(
            woke.elapsed() < Duration::from_millis(2500),
            "{:?}",
            woke.elapsed()
        );
    }

    // -----------------------------------------------------------------
    // Busy devices (PLAN.md Phase 9)
    // -----------------------------------------------------------------

    /// Probes every interface it may open, like the VIA and HID++ modules:
    /// a device that doesn't answer isn't one of its own.
    struct ProbingModule(Manifest);

    impl Module for ProbingModule {
        fn manifest(&self) -> &Manifest {
            &self.0
        }
        fn discover(&self, host: &HidHost) -> Result<Vec<Box<dyn Device>>> {
            let mut out: Vec<Box<dyn Device>> = Vec::new();
            for c in host.candidates_for(&self.0) {
                let Ok(mut hid) = host.open_for(&self.0, c) else {
                    continue;
                };
                if hid.write(&[0, 1]).is_err() {
                    continue;
                }
                out.push(Box::new(FakeDevice {
                    definition: None,
                    info: DeviceInfo {
                        id: format!("probe:{:04x}:{:04x}:0", c.vendor_id, c.product_id),
                        name: "Free keyboard".into(),
                        manufacturer: None,
                        kind: DeviceKind::Keyboard,
                        module: "probe",
                        usb_id: Some((c.vendor_id, c.product_id)),
                    },
                    battery: Arc::new(Mutex::new(None)),
                    dpi: 800,
                    mode: None,
                    writes: Arc::default(),
                }));
            }
            Ok(out)
        }
    }

    fn busy_harness(free: bool) -> (Service, Receiver<Event>) {
        use openperiph_core::testing::{candidate, BusyHid, Exchange, ScriptedHid};
        let (tx, rx) = mpsc::channel();
        let mut vendor = candidate("kb", 0x320f, 0x5055, 0xff60, 0x61);
        vendor.product = Some("QwertyKey75".into());
        let keys = candidate("keys", 0x320f, 0x5055, 0x0001, 0x06);
        /// Hands out a busy handle every time (a scripted one opens once).
        struct Held;
        impl openperiph_core::HidBackend for Held {
            fn open(
                &self,
                _path: &std::ffi::CStr,
            ) -> Result<Box<dyn openperiph_core::HidTransport>> {
                Ok(Box::new(BusyHid))
            }
            fn enumerate(&mut self) -> Result<Vec<openperiph_core::HidCandidate>> {
                Ok(vec![
                    {
                        let mut v = candidate("kb", 0x320f, 0x5055, 0xff60, 0x61);
                        v.product = Some("QwertyKey75".into());
                        v
                    },
                    candidate("keys", 0x320f, 0x5055, 0x0001, 0x06),
                ])
            }
        }
        let candidates = vec![vendor, keys];
        let host = if free {
            ScriptedBackend::new()
                .with_device("kb", ScriptedHid::new(vec![Exchange::new(&[0, 1], &[])]))
                .into_host(candidates)
        } else {
            HidHost::with_backend(candidates, Box::new(Held))
        };
        let module = ProbingModule(Manifest {
            id: "probe",
            name: "probe",
            description: "",
            hid: vec![HidFilter {
                usage_page: Some(0xff60),
                ..Default::default()
            }],
            ddc: false,
        });
        let service = Service::new(
            vec![Box::new(module)],
            host,
            Settings {
                low_battery_percent: 15,
                notifications: true,
                alert_style: AlertStyle::Windows,
                battery_poll: SLOW,
                watch: Watch::off(),
                profiles_dir: None,
            },
            Box::new(Recorder::default()),
            tx,
            Waker::new(|| {}),
        );
        (service, rx)
    }

    #[test]
    fn a_device_another_app_holds_is_listed_as_busy() {
        let (mut service, rx) = busy_harness(false);
        service.scan_all();
        let devices = service.summaries();
        assert_eq!(devices.len(), 1, "{devices:?}");
        let d = &devices[0];
        assert!(d.busy);
        assert_eq!(d.id, "probe:320f:5055:0");
        assert_eq!(d.name, "QwertyKey75");
        assert_eq!(d.kind, DeviceKind::Keyboard);
        assert_eq!(d.usb_id, Some((0x320f, 0x5055)));
        assert!(d.quick.is_empty() && d.profiles.is_none());
        // Not offered as an unknown device to write a module for.
        assert!(service.unknown.is_empty());

        // Every request answers at once with why, nothing waits or retries.
        for request in [
            Request::GetSettings {
                device: d.id.clone(),
            },
            Request::Get {
                device: d.id.clone(),
                setting: "dpi".into(),
            },
            Request::Set {
                device: d.id.clone(),
                setting: "dpi".into(),
                value: Value::Int(800),
            },
        ] {
            let (reply, answer) = Responder::channel(1);
            assert!(service.request(request, reply).is_none());
            let Ok(ServiceLine::Reply { result, .. }) = answer.try_recv() else {
                panic!("not answered at once");
            };
            let e = result.unwrap_err();
            assert!(openperiph_core::is_busy_text(&e), "{e}");
        }
        // No timer, no worker, nothing queued: no retry loop.
        assert_eq!(service.deadline(), None);
        assert!(rx.try_recv().is_err());
        // The tray still names it.
        assert_eq!(service.devices()[0].name, "QwertyKey75");
    }

    #[test]
    fn a_busy_device_is_looked_at_again_only_on_a_rescan() {
        let (mut service, _rx) = busy_harness(false);
        let (tx, events) = mpsc::channel();
        service.subscribers.insert(1, tx);
        service.scan_all();
        assert!(service.summaries()[0].busy);
        let added = |events: &Receiver<ServiceLine>| -> Vec<bool> {
            events
                .try_iter()
                .filter_map(|l| match l {
                    ServiceLine::Event(Notice::DeviceAdded { device }) => Some(device.busy),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(added(&events), [true]);
        // Still held: the same busy device, and no news.
        service.scan_all();
        assert!(service.summaries()[0].busy);
        assert_eq!(added(&events), Vec::<bool>::new());
    }

    #[test]
    fn a_free_device_is_opened_normally() {
        let (mut service, _rx) = busy_harness(true);
        service.scan_all();
        let devices = service.summaries();
        assert_eq!(devices.len(), 1);
        assert!(!devices[0].busy);
        assert_eq!(devices[0].name, "Free keyboard");
    }

    #[test]
    fn a_device_taken_while_open_turns_busy_and_its_worker_stops() {
        let mut h = harness(Duration::from_millis(20));
        let level = h.mice.plug("m1", bat(60, false));
        h.service.scan_all();
        h.expect(bat(60, false));
        let (tx, events) = mpsc::channel();
        h.service.subscribers.insert(1, tx);

        *level.lock().unwrap() = Some(TAKEN);
        pump_until(&mut h, |e| matches!(e, Event::Busy { .. }));
        let d = &h.service.summaries()[0];
        assert!(d.busy && d.battery.is_none(), "{d:?}");
        assert!(events.try_iter().any(|l| matches!(
            l,
            ServiceLine::Event(Notice::DeviceAdded { device }) if device.busy
        )));
        // The worker is gone: nothing more arrives, however long we wait.
        assert!(h.rx.recv_timeout(Duration::from_millis(200)).is_err());
        let e = get(&mut h, "m1", "dpi").unwrap_err();
        assert!(openperiph_core::is_busy_text(&e), "{e}");

        // The other app quits; "Try again" rescans and it's back.
        *level.lock().unwrap() = bat(60, false);
        h.service.scan_all();
        assert!(!h.service.summaries()[0].busy);
        h.expect(bat(60, false));
    }

    // -----------------------------------------------------------------
    // Sleep/resume and fast user switching (PLAN.md Phase 9)
    // -----------------------------------------------------------------

    /// Run the rescan the service scheduled.
    fn run_rescan(h: &mut Harness) {
        let (due, _) = h.service.rescan.clone().expect("a rescan is due");
        assert!(h.service.on_timer(due));
    }

    #[test]
    fn settings_come_back_after_sleep() {
        let mut h = harness(SLOW);
        h.mice.plug("m1", None);
        h.monitors.plug("d1", None);
        h.service.scan_all();
        applied(&mut h);
        applied(&mut h);
        set(&mut h, "m1", "dpi", Value::Int(1600));
        set(&mut h, "d1", "dpi", Value::Int(400));
        h.mice.writes();
        h.monitors.writes();

        // USB power was cut while asleep: the devices come back with
        // their defaults (a fresh FakeDevice has DPI 800).
        h.service.handle(Event::Resumed);
        run_rescan(&mut h);
        applied(&mut h);
        applied(&mut h);
        assert_eq!(h.mice.writes(), ["m1 dpi=1600"]);
        assert_eq!(h.monitors.writes(), ["d1 dpi=400"]);
        assert_eq!(get(&mut h, "m1", "dpi"), Ok(Value::Int(1600)));
    }

    #[test]
    fn events_from_before_sleep_are_ignored_after_it() {
        let mut h = harness(Duration::from_millis(20));
        h.mice.plug("m1", bat(60, false));
        h.service.scan_all();
        h.expect(bat(60, false));
        let old = h.service.entries[0].worker.id();
        h.service.handle(Event::Resumed);
        run_rescan(&mut h);
        assert_ne!(h.service.entries[0].worker.id(), old);
        // A reading the old worker sent just before it stopped.
        let stale = Event::Battery {
            worker: old,
            battery: Battery {
                percent: 5,
                charging: false,
            },
        };
        assert!(!h.service.handle(stale));
        assert!(h.notes().is_empty(), "no low-battery alert from it");
    }

    #[test]
    fn sleeping_twice_quickly_rescans_once() {
        let mut h = harness(SLOW);
        h.mice.plug("m1", None);
        h.service.scan_all();
        applied(&mut h);
        h.service.handle(Event::Resumed);
        let (first, _) = h.service.rescan.clone().unwrap();
        h.service.handle(Event::Resumed);
        let (second, _) = h.service.rescan.clone().unwrap();
        assert!(second >= first);
        run_rescan(&mut h);
        assert!(h.service.rescan.is_none(), "one rescan, nothing left");
        assert_eq!(h.service.summaries().len(), 1);
    }

    #[test]
    fn a_busy_device_is_looked_at_again_after_resume() {
        let (mut service, _rx) = busy_harness(false);
        service.scan_all();
        assert!(service.summaries()[0].busy);
        service.handle(Event::Resumed);
        let due = service.deadline().expect("resume rescans");
        assert!(service.on_timer(due));
        assert!(service.summaries()[0].busy, "still held, still listed");
        assert_eq!(service.deadline(), None, "and nothing more scheduled");
    }

    #[test]
    fn switching_user_lets_go_of_devices_and_takes_them_back() {
        let mut h = harness(Duration::from_millis(20));
        h.mice.plug("m1", bat(60, false));
        h.service.scan_all();
        h.expect(bat(60, false));
        set(&mut h, "m1", "dpi", Value::Int(1600));
        h.mice.writes();
        let (tx, events) = mpsc::channel();
        h.service.subscribers.insert(1, tx);

        // Another user's session takes the console.
        assert!(h.service.handle(Event::Session { active: false }));
        assert!(h.service.summaries().is_empty(), "every device closed");
        assert!(h.service.entries.is_empty());
        assert!(events.try_iter().any(|l| matches!(
            l,
            ServiceLine::Event(Notice::DeviceRemoved { id }) if id == "m1"
        )));
        // While away: no polling, and nothing reopens the devices.
        while h.rx.try_recv().is_ok() {}
        assert!(h.rx.recv_timeout(Duration::from_millis(200)).is_err());
        h.service.handle(Event::Hotplug(DeviceClass::Hid));
        h.service.handle(Event::Resumed);
        assert_eq!(h.service.deadline(), None);
        h.service.scan_all(); // "Scan again" from a client
        assert!(h.service.summaries().is_empty());
        // The same event twice changes nothing.
        assert!(!h.service.handle(Event::Session { active: false }));

        // Back to this user: the other user's service may have changed
        // the mouse (a fresh FakeDevice is back at 800 DPI).
        assert!(h.service.handle(Event::Session { active: true }));
        let (due, _) = h.service.rescan.clone().expect("reopens after a pause");
        assert!(due >= Instant::now() + RESUME_SETTLE - Duration::from_millis(100));
        assert!(h.service.on_timer(due));
        applied(&mut h);
        assert_eq!(h.mice.writes(), ["m1 dpi=1600"]);
        assert_eq!(h.battery_of("Device m1"), bat(60, false));
        assert!(events.try_iter().any(|l| matches!(
            l,
            ServiceLine::Event(Notice::DeviceAdded { device }) if device.id == "m1"
        )));
    }

    #[test]
    fn a_rescan_pending_when_the_user_switches_away_is_dropped() {
        let mut h = harness(SLOW);
        h.mice.plug("m1", None);
        h.service.scan_all();
        applied(&mut h);
        h.service.handle(Event::Hotplug(DeviceClass::Hid));
        assert!(h.service.deadline().is_some());
        h.service.handle(Event::Session { active: false });
        assert_eq!(h.service.deadline(), None);
    }

    // Any request a client can send, with any fields (PLAN.md Phase 9):
    // answered or refused, never a panic, and the service keeps working.
    mod fuzz {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            #![proptest_config(ProptestConfig {
                cases: std::env::var("PROPTEST_CASES").ok().and_then(|c| c.parse().ok()).map_or(48, |c: u32| c / 50 + 1),
                ..Default::default()
            })]
            #[test]
            fn fuzz_client_requests(
                lines in proptest::collection::vec((
                    proptest::sample::select(&[
                        "GetSettings", "Get", "Set", "UseProfile", "NewProfile", "RenameProfile",
                        "DeleteProfile", "RemoveModule", "InspectModule", "ListBackups", "Backup",
                        "RestoreBackup", "BackupValue", "RemoveDefinition", "ListDevices", "Hello",
                    ][..]),
                    proptest::sample::select(&["m1", "d1", "", "nope", "m1 "][..]),
                    ".{0,8}",
                    proptest::prop_oneof![
                        proptest::prelude::any::<i64>().prop_map(|n| serde_json::json!({ "Int": n })),
                        ".{0,6}".prop_map(|t| serde_json::json!({ "Text": t })),
                        proptest::prelude::any::<bool>().prop_map(|b| serde_json::json!({ "Bool": b })),
                        proptest::prelude::any::<[u8; 3]>().prop_map(|c| serde_json::json!({ "Color": c })),
                        proptest::prelude::Just(serde_json::json!({ "Keymap": [[1, 2]] })),
                    ],
                    proptest::sample::select(&["dpi", "mode", "fw", "x", ""][..]),
                ), 1..12)
            ) {
                let mut h = harness(SLOW);
                h.mice.plug("m1", None);
                h.monitors.plug("d1", None);
                h.service.scan_all();
                for (kind, device, name, value, setting) in lines {
                    let line = serde_json::json!({
                        "id": 1,
                        "request": {
                            "type": kind, "device": device, "setting": setting, "value": value,
                            "name": name, "old": name, "new": "Game", "id": name, "path": name,
                            "version": 2, "client": "fuzz",
                        }
                    })
                    .to_string();
                    let Ok(msg) = openperiph_ipc::decode::<openperiph_ipc::ClientLine>(&line) else {
                        continue;
                    };
                    let (reply, answer) = Responder::channel(1);
                    if h.service.request(msg.request, reply).is_none() {
                        // Answered now or by the device's worker, within a moment.
                        let got = answer.recv_timeout(Duration::from_secs(5));
                        proptest::prop_assert!(got.is_ok(), "no answer to {line}");
                    }
                    while let Ok(ev) = h.rx.try_recv() {
                        h.service.handle(ev);
                    }
                }
                // Still answering.
                prop_assert!(ask(&mut h, Request::ListDevices).is_ok());
            }
        }
    }

    #[test]
    fn resume_reopens_every_device_after_a_pause() {
        let mut h = harness(SLOW);
        let before = Instant::now();
        h.service.handle(Event::Resumed);
        let (due, classes) = h.service.rescan.clone().unwrap();
        assert!(due >= before + RESUME_SETTLE);
        assert_eq!(classes, [DeviceClass::Hid, DeviceClass::Monitor]);
        // A hotplug meanwhile doesn't bring it forward.
        h.service.handle(Event::Hotplug(DeviceClass::Hid));
        assert_eq!(h.service.deadline(), Some(due));
    }

    #[test]
    fn monitors_that_wake_late_are_found_after_resume() {
        let mut h = harness(SLOW);
        h.monitors.plug("d1", None);
        h.service.scan_all();
        h.service.handle(Event::Resumed);
        // The screen is still dark when the resume rescan runs.
        h.monitors.unplug("d1");
        let due = h.service.deadline().unwrap();
        let ran = Instant::now();
        assert!(h.service.on_timer(due));
        assert!(h.service.devices().is_empty());
        let (retry, classes) = h.service.rescan.clone().expect("looks again");
        assert_eq!(classes, [DeviceClass::Monitor]);
        assert!(retry >= ran + MONITOR_RETRY);

        h.monitors.plug("d1", None);
        assert!(h.service.on_timer(retry));
        assert_eq!(h.service.devices().len(), 1);
        assert_eq!(h.service.deadline(), None, "found: no more retries");
    }

    #[test]
    fn looking_for_monitors_after_resume_gives_up() {
        let mut h = harness(SLOW);
        h.monitors.plug("d1", None);
        h.service.scan_all();
        h.service.handle(Event::Resumed);
        h.monitors.unplug("d1");
        let mut rescans = 0;
        while let Some(due) = h.service.deadline() {
            h.service.on_timer(due);
            rescans += 1;
            assert!(rescans <= 1 + MONITOR_RETRIES as usize, "never stops");
        }
        assert_eq!(rescans, 1 + MONITOR_RETRIES as usize);
        // Without a resume, a monitor going away is just unplugged.
        h.monitors.plug("d1", None);
        h.service.scan_all();
        h.monitors.unplug("d1");
        h.service.rescan(&[DeviceClass::Monitor]);
        assert_eq!(h.service.deadline(), None);
    }

    /// Installed modules the test controls: `install` puts a module that
    /// drives the given devices in the list, `remove` takes it out.
    #[derive(Clone, Default)]
    struct FakeStore {
        installed: Shared<Vec<(&'static str, Plugged)>>,
        unsigned: Shared<bool>,
    }

    impl ModuleStore for FakeStore {
        fn load(&self) -> Vec<Installed> {
            self.installed
                .lock()
                .unwrap()
                .iter()
                .map(|(id, plugged)| Installed {
                    module: FakeModule::boxed(id, false, plugged.clone()),
                    version: "1.0.0".into(),
                    origin: "verified",
                    removable: true,
                })
                .collect()
        }
        fn inspect(&self, path: &Path) -> Result<PackageInfo> {
            Ok(PackageInfo {
                id: path.to_string_lossy().into_owned(),
                name: "Razer".into(),
                version: "1.1.0".into(),
                description: String::new(),
                origin: "verified".into(),
                permissions: vec![],
                installed: None,
            })
        }
        fn install(&self, path: &Path, approve: bool) -> Result<String> {
            if *self.unsigned.lock().unwrap() && !approve {
                bail!("isn't signed");
            }
            let id: &'static str = Box::leak(path.to_string_lossy().into_owned().into_boxed_str());
            let plugged = Plugged::default();
            plugged.plug(&format!("{id}-1"), None);
            self.installed.lock().unwrap().push((id, plugged));
            Ok(id.into())
        }
        fn remove(&self, id: &str) -> Result<()> {
            let mut v = self.installed.lock().unwrap();
            let n = v.len();
            v.retain(|(i, _)| *i != id);
            if v.len() == n {
                bail!("no installed module '{id}'");
            }
            Ok(())
        }
    }

    fn ids(h: &Harness) -> Vec<String> {
        h.service.summaries().into_iter().map(|d| d.id).collect()
    }

    #[test]
    fn installing_a_module_finds_its_devices_and_removing_lets_them_go() {
        let mut h = harness(SLOW);
        let store = FakeStore::default();
        h.service = std::mem::replace(&mut h.service, harness(SLOW).service)
            .with_store(Box::new(store.clone()));
        h.mice.plug("m1", None);
        h.service.scan_all();
        let rx = subscribe(&mut h, 1);
        assert_eq!(ids(&h), ["m1"]);

        let install = |approve| Request::InstallModule {
            path: "razer".into(),
            approve,
        };
        assert_eq!(ask(&mut h, install(false)), Ok(Reply::Done));
        assert_eq!(ids(&h), ["m1", "razer-1"]);
        let Ok(Reply::Modules { modules }) = ask(&mut h, Request::ListModules) else {
            panic!()
        };
        let razer = modules.iter().find(|m| m.id == "razer").unwrap();
        assert_eq!(
            (
                razer.builtin,
                razer.version.as_str(),
                razer.origin.as_str(),
                razer.devices
            ),
            (false, "1.0.0", "verified", 1)
        );
        let mice = modules.iter().find(|m| m.id == "mice").unwrap();
        assert_eq!((mice.builtin, mice.origin.as_str()), (true, "built-in"));

        // Inspecting a package says which version is installed.
        let Ok(Reply::Package { package }) = ask(
            &mut h,
            Request::InspectModule {
                path: "razer".into(),
            },
        ) else {
            panic!()
        };
        assert_eq!(package.installed.as_deref(), Some("1.0.0"));

        assert_eq!(
            ask(&mut h, Request::RemoveModule { id: "razer".into() }),
            Ok(Reply::Done)
        );
        assert_eq!(ids(&h), ["m1"]);
        let notes = events(&rx);
        assert!(notes.contains(&Notice::ModuleChanged { id: "razer".into() }));
        assert!(notes.contains(&Notice::DeviceRemoved {
            id: "razer-1".into()
        }));
        assert!(ask(&mut h, Request::RemoveModule { id: "razer".into() })
            .unwrap_err()
            .contains("no installed module"));

        // Unsigned needs approval.
        *store.unsigned.lock().unwrap() = true;
        assert!(ask(&mut h, install(false)).unwrap_err().contains("signed"));
        assert_eq!(ids(&h), ["m1"]);
        assert_eq!(ask(&mut h, install(true)), Ok(Reply::Done));
        assert_eq!(ids(&h), ["m1", "razer-1"]);
    }

    #[test]
    fn interfaces_are_listed_for_onboarding() {
        let mut h = harness(SLOW);
        h.service.hid =
            ScriptedBackend::new().into_host(vec![openperiph_core::testing::candidate(
                "a", 0x1532, 0x00ab, 0xff00, 1,
            )]);
        let Ok(Reply::Interfaces { interfaces }) = ask(&mut h, Request::ListInterfaces) else {
            panic!()
        };
        assert_eq!(
            interfaces
                .iter()
                .map(|i| (i.vendor_id, i.product_id, i.usage_page))
                .collect::<Vec<_>>(),
            [(0x1532, 0x00ab, 0xff00)]
        );
    }

    /// PLAN.md Phase 7 "Done when": a fresh install with nothing installed
    /// finds the device, matches it to the registry, downloads, checks and
    /// installs the module, and the device works. (The same steps the
    /// onboarding window takes; here with a local registry signed by a
    /// test key, and the sandbox test module as the "vendor" module.)
    #[test]
    fn a_fresh_install_finds_devices_and_installs_their_modules() {
        use openperiph_builtin::store::Store;
        use openperiph_builtin::ModuleDirs;
        use openperiph_core::testing::{candidate, ScriptedHid};
        use openperiph_registry::fetch::Source;
        use openperiph_registry::index::{Entry, File, Index, Tier, FORMAT};
        use openperiph_registry::verify::{module_comment, sha256_hex, Key, INDEX_COMMENT};
        use openperiph_registry::{Interface, ModuleToml};
        use std::io::Cursor;

        let root = std::env::temp_dir().join(format!("openperiph-e2e-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let pair = minisign::KeyPair::generate_unencrypted_keypair().unwrap();
        let sign = |data: &[u8], comment: &str| {
            minisign::sign(
                Some(&pair.pk),
                &pair.sk,
                Cursor::new(data),
                Some(comment),
                None,
            )
            .unwrap()
            .into_string()
        };
        let key = Key::from_base64(&pair.pk.to_base64()).unwrap();

        // The registry: the sandbox test module, signed.
        let crate_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../wasm-host/test-module");
        let wasm = std::fs::read(openperiph_wasm_host::testing::build(
            &crate_dir,
            "openperiph-test-module",
        ))
        .unwrap();
        let toml = std::fs::read(crate_dir.join("module.toml")).unwrap();
        let m = ModuleToml::parse(std::str::from_utf8(&toml).unwrap()).unwrap();
        let reg = root.join("registry");
        std::fs::create_dir_all(&reg).unwrap();
        let file = |name: &str, data: &[u8]| {
            std::fs::write(reg.join(name), data).unwrap();
            File {
                url: format!("https://example.invalid/r1/{name}"),
                sha256: sha256_hex(data),
                size: data.len() as u64,
            }
        };
        let entry = Entry {
            id: m.id.clone(),
            name: m.name.clone(),
            version: m.version.clone(),
            description: String::new(),
            authors: vec![],
            licence: m.licence.clone(),
            tier: Tier::Verified,
            min_host: m.min_host.clone(),
            hid: m.hid.clone(),
            toml: file("m.toml", &toml),
            wasm: file("m.wasm", &wasm),
            signature: "https://example.invalid/r1/m.minisig".into(),
        };
        let comment = module_comment(&m.id, &m.version, Tier::Verified, &toml);
        std::fs::write(reg.join("m.minisig"), sign(&wasm, &comment)).unwrap();
        let index = serde_json::to_vec(&Index {
            format: FORMAT,
            modules: vec![entry],
        })
        .unwrap();
        std::fs::write(reg.join("index.json"), &index).unwrap();
        std::fs::write(reg.join("index.json.minisig"), sign(&index, INDEX_COMMENT)).unwrap();

        // A fresh PC: nothing installed, one device of that vendor.
        let mut h = harness(SLOW);
        let store = Store {
            dirs: ModuleDirs {
                bundled: vec![],
                installed: Some(root.join("home/modules")),
                cache: None,
                storage: None,
                keyboards: None,
                backups: None,
            },
            keys: vec![key.clone()],
        };
        h.service = std::mem::replace(&mut h.service, harness(SLOW).service)
            .with_store(Box::new(crate::modules::Modules(store)));
        h.service.hid = ScriptedBackend::new()
            .with_device("ours", ScriptedHid::default())
            .into_host(vec![candidate("ours", 0x1234, 0x0001, 0xff00, 0x01)]);
        h.service.scan_all();
        assert!(h.service.summaries().is_empty(), "nothing drives it yet");

        // Onboarding: match, download, install.
        let Ok(Reply::Interfaces { interfaces }) = ask(&mut h, Request::ListInterfaces) else {
            panic!()
        };
        let here: Vec<Interface> = interfaces
            .iter()
            .map(|i| Interface {
                vendor_id: i.vendor_id,
                product_id: i.product_id,
                usage_page: i.usage_page,
                usage: i.usage,
            })
            .collect();
        let source = Source::Dir(reg.clone());
        let index = source.index(std::slice::from_ref(&key)).unwrap();
        let needed: Vec<&Entry> = index
            .usable()
            .filter(|e| !e.fits(&here).is_empty())
            .collect();
        assert_eq!(needed.len(), 1);
        let pkg = root.join("download");
        source
            .download(needed[0], std::slice::from_ref(&key), &pkg)
            .unwrap();
        assert_eq!(
            ask(
                &mut h,
                Request::InstallModule {
                    path: pkg.to_string_lossy().into_owned(),
                    approve: false
                }
            ),
            Ok(Reply::Done)
        );

        let devices = h.service.summaries();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].module, "test-module");
        let Ok(Reply::Modules { modules }) = ask(&mut h, Request::ListModules) else {
            panic!()
        };
        let installed = modules.iter().find(|m| m.id == "test-module").unwrap();
        assert_eq!(
            (installed.origin.as_str(), installed.devices),
            ("verified", 1)
        );
        drop(h);
        let _ = std::fs::remove_dir_all(root);
    }
}
