//! `openperiphd`: the OpenPeriph background service.
//!
//! Owns the HID host, the modules and the open devices; shows battery levels
//! in the tray; rescans only when Windows reports a device change.

// Release builds run without a console window.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod control;
mod instance;
mod ipc;
mod logging;
mod modules;
mod osd;
mod platform;
mod profiles;
mod service;
mod summary;
mod worker;

use std::sync::mpsc::Sender;
use std::time::Duration;

use anyhow::{Context, Result};
use openperiph_core::HidHost;
use tracing::{info, warn};

use config::{Config, Paths};
use service::{Event, Notifier, Service, Settings, Waker};
use worker::Watch;

const BATTERY_POLL: Duration = Duration::from_secs(5 * 60);
/// How often settings a device changes by itself are re-read (DPI button on
/// mice that don't report it): fast while the user is busy, slower after a
/// few seconds without input, never when the PC is idle (worker.rs).
const WATCH_FAST: Duration = Duration::from_millis(150);
const WATCH_EVERY: Duration = Duration::from_secs(2);

fn main() {
    if let Err(e) = run() {
        // Before logging is up (or if it failed) stderr is all there is.
        tracing::error!("{e:#}");
        eprintln!("openperiphd: {e:#}");
        std::process::exit(1);
    }
}

fn run() -> Result<()> {
    // `openperiphd --demo-overlay dpi|choice|battery [dark]`: show the
    // overlay with the mockups' sample data and exit (design checks).
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--demo-overlay") {
        let kind = args.get(1).map(String::as_str).unwrap_or("dpi");
        let dark = args.get(2).map(String::as_str) == Some("dark");
        return platform::demo_overlay(&osd::demo(kind), dark);
    }
    let paths = Paths::detect()?;
    paths.create_all()?;

    let (config, config_error) = match config::load(&paths.config_file()) {
        Ok(Some(c)) => (c, None),
        Ok(None) => {
            let c = Config::default();
            let err = config::save(&c, &paths.config_file()).err();
            (c, err)
        }
        // Keep the user's file untouched so they can fix it.
        Err(e) => (Config::default(), Some(e)),
    };
    logging::init(&paths.logs_dir(), &config.log_level).context("starting logging")?;
    if let Some(e) = config_error {
        warn!("config: {e:#}; using defaults");
    }

    let Some(_lock) = instance::acquire(&paths.lock_file())? else {
        info!("already running");
        return Ok(());
    };
    info!(version = env!("CARGO_PKG_VERSION"), "starting");

    platform::run(&paths, config)
}

pub(crate) fn build_service(
    paths: &Paths,
    config: &Config,
    notifier: Box<dyn Notifier>,
    events: Sender<Event>,
    waker: Waker,
) -> Result<Service> {
    let service = Service::new(
        openperiph_builtin::builtin_modules(),
        HidHost::new().context("opening HID")?,
        Settings {
            low_battery_percent: config.low_battery_percent,
            notifications: config.notifications,
            alert_style: config.alert_style,
            battery_poll: BATTERY_POLL,
            watch: Watch {
                enabled: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(
                    config.show_device_changes,
                )),
                active: std::sync::Arc::new(platform::user_active_within),
                fast: WATCH_FAST,
                every: WATCH_EVERY,
            },
            profiles_dir: Some(paths.profiles_dir()),
        },
        notifier,
        events,
        waker,
    )
    .with_store(Box::new(modules::Modules::detect()));
    Ok(match modules::Definitions::detect() {
        Some(d) => service.with_definitions(Box::new(d)),
        None => service,
    })
}
