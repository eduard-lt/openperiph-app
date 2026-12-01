//! The service's state, independent of the tray and the OS: which devices are
//! open, their battery, low-battery alerts, and hotplug rescans.
//!
//! The platform loop feeds it [`Event`]s and calls [`Service::on_timer`] at
//! [`Service::deadline`]; it never polls.

use std::collections::HashSet;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::{Duration, Instant};

use openperiph_core::{Battery, DeviceInfo, DeviceKind, HidHost, Manifest, Module};
use tracing::{info, warn};

use crate::worker::Worker;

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

pub trait Notifier {
    fn notify(&mut self, title: &str, body: &str);
}

#[derive(Debug, Clone)]
pub struct Settings {
    /// 0 disables low-battery alerts.
    pub low_battery_percent: u8,
    pub notifications: bool,
    pub battery_poll: Duration,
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
}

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
        }
    }

    pub fn scan_all(&mut self) {
        self.rescan(&[DeviceClass::Hid, DeviceClass::Monitor]);
    }

    /// Close every device of these classes and discover them again.
    pub fn rescan(&mut self, classes: &[DeviceClass]) {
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
                self.next_worker += 1;
                match Worker::spawn(
                    self.next_worker,
                    device,
                    self.settings.battery_poll,
                    self.events.clone(),
                    self.waker.clone(),
                ) {
                    Ok(worker) => self.entries.push(Entry {
                        info,
                        class,
                        worker,
                        battery: None,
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
                info!(device = %e.info.id, percent = battery.percent, charging = battery.charging, "battery");
                let (id, name) = (e.info.id.clone(), e.info.name.clone());
                self.check_low(&id, &name, battery);
                true
            }
            Event::BatteryUnknown { worker } => {
                match self.entries.iter_mut().find(|e| e.worker.id() == worker) {
                    Some(e) => e.battery.take().is_some(),
                    None => false,
                }
            }
            Event::Menu(_) => false,
        }
    }

    fn check_low(&mut self, id: &str, name: &str, b: Battery) {
        let threshold = self.settings.low_battery_percent;
        if threshold == 0 {
            return;
        }
        if b.charging || b.percent > threshold.saturating_add(ALERT_HYSTERESIS) {
            self.warned.remove(id);
        } else if b.percent <= threshold && self.warned.insert(id.to_owned()) {
            warn!(device = %id, percent = b.percent, "low battery");
            if self.settings.notifications {
                self.notifier.notify(
                    &format!("{name}: battery low"),
                    &format!("{}% left. Charge it soon.", b.percent),
                );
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

    #[cfg_attr(not(windows), allow(dead_code))] // tray only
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
    use anyhow::{bail, Result};
    use openperiph_core::testing::ScriptedBackend;
    use openperiph_core::{Device, HidFilter, SettingDescriptor, Value};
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
                        },
                        battery: battery.clone(),
                    }) as Box<dyn Device>
                })
                .collect())
        }
    }

    struct FakeDevice {
        info: DeviceInfo,
        battery: Shared<Option<Battery>>,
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
            vec![]
        }
        fn get(&mut self, _: &str) -> Result<Value> {
            bail!("none")
        }
        fn set(&mut self, _: &str, _: Value) -> Result<()> {
            bail!("none")
        }
    }

    #[derive(Clone, Default)]
    struct Recorder(Shared<Vec<String>>);

    impl Notifier for Recorder {
        fn notify(&mut self, title: &str, body: &str) {
            self.0.lock().unwrap().push(format!("{title} | {body}"));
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
                battery_poll: poll,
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
}
