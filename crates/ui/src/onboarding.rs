//! `openperiph-ui --onboarding`: first-run setup. The service opens it when
//! it starts and the config isn't `onboarded` yet.
//!
//! Scan (devices, HID interfaces, installed modules, the registry's signed
//! index) → Devices (what works now, what needs a module) → Modules
//! (Verified ticked, Community not) → Permissions (exactly what each may
//! open; Install downloads them) → Done (start with Windows, alerts).
//! Closing the window at any step counts as done, so it doesn't come back
//! every time; Modules has everything it offers.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

use openperiph_ipc::{
    Client, Config, DeviceKind, DeviceSummary, HidInterface, ModuleInfo, Reply, Request,
    UnknownDevice,
};
use openperiph_registry::fetch::Source;
use openperiph_registry::{Entry, Index, Key, Tier};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::modules::{fit_names, permissions_text};
use crate::{ss, OnbActions, OnbDevice, OnbModule, OnboardingWindow, Options, Theme};

/// One module the scan says this PC needs.
struct Need {
    entry: Entry,
    for_devices: Vec<String>,
    on: bool,
    status: &'static str,
    error: String,
}

#[derive(Default)]
struct State {
    client: Option<Arc<Client>>,
    config: Config,
    devices: Vec<DeviceSummary>,
    unknown: Vec<UnknownDevice>,
    interfaces: Vec<HidInterface>,
    installed: Vec<ModuleInfo>,
    registry_error: String,
    needs: Vec<Need>,
    step: i32,
    installing: bool,
    finished: bool,
    service: &'static str,
    /// The user flipped "Start with Windows" / "Low-battery alerts" on the
    /// last step: kept even if the window is closed instead of finished.
    login_chosen: bool,
    alerts_chosen: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static UI: RefCell<Option<slint::Weak<OnboardingWindow>>> = const { RefCell::new(None) };
}

fn ui() -> Option<OnboardingWindow> {
    UI.with(|u| u.borrow().as_ref().and_then(|w| w.upgrade()))
}

pub fn run(opts: Options) {
    crate::init_backend();
    let ui = match OnboardingWindow::new() {
        Ok(u) => u,
        Err(e) => return eprintln!("openperiph-ui: {e}"),
    };
    UI.with(|u| *u.borrow_mut() = Some(ui.as_weak()));
    let appearance = crate::system::appearance();
    let dark = crate::set_theme(
        &ui.global::<Theme>(),
        &appearance,
        &Config::default(),
        opts.theme.as_deref(),
        opts.text_scale,
    );
    let a = ui.global::<OnbActions>();
    a.on_next(next);
    a.on_back(back);
    a.on_toggle(|i| {
        STATE.with(|s| {
            if let Some(n) = s.borrow_mut().needs.get_mut(i as usize) {
                n.on = !n.on;
            }
        });
        render();
    });
    a.on_retry(scan);
    // The switches show what `render` sets, so render after each change or
    // they never move.
    a.on_set_login(|v| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.config.start_at_login = v;
            s.login_chosen = true;
        });
        render();
    });
    a.on_set_alerts(|v| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.config.notifications = v;
            s.alerts_chosen = true;
        });
        render();
    });
    STATE.with(|s| s.borrow_mut().config.notifications = true);
    if opts.demo {
        // `--onboarding --demo --state 2`: a step with sample data, no
        // service (for comparing with the mockups).
        demo(
            &ui,
            opts.demo_state
                .as_deref()
                .and_then(|s| s.parse().ok())
                .unwrap_or(2),
        );
    } else {
        render();
        scan();
    }
    if ui.show().is_ok() {
        let (bg, fg) = if dark {
            ([0x1B, 0x1D, 0x23], [0xF2, 0xF3, 0xF7])
        } else {
            ([0xEE, 0xF0, 0xF5], [0x1A, 0x1C, 0x22])
        };
        crate::system::style_window(ui.window(), dark, bg, fg);
        let _ = ui.run();
    }
    // Closed (finished or not): don't open again at every start, and keep
    // the switches the user flipped.
    let (client, finished, chosen) = STATE.with(|s| {
        let s = s.borrow();
        let login = s.login_chosen.then_some(s.config.start_at_login);
        let alerts = s.alerts_chosen.then_some(s.config.notifications);
        (s.client.clone(), s.finished, (login, alerts))
    });
    if let (Some(c), false) = (client, finished) {
        if let Ok(mut config) = c.get_config() {
            config.onboarded = true;
            if let Some(v) = chosen.0 {
                config.start_at_login = v;
            }
            if let Some(v) = chosen.1 {
                config.notifications = v;
            }
            if let Err(e) = c.set_config(config) {
                eprintln!("openperiph-ui: saving the setup choices: {e:#}");
            }
        }
    }
    std::process::exit(0);
}

