//! Windows main loop. One thread runs the tray's message pump and the
//! service; it sleeps in `MsgWaitForMultipleObjectsEx` until a window
//! message arrives, a worker or hotplug callback signals the wake event, or
//! the service's next deadline (hotplug settle) passes.

mod autostart;
mod hotplug;
mod overlay;
mod power;
mod session;
mod tray;

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{bail, Result};
use tracing::{info, warn};
use tray_icon::menu::MenuEvent;
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent, INFINITE};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, DispatchMessageW, MsgWaitForMultipleObjectsEx, PeekMessageW,
    TranslateMessage, MSG, MWMO_INPUTAVAILABLE, PM_REMOVE, QS_ALLINPUT, WM_QUIT,
};

use crate::config::{Config, Paths};
use crate::ipc::ClientEvent;
use crate::service::{Alert, Event, Notifier, Service, Waker};
use openperiph_ipc::ThemeChoice;
use tray::{Tray, TrayState};

/// NUL-terminated UTF-16 for Win32 calls.
pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Menu-style event from the overlay: open this device in the window.
pub(crate) const OPEN_DEVICE: &str = "open-device:";

/// Alerts: the on-screen overlay, or a Windows notification.
struct WinNotifier {
    theme: ThemeChoice,
}

impl Notifier for WinNotifier {
    fn overlay(&mut self, alert: &Alert) {
        let dark = match self.theme {
            ThemeChoice::Dark => true,
            ThemeChoice::Light => false,
            ThemeChoice::System => apps_use_dark(),
        };
        overlay::show(&crate::osd::view(alert), dark);
    }

    fn configure(&mut self, config: &Config) {
        self.theme = config.theme;
    }

    fn toast(&mut self, title: &str, body: &str) {
        let mut n = notify_rust::Notification::new();
        n.appname("OpenPeriph").summary(title).body(body);
        // Toasts under an unregistered app id are dropped, so ours is used
        // only once the installer has registered it (portable copies keep
        // PowerShell's).
        if app_id_registered() {
            n.app_id(APP_ID);
        }
        let r = n.show();
        if let Err(e) = r {
            warn!("notification failed: {e}");
        }
    }
}

/// The AppUserModelID the MSI registers under
/// `HKCU\Software\Classes\AppUserModelId` (packaging/windows/openperiph.wxs).
const APP_ID: &str = "OpenPeriph";

fn app_id_registered() -> bool {
    use windows_sys::Win32::Foundation::ERROR_SUCCESS;
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let key = wide(&format!(r"Software\Classes\AppUserModelId\{APP_ID}"));
    let value = wide("DisplayName");
    let mut size = 0u32;
    // SAFETY: NUL-terminated UTF-16 strings that outlive the call; no data
    // buffer, so only the size is written.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        )
    };
    r == ERROR_SUCCESS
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

/// The app mode (the overlay is app UI, like the window).
fn apps_use_dark() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
    let name = wide("AppsUseLightTheme");
    let (mut v, mut size) = (1u32, 4u32);
    // SAFETY: valid strings and a 4-byte buffer.
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut v as *mut u32).cast(),
            &mut size,
        )
    };
    r == 0 && v == 0
}

/// Show one overlay, pump messages until it hides, return.
pub fn demo_overlay(alert: &Alert, dark: bool) -> Result<()> {
    // SAFETY: as in `run`.
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
    };
    let (tx, _rx) = mpsc::channel();
    overlay::init(tx, Waker::new(|| {}));
    overlay::show(&crate::osd::view(alert), dark);
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    let start = Instant::now();
    while overlay::is_open() && start.elapsed() < std::time::Duration::from_secs(30) {
        // SAFETY: standard message pump.
        unsafe {
            while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(15));
    }
    Ok(())
}

