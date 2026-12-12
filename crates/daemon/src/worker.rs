//! One thread per open device. It owns the device, so blocking HID reads
//! never stall the tray; it reports battery changes to the main loop and runs
//! the reads and writes clients ask for ([`Command`]).
//!
//! A device without pushed reports sleeps on its command channel until the
//! next battery poll (every few minutes) or a command: no busy polling. A
//! device that pushes reports waits in `wait_event`, waking once a second to
//! check for commands (every 100 ms for a while after one, so a slider being
//! dragged in the UI feels immediate). Dropping the channel stops the thread.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, Sender, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use openperiph_core::{Battery, Device, DeviceEvent, SettingKind, Value};
use openperiph_ipc::{ChangeSource, Reply, Setting, SettingState};
use tracing::{debug, info, warn};

use crate::ipc::Responder;
use crate::profiles::Saved;
use crate::service::{Event, Waker};

const EVENT_WAIT_MS: i32 = 1000;
const ACTIVE_EVENT_WAIT_MS: i32 = 100;
/// How long after a command the worker keeps checking for the next one fast.
const ACTIVE_FOR: Duration = Duration::from_secs(30);
const STACK_SIZE: usize = 256 * 1024;
/// Battery poll while the device is off or asleep, so it is seen coming
/// back (and its profile put back) soon after, not at the next long poll:
/// every few seconds while someone is using the PC (a mouse waking up is
/// someone using it), less often when nobody is. One short exchange each.
const OFFLINE_POLL_ACTIVE: Duration = Duration::from_secs(2);
const OFFLINE_POLL: Duration = Duration::from_secs(15);
/// Watched settings are read every [`Watch::fast`] while there was input
/// this recently (or a watched setting changed this recently: the next
/// press of a burst), so a DPI button press shows within ~0.2 s.
const WATCH_FAST_FOR: Duration = Duration::from_secs(3);
/// After that, every [`Watch::every`] until nobody has touched the PC for
/// this long; then not at all.
const WATCH_IDLE_AFTER: Duration = Duration::from_secs(30);

/// Re-reading settings a device changes on its own ([`Device::watched`]).
#[derive(Clone)]
pub struct Watch {
    /// "Show changes made on the device" is on.
    pub enabled: Arc<AtomicBool>,
    /// Whether the user gave input within the given time (keyboard, mouse).
    pub active: Arc<dyn Fn(Duration) -> bool + Send + Sync>,
    /// Read this often while the user is busy (see [`WATCH_FAST_FOR`]).
    pub fast: Duration,
    /// Otherwise this often, until the PC is idle.
    pub every: Duration,
}

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Watch")
            .field("enabled", &self.enabled.load(Ordering::Relaxed))
            .field("fast", &self.fast)
            .field("every", &self.every)
            .finish()
    }
}

impl Watch {
    /// Never watches (tests).
    #[cfg(test)]
    pub fn off() -> Self {
        Self {
            enabled: Arc::new(AtomicBool::new(false)),
            active: Arc::new(|_| false),
            fast: Duration::from_millis(150),
            every: Duration::from_secs(2),
        }
    }
}

/// Work a client (or the service) asked for, run on the device's own thread.
pub enum Command {
    Settings(Responder),
    Get(String, Responder),
    Set(String, Value, Responder),
    /// Put saved values back on the device ([`Loop::apply`]).
    Apply(Apply),
    /// Backups of what the device stores itself (keymap, macros).
    Backups(Responder),
    /// Take a backup now; answers with the list.
    Backup(Responder),
    Restore(String, Responder),
    /// One setting as a backup holds it: (backup, setting id).
    BackupValue(String, String, Responder),
}

/// Saved values to put back on a device: when it appears, comes back on,
/// or the user switches profile.
#[derive(Debug, Clone)]
pub struct Apply {
    pub values: Vec<(String, Saved)>,
    /// Write even values the device reports as already set (a wireless
    /// headset that just came back on may report its dongle's copy).
    pub force: bool,
    /// Pause between writes, so devices that dislike bursts (DDC/CI
    /// monitors) get time to settle.
    pub gap: Duration,
}