/// Sample data for `--demo`: the mockups' devices and modules.
fn demo(ui: &OnboardingWindow, step: i32) {
    let dev = |name: &str, detail: &str, kind: &str| OnbDevice {
        name: ss(name),
        detail: ss(detail),
        kind: ss(kind),
    };
    let module = |name: &str, tier: &str, for_devices: &str, on: bool| OnbModule {
        id: ss(name.to_lowercase()),
        name: ss(name),
        tier: ss(tier),
        for_devices: ss(for_devices),
        permissions: ss("HID 1532:00ab"),
        on,
        status: ss(""),
        error: ss(""),
    };
    let needs = vec![
        module("Razer", "Verified", "Basilisk V3 Pro", true),
        module("SteelSeries", "Verified", "Arctis Nova 7", true),
        module(
            "Logitech HID++",
            "Verified",
            "G502 HERO and G610 Orion",
            true,
        ),
        module(
            "MSI Mystic Light",
            "Community",
            "MYSTIC LIGHT (1462:7D77)",
            false,
        ),
    ];
    ui.set_step(step);
    ui.set_service(ss(""));
    ui.set_scan_note(ss("Found 7 so far…"));
    ui.set_ready(ModelRc::new(VecModel::from(vec![
        dev("Monitor 1", "Built in", "monitor"),
        dev("QwertyKey75", "Built in", "keyboard"),
    ])));
    ui.set_chosen(needs.iter().filter(|n| n.on).count() as i32);
    let model = std::rc::Rc::new(VecModel::from(needs));
    ui.set_needs(ModelRc::from(model.clone()));
    let weak = ui.as_weak();
    ui.global::<OnbActions>().on_toggle(move |i| {
        if let Some(mut m) = model.row_data(i as usize) {
            m.on = !m.on;
            model.set_row_data(i as usize, m);
        }
        if let Some(ui) = weak.upgrade() {
            ui.set_chosen(
                (0..model.row_count())
                    .filter(|&r| model.row_data(r).is_some_and(|m| m.on))
                    .count() as i32,
            );
        }
    });
    let weak = ui.as_weak();
    ui.global::<OnbActions>().on_next(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_step((ui.get_step() + 1).min(4));
        }
    });
    let weak = ui.as_weak();
    ui.global::<OnbActions>().on_back(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_step((ui.get_step() - 1).max(0));
        }
    });
}

/// Everything onboarding needs to know, read off the UI thread.
struct Scan {
    client: Result<Arc<Client>, String>,
    config: Option<Config>,
    devices: Vec<DeviceSummary>,
    unknown: Vec<UnknownDevice>,
    interfaces: Vec<HidInterface>,
    installed: Vec<ModuleInfo>,
    index: Result<Index, String>,
}

fn scan() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.step = 0;
        s.service = "connecting";
    });
    if let Some(ui) = ui() {
        ui.set_scan_note(ss("Checking USB devices and monitors…"));
    }
    render();
    let existing = STATE.with(|s| s.borrow().client.clone());
    std::thread::spawn(move || {
        let index = std::thread::spawn(|| {
            Source::detect()
                .index(&[Key::official()])
                .map_err(|e| format!("{e:#}."))
        });
        let client = match existing {
            Some(c) => Ok(c),
            None => Client::connect("openperiph-ui onboarding", false)
                .map(Arc::new)
                .map_err(|e| format!("{e:#}")),
        };
        let mut scan = Scan {
            client: client.clone(),
            config: None,
            devices: vec![],
            unknown: vec![],
            interfaces: vec![],
            installed: vec![],
            index: Err(String::new()),
        };
        if let Ok(c) = &client {
            scan.config = c.get_config().ok();
            if let Ok((d, u)) = c.list_devices() {
                scan.devices = d;
                scan.unknown = u;
            }
            if let Ok(Reply::Interfaces { interfaces }) = c.request(Request::ListInterfaces) {
                scan.interfaces = interfaces;
            }
            scan.installed = c.list_modules().unwrap_or_default();
        }
        scan.index = index
            .join()
            .unwrap_or_else(|_| Err("the registry check failed".into()));
        // Long enough to read the first screen.
        std::thread::sleep(Duration::from_millis(700));
        let _ = slint::invoke_from_event_loop(move || scanned(scan));
    });
}

