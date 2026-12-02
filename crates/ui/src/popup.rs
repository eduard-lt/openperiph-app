//! The tray popup (DESIGN.md › Tray popup): `openperiph-ui --popup`, started
//! by the service on a left click on the tray icon. Battery rings, profile
//! switches (devices with two or more profiles), up to four quick settings,
//! the other devices, and a way into the main window. It closes on Esc, on
//! focus loss, or when the icon is clicked again.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::Duration;

use openperiph_ipc::{
    Client, Config, DeviceSummary, Reply, Request, SettingKind, SettingState, Value,
};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use crate::model::{self, RowState, PROFILE};
use crate::{set_theme, ss, system, Actions, Options, Theme, TrayPopup};

/// DESIGN.md: at most four quick settings across all devices.
const MAX_QUICK: usize = 4;
/// Space between the popup and the taskbar's edge.
const MARGIN: f32 = 12.0;

#[derive(Default)]
struct State {
    client: Option<Arc<Client>>,
    devices: Vec<DeviceSummary>,
    /// Quick settings: the device and the setting, in display order.
    quick: Vec<(DeviceSummary, SettingState)>,
    failed: RowState,
    config: Config,
    theme: Option<String>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
    static UI: RefCell<Option<slint::Weak<TrayPopup>>> = const { RefCell::new(None) };
}

fn popup() -> Option<TrayPopup> {
    UI.with(|u| u.borrow().as_ref().and_then(|w| w.upgrade()))
}

pub fn run(opts: Options) {
    crate::init_backend();
    // Ask the service first (a few milliseconds over the pipe), so the
    // window opens at its final size: everything but the quick settings'
    // values is known before it shows.
    let client = Client::connect("openperiph-ui popup", false)
        .ok()
        .map(Arc::new);
    if let Some(c) = &client {
        let devices = c.list_devices().map(|d| d.0).unwrap_or_default();
        let quick = devices
            .iter()
            .flat_map(|d| {
                d.quick.iter().map(move |s| {
                    let st = SettingState {
                        setting: s.clone(),
                        value: None,
                        error: None,
                    };
                    (d.clone(), st)
                })
            })
            .take(MAX_QUICK)
            .collect();
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.config = c.get_config().unwrap_or_default();
            s.devices = devices;
            s.quick = quick;
            s.client = Some(c.clone());
        });
    }
    STATE.with(|s| s.borrow_mut().theme = opts.theme.clone());

    let ui = match TrayPopup::new() {
        Ok(ui) => ui,
        Err(e) => {
            eprintln!("openperiph-ui: {e}");
            return;
        }
    };
    UI.with(|u| *u.borrow_mut() = Some(ui.as_weak()));
    ui.set_service(ss(if client.is_some() { "ok" } else { "down" }));
    apply_theme();
    wire(&ui);
    render();

    // Open it where it belongs: created on another monitor and then moved,
    // it would be rescaled and only partly repainted.
    place_at(system::dpi_scale(), ui.get_wanted_height());
    if ui.show().is_err() {
        return;
    }
    place();
    // The window settles its size (scale factor) just after it shows.
    slint::Timer::single_shot(Duration::from_millis(30), place);
    system::style_popup(ui.window(), [0x7E, 0x84, 0x96]);
    system::bring_to_front(ui.window());
    if let Some(c) = client {
        read_quick_values(c);
    }
    let _ = slint::run_event_loop();
    std::process::exit(0);
}

fn apply_theme() {
    let Some(ui) = popup() else { return };
    let a = system::appearance();
    let (config, theme) = STATE.with(|s| {
        let s = s.borrow();
        (s.config.clone(), s.theme.clone())
    });
    set_theme(&ui.global::<Theme>(), &a, &config, theme.as_deref(), None);
}

/// Anchor the window above the taskbar's right end (DESIGN.md: 12 px).
fn place() {
    let Some(ui) = popup() else { return };
    let w = ui.window();
    let size = w.size();
    let Some((_, _, right, bottom)) = system::work_area() else {
        return;
    };
    let m = (MARGIN * w.scale_factor()) as i32;
    w.set_position(slint::PhysicalPosition::new(
        right - size.width as i32 - m,
        bottom - size.height as i32 - m,
    ));
}

