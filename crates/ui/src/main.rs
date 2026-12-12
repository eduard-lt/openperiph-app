//! `openperiph-ui`: the OpenPeriph window (and, with `--popup`, the tray
//! popup). A separate process from the service that runs only while open:
//! closing the window exits it, so the idle cost stays the service's alone
//! (PLAN.md › Resource budgets).
//!
//!   openperiph-ui                    the main window
//!   openperiph-ui --device <id>      … opened at a device
//!   openperiph-ui --page settings    … at a page (modules, settings, unknown)
//!   openperiph-ui --popup            the tray popup
//!   openperiph-ui --onboarding       first-run setup (opened by the service)
//!   openperiph-ui --demo [--state S] the mockups' sample data, no service
//!                                    (S = loading | busy | error | off | app)
//!   --theme light|dark  --text-scale 1.5  --width 700   overrides for checks

// No console window in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod demo;
mod geometry;
mod home;
mod keymap;
mod lighting;
mod model;
mod modules;
mod onboarding;
mod popup;
mod sound;
mod system;
mod tabs;
mod update;
mod vendors;

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use openperiph_ipc::{
    parse_color, AccentChoice, Client, Config, DeviceSummary, Event, LookChoice, ModuleInfo, Reply,
    Request, SettingKind, SettingState, ThemeChoice, UnknownDevice, Value,
};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use model::{ProfileUi, RowState, APP, PROFILE};
use system::Appearance;

slint::include_modules!();

/// Where requests go: the service, or the demo data.
#[derive(Clone)]
pub enum Backend {
    Service(Arc<Client>),
    Demo(Arc<Mutex<demo::Demo>>),
}

impl Backend {
    /// Send a request off the UI thread; `done` runs back on the UI thread.
    pub fn call(
        &self,
        request: Request,
        done: impl FnOnce(Result<Reply, String>) + Send + 'static,
    ) {
        match self {
            Backend::Demo(d) => {
                let r = d.lock().unwrap().answer(request);
                let _ = slint::invoke_from_event_loop(move || done(r));
            }
            Backend::Service(c) => {
                let c = c.clone();
                std::thread::spawn(move || {
                    let r = c.request(request).map_err(|e| format!("{e:#}"));
                    let _ = slint::invoke_from_event_loop(move || done(r));
                });
            }
        }
    }
}

#[derive(Default)]
pub struct Options {
    pub demo: bool,
    pub demo_state: Option<String>,
    pub device: Option<String>,
    pub page: Option<String>,
    pub popup: bool,
    pub onboarding: bool,
    pub theme: Option<String>,
    pub text_scale: Option<f32>,
    pub width: Option<f32>,
}

fn parse_args() -> Options {
    let mut o = Options::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--demo" => o.demo = true,
            "--state" => o.demo_state = args.next(),
            "--device" => o.device = args.next(),
            "--page" => o.page = args.next(),
            "--popup" => o.popup = true,
            "--onboarding" => o.onboarding = true,
            "--theme" => o.theme = args.next(),
            "--text-scale" => o.text_scale = args.next().and_then(|s| s.parse().ok()),
            "--width" => o.width = args.next().and_then(|s| s.parse().ok()),
            _ => {}
        }
    }
    o
}

/// A shown device that disappeared, and the page shown instead.
struct Gone {
    id: String,
    name: String,
    module: String,
    at: std::time::Instant,
    /// The device shown in its place; going elsewhere forgets `Gone`.
    fallback: Option<String>,
}

/// The same device again: its id, or (dongle to cable) the same module
/// with the name plus something ("Razer Basilisk V3 Pro (wired)").
fn same_device(g: &Gone, d: &DeviceSummary) -> bool {
    d.id == g.id
        || (d.module == g.module
            && (d.name.starts_with(&g.name) || g.name.starts_with(&d.name))
            && !g.name.is_empty()
            && !d.name.is_empty())
}

/// Everything the window shows, owned by the UI thread.
#[derive(Default)]
struct State {
    backend: Option<Backend>,
    devices: Vec<DeviceSummary>,
    unknown: Vec<UnknownDevice>,
    modules: Vec<ModuleInfo>,
    config: Config,
    version: String,
    page: String,
    current: usize,
    /// The device whose settings are shown, and its settings once loaded.
    settings: Option<(String, Option<Loaded>)>,
    /// Settings last read from each device while the window is open, so a
    /// page visited again shows them at once while they're read again.
    cache: HashMap<String, Vec<SettingState>>,
    /// The shown settings came from `cache` and are being read again.
    refreshing: bool,
    rows: RowState,
    app_rows: RowState,
    /// The device page's Profile group: editing state and last error.
    profile: ProfileUi,
    /// Writes in flight per (device, setting), with the newest value that
    /// arrived meanwhile (slider drags send only the latest).
    inflight: HashMap<(String, String), Option<Value>>,
    appearance: Appearance,
    registry: modules::Registry,
    forced_state: Option<String>,
    overrides: Options,
    /// The device page that went away (unplugged, or switching from its
    /// dongle to a cable), for going back to it when it returns.
    gone: Option<Gone>,
    definition: DefinitionUi,
    /// Home: devices whose settings are being read, and each device's
    /// failed writes from its card.
    home_reading: HashSet<String>,
    home_rows: HashMap<String, RowState>,
}

/// The device page's keyboard-definition banner.
#[derive(Default)]
struct DefinitionUi {
    /// A load or download is on its way.
    busy: bool,
    /// The VIA library doesn't have this keyboard.
    missing: bool,
    /// Why the last try failed.
    note: String,
}

fn render_definition() {
    let Some(ui) = window() else { return };
    STATE.with(|s| {
        let d = &s.borrow().definition;
        ui.set_definition_busy(d.busy);
        ui.set_definition_missing(d.missing);
        ui.set_definition_note(ss(&d.note));
    });
}

/// A device's settings, or why they couldn't be read.
type Loaded = Result<Vec<SettingState>, String>;

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static UI: RefCell<Option<slint::Weak<MainWindow>>> = const { RefCell::new(None) };
}

fn window() -> Option<MainWindow> {
    UI.with(|u| u.borrow().as_ref().and_then(|w| w.upgrade()))
}

/// The page the window shows ("home", "sound", …).
pub fn current_page() -> String {
    STATE.with(|s| s.borrow().page.clone())
}

pub fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
}

pub fn model_of<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    model(v)
}

fn main() {
    let opts = parse_args();
    if opts.popup {
        return popup::run(opts);
    }
    if opts.onboarding {
        return onboarding::run(opts);
    }
    // One window: a second launch (tray "Open", a popup row) hands over its
    // target to the running one and exits.
    if !opts.demo && single::hand_over(&opts) {
        return;
    }
    if let Err(e) = run(opts) {
        eprintln!("openperiph-ui: {e:#}");
        std::process::exit(1);
    }
}

/// The software renderer: about 12 MB private memory with the window open,
/// against several hundred for an OpenGL context (PLAN.md › Resource budgets).
pub fn init_backend() {
    let r = slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select();
    if let Err(e) = r {
        eprintln!("openperiph-ui: {e}");
    }
}

