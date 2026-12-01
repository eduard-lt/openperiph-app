//! One thread per open device. It owns the device, so blocking HID reads
//! never stall the tray, and it reports battery changes to the main loop.
//!
//! A device without pushed reports sleeps on its stop channel until the next
//! battery poll (every few minutes): no busy polling. A device that pushes
//! reports waits in `wait_event`, waking at most once a second to check for
//! a stop request.

use std::sync::mpsc::{self, RecvTimeoutError, Sender, TryRecvError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use openperiph_core::{Battery, Device, DeviceEvent};
use tracing::{debug, info, warn};

use crate::service::{Event, Waker};

const EVENT_WAIT_MS: i32 = 1000;
const STACK_SIZE: usize = 256 * 1024;

pub struct Worker {
    id: u64,
    stop: Option<Sender<()>>,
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
        let (stop_tx, stop_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name(format!("device-{id}"))
            .stack_size(STACK_SIZE)
            .spawn(move || {
                Loop {
                    id,
                    device,
                    poll,
                    stop: stop_rx,
                    events,
                    waker,
                    last: None,
                }
                .run()
            })?;
        Ok(Self {
            id,
            stop: Some(stop_tx),
            thread: Some(thread),
        })
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    /// Ask the thread to stop without waiting. Lets the caller stop many
    /// workers at once, then join them.
    pub fn signal_stop(&mut self) {
        self.stop.take();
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
    stop: mpsc::Receiver<()>,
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

        loop {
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

            if listening {
                match self.stop.try_recv() {
                    Err(TryRecvError::Empty) => {}
                    _ => break,
                }
                match self.device.wait_event(EVENT_WAIT_MS) {
                    Ok(Some(DeviceEvent::Battery(b))) => self.report(b),
                    Ok(None) => {}
                    Err(e) => {
                        // Unplugged or not readable. Hotplug restarts the worker.
                        warn!(device = %name, "stopped listening for reports: {e:#}");
                        listening = false;
                    }
                }
            } else {
                let r = if polling {
                    self.stop
                        .recv_timeout(next_poll.saturating_duration_since(Instant::now()))
                } else {
                    self.stop.recv().map_err(|_| RecvTimeoutError::Disconnected)
                };
                if !matches!(r, Err(RecvTimeoutError::Timeout)) {
                    break;
                }
            }
        }
        debug!(device = %name, "worker stopped");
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