/// Before the window exists: its size from the layout and the system DPI.
fn place_at(scale: f32, height: f32) {
    let Some(ui) = popup() else { return };
    let Some((_, _, right, bottom)) = system::work_area() else {
        return;
    };
    let (w, h, m) = (360.0 * scale, height * scale, MARGIN * scale);
    ui.window().set_position(slint::PhysicalPosition::new(
        right - (w + m) as i32,
        bottom - (h + m) as i32,
    ));
}

/// Fill in the quick settings' values (monitors take a moment over DDC/CI).
fn read_quick_values(c: Arc<Client>) {
    let ids: Vec<String> = STATE.with(|s| {
        let mut v: Vec<String> = s.borrow().quick.iter().map(|(d, _)| d.id.clone()).collect();
        v.dedup();
        v
    });
    for id in ids {
        let c = c.clone();
        std::thread::spawn(move || {
            let Ok(settings) = c.get_settings(&id) else {
                return;
            };
            let _ = slint::invoke_from_event_loop(move || {
                let changed: Vec<String> = STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    let mut changed = Vec::new();
                    for (d, st) in s.quick.iter_mut().filter(|(d, _)| d.id == id) {
                        if let Some(fresh) = settings.iter().find(|x| x.setting.id == st.setting.id)
                        {
                            st.value = fresh.value.clone();
                            changed.push(st.setting.id.clone());
                        }
                        let _ = d;
                    }
                    changed
                });
                for setting in changed {
                    refresh_quick(&id, &setting);
                }
            });
        });
    }
}

fn quick_row(d: &DeviceSummary, st: &SettingState, failed: &RowState) -> crate::SettingData {
    let mut row = model::setting_data(&d.id, st, !d.offline, failed);
    let context = if st.setting.write_only {
        format!("{} · last set", d.name)
    } else {
        d.name.clone()
    };
    row.context = ss(context);
    // The tray shows which device a row belongs to instead of the description.
    row.description = ss("");
    // In the tray a value that couldn't be read is just left empty.
    if !failed.failed.contains_key(&st.setting.id) {
        row.failed = ss("");
    }
    row
}

/// Devices with two or more profiles get a switch, labelled with their name.
fn profile_rows(devices: &[DeviceSummary]) -> Vec<crate::SettingData> {
    devices
        .iter()
        .filter(|d| d.profiles.as_ref().is_some_and(|p| p.names.len() > 1))
        .filter_map(|d| {
            let mut row = model::profile_row(d, &d.name, "", !d.offline)?;
            row.description = ss("");
            Some(row)
        })
        .collect()
}

fn render() {
    let Some(ui) = popup() else { return };
    STATE.with(|s| {
        let s = s.borrow();
        ui.set_profiles(ModelRc::new(VecModel::from(profile_rows(&s.devices))));
        let (battery, others): (Vec<_>, Vec<_>) = s
            .devices
            .iter()
            .partition(|d| d.battery.is_some() || d.offline);
        ui.set_battery_devices(ModelRc::new(VecModel::from(
            battery
                .into_iter()
                .map(model::device_data)
                .collect::<Vec<_>>(),
        )));
        ui.set_others(ModelRc::new(VecModel::from(
            others
                .into_iter()
                .map(model::device_data)
                .collect::<Vec<_>>(),
        )));
        ui.set_quick(ModelRc::new(VecModel::from(
            s.quick
                .iter()
                .map(|(d, st)| quick_row(d, st, &s.failed))
                .collect::<Vec<_>>(),
        )));
        let threshold = s.config.low_battery_percent;
        ui.set_crit_at(if threshold == 0 { 15 } else { threshold as i32 });
        ui.set_low(model::any_low(&s.devices, threshold));
    });
}

fn refresh_quick(device: &str, id: &str) {
    let Some(ui) = popup() else { return };
    let m = ui.get_quick();
    STATE.with(|s| {
        let s = s.borrow();
        for (i, (d, st)) in s.quick.iter().enumerate() {
            if d.id == device && st.setting.id == id && i < m.row_count() {
                m.set_row_data(i, quick_row(d, st, &s.failed));
            }
        }
    });
}

/// Start the main window (at a device, a page, or as it was) and close.
fn open_window(args: &[&str]) {
    if let Some(exe) = system::sibling("openperiph-ui") {
        system::allow_foreground();
        let _ = std::process::Command::new(exe).args(args).spawn();
    }
    std::process::exit(0);
}