fn run(opts: Options) -> anyhow::Result<()> {
    init_backend();
    let ui = MainWindow::new()?;
    UI.with(|u| *u.borrow_mut() = Some(ui.as_weak()));
    // The saved size and place (or one that fits the screen); --width
    // (screenshots) wins.
    let open_maximized = if let Some(w) = opts.width {
        ui.window().set_size(slint::LogicalSize::new(w, 680.0));
        false
    } else {
        geometry::restore(ui.window())
    };
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        // Home unless asked for a device or a page.
        s.page = opts.page.clone().unwrap_or_else(|| {
            if opts.device.is_some() {
                "device"
            } else {
                "home"
            }
            .into()
        });
        s.forced_state = opts.demo_state.clone();
        s.overrides = Options {
            theme: opts.theme.clone(),
            text_scale: opts.text_scale,
            device: opts.device.clone(),
            ..Default::default()
        };
    });
    ui.set_page(ss(STATE.with(|s| s.borrow().page.clone())));
    wire(&ui);
    apply_appearance();
    if opts.demo {
        sound::demo();
    }
    sound::refresh();
    // Sound follows changes made elsewhere while Home or Sound is shown.
    let sound_timer = slint::Timer::default();
    sound_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(2),
        sound::tick,
    );

    // Follow Windows (app mode, text size, contrast, accent) while open.
    let theme_timer = slint::Timer::default();
    theme_timer.start(
        slint::TimerMode::Repeated,
        Duration::from_secs(2),
        apply_appearance,
    );

    // `--state swap`: the shown mouse drops out after 3 s and comes back
    // on its cable (a new id, "(wired)") 3 s later, as when charging.
    let _swap = slint::Timer::default();
    if opts.demo {
        let demo = Arc::new(Mutex::new(demo::Demo::new()));
        connected(
            Backend::Demo(demo.clone()),
            env!("CARGO_PKG_VERSION").into(),
        );
        if opts.demo_state.as_deref() == Some("swap") {
            let step = std::cell::Cell::new(0);
            _swap.start(
                slint::TimerMode::Repeated,
                Duration::from_secs(3),
                move || {
                    let mut d = demo.lock().unwrap();
                    match step.get() {
                        0 => {
                            let i = d.devices.iter().position(|x| x.0.id == "razer:1532:00ab");
                            if let Some(i) = i {
                                let mut wired = d.devices.remove(i);
                                wired.0.id = "razer:1532:00aa".into();
                                wired.0.name = format!("{} (wired)", wired.0.name);
                                d.devices.push(wired);
                                let back = d.devices.pop();
                                d.parked = back;
                            }
                        }
                        1 => {
                            if let Some(w) = d.parked.take() {
                                d.devices.insert(0, w);
                            }
                        }
                        _ => return,
                    }
                    drop(d);
                    step.set(step.get() + 1);
                    reload_devices(false);
                },
            );
        }
    } else {
        single::listen(ui.as_weak());
        try_connect();
    }

    ui.show()?;
    apply_appearance();
    // The native window appears once the event loop runs: style it then.
    when_window_ready(ui.as_weak(), 0, open_maximized);
    // Remember the size and place on close. While maximised, the size to
    // come back to is the last one seen before.
    let last_normal = std::rc::Rc::new(std::cell::Cell::new(None::<geometry::Geometry>));
    {
        let last = last_normal.clone();
        let weak = ui.as_weak();
        let keep = slint::Timer::default();
        keep.start(
            slint::TimerMode::Repeated,
            Duration::from_secs(1),
            move || {
                if let Some(ui) = weak.upgrade() {
                    let w = ui.window();
                    if w.is_visible() && !w.is_maximized() && !w.is_minimized() {
                        last.set(Some(geometry::current(w)));
                    }
                }
            },
        );
        std::mem::forget(keep);
    }
    if opts.width.is_none() && !opts.demo {
        let weak = ui.as_weak();
        ui.window().on_close_requested(move || {
            if let Some(ui) = weak.upgrade() {
                geometry::save(ui.window(), last_normal.get());
            }
            slint::CloseRequestResponse::HideWindow
        });
    }
    let weak = ui.as_weak();
    ui.on_nav_toggle(move || {
        let Some(ui) = weak.upgrade() else { return };
        let open = !ui.get_nav_open();
        ui.set_nav_open(open);
        STATE.with(|s| s.borrow_mut().config.sidebar_open = open);
        save_config();
    });
    ui.run()?;
    // Closing the window ends the process, threads and all.
    std::process::exit(0);
}

// ---------------------------------------------------------------------------
// Connection
// ---------------------------------------------------------------------------

fn try_connect() {
    std::thread::spawn(|| {
        let r = Client::connect("openperiph-ui", true);
        let _ = slint::invoke_from_event_loop(move || match r {
            Ok(c) => {
                let events = c.take_events();
                let version = c.service_version().to_owned();
                connected(Backend::Service(Arc::new(c)), version);
                if let Some(events) = events {
                    std::thread::spawn(move || {
                        for e in events {
                            let _ = slint::invoke_from_event_loop(move || on_event(e));
                        }
                        let _ = slint::invoke_from_event_loop(disconnected);
                    });
                }
            }
            Err(_) => disconnected(),
        });
    });
}

fn disconnected() {
    STATE.with(|s| s.borrow_mut().backend = None);
    if let Some(ui) = window() {
        ui.set_service(ss("down"));
        ui.set_service_message(ss(
            "The background service shows your devices in the tray and keeps their settings. Start it to see them here.",
        ));
    }
    // Retry quietly: the service may be starting.
    slint::Timer::single_shot(Duration::from_secs(2), try_connect);
}

fn connected(backend: Backend, version: String) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.backend = Some(backend.clone());
        s.version = version;
    });
    if let Some(ui) = window() {
        ui.set_version(ss(STATE.with(|s| s.borrow().version.clone())));
    }
    backend.call(Request::GetConfig, |r| {
        if let Ok(Reply::Config { config }) = r {
            let check = config.check_updates;
            STATE.with(|s| s.borrow_mut().config = config);
            apply_appearance();
            render_app();
            update::set_enabled(check, render_update);
        }
    });
    reload_devices(true);
}

fn backend() -> Option<Backend> {
    STATE.with(|s| s.borrow().backend.clone())
}

/// Ask for the device list; keep showing the same device if it's still there.
fn reload_devices(first: bool) {
    let Some(b) = backend() else { return };
    b.call(Request::ListDevices, move |r| {
        let Ok(Reply::Devices { devices, unknown }) = r else {
            return;
        };
        // The unknown device on screen, if any: once a module for it is
        // installed it comes back as a device, and its page opens.
        let mut adopted = None;
        let target = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let keep = s.settings.as_ref().map(|x| x.0.clone());
            let shown = (s.page == "unknown")
                .then(|| {
                    s.unknown
                        .get(s.current)
                        .map(|u| (u.vendor_id, u.product_id))
                })
                .flatten();
            if let Some(usb) = shown {
                if !unknown.iter().any(|u| (u.vendor_id, u.product_id) == usb) {
                    adopted = Some(
                        devices
                            .iter()
                            .position(|d| d.usb_id == Some(usb))
                            .unwrap_or(0),
                    );
                }
            }
            // The shown device is back within a minute (and nothing else
            // was chosen meanwhile): show it again.
            let back = s
                .gone
                .as_ref()
                .filter(|g| g.at.elapsed() < Duration::from_secs(60) && g.fallback == keep)
                .and_then(|g| devices.iter().find(|d| same_device(g, d)))
                .map(|d| d.id.clone());
            if back.is_some() || s.gone.as_ref().is_some_and(|g| g.fallback != keep) {
                s.gone = None;
            }
            // The shown device went away: remember it.
            let on_device = matches!(s.page.as_str(), "device" | "keymap" | "macros");
            if !first && on_device && back.is_none() && s.gone.is_none() {
                if let Some(old) = keep
                    .as_ref()
                    .filter(|id| !devices.iter().any(|d| &d.id == *id))
                    .and_then(|id| s.devices.iter().find(|d| &d.id == id))
                {
                    s.gone = Some(Gone {
                        id: old.id.clone(),
                        name: old.name.clone(),
                        module: old.module.clone(),
                        at: std::time::Instant::now(),
                        fallback: None,
                    });
                }
            }
            s.devices = devices;
            s.unknown = unknown;
            let wanted = if first {
                s.overrides.device.take()
            } else {
                back.clone().or(keep)
            };
            let target = wanted.and_then(|id| s.devices.iter().position(|d| d.id == id));
            (target, back.is_some())
        });
        let (target, came_back) = target;
        render_sidebar();
        if let Some(ui) = window() {
            ui.set_service(ss("ok"));
            if let Some(i) = adopted {
                ui.invoke_go(ss("device"), i as i32);
                return;
            }
            let page = ui.get_page().to_string();
            // Home stood in for a device that dropped out: it's back.
            if page == "home" && came_back {
                if let Some(i) = target {
                    ui.invoke_go(ss("device"), i as i32);
                    return;
                }
            }
            // Home already shows the new list (render_sidebar).
            if page == "home" && !first {
                return;
            }
            let device_page = matches!(page.as_str(), "device" | "keymap" | "macros");
            let idx = match (device_page, target) {
                (true, Some(i)) => i,
                (true, None) if !first => {
                    // The device went away: Home, until it comes back.
                    ui.invoke_go(ss("home"), 0);
                    STATE.with(|s| {
                        if let Some(g) = s.borrow_mut().gone.as_mut() {
                            g.fallback = None;
                        }
                    });
                    return;
                }
                (true, None) => 0,
                _ => ui.get_current() as usize,
            };
            let same = STATE.with(|s| {
                let s = s.borrow();
                device_page
                    && s.settings.as_ref().map(|x| x.0.as_str())
                        == s.devices.get(idx).map(|d| d.id.as_str())
            });
            if first || !same {
                // An editor whose device changed or went: its device page.
                let page = if !first && (page == "keymap" || page == "macros") {
                    "device".to_owned()
                } else {
                    page
                };
                ui.invoke_go(ss(page), idx as i32);
            } else {
                // Same device, but the list around it changed: its place
                // in the sidebar may have moved, and the header and the
                // selection follow the index.
                if device_page && ui.get_current() as usize != idx {
                    ui.set_current(idx as i32);
                }
                render_header();
            }
            // What the window shows now in place of a device that went.
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                let shown = s.settings.as_ref().map(|x| x.0.clone());
                if let Some(g) = s.gone.as_mut() {
                    if g.fallback.is_none() {
                        g.fallback = shown;
                    }
                }
            });
        }
    });
}