fn scanned(scan: Scan) {
    let ok = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Ok(client) = scan.client else {
            s.service = "down";
            return false;
        };
        s.client = Some(client);
        s.service = "";
        if let Some(c) = scan.config {
            let (alerts, login) = (s.config.notifications, s.config.start_at_login);
            s.config = c;
            s.config.notifications = s.config.notifications && alerts;
            if s.login_chosen {
                s.config.start_at_login = login;
            }
        }
        s.devices = scan.devices;
        s.unknown = scan.unknown;
        s.interfaces = scan.interfaces;
        s.installed = scan.installed;
        s.needs.clear();
        s.registry_error.clear();
        match scan.index {
            Ok(index) => {
                let mut needs: Vec<Need> = index
                    .usable()
                    .filter(|e| !s.installed.iter().any(|m| m.id == e.id))
                    .filter_map(|e| {
                        let names = fit_names(e, &s.interfaces);
                        (!names.is_empty()).then(|| Need {
                            on: e.tier == Tier::Verified,
                            entry: e.clone(),
                            for_devices: names,
                            status: "",
                            error: String::new(),
                        })
                    })
                    .collect();
                needs
                    .sort_by_key(|n| (n.entry.tier != Tier::Verified, n.entry.name.to_lowercase()));
                s.needs = needs;
            }
            Err(e) => s.registry_error = e,
        }
        s.step = 1;
        true
    });
    if !ok {
        if let Some(ui) = ui() {
            ui.set_scan_note(ss("The service isn't running."));
        }
    }
    render();
}

fn interfaces(here: &[HidInterface]) -> Vec<openperiph_registry::Interface> {
    here.iter()
        .map(|i| openperiph_registry::Interface {
            vendor_id: i.vendor_id,
            product_id: i.product_id,
            usage_page: i.usage_page,
            usage: i.usage,
        })
        .collect()
}

fn kind(k: DeviceKind) -> &'static str {
    match k {
        DeviceKind::Mouse => "mouse",
        DeviceKind::Keyboard => "keyboard",
        DeviceKind::Headset => "headset",
        DeviceKind::Monitor => "monitor",
        _ => "other",
    }
}

fn render() {
    let Some(ui) = ui() else { return };
    STATE.with(|s| {
        let s = s.borrow();
        let module_name = |id: &str| {
            s.installed
                .iter()
                .find(|m| m.id == id)
                .map(|m| {
                    if m.builtin {
                        "Built in".to_owned()
                    } else {
                        format!("{} module", m.name)
                    }
                })
                .unwrap_or_else(|| "Built in".into())
        };
        let ready: Vec<OnbDevice> = s
            .devices
            .iter()
            .map(|d| OnbDevice {
                name: ss(&d.name),
                detail: ss(module_name(&d.module)),
                kind: ss(kind(d.kind)),
            })
            .collect();
        // Unclaimed products that no registry module fits either.
        let covered = |u: &UnknownDevice| {
            s.needs.iter().any(|n| {
                n.entry
                    .fits(&interfaces(&s.interfaces))
                    .contains(&(u.vendor_id, u.product_id))
            })
        };
        let unsupported: Vec<OnbDevice> = s
            .unknown
            .iter()
            .filter(|u| !covered(u))
            .map(|u| OnbDevice {
                name: ss(if u.name.is_empty() {
                    format!("{:04x}:{:04x}", u.vendor_id, u.product_id)
                } else {
                    u.name.clone()
                }),
                detail: ss("No module yet"),
                kind: ss("other"),
            })
            .collect();
        let needs: Vec<OnbModule> = s
            .needs
            .iter()
            .map(|n| OnbModule {
                id: ss(&n.entry.id),
                name: ss(&n.entry.name),
                tier: ss(match n.entry.tier {
                    Tier::Verified => "Verified",
                    Tier::Community => "Community",
                }),
                for_devices: ss(n.for_devices.join(", ")),
                permissions: ss(permissions_text(
                    &n.entry
                        .hid
                        .iter()
                        .map(|h| format!("HID {}", h.describe()))
                        .collect::<Vec<_>>(),
                )),
                on: n.on,
                status: ss(n.status),
                error: ss(&n.error),
            })
            .collect();
        ui.set_step(s.step);
        ui.set_service(ss(s.service));
        ui.set_ready(ModelRc::new(VecModel::from(ready)));
        ui.set_needs(ModelRc::new(VecModel::from(needs)));
        ui.set_unsupported(ModelRc::new(VecModel::from(unsupported)));
        ui.set_registry_error(ss(&s.registry_error));
        ui.set_installing(s.installing);
        ui.set_start_at_login(s.config.start_at_login);
        ui.set_alerts(s.config.notifications);
        ui.set_chosen(
            s.needs
                .iter()
                .filter(|n| n.on && n.status != "done")
                .count() as i32,
        );
    });
}

