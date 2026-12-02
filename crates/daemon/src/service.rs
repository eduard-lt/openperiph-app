//! The service's state, independent of the tray and the OS: which devices are
//! open, their battery, low-battery alerts, and hotplug rescans.
//!
//! The platform loop feeds it [`Event`]s and calls [`Service::on_timer`] at
//! [`Service::deadline`]; it never polls.

use std::collections::{HashMap, HashSet};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use openperiph_core::{suggest_module_for_vendor, HidCandidate};
use openperiph_core::{Battery, DeviceInfo, DeviceKind, HidHost, Manifest, Module, Value};
use openperiph_ipc::{
    ChangeSource, DeviceSummary, Event as Notice, ModuleInfo, Reply, Request, ServiceLine,
    UnknownDevice,
};
use tracing::{info, warn};

use crate::ipc::{ClientEvent, Responder};
use crate::worker::{Command, Watch, Worker};
use openperiph_ipc::{AlertStyle, Setting};

/// How long to wait after the last hotplug notification before rescanning.
/// One USB device announces each of its interfaces separately.
pub const HOTPLUG_SETTLE: Duration = Duration::from_millis(800);
/// Battery level must rise this far above the threshold to re-arm the alert.
const ALERT_HYSTERESIS: u8 = 5;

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
        descriptor: Option<Setting>,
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
}

impl Entry {
    fn summary(&self) -> DeviceSummary {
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
        }
    }
}

/// A request the service itself doesn't answer (config, rescan): the
/// platform loop handles it.
pub type Unhandled = (Request, Responder);