// ---------------------------------------------------------------------------
// Rendering
// ---------------------------------------------------------------------------

fn render_sidebar() {
    let Some(ui) = window() else { return };
    STATE.with(|s| {
        let s = s.borrow();
        ui.set_devices(model(s.devices.iter().map(model::device_data).collect()));
        ui.set_unknown(model(s.unknown.iter().map(model::unknown_data).collect()));
        let threshold = s.config.low_battery_percent;
        ui.set_crit_at(if threshold == 0 { 15 } else { threshold as i32 });
        ui.set_low_battery(model::any_low(&s.devices, threshold));
        ui.set_has_lighting(!lighting::lit(&s.devices).is_empty());
    });
    if window().is_some_and(|ui| ui.get_page() == "lighting") {
        render_lighting();
    }
    if home::on_home() {
        home::open(false);
    }
}

/// Battery changes: the sidebar and header, without touching the rows.
fn render_header() {
    let Some(ui) = window() else { return };
    STATE.with(|s| {
        let s = s.borrow();
        let m = ui.get_devices();
        for (i, d) in s.devices.iter().enumerate() {
            if i < m.row_count() {
                m.set_row_data(i, model::device_data(d));
            }
        }
        ui.set_low_battery(model::any_low(&s.devices, s.config.low_battery_percent));
    });
    if home::on_home() {
        home::render();
    }
}

fn current_device() -> Option<DeviceSummary> {
    STATE.with(|s| {
        let s = s.borrow();
        let id = &s.settings.as_ref()?.0;
        s.devices.iter().find(|d| &d.id == id).cloned()
    })
}

/// The device page, rebuilt (navigation, settings loaded).
fn render_device_page() {
    let Some(ui) = window() else { return };
    let Some(d) = current_device() else { return };
    STATE.with(|s| {
        let s = s.borrow();
        let loaded = s.settings.as_ref().and_then(|x| x.1.as_ref());
        let apps = vendors::running_cached(false);
        let app = vendors::for_device(&apps, &d);
        let mut state = model::page_state(&d, loaded, app);
        if let Some(forced) = &s.forced_state {
            state = forced_state(&d, forced, state);
        }
        if state.state == "loading" {
            state.expected = 2;
        }
        let enabled = !matches!(state.state.as_str(), "busy" | "off");
        let mut sections = match loaded {
            Some(Ok(v)) => model::sections(&d, v, enabled, &s.rows),
            _ => vec![],
        };
        let profile = model::profile_data(&d, &s.profile, enabled);
        let tabs = tabs::arrange(&mut sections, profile.show);
        // Keep the open tab while it still exists (a refresh, a profile
        // switch); otherwise the first one.
        let open = ui.get_device_tab();
        if !tabs.contains(&open) {
            ui.set_device_tab(tabs.first().cloned().unwrap_or_default());
        }
        if ui.get_device_tabs().iter().ne(tabs.iter().cloned()) {
            ui.set_device_tabs(model(tabs));
        }
        ui.set_profile(profile);
        ui.set_refreshing(s.refreshing && state.state != "loading");
        ui.set_page_state(state);
        ui.set_sections(model(sections));
        ui.set_about(model(model::about(&d)));
        // Glass: the backdrop glows in the device's light colour.
        let lit = match loaded {
            Some(Ok(v)) => lighting::lit_zones(v),
            _ => vec![],
        };
        let rgb = |[r, g, b]: [u8; 3]| slint::Color::from_rgb_u8(r, g, b);
        let t = ui.global::<Theme>();
        t.set_has_device_glow(!lit.is_empty());
        if let Some((_, c)) = lit.first() {
            t.set_device_glow(rgb(*c));
        }
        // A second glow in another zone's colour, when it differs.
        let second = lit
            .iter()
            .skip(1)
            .map(|z| z.1)
            .find(|c| Some(c) != lit.first().map(|z| &z.1));
        t.set_has_device_glow_2(second.is_some());
        if let Some(c) = second {
            t.set_device_glow_2(rgb(c));
        }
        ui.set_lit_zones(model(
            lit.into_iter()
                .map(|(name, c)| LitZone {
                    name: zone_label(&name).into(),
                    color: rgb(c),
                })
                .collect(),
        ));
    });
    update_backdrop();
}

/// A zone's chip label: its section without a trailing "lighting"
/// ("Scroll wheel lighting" → "Scroll wheel").
fn zone_label(section: &str) -> &str {
    let t = section.trim();
    let n = t.len();
    if n > 9 && t[n - 9..].eq_ignore_ascii_case(" lighting") {
        t[..n - 9].trim_end()
    } else {
        t
    }
}

/// The window's backdrop, lit by the gear: each lit, connected device's
/// colour (keyboards, then mice, headsets and the rest; main.slint ›
/// GlowField places them by how many there are). Read from the latest
/// values (the shown page's, else the cache), so a colour change shows at
/// once.
pub fn update_backdrop() {
    let Some(ui) = window() else { return };
    let glows = STATE.with(|s| {
        let s = s.borrow();
        let states_of = |id: &str| -> Option<&Vec<SettingState>> {
            match &s.settings {
                Some((cur, Some(Ok(v)))) if cur == id => Some(v),
                _ => s.cache.get(id),
            }
        };
        let mut lit: Vec<(u8, [u8; 3])> = s
            .devices
            .iter()
            .filter(|d| !d.offline)
            .filter_map(|d| {
                let c = states_of(&d.id).and_then(|v| lighting::glow(v))?;
                Some((glow_rank(d.kind), c))
            })
            .collect();
        lit.sort_by_key(|x| x.0);
        lit.into_iter()
            .map(|(_, [r, g, b])| slint::Color::from_rgb_u8(r, g, b))
            .collect::<Vec<_>>()
    });
    // OPENPERIPH_GLOWS=#RRGGBB,#RRGGBB… replaces them (screenshots).
    let glows = match std::env::var("OPENPERIPH_GLOWS") {
        Ok(list) => list
            .split(',')
            .filter_map(|h| u32::from_str_radix(h.trim().trim_start_matches('#'), 16).ok())
            .map(|v| slint::Color::from_rgb_u8((v >> 16) as u8, (v >> 8) as u8, v as u8))
            .collect(),
        Err(_) => glows,
    };
    let t = ui.global::<Theme>();
    if t.get_glows().iter().ne(glows.iter().copied()) {
        t.set_glows(model(glows));
    }
}

