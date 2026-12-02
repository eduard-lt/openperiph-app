//! Linux/macOS for now: no tray, no hotplug (udev/IOKit come later). Scans
//! once, then logs battery changes and low-battery warnings.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Instant;

use anyhow::{bail, Result};
use tracing::{info, warn};

use crate::config::{Config, Paths};
use crate::ipc::ClientEvent;
use crate::service::{Event, Notifier, Waker};
use crate::summary;

struct LogNotifier;

impl Notifier for LogNotifier {
    fn toast(&mut self, title: &str, body: &str) {
        warn!("{title}: {body}");
    }
}

/// No overlay here yet: print what it would show.
pub fn demo_overlay(alert: &crate::service::Alert, _dark: bool) -> Result<()> {
    println!("{:?}", crate::osd::view(alert));
    Ok(())
}

/// No input-activity check here yet, so nothing is re-read.
pub fn user_active_within(_: std::time::Duration) -> bool {
    false
}

pub fn set_start_at_login(enabled: bool) -> Result<()> {
    if enabled {
        bail!("not supported on this OS yet");
    }
    Ok(())
}

pub fn run(paths: &Paths, mut config: Config) -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let mut service = crate::build_service(
        paths,
        &config,
        Box::new(LogNotifier),
        tx.clone(),
        Waker::new(|| {}),
    )?;
    if let Err(e) = crate::ipc::start(tx, Waker::new(|| {})) {
        warn!("clients can't connect: {e:#}");
    }
    service.scan_all();
    loop {
        let event = match service.deadline() {
            Some(d) => match rx.recv_timeout(d.saturating_duration_since(Instant::now())) {
                Ok(e) => Some(e),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            },
            None => match rx.recv() {
                Ok(e) => Some(e),
                Err(_) => break,
            },
        };
        let mut changed = match event {
            Some(Event::Client(ClientEvent::Request { request, reply })) => {
                crate::control::client_request(&mut service, &mut config, paths, request, reply.0)
            }
            Some(e) => service.handle(e),
            None => false,
        };
        changed |= service.on_timer(Instant::now());
        if changed {
            info!(
                "{}",
                summary::tooltip(&service.devices(), service.low_battery_percent())
                    .replace('\n', "; ")
            );
        }
    }
    service.shutdown();
    Ok(())
}