fn wire(ui: &TrayPopup) {
    ui.on_open(|id| {
        if id.is_empty() {
            open_window(&[]);
        } else {
            open_window(&["--device", id.as_str()]);
        }
    });
    ui.on_open_settings(|| open_window(&["--page", "settings"]));
    // Focus loss closes the popup a moment later, so a click on the tray
    // icon that caused it still finds the popup open and toggles it shut
    // instead of opening it again.
    ui.on_dismiss(|| {
        slint::Timer::single_shot(Duration::from_millis(250), || std::process::exit(0));
    });

    let a = ui.global::<Actions>();
    a.on_set_int(|d, id, v| set(&d, &id, Value::Int(v as i64)));
    a.on_preview_int(|_, _, _| {});
    a.on_set_bool(|d, id, v| set(&d, &id, Value::Bool(v)));
    a.on_set_choice(|d, id, i| {
        if id == PROFILE {
            return use_profile(&d, i as usize);
        }
        let opt = STATE.with(|s| {
            let s = s.borrow();
            let (_, st) = s
                .quick
                .iter()
                .find(|(x, st)| x.id == d.as_str() && st.setting.id == id.as_str())?;
            match &st.setting.kind {
                SettingKind::Choice(o) => o.get(i as usize).cloned(),
                _ => None,
            }
        });
        if let Some(opt) = opt {
            set(&d, &id, Value::Text(opt));
        }
    });
    a.on_set_color(|d, id, c| set(&d, &id, Value::Color([c.red(), c.green(), c.blue()])));
    a.on_set_color_hex(|_, _, _| false);
    a.on_copy(|t| system::copy_text(&t));
    a.on_open_url(|u| system::open(&u));
}

/// Switch a device's profile. The quick settings are read again afterwards:
/// the profile may have changed them.
fn use_profile(device: &str, index: usize) {
    let (client, name) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        let name = s
            .devices
            .iter_mut()
            .find(|d| d.id == device)
            .and_then(|d| d.profiles.as_mut())
            .and_then(|p| {
                let name = p.names.get(index).filter(|n| **n != p.active)?.clone();
                p.active = name.clone();
                Some(name)
            });
        (s.client.clone(), name)
    });
    let (Some(client), Some(name)) = (client, name) else {
        return;
    };
    render();
    let device = device.to_owned();
    std::thread::spawn(move || {
        let r = client.request(Request::UseProfile {
            device: device.clone(),
            name,
        });
        let _ = slint::invoke_from_event_loop(move || {
            if let Ok(Reply::Profiles { profiles }) = r {
                STATE.with(|s| {
                    if let Some(d) = s.borrow_mut().devices.iter_mut().find(|d| d.id == device) {
                        d.profiles = Some(profiles);
                    }
                });
            }
            render();
            if let Some(c) = STATE.with(|s| s.borrow().client.clone()) {
                // The worker applies the profile after replying; give it a
                // moment before reading the values back.
                slint::Timer::single_shot(Duration::from_millis(300), move || read_quick_values(c));
            }
        });
    });
}

/// Show the change at once, send it, put it back if the device refuses.
fn set(device: &str, id: &str, value: Value) {
    let (client, previous) = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.failed.failed.remove(id);
        let prev = s
            .quick
            .iter_mut()
            .find(|(d, st)| d.id == device && st.setting.id == id)
            .and_then(|(_, st)| st.value.replace(value.clone()));
        (s.client.clone(), prev)
    });
    refresh_quick(device, id);
    let Some(client) = client else { return };
    let (device, id) = (device.to_owned(), id.to_owned());
    std::thread::spawn(move || {
        let r = client.set(&device, &id, value);
        let _ = slint::invoke_from_event_loop(move || {
            if r.is_err() {
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    let word = s
                        .quick
                        .iter()
                        .find(|(d, _)| d.id == device)
                        .map(|(d, _)| model::kind_word(d.kind))
                        .unwrap_or("device");
                    let note = format!("The {word} didn't accept the change. Try again.");
                    s.failed.failed.insert(id.clone(), note);
                    if let Some((_, st)) = s
                        .quick
                        .iter_mut()
                        .find(|(d, st)| d.id == device && st.setting.id == id)
                    {
                        st.value = previous;
                    }
                });
            }
            refresh_quick(&device, &id);
        });
    });
}