/// Which glow a device gets first: the keyboard keeps the top right.
fn glow_rank(kind: openperiph_ipc::DeviceKind) -> u8 {
    use openperiph_ipc::DeviceKind as K;
    match kind {
        K::Keyboard => 0,
        K::Mouse => 1,
        K::Headset => 2,
        _ => 3,
    }
}

/// Only the Profile group (the rows below keep their state and focus).
fn render_profile() {
    let Some(ui) = window() else { return };
    let Some(d) = current_device() else { return };
    STATE.with(|s| {
        let s = s.borrow();
        let enabled = !ui.get_page_state().state.is_empty()
            && !matches!(ui.get_page_state().state.as_str(), "busy" | "off")
            && !d.offline;
        ui.set_profile(model::profile_data(&d, &s.profile, enabled));
    });
}

/// A profile request from the device page. On success the device's
/// profiles are replaced by the reply and the actions row closes; on
/// failure the error shows under the name field.
fn profile_request(request: Request) {
    let Some(b) = backend() else { return };
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.profile.busy = true;
        s.profile.error.clear();
    });
    render_profile();
    let device = match &request {
        Request::UseProfile { device, .. }
        | Request::NewProfile { device, .. }
        | Request::RenameProfile { device, .. }
        | Request::DeleteProfile { device, .. } => device.clone(),
        _ => return,
    };
    b.call(request, move |r| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.profile.busy = false;
            match r {
                Ok(Reply::Profiles { profiles }) => {
                    if let Some(d) = s.devices.iter_mut().find(|d| d.id == device) {
                        d.profiles = Some(profiles);
                    }
                    s.profile.mode.clear();
                }
                Ok(other) => s.profile.error = format!("unexpected reply {other:?}"),
                Err(e) => s.profile.error = e,
            }
        });
        render_profile();
    });
}

/// `--demo --state busy` etc.: show a state the dev machine can't produce
/// on demand, for comparing with the mockups.
fn forced_state(d: &DeviceSummary, forced: &str, real: PageState) -> PageState {
    let word = model::kind_word(d.kind);
    let mk = |state: &str, title: String, message: &str| PageState {
        state: ss(state),
        title: ss(title),
        message: ss(message),
        app_title: ss(""),
        app_text: ss(""),
        expected: 2,
    };
    match forced {
        "loading" => model::page_state(d, None, None),
        "busy" => {
            let mut held = d.clone();
            held.busy = true;
            let ghub = vendors::detect(&["lghub_agent.exe"]);
            model::page_state(&held, None, ghub.first().copied())
        }
        // A vendor app runs alongside: the note above working settings.
        "app" => {
            let synapse = vendors::detect(&["RazerAppEngine.exe"]);
            let note = model::page_state(d, None, synapse.first().copied());
            PageState {
                app_title: note.app_title,
                app_text: note.app_text,
                ..real
            }
        }
        "error" => mk(
            "error",
            format!("Couldn't read settings from {}", d.name),
            &format!("The {word} didn't answer. Unplug it and plug it back in, then try again. If it keeps happening, the log shows what went wrong."),
        ),
        "off" => mk(
            "off",
            format!("The {word} is off"),
            "The wireless receiver is connected, but the headset isn't. Turn it on to change its settings.",
        ),
        _ => real,
    }
}

/// Update one row in place (keeps keyboard focus on it).
fn refresh_row(device: &str, id: &str) {
    let Some(ui) = window() else { return };
    let sections = if device == APP {
        ui.get_app_sections()
    } else {
        ui.get_sections()
    };
    let row = STATE.with(|s| {
        let s = s.borrow();
        if device == APP {
            model::app_sections(&s.config, &s.app_rows)
                .into_iter()
                .flat_map(|sec| sec.rows.iter().collect::<Vec<_>>())
                .find(|r| r.id == id)
        } else {
            let d = s.devices.iter().find(|d| d.id == device)?;
            let (_, Some(Ok(states))) = s.settings.as_ref()? else {
                return None;
            };
            let st = states.iter().find(|x| x.setting.id == id)?;
            let enabled = !d.offline;
            Some(model::setting_data(device, st, enabled, &s.rows))
        }
    });
    let Some(row) = row else { return };
    for sec in sections.iter() {
        for m in section_models(&sec) {
            for i in 0..m.row_count() {
                if m.row_data(i).is_some_and(|r| r.id == row.id) {
                    m.set_row_data(i, row.clone());
                }
            }
        }
    }
    if device != APP {
        show_dependent_rows(device, id, &sections);
        sync_all_zones(device, &sections);
    }
}

/// A section's row lists, the zones of a Lighting section included.
fn section_models(sec: &SectionData) -> Vec<ModelRc<SettingData>> {
    let mut v = vec![sec.rows.clone(), sec.more.clone()];
    for z in sec.zones.iter() {
        v.push(z.rows);
        v.push(z.more);
    }
    v
}

/// Show or hide the rows that depend on setting `id` (`shown_when`), such
/// as a lighting colour after the effect changed. Rows are inserted and
/// removed in place, so focus stays on the row that changed.
fn show_dependent_rows(device: &str, id: &str, current: &ModelRc<SectionData>) {
    let fresh = STATE.with(|s| {
        let s = s.borrow();
        let d = s.devices.iter().find(|d| d.id == device)?;
        let (_, Some(Ok(states))) = s.settings.as_ref()? else {
            return None;
        };
        let depends = states.iter().any(|x| {
            x.setting
                .shown_when
                .as_ref()
                .is_some_and(|w| w.setting == id)
        });
        depends.then(|| model::sections(d, states, !d.offline, &s.rows))
    });
    let Some(fresh) = fresh else { return };
    for sec in current.iter() {
        let Some(new) = fresh.iter().find(|n| n.title == sec.title) else {
            continue;
        };
        sync_rows(&sec.rows, &new.rows);
        sync_rows(&sec.more, &new.more);
        for z in sec.zones.iter() {
            if let Some(nz) = new.zones.iter().find(|n| n.title == z.title) {
                sync_rows(&z.rows, &nz.rows);
                sync_rows(&z.more, &nz.more);
            }
        }
    }
}

/// Make the row list `m` match `new` by inserting and removing rows (the
/// order of shared rows never changes).
fn sync_rows(m: &ModelRc<SettingData>, new: &ModelRc<SettingData>) {
    let Some(vec) = m.as_any().downcast_ref::<VecModel<SettingData>>() else {
        return;
    };
    let new: Vec<SettingData> = new.iter().collect();
    let mut i = 0;
    while i < new.len() || i < vec.row_count() {
        let old = vec.row_data(i);
        match (old, new.get(i)) {
            (Some(o), Some(n)) if o.id == n.id => i += 1,
            // The old row is gone from the new list: hidden.
            (Some(o), _) if !new.iter().any(|n| n.id == o.id) => {
                vec.remove(i);
            }
            // A new row: shown.
            (_, Some(n)) => {
                vec.insert(i, n.clone());
                i += 1;
            }
            (Some(_), None) => {
                vec.remove(i);
            }
            (None, None) => break,
        }
    }
}

fn render_app() {
    let Some(ui) = window() else { return };
    STATE.with(|s| {
        let s = s.borrow();
        ui.set_app_sections(model(model::app_sections(&s.config, &s.app_rows)));
    });
}

