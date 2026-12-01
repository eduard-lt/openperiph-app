//! Linux/macOS for now: no tray, no hotplug (udev/IOKit come later). Scans
//! once, then logs battery changes and low-battery warnings.

use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Instant;

use anyhow::Result;
use tracing::{info, warn};

use crate::config::{Config, Paths};
use crate::service::{Notifier, Waker};
use crate::summary;

struct LogNotifier;

impl Notifier for LogNotifier {
    fn notify(&mut self, title: &str, body: &str) {
        warn!("{title}: {body}");
    }
}

pub fn run(_paths: &Paths, config: Config) -> Result<()> {
    let (tx, rx) = mpsc::channel();
    let mut service = crate::build_service(&config, Box::new(LogNotifier), tx, Waker::new(|| {}))?;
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
        let mut changed = event.is_some_and(|e| service.handle(e));
        changed |= service.on_timer(Instant::now());
        if changed {
            info!(
                "{}",
                summary::tooltip(&service.devices()).replace('\n', "; ")
            );
        }
    }
    service.shutdown();
    Ok(())
}