pub struct Service {
    modules: Vec<Box<dyn Module>>,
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
    next_worker: u64,
    /// Clients that subscribed to events, by connection.
    subscribers: HashMap<u64, Sender<ServiceLine>>,
    /// HID products with a vendor-defined interface that no module claimed.
    unknown: Vec<UnknownDevice>,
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
        Self {
            modules,
            hid,
            entries: Vec::new(),
            warned: HashSet::new(),
            settings,
            notifier,
            events,
            waker,
            rescan: None,
            next_worker: 0,
            subscribers: HashMap::new(),
            unknown: Vec::new(),
        }
    }

    pub fn scan_all(&mut self) {
        self.rescan(&[DeviceClass::Hid, DeviceClass::Monitor]);
    }

    /// Close every device of these classes and discover them again.
    pub fn rescan(&mut self, classes: &[DeviceClass]) {
        let before: Vec<String> = self.entries.iter().map(|e| e.info.id.clone()).collect();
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
        for m in &self.modules {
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
            for device in devices {
                let info = device.info().clone();
                // Descriptors need no I/O; values do, and the worker reads those.
                let quick = device
                    .settings()
                    .iter()
                    .filter(|s| s.quick)
                    .map(openperiph_ipc::Setting::from)
                    .collect();
                self.next_worker += 1;
                match Worker::spawn(
                    self.next_worker,
                    device,
                    self.settings.battery_poll,
                    self.settings.watch.clone(),
                    self.events.clone(),
                    self.waker.clone(),
                ) {
                    Ok(worker) => self.entries.push(Entry {
                        info,
                        class,
                        worker,
                        battery: None,
                        offline: false,
                        quick,
                    }),
                    Err(e) => warn!(device = %info.id, "could not start worker: {e}"),
                }
            }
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
            let claimed: Vec<(u16, u16)> =
                self.entries.iter().filter_map(|e| e.info.usb_id).collect();
            let installed: Vec<&str> = self.modules.iter().map(|m| m.manifest().id).collect();
            self.unknown = unknown_devices(self.hid.candidates(), &claimed, &installed);
        }

        // Tell clients what really came and went (a rescan reopens devices
        // that stayed plugged in; those aren't news).
        for id in &before {
            if !self.entries.iter().any(|e| &e.info.id == id) {
                self.broadcast(Notice::DeviceRemoved { id: id.clone() });
            }
        }
        let added: Vec<DeviceSummary> = self
            .entries
            .iter()
            .filter(|e| !before.contains(&e.info.id))
            .map(Entry::summary)
            .collect();
        for device in added {
            self.broadcast(Notice::DeviceAdded { device });
        }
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
            Event::Hotplug(class) => {
                let due = Instant::now() + HOTPLUG_SETTLE;
                let mut classes = self.rescan.take().map(|r| r.1).unwrap_or_default();
                if !classes.contains(&class) {
                    classes.push(class);
                }
                self.rescan = Some((due, classes));
                false
            }
            Event::Battery { worker, battery } => {
                let Some(e) = self.entries.iter_mut().find(|e| e.worker.id() == worker) else {
                    return false; // from a worker stopped by a rescan
                };
                e.battery = Some(battery);
                e.offline = false;
                info!(device = %e.info.id, percent = battery.percent, charging = battery.charging, "battery");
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
                // Changes made through OpenPeriph never show the overlay.
                let watching = self
                    .settings
                    .watch
                    .enabled
                    .load(std::sync::atomic::Ordering::Relaxed);
                if source == ChangeSource::Device && watching {
                    if let Some(descriptor) = descriptor {
                        let alert = Alert::Changed {
                            device: device.clone(),
                            name: e.info.name.clone(),
                            kind: e.info.kind,
                            battery: e.battery,
                            setting: descriptor,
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
            Request::InstallModule { .. } => reply
                .err("Installing modules comes with the module runtime (PLAN.md Phases 6 and 7)."),
            Request::RemoveModule { id } => {
                if self.modules.iter().any(|m| m.manifest().id == id) {
                    reply.err(format!("'{id}' is built in and can't be removed."))
                } else {
                    reply.err(format!("no module '{id}'"))
                }
            }
            Request::Hello { .. } => reply.err("already connected"),
            other => return Some((other, reply)),
        }
        None
    }

    fn to_worker(&self, device: &str, reply: Responder, cmd: impl FnOnce(Responder) -> Command) {
        let Some(e) = self.entries.iter().find(|e| e.info.id == device) else {
            return reply.err(format!("no device '{device}'"));
        };
        if let Err(cmd) = e.worker.send(cmd(reply)) {
            let reply = match cmd {
                Command::Settings(r) | Command::Get(_, r) | Command::Set(_, _, r) => r,
            };
            reply.err(format!("'{device}' is not available"));
        }
    }

    /// Devices for clients, in display order.
    pub fn summaries(&self) -> Vec<DeviceSummary> {
        let mut v: Vec<&Entry> = self.entries.iter().collect();
        v.sort_by(|a, b| {
            (kind_order(a.info.kind), &a.info.name).cmp(&(kind_order(b.info.kind), &b.info.name))
        });
        v.into_iter().map(Entry::summary).collect()
    }

    fn module_infos(&self) -> Vec<ModuleInfo> {
        self.modules
            .iter()
            .map(|m| {
                let mf = m.manifest();
                ModuleInfo {
                    id: mf.id.into(),
                    name: mf.name.into(),
                    description: mf.description.into(),
                    builtin: true,
                    permissions: permissions(mf),
                    devices: self
                        .entries
                        .iter()
                        .filter(|e| e.info.module == mf.id)
                        .count(),
                }
            })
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
        self.rescan.as_ref().map(|r| r.0)
    }

    /// Returns true if what the tray shows may have changed.
    pub fn on_timer(&mut self, now: Instant) -> bool {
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
            .collect();
        v.sort_by(|a, b| (kind_order(a.kind), &a.name).cmp(&(kind_order(b.kind), &b.name)));
        v
    }

    pub fn low_battery_percent(&self) -> u8 {
        self.settings.low_battery_percent
    }

    /// Stop every worker and wait for them.
    pub fn shutdown(&mut self) {
        for e in &mut self.entries {
            e.worker.signal_stop();
        }
        self.entries.clear();
    }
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
    let mut v: Vec<String> = m
        .hid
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
    if m.ddc {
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

    /// Devices currently "plugged in": (id, battery).
    #[derive(Clone, Default)]
    struct Plugged(Shared<Vec<(String, Shared<Option<Battery>>)>>);

    impl Plugged {
        fn plug(&self, id: &str, battery: Option<Battery>) -> Shared<Option<Battery>> {
            let b = Arc::new(Mutex::new(battery));
            self.0.lock().unwrap().push((id.into(), b.clone()));
            b
        }
        fn unplug(&self, id: &str) {
            self.0.lock().unwrap().retain(|(i, _)| i != id);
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
                    Box::new(FakeDevice {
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
                            usb_id: None,
                        },
                        battery: battery.clone(),
                        dpi: 800,
                    }) as Box<dyn Device>
                })
                .collect())
        }
    }

    struct FakeDevice {
        info: DeviceInfo,
        battery: Shared<Option<Battery>>,
        dpi: i64,
    }

    impl Device for FakeDevice {
        fn info(&self) -> &DeviceInfo {
            &self.info
        }
        fn battery(&mut self) -> Result<Option<Battery>> {
            match *self.battery.lock().unwrap() {
                Some(b) if b == OFF => bail!("device is off"),
                other => Ok(other),
            }
        }
        fn settings(&self) -> Vec<SettingDescriptor> {
            vec![SettingDescriptor::new(
                "dpi",
                "DPI",
                SettingKind::Range {
                    min: 100,
                    max: 3200,
                    step: 100,
                },
            )]
        }
        fn get(&mut self, id: &str) -> Result<Value> {
            match id {
                "dpi" => Ok(Value::Int(self.dpi)),
                _ => bail!("no setting {id}"),
            }
        }
        fn set(&mut self, id: &str, v: Value) -> Result<()> {
            match (id, v) {
                ("dpi", Value::Int(3200)) => bail!("the mouse didn't accept it"),
                ("dpi", Value::Int(v)) => {
                    self.dpi = v;
                    Ok(())
                }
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
            let (title, body) = alert.text();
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
                watch: Watch::off(),
            },
            Box::new(notes.clone()),
            tx,
            Waker::new(|| {}),
        );
        Harness {
            service,
            rx,
            notes,
            mice,
            monitors,
        }
    }

    impl Harness {
        /// Feed the next worker event to the service.
        fn pump(&mut self) -> bool {
            let ev = self
                .rx
                .recv_timeout(Duration::from_secs(5))
                .expect("worker event");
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
        let stale = h.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        h.service.rescan(&[DeviceClass::Hid]);
        assert!(!h.service.handle(stale));
        assert!(h.pump(), "new worker reports again");
    }

    /// A reading the fake device turns into an error ("switched off").
    const OFF: Battery = Battery {
        percent: 255,
        charging: false,
    };

    #[test]
    fn battery_is_cleared_while_the_device_is_off() {
        let mut h = harness(Duration::from_millis(20));
        let level = h.mice.plug("m1", bat(60, false));
        h.service.scan_all();
        h.expect(bat(60, false));

        *level.lock().unwrap() = Some(OFF);
        let ev = h.rx.recv_timeout(Duration::from_secs(5)).unwrap();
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
        assert_eq!(settings.len(), 1);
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
        assert!(ask(&mut h, Request::InstallModule { path: "x".into() }).is_err());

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
            descriptor: Some(openperiph_ipc::Setting::new(
                "dpi",
                "DPI",
                SettingKind::Toggle,
            )),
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
        assert_eq!(h.notes(), ["overlay: Device m1: DPI | 2200"]);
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
}