/// The update notice: Settings' row and the sidebar's "Update" note.
fn render_update() {
    let Some(ui) = window() else { return };
    let r = update::available();
    ui.set_update_version(ss(r.as_ref().map_or("", |r| r.version.as_str())));
    ui.set_update_url(ss(r.as_ref().map_or("", |r| r.url.as_str())));
}

fn render_unknown(index: usize) {
    let Some(ui) = window() else { return };
    STATE.with(|s| {
        let s = s.borrow();
        let Some(u) = s.unknown.get(index) else {
            return;
        };
        ui.set_unknown_sections(model(model::unknown_sections(u)));
        ui.set_unknown_others(model(
            s.unknown
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .map(|(_, u)| model::unknown_data(u))
                .collect(),
        ));
        ui.set_unknown_offer(modules::offer(u, &s.registry, &s.modules));
    });
}

/// Merge the title bar and apply the window colours once the native
/// window exists (tried every 20 ms, for up to 4 s).
fn when_window_ready(weak: slint::Weak<MainWindow>, tries: u32, maximize: bool) {
    let Some(ui) = weak.upgrade() else { return };
    if system::window_ready(ui.window()) || tries >= 200 {
        merge_title_bar(&ui);
        apply_appearance();
        if maximize {
            ui.window().set_maximized(true);
            ui.set_zoomed(true);
        }
        return;
    }
    slint::Timer::single_shot(Duration::from_millis(20), move || {
        when_window_ready(weak, tries + 1, maximize)
    });
}

/// Windows: the title bar becomes part of the window (system.rs ›
/// merge_title_bar) and the app draws its caption buttons.
/// `OPENPERIPH_TITLE_PREVIEW=1` draws them anywhere, for screenshots.
fn merge_title_bar(ui: &MainWindow) {
    let weak = ui.as_weak();
    let merged = system::merge_title_bar(ui.window(), move |maximized| {
        if let Some(ui) = weak.upgrade() {
            ui.set_zoomed(maximized);
        }
    });
    let preview = std::env::var_os("OPENPERIPH_TITLE_PREVIEW").is_some();
    ui.set_merged_title_bar(merged || preview);
    let weak = ui.as_weak();
    ui.on_title_minimize(move || {
        if let Some(ui) = weak.upgrade() {
            ui.window().set_minimized(true);
        }
    });
    let weak = ui.as_weak();
    ui.on_title_maximize(move || {
        if let Some(ui) = weak.upgrade() {
            let w = ui.window();
            let to = !w.is_maximized();
            w.set_maximized(to);
            ui.set_zoomed(to);
        }
    });
    let weak = ui.as_weak();
    ui.on_title_close(move || {
        if let Some(ui) = weak.upgrade() {
            ui.window()
                .dispatch_event(slint::platform::WindowEvent::CloseRequested);
        }
    });
}

fn apply_appearance() {
    let Some(ui) = window() else { return };
    let a = system::appearance();
    STATE.with(|s| s.borrow_mut().appearance = a.clone());
    let (config, theme, scale) = STATE.with(|s| {
        let s = s.borrow();
        (
            s.config.clone(),
            s.overrides.theme.clone(),
            s.overrides.text_scale,
        )
    });
    let dark = set_theme(&ui.global::<Theme>(), &a, &config, theme.as_deref(), scale);
    let (caption, text) = match &a.high_contrast {
        Some(hc) => (hc.canvas, hc.canvas_text),
        None if dark => ([0x1B, 0x1D, 0x23], [0xF2, 0xF3, 0xF7]),
        None => ([0xEE, 0xF0, 0xF5], [0x1A, 0x1C, 0x22]),
    };
    system::style_window(ui.window(), dark, caption, text);
    ui.set_nav_open(config.sidebar_open);
}

/// Fill the Theme global from Windows' settings and the app's. Returns
/// whether the dark palette is in use.
pub fn set_theme(
    t: &Theme,
    a: &Appearance,
    config: &Config,
    theme_override: Option<&str>,
    scale_override: Option<f32>,
) -> bool {
    let dark = match theme_override {
        Some("dark") => true,
        Some("light") => false,
        _ => match config.theme {
            ThemeChoice::System => a.dark,
            ThemeChoice::Light => false,
            ThemeChoice::Dark => true,
        },
    };
    t.set_dark(dark);
    // Cascadia Mono ships only as a variable font, which the software
    // renderer doesn't pick up by family name; Consolas is always there.
    t.set_mono(ss(
        std::env::var("OPENPERIPH_MONO").unwrap_or_else(|_| "Consolas".into())
    ));
    t.set_text_scale(scale_override.unwrap_or(a.text_scale));
    t.set_reduced_motion(a.reduced_motion);
    // OPENPERIPH_LOOK=glass|clear overrides the setting (screenshots).
    t.set_look_glass(match std::env::var("OPENPERIPH_LOOK").as_deref() {
        Ok("glass") => true,
        Ok("clear") => false,
        _ => config.look == LookChoice::Glass,
    });
    t.set_use_system_accent(config.accent == AccentChoice::Windows);
    t.set_system_accent(system::color(a.accent));
    t.set_high_contrast(a.high_contrast.is_some());
    if let Some(hc) = &a.high_contrast {
        t.set_hc_canvas(system::color(hc.canvas));
        t.set_hc_canvas_text(system::color(hc.canvas_text));
        t.set_hc_highlight(system::color(hc.highlight));
        t.set_hc_highlight_text(system::color(hc.highlight_text));
        t.set_hc_button_text(system::color(hc.button_text));
        t.set_hc_gray_text(system::color(hc.gray_text));
    }
    dark
}

// ---------------------------------------------------------------------------
// Callbacks from the UI
// ---------------------------------------------------------------------------