fn set_step(step: i32) {
    STATE.with(|s| s.borrow_mut().step = step);
    render();
}

fn next() {
    let (step, needs, chosen) = STATE.with(|s| {
        let s = s.borrow();
        (
            s.step,
            !s.needs.is_empty(),
            s.needs.iter().any(|n| n.on && n.status != "done"),
        )
    });
    match step {
        0 => set_step(4),
        1 if !needs => set_step(4),
        1 => set_step(2),
        2 => set_step(3),
        3 if !chosen => set_step(4),
        3 => install(),
        _ => finish(),
    }
}

fn back() {
    let step = STATE.with(|s| s.borrow().step);
    match step {
        1 => scan(),
        2 | 3 => set_step(step - 1),
        _ => {}
    }
}

/// Download and install every ticked module, one after another; stay on
/// Permissions if any failed (pressing Install again retries those).
fn install() {
    let (client, entries) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.installing = true;
        let entries: Vec<Entry> = s
            .needs
            .iter_mut()
            .filter(|n| n.on && n.status != "done")
            .map(|n| {
                n.status = "installing";
                n.error.clear();
                n.entry.clone()
            })
            .collect();
        (s.client.clone(), entries)
    });
    render();
    let Some(client) = client else { return };
    std::thread::spawn(move || {
        for entry in entries {
            let dir = std::env::temp_dir()
                .join("openperiph-install")
                .join(format!("{}-{}", entry.id, std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let result = Source::detect()
                .download(&entry, &[Key::official()], &dir)
                .and_then(|()| {
                    client.request(Request::InstallModule {
                        path: dir.to_string_lossy().into_owned(),
                        approve: false,
                    })
                })
                .map(|_| ())
                .map_err(|e| format!("{e:#}"));
            let _ = std::fs::remove_dir_all(&dir);
            let id = entry.id.clone();
            let _ = slint::invoke_from_event_loop(move || {
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    if let Some(n) = s.needs.iter_mut().find(|n| n.entry.id == id) {
                        match result {
                            Ok(()) => n.status = "done",
                            Err(e) => {
                                n.status = "error";
                                n.error = e;
                            }
                        }
                    }
                });
                render();
            });
        }
        let _ = slint::invoke_from_event_loop(|| {
            let all_done = STATE.with(|s| {
                let mut s = s.borrow_mut();
                s.installing = false;
                s.needs.iter().all(|n| !n.on || n.status == "done")
            });
            if all_done {
                set_step(4);
            } else {
                render();
            }
        });
    });
}

/// Save the choices, mark onboarding done and open the main window.
fn finish() {
    let (client, mut config) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.finished = true;
        (s.client.clone(), s.config.clone())
    });
    config.onboarded = true;
    if let Some(c) = client {
        if let Err(e) = c.set_config(config) {
            eprintln!("openperiph-ui: saving the setup choices: {e:#}");
        }
    }
    if let Some(exe) = crate::system::sibling("openperiph-ui") {
        crate::system::allow_foreground();
        let _ = std::process::Command::new(exe).spawn();
    }
    let _ = slint::quit_event_loop();
}
