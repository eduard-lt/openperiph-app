//! One thread per open device. It owns the device, so blocking HID reads
//! never stall the tray; it reports battery changes to the main loop and runs
//! the reads and writes clients ask for ([`Command`]).
//!
//! A device without pushed reports sleeps on its command channel until the
//! next battery poll (every few minutes) or a command: no busy polling. A
//! device that pushes reports waits in `wait_event`, waking once a second to
//! check for commands (every 100 ms for a while after one, so a slider being
//! dragged in the UI feels immediate). Dropping the channel stops the thread.

use std::sync::mpsc::{self, RecvTimeoutError, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use openperiph_core::{Battery, Device, DeviceEvent, Value};
use openperiph_ipc::{ChangeSource, Reply, Setting, SettingState};
use tracing::{debug, info, warn};

use crate::ipc::Responder;
use crate::service::{Event, Waker};

const EVENT_WAIT_MS: i32 = 1000;
const ACTIVE_EVENT_WAIT_MS: i32 = 100;
/// How long after a command the worker keeps checking for the next one fast.
const ACTIVE_FOR: Duration = Duration::from_secs(30);
const STACK_SIZE: usize = 256 * 1024;

/// Work a client asked for, run on the device's own thread.
pub enum Command {
    Settings(Responder),
    Get(String, Responder),
    Set(String, Value, Responder),
}

pub struct Worker {
    id: u64,
    commands: Option<Sender<Command>>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn spawn(
        id: u64,
        device: Box<dyn Device>,
        poll: Duration,
        events: Sender<Event>,
        waker: Waker,
    ) -> std::io::Result<Self> {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name(format!("device-{id}"))
            .stack_size(STACK_SIZE)
            .spawn(move || {
                Loop {
                    id,
                    device,
                    poll,
                    commands: cmd_rx,
                    events,
                    waker,
                    last: None,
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
    commands: mpsc::Receiver<Command>,
    events: Sender<Event>,
    waker: Waker,
    last: Option<Battery>,
}

impl Loop {
    fn run(mut self) {
        let name = self.device.info().id.clone();
        let mut listening = self.device.has_events();
        let mut polling = true;
        let mut failures = 0u32;
        let mut next_poll = Instant::now();
        let mut last_command: Option<Instant> = None;

        'outer: loop {
            let now = Instant::now();
            if polling && now >= next_poll {
                match self.device.battery() {
                    Ok(Some(b)) => {
                        failures = 0;
                        self.report(b);
                    }
                    Ok(None) => polling = false,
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
                    }
                }
                next_poll = now + self.poll;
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
                match self.device.wait_event(wait) {
                    Ok(Some(DeviceEvent::Battery(b))) => self.report(b),
                    Ok(Some(DeviceEvent::Setting { id, value })) => {
                        self.changed(id.to_owned(), value, ChangeSource::Device)
                    }
                    Ok(None) => {}
                    Err(e) => {
                        // Unplugged or not readable. Hotplug restarts the worker.
                        warn!(device = %name, "stopped listening for reports: {e:#}");
                        listening = false;
                    }
                }
            } else {
                let r = if polling {
                    self.commands
                        .recv_timeout(next_poll.saturating_duration_since(Instant::now()))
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

    fn execute(&mut self, cmd: Command) {
        match cmd {
            Command::Settings(reply) => {
                let settings = self
                    .device
                    .settings()
                    .iter()
                    .map(|d| {
                        let (value, error) = match self.device.get(d.id) {
                            Ok(v) => (Some(v), None),
                            Err(e) => (None, Some(format!("{e:#}"))),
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
                        info!(device = %self.device.info().id, setting = %id, %value, "set");
                        reply.ok(Reply::Done);
                        self.changed(id, value, ChangeSource::Client);
                    }
                    Err(e) => {
                        warn!(device = %self.device.info().id, setting = %id, "set failed: {e:#}");
                        reply.err(format!("{e:#}"));
                    }
                }
            }
        }
    }

    fn changed(&mut self, setting: String, value: Value, source: ChangeSource) {
        let _ = self.events.send(Event::SettingChanged {
            worker: self.id,
            setting,
            value,
            source,
        });
        self.waker.wake();
    }

    fn forget(&mut self) {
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