fn wire(ui: &MainWindow) {
    ui.on_navigate(navigate);
    let pa = ui.global::<PageActions>();
    pa.on_go(|page, index| {
        let Some(ui) = window() else { return };
        if page == "unknown-other" {
            // `index` counts the other unknown devices, skipping the shown one.
            let shown = ui.get_current() as usize;
            let real = if (index as usize) < shown {
                index
            } else {
                index + 1
            };
            ui.invoke_go(ss("unknown"), real);
        } else {
            ui.invoke_go(page, index);
        }
    });
    pa.on_retry(|| {
        let Some(ui) = window() else { return };
        STATE.with(|s| s.borrow_mut().forced_state = None);
        // Look at the running apps again too (one may have been quit).
        vendors::running_cached(true);
        let reopen = || {
            if let Some(ui) = window() {
                let (p, c) = (ui.get_page(), ui.get_current());
                ui.invoke_go(p, c);
            }
        };
        // A busy device isn't open: the service has to look for it again.
        // Only on this click, never by itself.
        let busy = ui.get_page_state().state == "busy" || current_device().is_some_and(|d| d.busy);
        match backend() {
            Some(b) if busy => b.call(Request::Rescan, move |_| {
                reload_devices(false);
                reopen();
            }),
            _ => reopen(),
        }
    });
    pa.on_open_logs(|| {
        if let Some(dir) = system::logs_dir() {
            system::open(&dir.to_string_lossy());
        }
    });
    pa.on_run_setup(|| {
        if let Ok(exe) = std::env::current_exe() {
            if let Err(e) = std::process::Command::new(exe).arg("--onboarding").spawn() {
                eprintln!("openperiph-ui: setup: {e}");
            }
        }
    });
    pa.on_rescan(|| {
        if let Some(b) = backend() {
            b.call(Request::Rescan, |_| reload_devices(false));
        }
    });
    pa.on_profile_mode(|_, mode| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.profile.mode = mode.to_string();
            s.profile.error.clear();
        });
        render_profile();
    });
    pa.on_profile_submit(|device, name| {
        let mode = STATE.with(|s| s.borrow().profile.mode.clone());
        let active = current_device()
            .and_then(|d| d.profiles)
            .map(|p| p.active)
            .unwrap_or_default();
        let device = device.to_string();
        let name = name.to_string();
        profile_request(match mode.as_str() {
            "rename" => Request::RenameProfile {
                device,
                from: active,
                to: name,
            },
            _ => Request::NewProfile { device, name },
        });
    });
    pa.on_profile_delete(|device| {
        let Some(active) = current_device().and_then(|d| d.profiles).map(|p| p.active) else {
            return;
        };
        profile_request(Request::DeleteProfile {
            device: device.to_string(),
            name: active,
        });
    });
    pa.on_module_install(|id| modules::install(&id));
    pa.on_module_remove(|id, confirmed| modules::remove(&id, confirmed));
    pa.on_module_remove_cancel(|_| modules::remove_cancel());
    pa.on_modules_check(modules::check);
    pa.on_unknown_find(modules::check);
    pa.on_module_file(modules::from_file);
    pa.on_module_file_answer(modules::file_answer);
    pa.on_start_service(|| {
        if let Some(exe) = system::sibling("openperiphd") {
            let _ = std::process::Command::new(exe).spawn();
            if let Some(ui) = window() {
                ui.set_service(ss("connecting"));
            }
        }
    });

    let sa = ui.global::<SoundActions>();
    sa.on_pick_output(|i| sound::pick_output(i.max(0) as usize));
    sa.on_make_default(|id| sound::make_default(&id));
    sa.on_set_enabled(|id, on| sound::set_enabled(&id, on));
    sa.on_set_volume(sound::set_volume);
    sa.on_set_muted(sound::set_muted);
    sa.on_open(|what| sound::open(&what));
    sa.on_toggle(|id| sound::toggle(&id));
    sa.on_set_device_volume(sound::set_device_volume);
    sa.on_set_device_muted(sound::set_device_muted);
    sa.on_set_balance(sound::set_balance);
    sa.on_pick_format(|i| sound::pick_format(i.max(0) as usize));
    sa.on_set_enhancements(sound::set_enhancements);
    sa.on_eq_preset(|i| sound::eq_preset(i.max(0) as usize));
    sa.on_eq_band(|b, v| sound::eq_band(b.max(0) as usize, v));

    let a = ui.global::<Actions>();
    a.on_set_int(|d, id, v| set_value(&d, &id, Value::Int(v as i64)));
    a.on_preview_int(|d, id, v| set_value(&d, &id, Value::Int(v as i64)));
    a.on_set_bool(|d, id, v| set_value(&d, &id, Value::Bool(v)));
    a.on_lighting_mode(|advanced| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if let Some(id) = s.settings.as_ref().map(|x| x.0.clone()) {
                s.rows.advanced.insert(id, advanced);
            }
        });
    });
    a.on_set_choice(|d, id, i| {
        if id == PROFILE {
            let name = STATE.with(|s| {
                let s = s.borrow();
                let p = s
                    .devices
                    .iter()
                    .find(|x| x.id == d.as_str())?
                    .profiles
                    .as_ref()?;
                p.names.get(i as usize).filter(|n| **n != p.active).cloned()
            });
            if let Some(name) = name {
                profile_request(Request::UseProfile {
                    device: d.to_string(),
                    name,
                });
            }
            return;
        }
        if let Some(opt) = choice_option(&d, &id, i as usize) {
            set_value(&d, &id, Value::Text(opt));
        }
    });
    a.on_set_color(|d, id, c| set_value(&d, &id, Value::Color([c.red(), c.green(), c.blue()])));
    a.on_set_color_hex(|d, id, hex| match parse_color(&hex) {
        Ok(c) => {
            set_value(&d, &id, Value::Color(c));
            true
        }
        Err(_) => false,
    });
    a.on_copy(|t| system::copy_text(&t));
    a.on_open_editor(|device, page| {
        let Some(ui) = window() else { return };
        let i = STATE.with(|s| {
            s.borrow()
                .devices
                .iter()
                .position(|d| d.id == device.as_str())
        });
        if let Some(i) = i {
            ui.invoke_go(page, i as i32);
        }
    });
    a.on_definition_file(|d| keymap::definition_file(d.to_string()));
    a.on_definition_download(|d| keymap::definition_download(d.to_string()));
    a.on_definition_remove(|d| keymap::definition_remove(d.to_string()));
    keymap::wire(ui);
    a.on_open_url(|u| system::open(&u));
}

fn choice_option(device: &str, id: &str, index: usize) -> Option<String> {
    if device == lighting::ALL_DEVICES {
        return STATE.with(|s| lighting::page_choice(&s.borrow().devices, index));
    }
    if lighting::all_role(id).is_some() {
        return STATE.with(|s| match &s.borrow().settings {
            Some((_, Some(Ok(states)))) => lighting::all_choice(states, id, index),
            _ => None,
        });
    }
    if home::on_home() {
        return home::choice(device, id, index);
    }
    if device == APP {
        return model::app_choice_options(id)
            .get(index)
            .map(|s| s.to_string());
    }
    STATE.with(|s| {
        let s = s.borrow();
        let (_, Some(Ok(states))) = s.settings.as_ref()? else {
            return None;
        };
        match &states.iter().find(|x| x.setting.id == id)?.setting.kind {
            SettingKind::Choice(o) => o.get(index).cloned(),
            _ => None,
        }
    })
}

fn navigate(page: SharedString, index: i32) {
    let index = index.max(0) as usize;
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.page = page.to_string();
        s.current = index;
    });
    match page.as_str() {
        "device" => load_device(index),
        "keymap" | "macros" => keymap::open(index, &page),
        "unknown" => {
            render_unknown(index);
            // Which modules are installed, for the offer.
            modules::reload();
        }
        "modules" => modules::reload(),
        "settings" => render_app(),
        "lighting" => render_lighting(),
        "home" => {
            // No device page is shown: keep its settings for the next visit.
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                if let Some((prev, Some(Ok(states)))) = s.settings.take() {
                    s.cache.insert(prev, states);
                }
                s.settings = None;
            });
            home::open(true);
            sound::refresh();
        }
        "sound" => sound::refresh(),
        _ => {}
    }
}

fn load_device(index: usize) {
    let Some(id) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let id = s.devices.get(index)?.id.clone();
        // Keep what the page showed (with any changes made on it) for the
        // next visit.
        if let Some((prev, Some(Ok(states)))) = s.settings.take() {
            s.cache.insert(prev, states);
        }
        let cached = s.cache.get(&id).cloned();
        s.refreshing = cached.is_some();
        s.settings = Some((id.clone(), cached.map(Ok)));
        s.rows = RowState {
            advanced: std::mem::take(&mut s.rows.advanced),
            ..RowState::default()
        };
        s.profile = ProfileUi::default();
        s.definition = DefinitionUi::default();
        Some(id)
    }) else {
        return;
    };
    render_device_page();
    render_definition();
    let Some(b) = backend() else { return };
    let forced_loading = STATE.with(|s| s.borrow().forced_state.as_deref() == Some("loading"));
    if forced_loading {
        return;
    }
    b.call(Request::GetSettings { device: id.clone() }, move |r| {
        let r = match r {
            Ok(Reply::Settings { settings }) => Ok(settings),
            Ok(other) => Err(format!("unexpected reply {other:?}")),
            Err(e) => Err(e),
        };
        let still = STATE.with(|s| {
            let mut s = s.borrow_mut();
            match &mut s.settings {
                Some((cur, slot)) if *cur == id => {
                    // A read that failed after a cached one worked: keep
                    // showing the error (the values may be stale).
                    *slot = Some(r);
                    s.refreshing = false;
                    true
                }
                _ => false,
            }
        });
        if still {
            render_device_page();
        }
    });
}