pub struct Worker {
    id: u64,
    commands: Option<Sender<Command>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    /// `slow`: reads are slow (DDC/CI), so a write isn't read back to learn
    /// the value the device really took.
    #[allow(clippy::too_many_arguments)]
    pub fn spawn(
        id: u64,
        device: Box<dyn Device>,
        poll: Duration,
        watch: Watch,
        slow: bool,
        events: Sender<Event>,
        waker: Waker,
    ) -> std::io::Result<Self> {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        // The module in the name, so a profiler or `scripts/budget.ps1`
        // shows which device a thread's CPU time belongs to.
        let thread = std::thread::Builder::new()
            .name(format!("device-{id}-{}", device.info().module))
            .stack_size(STACK_SIZE)
            .spawn(move || {
                Loop {
                    id,
                    device,
                    poll,
                    watch,
                    slow,
                    seen: HashMap::new(),
                    commands: cmd_rx,
                    events,
                    waker,
                    last: None,
                    watch_changed: None,
                    watch_ok: true,
                }
                .run()
            })?;
        Ok(Self {
            id,
            commands: Some(cmd_tx),
            thread: Some(thread),
        })
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// Queue a command. Gives it back if the thread has stopped.
    pub fn send(&self, cmd: Command) -> Result<(), Command> {
        match &self.commands {
            Some(tx) => tx.send(cmd).map_err(|e| e.0),
            None => Err(cmd),
        }
    }

    /// Ask the thread to stop without waiting. Lets the caller stop many
    /// workers at once, then join them.
    pub fn signal_stop(&mut self) {
        self.commands.take();
    }
}

impl Drop for Worker {
    /// Stops the thread and waits for it, so the device handle is closed
    /// before anything reopens it.
    fn drop(&mut self) {
        self.signal_stop();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Loop {
    id: u64,
    device: Box<dyn Device>,
    poll: Duration,
    watch: Watch,
    slow: bool,
    /// Last value read of each watched setting.
    seen: HashMap<&'static str, Value>,
    commands: mpsc::Receiver<Command>,
    events: Sender<Event>,
    waker: Waker,
    last: Option<Battery>,
    /// When a watched setting last changed on the device.
    watch_changed: Option<Instant>,
    /// The last watched read worked (the device is awake).
    watch_ok: bool,
}

impl Loop {
    fn run(mut self) {
        let name = self.device.info().id.clone();
        let mut listening = self.device.has_events();
        let mut polling = true;
        let mut failures = 0u32;
        // When the last battery read that failed was made.
        let mut offline_read: Option<Instant> = None;
        let mut next_poll = Instant::now();
        let mut last_command: Option<Instant> = None;
        let watched = self.device.watched();
        let mut next_watch = Instant::now();

        'outer: loop {
            let now = Instant::now();
            let watching = !watched.is_empty() && self.watch.enabled.load(Ordering::Relaxed);
            if watching && now >= next_watch {
                // Only while someone is using the PC: no reads when idle.
                let pace = self.watch_pace(now);
                if pace.is_some() {
                    let answered = self.check_watched(watched);
                    // Switched off or asleep, or answering again after
                    // that: check the battery now rather than at the next
                    // poll, so the change shows (and the profile is put
                    // back) at once.
                    if polling && answered != self.last.is_some() {
                        next_poll = now;
                    }
                }
                // Idle: look again whether someone is back at `every`.
                next_watch = now + self.watch_pace(now).unwrap_or(self.watch.every);
            }
            // Off or asleep and nobody using the PC: look only every
            // OFFLINE_POLL, but notice within OFFLINE_POLL_ACTIVE when someone
            // starts (waking the mouse is someone starting).
            if polling
                && now >= next_poll
                && failures > 0
                && offline_read.is_some_and(|t| now < t + self.poll.min(OFFLINE_POLL))
                && !(self.watch.active)(OFFLINE_POLL_ACTIVE)
            {
                next_poll = now + self.poll.min(OFFLINE_POLL_ACTIVE);
            }
            if polling && now >= next_poll {
                next_poll = now + self.poll;
                match self.device.battery() {
                    Ok(Some(b)) => {
                        failures = 0;
                        offline_read = None;
                        self.report(b);
                    }
                    Ok(None) => polling = false,
                    // Another program holds the device: asking again won't
                    // help until it lets go, so stop and say so. A rescan
                    // (hotplug, resume, "Try again") looks again.
                    Err(e) if openperiph_core::is_busy(&e) => {
                        warn!(device = %name, "in use by another program: {e:#}");
                        self.busy();
                        break 'outer;
                    }
                    Err(e) => {
                        // Usually the device is off or asleep (a headset on
                        // its stand, a wireless mouse); show no level.
                        failures += 1;
                        if failures == 1 {
                            info!(device = %name, "battery unavailable: {e:#}");
                        } else {
                            debug!(device = %name, failures, "battery unavailable: {e:#}");
                        }
                        self.forget();
                        offline_read = Some(now);
                        next_poll = now + self.poll.min(OFFLINE_POLL_ACTIVE);
                    }
                }
            }

            loop {
                match self.commands.try_recv() {
                    Ok(cmd) => {
                        self.execute(cmd);
                        last_command = Some(Instant::now());
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => break 'outer,
                }
            }

            if listening {
                let active = last_command.is_some_and(|t| t.elapsed() < ACTIVE_FOR);
                let wait = if active {
                    ACTIVE_EVENT_WAIT_MS
                } else {
                    EVENT_WAIT_MS
                };
                let wait = if watching {
                    wait.min(
                        next_watch
                            .saturating_duration_since(Instant::now())
                            .as_millis() as i32
                            + 1,
                    )
                } else {
                    wait
                };
                match self.device.wait_event(wait) {
                    Ok(Some(DeviceEvent::Battery(b))) => {
                        failures = 0;
                        self.report(b);
                    }
                    Ok(Some(DeviceEvent::Offline)) => {
                        self.forget();
                        // Look again soon, as for a failed battery read.
                        next_poll = next_poll.min(Instant::now() + OFFLINE_POLL);
                    }
                    Ok(Some(DeviceEvent::Setting { id, value })) => {
                        let previous = self.seen.insert(id, value.clone());
                        self.changed(id.to_owned(), value, ChangeSource::Device, previous)
                    }
                    Ok(None) => {}
                    Err(e) if openperiph_core::is_busy(&e) => {
                        warn!(device = %name, "in use by another program: {e:#}");
                        self.busy();
                        break 'outer;
                    }
                    Err(e) => {
                        // Unplugged or not readable. Hotplug restarts the worker.
                        warn!(device = %name, "stopped listening for reports: {e:#}");
                        listening = false;
                    }
                }
            } else {
                let deadline = match (polling, watching) {
                    (true, true) => Some(next_poll.min(next_watch)),
                    (true, false) => Some(next_poll),
                    (false, true) => Some(next_watch),
                    (false, false) => None,
                };
                let r = if let Some(d) = deadline {
                    self.commands
                        .recv_timeout(d.saturating_duration_since(Instant::now()))
                } else {
                    self.commands
                        .recv()
                        .map_err(|_| RecvTimeoutError::Disconnected)
                };
                match r {
                    Ok(cmd) => {
                        self.execute(cmd);
                        last_command = Some(Instant::now());
                    }
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        }
        debug!(device = %name, "worker stopped");
    }

    /// How often to read watched settings now; `None` while the PC is idle.
    fn watch_pace(&self, now: Instant) -> Option<Duration> {
        let burst = self
            .watch_changed
            .is_some_and(|t| now.saturating_duration_since(t) < WATCH_FAST_FOR);
        if !burst && !(self.watch.active)(WATCH_IDLE_AFTER) {
            return None;
        }
        // Asleep or off: no need to hurry, waking it is noticed at `every`.
        if !self.watch_ok {
            return Some(self.watch.every);
        }
        if burst || (self.watch.active)(WATCH_FAST_FOR) {
            Some(self.watch.fast)
        } else {
            Some(self.watch.every)
        }
    }

    fn busy(&self) {
        let _ = self.events.send(Event::Busy { worker: self.id });
        self.waker.wake();
    }

    fn execute(&mut self, cmd: Command) {
        match cmd {
            Command::Settings(reply) => {
                let ids: Vec<&'static str> = self.device.settings().iter().map(|d| d.id).collect();
                let mut values: Vec<_> = ids
                    .iter()
                    .map(|id| match self.device.get(id) {
                        Ok(v) => (Some(v), None),
                        Err(e) => (None, Some(format!("{e:#}"))),
                    })
                    .collect();
                // Described again after the reads: a choice's options can
                // come from the device (a mouse's on-board profile names).
                let settings = self
                    .device
                    .settings()
                    .iter()
                    .map(|d| {
                        let (value, error) = match ids.iter().position(|id| *id == d.id) {
                            Some(i) => std::mem::take(&mut values[i]),
                            None => (None, None),
                        };
                        SettingState {
                            setting: Setting::from(d),
                            value,
                            error,
                        }
                    })
                    .collect();
                reply.ok(Reply::Settings { settings });
            }
            Command::Get(id, reply) => match self.device.get(&id) {
                Ok(value) => reply.ok(Reply::Value { value }),
                Err(e) => reply.err(format!("{e:#}")),
            },
            Command::Apply(a) => self.apply(a),
            Command::Backups(reply) => match self.device.backups() {
                Ok(backups) => reply.ok(Reply::Backups { backups }),
                Err(e) => reply.err(format!("{e:#}")),
            },
            Command::Backup(reply) => {
                match self.device.backup().and_then(|_| self.device.backups()) {
                    Ok(backups) => reply.ok(Reply::Backups { backups }),
                    Err(e) => reply.err(format!("{e:#}")),
                }
            }
            Command::BackupValue(name, id, reply) => match self.device.backup_value(&name, &id) {
                Ok(value) => reply.ok(Reply::Value { value }),
                Err(e) => reply.err(format!("{e:#}")),
            },
            Command::Restore(name, reply) => match self.device.restore(&name) {
                Ok(()) => {
                    info!(device = %self.device.info().id, backup = %name, "restored");
                    reply.ok(Reply::Done);
                }
                Err(e) => {
                    warn!(device = %self.device.info().id, backup = %name, "restore failed: {e:#}");
                    reply.err(format!("{e:#}"));
                }
            },
            Command::Set(id, value, reply) => {
                let Some(desc) = self.device.settings().into_iter().find(|d| d.id == id) else {
                    return reply.err(format!("no setting '{id}'"));
                };
                let value = match value.check_for(&desc.kind) {
                    Ok(v) => v,
                    Err(e) => return reply.err(e),
                };
                match self.device.set(&id, value.clone()) {
                    Ok(()) => {
                        let value = self.taken(&id, value, desc.write_only);
                        info!(device = %self.device.info().id, setting = %id, %value, "set");
                        reply.ok(Reply::Done);
                        self.changed(id, value, ChangeSource::Client, None);
                    }
                    Err(e) => {
                        warn!(device = %self.device.info().id, setting = %id, "set failed: {e:#}");
                        reply.err(format!("{e:#}"));
                    }
                }
            }
        }
    }

    /// The value a write really left on the device: modules may snap it
    /// (8 mic levels shown as 0–100 %). Read back unless reads are slow; a
    /// write-only setting answers from the module's memory, so that's free.
    /// Also tells the watch, so our own change isn't reported as the
    /// device's.
    fn taken(&mut self, id: &str, asked: Value, write_only: bool) -> Value {
        let value = if write_only || !self.slow {
            self.device.get(id).unwrap_or(asked)
        } else {
            asked
        };
        if let Some(w) = self.device.watched().iter().find(|w| **w == id) {
            self.seen.insert(w, value.clone());
        }
        value
    }

    /// Put saved values back. Each setting is read first and written only
    /// if it differs (unless `force`), one at a time with `gap` between
    /// writes; Info settings are never written. Settings without a saved
    /// value are read and reported, so the profile learns them. Ends with
    /// [`Event::Applied`].
    fn apply(&mut self, a: Apply) {
        let device = self.device.info().id.clone();
        let mut baseline = Vec::new();
        let mut incomplete = false;
        let mut wrote = 0;
        for d in self.device.settings() {
            // Keymaps and macros live on the device, not in profiles.
            if d.kind == SettingKind::Info || d.kind.stored_on_device() {
                continue;
            }
            let saved = a.values.iter().find(|(id, _)| id == d.id).map(|x| &x.1);
            // A write-only setting reads as whatever was last set: no
            // information, and an error before the first set.
            let current = if d.write_only {
                None
            } else {
                match self.device.get(d.id) {
                    Ok(v) => Some(v),
                    Err(e) => {
                        debug!(%device, setting = d.id, "apply: can't read: {e:#}");
                        incomplete = true;
                        None
                    }
                }
            };
            let Some(saved) = saved else {
                if let Some(v) = current {
                    baseline.push((d.id.to_owned(), v));
                }
                continue;
            };
            let Some(value) = saved.to_value(&d.kind) else {
                warn!(%device, setting = d.id, ?saved, "saved value doesn't fit the setting; skipped");
                continue;
            };
            if !a.force && current.as_ref() == Some(&value) {
                continue;
            }
            if wrote > 0 {
                std::thread::sleep(a.gap);
            }
            match self.device.set(d.id, value.clone()) {
                Ok(()) => {
                    wrote += 1;
                    let value = self.taken(d.id, value, d.write_only);
                    if current.as_ref() != Some(&value) {
                        info!(%device, setting = d.id, %value, "restored");
                        self.changed(d.id.to_owned(), value, ChangeSource::Client, current);
                    }
                }
                Err(e) => {
                    incomplete = true;
                    debug!(%device, setting = d.id, "apply: write failed: {e:#}");
                }
            }
        }
        let _ = self.events.send(Event::Applied {
            worker: self.id,
            baseline,
            incomplete,
        });
        self.waker.wake();
    }

    /// Re-read watched settings; report the ones that changed since last time.
    ///
    /// Returns false if a read failed: the device is probably off or asleep.
    /// That setting then forgets its last value, because a device switched
    /// off and on again comes back with its stored settings: that is not the
    /// user changing them (saving it would overwrite their profile).
    fn check_watched(&mut self, watched: &'static [&'static str]) -> bool {
        let mut ok = true;
        for id in watched {
            let Ok(value) = self.device.get(id) else {
                self.seen.remove(id);
                ok = false;
                continue; // asleep: try again next time
            };
            match self.seen.insert(id, value.clone()) {
                Some(prev) if prev != value => {
                    debug!(device = %self.device.info().id, setting = id, %value, "changed on the device");
                    self.changed((*id).to_owned(), value, ChangeSource::Device, Some(prev));
                    self.watch_changed = Some(Instant::now());
                }
                _ => {}
            }
        }
        self.watch_ok = ok;
        ok
    }

    fn changed(
        &mut self,
        setting: String,
        value: Value,
        source: ChangeSource,
        previous: Option<Value>,
    ) {
        let descriptor = self
            .device
            .settings()
            .iter()
            .find(|d| d.id == setting)
            .map(|d| Box::new(openperiph_ipc::Setting::from(d)));
        let _ = self.events.send(Event::SettingChanged {
            worker: self.id,
            setting,
            value,
            source,
            previous,
            descriptor,
        });
        self.waker.wake();
    }

    fn forget(&mut self) {
        // Off or asleep: whatever it comes back with is not a change the
        // user made on it (see `check_watched`).
        self.seen.clear();
        if self.last.take().is_some() {
            let _ = self.events.send(Event::BatteryUnknown { worker: self.id });
            self.waker.wake();
        }
    }

    fn report(&mut self, battery: Battery) {
        if self.last == Some(battery) {
            return;
        }
        self.last = Some(battery);
        let _ = self.events.send(Event::Battery {
            worker: self.id,
            battery,
        });
        self.waker.wake();
    }
}