/// Whether there was keyboard or mouse input within `d`. Used to re-read
/// settings devices change on their own only while someone is at the PC.
pub fn user_active_within(d: std::time::Duration) -> bool {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut info = LASTINPUTINFO {
        cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    // SAFETY: writes one LASTINPUTINFO.
    if unsafe { GetLastInputInfo(&mut info) } == 0 {
        return false;
    }
    // SAFETY: plain query. Both are 32-bit tick counts; wrapping_sub copes
    // with the 49-day wrap.
    let idle = unsafe { GetTickCount() }.wrapping_sub(info.dwTime);
    (idle as u128) <= d.as_millis()
}

/// `openperiph-ui.exe` next to this executable (Phase 4).
fn ui_exe() -> Option<PathBuf> {
    let p = std::env::current_exe()
        .ok()?
        .with_file_name("openperiph-ui.exe");
    p.is_file().then_some(p)
}

pub fn run(paths: &Paths, mut config: Config) -> Result<()> {
    // Crisp overlay and tray icon on scaled displays.
    // SAFETY: process-wide setting, called before any window exists.
    unsafe {
        windows_sys::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(
            windows_sys::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        )
    };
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
    // Left click opens the tray popup. Without a handler, tray-icon would
    // queue every click and hover event forever.
    {
        let (tx, waker) = (tx.clone(), waker.clone());
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = e
            {
                let _ = tx.send(Event::Menu(tray::ID_CLICK.into()));
                waker.wake();
            }
        }));
    }

    if let Err(e) = autostart::apply(config.start_at_login) {
        warn!("start at login: {e:#}");
    }

    let mut tray = Tray::new(ui_exe().is_some())?;
    let mut popup = Popup::default();
    overlay::init(tx.clone(), waker.clone());
    let notifier = WinNotifier {
        theme: config.theme,
    };
    let mut service = crate::build_service(
        paths,
        &config,
        Box::new(notifier),
        tx.clone(),
        waker.clone(),
    )?;
    if let Err(e) = crate::ipc::start(tx.clone(), waker.clone()) {
        warn!("clients can't connect: {e:#}");
    }
    let power = power::register(tx.clone(), waker.clone())
        .inspect_err(|e| warn!("resume notifications unavailable: {e:#}"))
        .ok();
    let session = session::register(tx.clone(), waker.clone())
        .inspect_err(|e| warn!("user switching notifications unavailable: {e:#}"))
        .ok();
    let hotplug = hotplug::register(tx, waker)
        .inspect_err(|e| warn!("hotplug notifications unavailable: {e:#}"))
        .ok();

    service.scan_all();
    redraw(&mut tray, &service, &config);
    info!("running");
    if !config.onboarded {
        open_onboarding();
    }

    let result = message_loop(
        &wake,
        &rx,
        &mut tray,
        &mut service,
        &mut config,
        paths,
        &mut popup,
    );
    popup.close();
    // Nothing may signal the wake event after it closes.
    MenuEvent::set_event_handler(None);
    drop(hotplug);
    drop(session);
    drop(power);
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
    popup: &mut Popup,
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
                    tray::ID_CLICK => popup.toggle(),
                    tray::ID_START_AT_LOGIN => {
                        toggle_start_at_login(service, config, paths);
                        changed = true;
                    }
                    other => {
                        if let Some(device) = other.strip_prefix(OPEN_DEVICE) {
                            open_ui_at(device);
                        }
                    }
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
    if let Err(e) = set_start_at_login(enabled) {
        warn!("start at login: {e:#}");
        return;
    }
    config.start_at_login = enabled;
    if let Err(e) = crate::config::save(config, &paths.config_file()) {
        warn!("saving config: {e:#}");
    }
    service.config_changed(config);
}

/// The user switched it (tray or Settings). Unlike the check at startup,
/// turning it on also overrides an earlier "Disabled" in Windows' Startup apps.
pub fn set_start_at_login(enabled: bool) -> Result<()> {
    autostart::apply(enabled)?;
    if enabled {
        if let Err(e) = autostart::allow() {
            warn!("start at login: {e:#}");
        }
    }
    Ok(())
}

/// The tray popup is `openperiph-ui --popup`, a process of its own, so no
/// UI code lives in the service. A click while it's open closes it: the
/// popup waits a moment before closing itself on focus loss, so this click
/// still finds it running.
#[derive(Default)]
struct Popup(Option<std::process::Child>);

impl Popup {
    fn toggle(&mut self) {
        if let Some(c) = &mut self.0 {
            if matches!(c.try_wait(), Ok(None)) {
                self.close();
                return;
            }
        }
        let Some(exe) = ui_exe() else { return };
        allow_foreground();
        match std::process::Command::new(&exe).arg("--popup").spawn() {
            Ok(c) => self.0 = Some(c),
            Err(e) => warn!("could not start {}: {e}", exe.display()),
        }
    }

    fn close(&mut self) {
        if let Some(mut c) = self.0.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// The user just clicked our icon; let the UI we start take the foreground.
fn allow_foreground() {
    // SAFETY: no pointers.
    unsafe { AllowSetForegroundWindow(u32::MAX) };
}

fn open_ui_at(device: &str) {
    if let Some(exe) = ui_exe() {
        allow_foreground();
        if let Err(e) = std::process::Command::new(&exe)
            .args(["--device", device])
            .spawn()
        {
            warn!("could not start {}: {e}", exe.display());
        }
    }
}

/// First-run setup: find the devices, install their modules. The UI marks
/// the config `onboarded` when it closes.
fn open_onboarding() {
    if let Some(exe) = ui_exe() {
        if let Err(e) = std::process::Command::new(&exe).arg("--onboarding").spawn() {
            warn!("could not start {}: {e}", exe.display());
        }
    }
}

fn open_ui() {
    allow_foreground();
    match ui_exe() {
        Some(exe) => {
            if let Err(e) = std::process::Command::new(&exe).spawn() {
                warn!("could not start {}: {e}", exe.display());
            }
        }
        None => info!("the settings window arrives in Phase 4"),
    }
}