/// Change a setting: show it at once, send it, and put it back with an
/// inline note if the device refuses (DESIGN.md › Row states).
fn set_value(device: &str, id: &str, value: Value) {
    if device == APP {
        return set_app(id, value);
    }
    if device == lighting::ALL_DEVICES {
        return set_all_lighting(id, value);
    }
    if home::on_home() {
        return home::set(device, id, value);
    }
    if lighting_change(device, id) {
        // "All zones": the same value to every zone.
        let targets = STATE.with(|s| match &s.borrow().settings {
            Some((_, Some(Ok(states)))) => lighting::targets(states, id),
            _ => vec![],
        });
        for t in targets {
            set_value(device, &t, value.clone());
        }
        return;
    }
    let key = (device.to_owned(), id.to_owned());
    let previous = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let prev = {
            let (cur, Some(Ok(states))) = s.settings.as_mut()? else {
                return None;
            };
            if cur != device {
                return None;
            }
            let st = states.iter_mut().find(|x| x.setting.id == id)?;
            st.value.replace(value.clone())
        };
        s.rows.failed.remove(id);
        s.rows.saved.retain(|x| x != id);
        Some(prev)
    });
    let Some(previous) = previous else { return };

    // One write at a time per setting; while one is out, keep only the newest.
    let busy = STATE.with(|s| {
        let mut s = s.borrow_mut();
        match s.inflight.get_mut(&key) {
            Some(q) => {
                *q = Some(value.clone());
                true
            }
            None => {
                s.inflight.insert(key.clone(), None);
                s.rows.pending.push(id.to_owned());
                false
            }
        }
    });
    refresh_row(device, id);
    update_backdrop();
    if !busy {
        send(key, value, previous);
    }
}

/// How long "Saved to …" stays beside a row after a write.
const SAVED_FOR: Duration = Duration::from_millis(1500);

fn send(key: (String, String), value: Value, previous: Option<Value>) {
    let Some(b) = backend() else { return };
    let req = Request::Set {
        device: key.0.clone(),
        setting: key.1.clone(),
        value,
    };
    b.call(req, move |r| {
        let next = STATE.with(|s| {
            let mut s = s.borrow_mut();
            let queued = s.inflight.get_mut(&key).and_then(Option::take);
            if queued.is_none() {
                s.inflight.remove(&key);
                s.rows.pending.retain(|p| *p != key.1);
            }
            if r.is_err() && queued.is_none() {
                let word = s
                    .devices
                    .iter()
                    .find(|d| d.id == key.0)
                    .map(|d| model::kind_word(d.kind))
                    .unwrap_or("device");
                s.rows.failed.insert(
                    key.1.clone(),
                    format!("The {word} didn't accept the change. Try again."),
                );
                if let Some((cur, Some(Ok(states)))) = s.settings.as_mut() {
                    if *cur == key.0 {
                        if let Some(st) = states.iter_mut().find(|x| x.setting.id == key.1) {
                            st.value = previous.clone();
                        }
                    }
                }
            }
            if r.is_ok() && queued.is_none() {
                let to = s
                    .devices
                    .iter()
                    .find(|d| d.id == key.0)
                    .and_then(|d| d.profiles.as_ref())
                    .map(|p| p.active.clone())
                    .unwrap_or_default();
                s.rows.saved_to = to;
                if !s.rows.saved.contains(&key.1) {
                    s.rows.saved.push(key.1.clone());
                }
            }
            queued
        });
        match next {
            Some(v) => send(key, v, previous),
            None => {
                refresh_row(&key.0, &key.1);
                let (device, id) = key;
                slint::Timer::single_shot(SAVED_FOR, move || {
                    let gone = STATE.with(|s| {
                        let mut s = s.borrow_mut();
                        let before = s.rows.saved.len();
                        s.rows.saved.retain(|x| *x != id);
                        before != s.rows.saved.len()
                    });
                    if gone {
                        refresh_row(&device, &id);
                    }
                });
            }
        }
    });
}

// ---------------------------------------------------------------------------
// Lighting (DESIGN.md › Lighting; the logic is in lighting.rs)
// ---------------------------------------------------------------------------

/// A change to a device's own lighting: the device stops following the
/// Lighting page. Returns whether `id` is an "All zones" row (which writes
/// to every zone instead).
fn lighting_change(device: &str, id: &str) -> bool {
    let changed = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let lit = match &s.settings {
            Some((cur, Some(Ok(states)))) if cur == device => lighting::is_lighting(states, id),
            _ => false,
        };
        lit && lighting::own_change(&mut s.config.lighting, device)
    });
    if changed {
        save_config();
    }
    lighting::all_role(id).is_some()
}

/// Send the app config to the service (it owns config.toml).
fn save_config() {
    let Some(b) = backend() else { return };
    let config = STATE.with(|s| s.borrow().config.clone());
    b.call(Request::SetConfig { config }, |r| {
        if let Err(e) = r {
            eprintln!("saving the lighting choice failed: {e}");
        }
    });
}

/// A change on the Lighting page: remember it, then write it to each
/// device that follows (or the one just switched on). Each write is an
/// ordinary `Set`, so it lands in the device's active profile.
fn set_all_lighting(id: &str, value: Value) {
    let (to, devices, chosen) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let devices = s.devices.clone();
        let to = lighting::change(&mut s.config.lighting, &devices, id, &value);
        for d in &to {
            s.app_rows.failed.remove(d);
        }
        (to, devices, s.config.lighting.clone())
    });
    save_config();
    render_lighting();
    let Some(b) = backend() else { return };
    for id in to {
        let Some(d) = devices.iter().find(|d| d.id == id && !d.offline) else {
            continue;
        };
        let word = model::kind_word(d.kind);
        let writes = lighting::writes(&chosen, d);
        // Show the new light in the backdrop at once.
        STATE.with(|s| {
            if let Some(v) = s.borrow_mut().cache.get_mut(&d.id) {
                for (sid, val) in &writes {
                    if let Some(st) = v.iter_mut().find(|x| &x.setting.id == sid) {
                        st.value = Some(val.clone());
                    }
                }
            }
        });
        update_backdrop();
        for req in lighting::requests(&d.id, writes) {
            let (device, word) = (d.id.clone(), word);
            b.call(req, move |r| {
                if r.is_err() {
                    STATE.with(|s| {
                        s.borrow_mut().app_rows.failed.insert(
                            device,
                            format!("The {word} didn't accept the lighting. Try again."),
                        )
                    });
                    render_lighting();
                }
            });
        }
    }
}

/// The Lighting page, updated in place (keeps keyboard focus).
fn render_lighting() {
    let Some(ui) = window() else { return };
    let (all, rows, note) = STATE.with(|s| {
        let s = s.borrow();
        lighting::page(&s.config.lighting, &s.devices, &s.app_rows)
    });
    update_rows(&ui.get_lighting_all(), all, |m| ui.set_lighting_all(m));
    update_rows(&ui.get_lighting_devices(), rows, |m| {
        ui.set_lighting_devices(m)
    });
    ui.set_lighting_note(ss(note));
}

/// A device page's "All zones" rows, after a zone changed.
fn sync_all_zones(device: &str, sections: &ModelRc<SectionData>) {
    let fresh = STATE.with(|s| {
        let s = s.borrow();
        let d = s.devices.iter().find(|d| d.id == device)?;
        let (_, Some(Ok(states))) = s.settings.as_ref()? else {
            return None;
        };
        Some(lighting::all_data(device, states, !d.offline, &s.rows))
    });
    let Some(fresh) = fresh else { return };
    for sec in sections.iter() {
        if sec.zones.row_count() > 0 {
            update_rows(&sec.rows, fresh.clone(), |_| {});
        }
    }
}

/// Make `m` show `new`: rows added and removed in place, changed rows
/// replaced. `replace` gets a new model when `m` isn't a `VecModel` yet.
fn update_rows(
    m: &ModelRc<SettingData>,
    new: Vec<SettingData>,
    replace: impl FnOnce(ModelRc<SettingData>),
) {
    if m.as_any().downcast_ref::<VecModel<SettingData>>().is_none() {
        return replace(model(new));
    }
    sync_rows(m, &model(new.clone()));
    for i in 0..m.row_count() {
        let Some(r) = m.row_data(i) else { continue };
        if let Some(n) = new.iter().find(|n| n.id == r.id) {
            if *n != r {
                m.set_row_data(i, n.clone());
            }
        }
    }
}

