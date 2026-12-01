//! Windows main loop. One thread runs the tray's message pump and the
//! service; it sleeps in `MsgWaitForMultipleObjectsEx` until a window
//! message arrives, a worker or hotplug callback signals the wake event, or
//! the service's next deadline (hotplug settle) passes.

mod autostart;
mod hotplug;
mod tray;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{bail, Result};
use tracing::{info, warn};
use tray_icon::menu::MenuEvent;
use tray_icon::TrayIconEvent;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, INFINITE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW, TranslateMessage, MSG,
    MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WM_QUIT,
};

use crate::config::{Config, Paths};
use crate::ipc::ClientEvent;
use crate::service::{Event, Notifier, Service, Waker};
use tray::{Tray, TrayState};

/// NUL-terminated UTF-16 for Win32 calls.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct ToastNotifier;

impl Notifier for ToastNotifier {
    fn notify(&mut self, title: &str, body: &str) {
        let r = notify_rust::Notification::new()
            .appname("OpenPeriph")
            .summary(title)
            .body(body)
            .show();
        if let Err(e) = r {
            warn!("notification failed: {e}");
        }
    }
}

/// Auto-reset event that wakes the loop. Closed on drop.
struct WakeEvent(HANDLE);

impl WakeEvent {
    fn new() -> Result<Self> {
        // SAFETY: plain auto-reset, initially unsignalled, unnamed event.
        let h = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if h.is_null() {
            bail!("CreateEventW failed: {}", std::io::Error::last_os_error());
        }
        Ok(Self(h))
    }

    fn waker(&self) -> Waker {
        // Event handles can be signalled from any thread; pass it as an integer
        // because raw pointers are not `Send`. The event outlives every waker
        // use: workers and hotplug are stopped before `run` returns.
        let h = self.0 as usize;
        Waker::new(move || {
            // SAFETY: `h` is a valid event handle for the life of the loop.
            unsafe { SetEvent(h as HANDLE) };
        })
    }
}

impl Drop for WakeEvent {
    fn drop(&mut self) {
        // SAFETY: handle from CreateEventW, closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// `openperiph-ui.exe` next to this executable (Phase 4).
fn ui_exe() -> Option<PathBuf> {
    let p = std::env::current_exe()
        .ok()?
        .with_file_name("openperiph-ui.exe");
    p.is_file().then_some(p)
}

pub fn run(paths: &Paths, mut config: Config) -> Result<()> {
    let wake = WakeEvent::new()?;
    let waker = wake.waker();
    let (tx, rx) = mpsc::channel();

    {
        let (tx, waker) = (tx.clone(), waker.clone());
        MenuEvent::set_event_handler(Some(Arc::new(move |e: MenuEvent| {
            let _ = tx.send(Event::Menu(e.id.0));
            waker.wake();
        })));
    }
    // Without a handler, tray-icon queues every click/hover event forever.
    TrayIconEvent::set_event_handler(Some(|_| {}));

    if let Err(e) = autostart::apply(config.start_at_login) {
        warn!("start at login: {e:#}");
    }

    let mut tray = Tray::new()?;
    let mut service =
        crate::build_service(&config, Box::new(ToastNotifier), tx.clone(), waker.clone())?;
    if let Err(e) = crate::ipc::start(tx.clone(), waker.clone()) {
        warn!("clients can't connect: {e:#}");
    }
    let hotplug = hotplug::register(tx, waker)
        .inspect_err(|e| warn!("hotplug notifications unavailable: {e:#}"))
        .ok();

    service.scan_all();
    redraw(&mut tray, &service, &config);
    info!("running");

    let result = message_loop(&wake, &rx, &mut tray, &mut service, &mut config, paths);
    // Nothing may signal the wake event after it closes.
    MenuEvent::set_event_handler(None);
    drop(hotplug);
    service.shutdown();
    result
}

fn message_loop(
    wake: &WakeEvent,
    rx: &Receiver<Event>,
    tray: &mut Tray,
    service: &mut Service,
    config: &mut Config,
    paths: &Paths,
) -> Result<()> {
    loop {
        let timeout = match service.deadline() {
            // +1 so we never wake a moment early and spin.
            Some(d) => d.saturating_duration_since(Instant::now()).as_millis() as u32 + 1,
            None => INFINITE,
        };
        // SAFETY: one valid event handle; the call only waits.
        unsafe {
            MsgWaitForMultipleObjectsEx(1, &wake.0, timeout, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
        };

        let mut msg: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: standard message pump on the thread that owns the tray window.
        while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if msg.message == WM_QUIT {
                return Ok(());
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }

        let mut changed = false;
        while let Ok(event) = rx.try_recv() {
            match event {
                Event::Menu(id) => match id.as_str() {
                    tray::ID_QUIT => return Ok(()),
                    tray::ID_OPEN => open_ui(),
                    tray::ID_START_AT_LOGIN => {
                        toggle_start_at_login(service, config, paths);
                        changed = true;
                    }
                    _ => {}
                },
                Event::Client(ClientEvent::Request { request, reply }) => {
                    changed |=
                        crate::control::client_request(service, config, paths, request, reply.0);
                }
                other => changed |= service.handle(other),
            }
        }
        changed |= service.on_timer(Instant::now());
        if changed {
            redraw(tray, service, config);
        }
    }
}

fn redraw(tray: &mut Tray, service: &Service, config: &Config) {
    let devices = service.devices();
    let state = TrayState {
        devices: &devices,
        low_threshold: service.low_battery_percent(),
        start_at_login: config.start_at_login,
        can_open: ui_exe().is_some(),
    };
    if let Err(e) = tray.update(&state) {
        warn!("tray update failed: {e:#}");
    }
}

fn toggle_start_at_login(service: &mut Service, config: &mut Config, paths: &Paths) {
    let enabled = !config.start_at_login;
    if let Err(e) = autostart::apply(enabled) {
        warn!("start at login: {e:#}");
        return;
    }
    config.start_at_login = enabled;
    if let Err(e) = crate::config::save(config, &paths.config_file()) {
        warn!("saving config: {e:#}");
    }
    service.config_changed(config);
}

pub fn set_start_at_login(enabled: bool) -> Result<()> {
    autostart::apply(enabled)
}

fn open_ui() {
    match ui_exe() {
        Some(exe) => {
            if let Err(e) = std::process::Command::new(&exe).spawn() {
                warn!("could not start {}: {e}", exe.display());
            }
        }
        None => info!("the settings window arrives in Phase 4"),
    }
}