fn set_app(id: &str, value: Value) {
    let (new, ok) = STATE.with(|s| {
        let s = s.borrow();
        let mut c = s.config.clone();
        let ok = model::apply_app_setting(&mut c, id, &value);
        (c, ok)
    });
    if !ok {
        return;
    }
    let previous = STATE.with(|s| std::mem::replace(&mut s.borrow_mut().config, new.clone()));
    refresh_row(APP, id);
    apply_appearance();
    let Some(b) = backend() else { return };
    let id = id.to_owned();
    b.call(Request::SetConfig { config: new }, move |r| {
        if let Err(e) = r {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.config = previous;
                s.app_rows.failed.insert(id.clone(), e);
            });
            apply_appearance();
        } else {
            STATE.with(|s| s.borrow_mut().app_rows.failed.remove(&id));
        }
        refresh_row(APP, &id);
        render_sidebar();
        if id == "check_updates" {
            update::set_enabled(
                STATE.with(|s| s.borrow().config.check_updates),
                render_update,
            );
        }
    });
}

// ---------------------------------------------------------------------------
// Events from the service
// ---------------------------------------------------------------------------

fn on_event(e: Event) {
    match e {
        Event::DeviceAdded { device } => {
            // The shown device came back (replugged, or opened again with
            // another definition): its settings may differ, so read them.
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.cache.remove(&device.id);
                if s.settings.as_ref().is_some_and(|x| x.0 == device.id) {
                    s.settings = None;
                }
            });
            reload_devices(false);
        }
        Event::DeviceRemoved { .. } => reload_devices(false),
        Event::BatteryChanged { device, battery } => {
            let (was_offline, is_current) = STATE.with(|s| {
                let mut s = s.borrow_mut();
                let cur = s.settings.as_ref().is_some_and(|x| x.0 == device);
                match s.devices.iter_mut().find(|d| d.id == device) {
                    Some(d) => {
                        let was = d.offline;
                        d.offline = battery.is_none() && (d.battery.is_some() || d.offline);
                        d.battery = battery;
                        (was != d.offline, cur)
                    }
                    None => (false, false),
                }
            });
            render_header();
            if was_offline && is_current {
                // Off ↔ on changes the banner and enables the rows.
                render_device_page();
            }
        }
        Event::SettingChanged {
            device,
            setting,
            value,
            ..
        } => {
            let changed = STATE.with(|s| {
                let mut s = s.borrow_mut();
                if s.inflight.contains_key(&(device.clone(), setting.clone())) {
                    return false; // our own write; its reply settles it
                }
                // Another device (Home's cards): its cached settings.
                if !s.settings.as_ref().is_some_and(|x| x.0 == device) {
                    if let Some(st) = s
                        .cache
                        .get_mut(&device)
                        .and_then(|v| v.iter_mut().find(|x| x.setting.id == setting))
                    {
                        st.value = Some(value);
                    }
                    return false;
                }
                let Some((_, Some(Ok(states)))) = s.settings.as_mut() else {
                    return false;
                };
                match states.iter_mut().find(|x| x.setting.id == setting) {
                    Some(st) if st.value.as_ref() != Some(&value) => {
                        st.value = Some(value);
                        true
                    }
                    _ => false,
                }
            });
            if changed {
                refresh_row(&device, &setting);
            } else if home::on_home() {
                home::render();
            }
        }
        Event::ConfigChanged { config } => {
            let check = config.check_updates;
            STATE.with(|s| s.borrow_mut().config = config);
            apply_appearance();
            render_app();
            render_sidebar();
            update::set_enabled(check, render_update);
        }
        Event::ProfilesChanged { device, profiles } => {
            let current = STATE.with(|s| {
                let mut s = s.borrow_mut();
                if let Some(d) = s.devices.iter_mut().find(|d| d.id == device) {
                    d.profiles = Some(profiles);
                }
                s.settings.as_ref().is_some_and(|x| x.0 == device)
            });
            if current {
                render_profile();
            }
        }
        Event::ModuleChanged { .. } => modules::reload(),
    }
}

// ---------------------------------------------------------------------------
// One window at a time
// ---------------------------------------------------------------------------

mod single {
    use super::*;
    use std::io::{BufRead, BufReader, Write};

    fn name() -> String {
        format!("{}-ui", openperiph_ipc::socket_name())
    }

    /// If a window is already open, tell it what to show and return true.
    pub fn hand_over(o: &Options) -> bool {
        use interprocess::local_socket::{prelude::*, GenericNamespaced, Stream};
        let Ok(ns) = name().to_ns_name::<GenericNamespaced>() else {
            return false;
        };
        let Ok(mut s) = Stream::connect(ns) else {
            return false;
        };
        system::allow_foreground();
        let target = match (&o.device, &o.page) {
            (Some(d), _) => format!("device {d}\n"),
            (None, Some(p)) => format!("page {p}\n"),
            _ => "show\n".into(),
        };
        let _ = s.write_all(target.as_bytes());
        true
    }

    /// Wait for later launches and bring this window forward for them.
    pub fn listen(ui: slint::Weak<MainWindow>) {
        use interprocess::local_socket::{prelude::*, GenericNamespaced, ListenerOptions};
        let Ok(ns) = name().to_ns_name::<GenericNamespaced>() else {
            return;
        };
        let Ok(listener) = ListenerOptions::new().name(ns).create_sync() else {
            return;
        };
        std::thread::spawn(move || {
            for conn in listener.incoming().flatten() {
                let mut line = String::new();
                let _ = BufReader::new(conn).read_line(&mut line);
                let line = line.trim().to_owned();
                let _ = ui.upgrade_in_event_loop(move |ui| {
                    system::bring_to_front(ui.window());
                    if let Some(id) = line.strip_prefix("device ") {
                        let i = STATE.with(|s| s.borrow().devices.iter().position(|d| d.id == id));
                        if let Some(i) = i {
                            ui.invoke_go(ss("device"), i as i32);
                        }
                    } else if let Some(p) = line.strip_prefix("page ") {
                        ui.invoke_go(ss(p), 0);
                    }
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn zone_labels_drop_lighting() {
        assert_eq!(super::zone_label("Scroll wheel lighting"), "Scroll wheel");
        assert_eq!(super::zone_label("Logo Lighting"), "Logo");
        assert_eq!(super::zone_label("Lighting"), "Lighting");
        assert_eq!(super::zone_label("Underglow"), "Underglow");
    }

    use super::*;

    fn gone(id: &str, name: &str) -> Gone {
        Gone {
            id: id.into(),
            name: name.into(),
            module: "razer".into(),
            at: std::time::Instant::now(),
            fallback: None,
        }
    }

    fn summary(id: &str, name: &str, module: &str) -> DeviceSummary {
        DeviceSummary {
            id: id.into(),
            name: name.into(),
            manufacturer: None,
            kind: openperiph_ipc::DeviceKind::Mouse,
            module: module.into(),
            battery: None,
            offline: false,
            usb_id: None,
            quick: vec![],
            profiles: None,
            definition: None,
            busy: false,
            lighting: Vec::new(),
        }
    }

    #[test]
    fn a_device_back_on_its_cable_is_the_same_device() {
        let g = gone("razer:1532:00ab", "Razer Basilisk V3 Pro");
        assert!(same_device(&g, &summary("razer:1532:00ab", "x", "other")));
        assert!(same_device(
            &g,
            &summary("razer:1532:00aa", "Razer Basilisk V3 Pro (wired)", "razer")
        ));
        assert!(!same_device(
            &g,
            &summary("razer:1532:0099", "Razer Viper", "razer")
        ));
        assert!(!same_device(
            &g,
            &summary("via:1", "Razer Basilisk V3 Pro (wired)", "via")
        ));
    }
}
