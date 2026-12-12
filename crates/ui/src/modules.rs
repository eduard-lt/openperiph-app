//! The Modules page: installed modules, the registry's (Available tab,
//! "Check for updates"), installing, updating, removing, and installing
//! from a file.
//!
//! Downloads happen here, in the UI process, and only when the user asks
//! (D9). The service checks and installs what was downloaded; it checks the
//! signature again every time it loads a module.

use std::collections::HashMap;
use std::path::PathBuf;

use openperiph_ipc::{HidInterface, ModuleInfo, PackageInfo, Reply, Request, UnknownDevice};
use openperiph_registry::fetch::Source;
use openperiph_registry::{Entry, Index, Interface, Key, Tier};

use crate::{backend, reload_devices, ss, window, ModuleData, OfferData, STATE};

/// The registry as the Modules page sees it.
#[derive(Default)]
pub struct Registry {
    /// "" (not asked yet) | "loading" | "ready" | "error"
    pub state: String,
    pub message: String,
    pub index: Option<Index>,
    pub interfaces: Vec<HidInterface>,
    /// Per module id: "Installing…" / "Removing…".
    pub busy: HashMap<String, String>,
    pub errors: HashMap<String, String>,
    /// A module whose Remove was pressed (asking in its row).
    pub confirm: Option<String>,
    /// Install from file: the path and package, waiting for a yes.
    pub file: Option<(String, PackageInfo)>,
    pub file_error: String,
}

pub fn tier_label(origin: &str) -> &'static str {
    match origin {
        "built-in" => "Built-in",
        "bundled" => "Bundled",
        "verified" => "Verified",
        "community" => "Community",
        "file" => "Unsigned",
        _ => "",
    }
}

/// "Basilisk V3 Pro, G502 HERO" for the products an entry fits.
pub fn fit_names(e: &Entry, here: &[HidInterface]) -> Vec<String> {
    let ifs: Vec<Interface> = here
        .iter()
        .map(|i| Interface {
            vendor_id: i.vendor_id,
            product_id: i.product_id,
            usage_page: i.usage_page,
            usage: i.usage,
        })
        .collect();
    e.fits(&ifs)
        .into_iter()
        .map(|(v, p)| {
            here.iter()
                .find(|i| (i.vendor_id, i.product_id) == (v, p) && !i.product.trim().is_empty())
                .map(|i| i.product.trim().to_owned())
                .unwrap_or_else(|| format!("{v:04x}:{p:04x}"))
        })
        .collect()
}

pub fn permissions_text(p: &[String]) -> String {
    if p.is_empty() {
        "nothing".into()
    } else {
        // One line per thing it may open: a module listing several
        // products of one maker reads as one "Logitech devices (USB 046d)".
        let mut lines: Vec<String> = Vec::new();
        for l in p.iter().map(|x| permission_line(x)) {
            if !lines.contains(&l) {
                lines.push(l);
            }
        }
        lines.join("; ")
    }
}

/// The service's "HID: vendor 1532, product 00ab" in words, brand first:
/// "Razer devices (USB 1532:00ab)". Anything else is kept as it is.
pub fn permission_line(p: &str) -> String {
    let Some(rest) = p.strip_prefix("HID: ") else {
        return p.to_owned();
    };
    let (mut vendor, mut product, mut page) = (None, None, None);
    for part in rest.split(", ") {
        match part.split_once(' ') {
            Some(("vendor", v)) => vendor = u16::from_str_radix(v, 16).ok(),
            Some(("product", v)) => product = Some(v),
            Some(("page", v)) => page = Some(v),
            _ => {}
        }
    }
    let usb = match (vendor, product) {
        (Some(v), Some(p)) => format!("USB {v:04x}:{p}"),
        (Some(v), None) => format!("USB {v:04x}"),
        _ => String::new(),
    };
    match (vendor, page) {
        (Some(v), _) => match brand(v) {
            Some(b) => format!("{b} devices ({usb})"),
            None => format!("devices from {usb}"),
        },
        (None, Some(pg)) => format!("devices with HID page {pg}, any maker"),
        (None, None) => "any HID device's standard reports".into(),
    }
}

/// The maker behind a USB vendor id, for saying what a module may open.
pub fn brand(vendor_id: u16) -> Option<&'static str> {
    Some(match vendor_id {
        0x046D => "Logitech",
        0x1532 => "Razer",
        0x1038 => "SteelSeries",
        0x1B1C => "Corsair",
        0x0951 | 0x03F0 => "HyperX",
        0x1E7D => "ROCCAT",
        0x3434 => "Keychron",
        0x258A => "Sinowealth",
        0x1462 => "MSI",
        0x0B05 => "ASUS",
        _ => return None,
    })
}

/// What a registry module may open, in words: "Razer devices (USB 1532)".
pub fn access_words(e: &Entry) -> String {
    let mut out: Vec<String> = Vec::new();
    for h in &e.hid {
        let w = match (h.vendor_id, h.product_id) {
            (None, _) => "any USB device".to_owned(),
            (Some(v), None) => match brand(v) {
                Some(b) => format!("{b} devices (USB {v:04x})"),
                None => format!("devices from USB vendor {v:04x}"),
            },
            (Some(v), Some(p)) => match brand(v) {
                Some(b) => format!("one {b} device (USB {v:04x}:{p:04x})"),
                None => format!("one USB device ({v:04x}:{p:04x})"),
            },
        };
        if !out.contains(&w) {
            out.push(w);
        }
    }
    match out.len() {
        0 => "nothing".into(),
        1 => out.remove(0),
        _ => {
            let last = out.pop().unwrap_or_default();
            format!("{} and {last}", out.join(", "))
        }
    }
}

/// The interfaces an unknown device has ("if0 ff00/0001" each).
fn unknown_interfaces(u: &UnknownDevice) -> Vec<Interface> {
    u.interfaces
        .iter()
        .filter_map(|i| i.split_whitespace().nth(1))
        .filter_map(|up| {
            let (p, u) = up.split_once('/')?;
            Some((
                u16::from_str_radix(p, 16).ok()?,
                u16::from_str_radix(u, 16).ok()?,
            ))
        })
        .map(|(usage_page, usage)| Interface {
            vendor_id: u.vendor_id,
            product_id: u.product_id,
            usage_page,
            usage,
        })
        .collect()
}

/// The unknown device page's offer: a registry module that fits it and
/// isn't installed (verified ones first, then the maker's suggested one).
pub fn offer(u: &UnknownDevice, r: &Registry, installed: &[ModuleInfo]) -> OfferData {
    let state = |st: &str| OfferData {
        state: ss(st),
        ..Default::default()
    };
    match r.state.as_str() {
        "loading" => return state("loading"),
        "error" => {
            return OfferData {
                error: ss(&r.message),
                ..state("error")
            }
        }
        "ready" => {}
        _ => return state("ask"),
    }
    let ifs = unknown_interfaces(u);
    let mut fits: Vec<&Entry> = r
        .index
        .iter()
        .flat_map(|i| i.usable())
        .filter(|e| !installed.iter().any(|m| m.id == e.id))
        .filter(|e| !e.fits(&ifs).is_empty())
        .collect();
    fits.sort_by_key(|e| {
        (
            !matches!(e.tier, Tier::Verified),
            u.suggested_module.as_deref() != Some(e.id.as_str()),
        )
    });
    let Some(e) = fits.first() else {
        return state("none");
    };
    OfferData {
        state: ss("found"),
        id: ss(&e.id),
        name: ss(&e.name),
        tier: ss(match e.tier {
            Tier::Verified => "Verified",
            Tier::Community => "Community",
        }),
        access: ss(access_words(e)),
        busy: ss(r.busy.get(&e.id).map(String::as_str).unwrap_or("")),
        error: ss(r.errors.get(&e.id).map(String::as_str).unwrap_or("")),
    }
}

fn installed_row(m: &ModuleInfo, r: &Registry) -> ModuleData {
    let update = r
        .index
        .as_ref()
        .and_then(|i| i.usable().find(|e| e.id == m.id))
        .filter(|e| !m.builtin && e.newer_than(&m.version))
        .map(|e| e.version.clone())
        .unwrap_or_default();
    ModuleData {
        id: ss(&m.id),
        name: ss(&m.name),
        version: ss(&m.version),
        tier: ss(tier_label(&m.origin)),
        description: ss(&m.description),
        permissions: ss(permissions_text(&m.permissions)),
        used: ss(match m.devices {
            0 => "No devices connected".to_owned(),
            1 => "1 device".to_owned(),
            n => format!("{n} devices"),
        }),
        can_remove: !m.builtin,
        update: ss(update),
        fits: false,
        busy: ss(r.busy.get(&m.id).map(String::as_str).unwrap_or("")),
        error: ss(r.errors.get(&m.id).map(String::as_str).unwrap_or("")),
        confirm: r.confirm.as_deref() == Some(&m.id),
    }
}

fn available_row(e: &Entry, r: &Registry) -> ModuleData {
    let fits = fit_names(e, &r.interfaces);
    ModuleData {
        id: ss(&e.id),
        name: ss(&e.name),
        version: ss(&e.version),
        tier: ss(match e.tier {
            Tier::Verified => "Verified",
            Tier::Community => "Community",
        }),
        description: ss(&e.description),
        permissions: ss(access_words(e)),
        used: ss(if fits.is_empty() {
            "No matching device connected".to_owned()
        } else {
            format!("For {}", fits.join(", "))
        }),
        can_remove: false,
        update: ss(""),
        fits: !fits.is_empty(),
        busy: ss(r.busy.get(&e.id).map(String::as_str).unwrap_or("")),
        error: ss(r.errors.get(&e.id).map(String::as_str).unwrap_or("")),
        confirm: false,
    }
}

pub fn render() {
    let Some(ui) = window() else { return };
    STATE.with(|s| {
        let s = s.borrow();
        let r = &s.registry;
        ui.set_modules(crate::model(
            s.modules.iter().map(|m| installed_row(m, r)).collect(),
        ));
        let mut available: Vec<ModuleData> = r
            .index
            .iter()
            .flat_map(|i| i.usable())
            .filter(|e| !s.modules.iter().any(|m| m.id == e.id))
            .map(|e| available_row(e, r))
            .collect();
        // Modules for devices on this PC first, then verified ones.
        available.sort_by_key(|m| (!m.fits, m.tier != "Verified", m.name.to_lowercase()));
        ui.set_available(crate::model(available));
        ui.set_registry(ss(&r.state));
        if s.page == "unknown" {
            if let Some(u) = s.unknown.get(s.current) {
                ui.set_unknown_offer(offer(u, r, &s.modules));
            }
        }
        ui.set_registry_message(ss(&r.message));
        ui.set_file_error(ss(&r.file_error));
        ui.set_file_shown(r.file.is_some());
        if let Some((_, p)) = &r.file {
            ui.set_file(ModuleData {
                id: ss(&p.id),
                name: ss(&p.name),
                version: ss(&p.version),
                tier: ss(tier_label(&p.origin)),
                description: ss(&p.description),
                permissions: ss(permissions_text(&p.permissions)),
                ..Default::default()
            });
        }
    });
}

/// Installed modules from the service, then the page.
pub fn reload() {
    let Some(b) = backend() else { return };
    b.call(Request::ListModules, |r| {
        if let Ok(Reply::Modules { modules }) = r {
            STATE.with(|s| s.borrow_mut().modules = modules);
            refresh_message();
            render();
        }
    });
}

fn refresh_message() {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        if s.registry.state != "ready" {
            return;
        }
        let updates = s
            .modules
            .iter()
            .filter(|m| !installed_row(m, &s.registry).update.is_empty())
            .count();
        s.registry.message = match updates {
            0 => "All modules are up to date.".into(),
            1 => "1 update available.".into(),
            n => format!("{n} updates available."),
        };
    });
}

/// Fetch the registry's index (and which HID interfaces are here).
pub fn check() {
    STATE.with(|s| {
        let r = &mut s.borrow_mut().registry;
        r.state = "loading".into();
        r.message.clear();
    });
    render();
    if let Some(b) = backend() {
        b.call(Request::ListInterfaces, |r| {
            if let Ok(Reply::Interfaces { interfaces }) = r {
                STATE.with(|s| s.borrow_mut().registry.interfaces = interfaces);
                render();
            }
        });
    }
    std::thread::spawn(|| {
        let r = Source::detect()
            .index(&[Key::official()])
            .map_err(|e| format!("{e:#}"));
        let _ = slint::invoke_from_event_loop(move || {
            STATE.with(|s| {
                let mut s = s.borrow_mut();
                match r {
                    Ok(i) => {
                        s.registry.index = Some(i);
                        s.registry.state = "ready".into();
                    }
                    Err(e) => {
                        s.registry.state = "error".into();
                        s.registry.message = format!("{e}.");
                    }
                }
            });
            refresh_message();
            render();
        });
    });
}

fn set_busy(id: &str, what: Option<&str>) {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        match what {
            Some(w) => {
                s.registry.busy.insert(id.into(), w.into());
                s.registry.errors.remove(id);
            }
            None => {
                s.registry.busy.remove(id);
            }
        }
    });
    render();
}

fn finish(id: &str, result: Result<(), String>, temp: Option<PathBuf>) {
    if let Some(d) = temp {
        let _ = std::fs::remove_dir_all(d);
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.registry.busy.remove(id);
        if let Err(e) = result {
            s.registry.errors.insert(id.into(), e);
        }
    });
    reload();
    reload_devices(false);
}

/// Download a module from the registry and have the service install it.
/// `done` runs on the UI thread afterwards (onboarding counts them).
pub fn install_from_registry(entry: Entry, done: impl FnOnce(Result<(), String>) + 'static) {
    let id = entry.id.clone();
    set_busy(&id, Some("Installing…"));
    DONE.with(|d| d.borrow_mut().insert(id.clone(), Box::new(done)));
    std::thread::spawn(move || {
        let dir = std::env::temp_dir()
            .join("openperiph-install")
            .join(format!("{}-{}", entry.id, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.to_string_lossy().into_owned();
        let got = Source::detect()
            .download(&entry, &[Key::official()], &dir)
            .map_err(|e| format!("{e:#}"));
        let _ = slint::invoke_from_event_loop(move || {
            let report = move |r: Result<(), String>| {
                finish(&id, r.clone(), Some(dir));
                if let Some(done) = DONE.with(|d| d.borrow_mut().remove(&id)) {
                    done(r);
                }
            };
            match (got, backend()) {
                (Err(e), _) => report(Err(e)),
                (Ok(()), None) => report(Err("The OpenPeriph service isn't running.".into())),
                (Ok(()), Some(b)) => {
                    let path = path.clone();
                    b.call(
                        Request::InstallModule {
                            path,
                            approve: false,
                        },
                        move |r| report(r.map(|_| ())),
                    );
                }
            }
        });
    });
}

/// Install or update `id` from the registry (Modules page buttons).
pub fn install(id: &str) {
    let entry = STATE.with(|s| {
        s.borrow()
            .registry
            .index
            .as_ref()
            .and_then(|i| i.get(id).cloned())
    });
    match entry {
        Some(e) => install_from_registry(e, |_| {}),
        None => check(),
    }
}

pub fn remove(id: &str, confirmed: bool) {
    if !confirmed {
        STATE.with(|s| s.borrow_mut().registry.confirm = Some(id.into()));
        return render();
    }
    STATE.with(|s| s.borrow_mut().registry.confirm = None);
    let Some(b) = backend() else { return };
    set_busy(id, Some("Removing…"));
    let id = id.to_owned();
    b.call(Request::RemoveModule { id: id.clone() }, move |r| {
        finish(&id, r.map(|_| ()), None)
    });
}

pub fn remove_cancel() {
    STATE.with(|s| s.borrow_mut().registry.confirm = None);
    render();
}

/// "Install from file…": pick the `.wasm`, show what it may open, and
/// install only after the user says yes.
pub fn from_file() {
    std::thread::spawn(|| {
        let Some(path) = crate::system::pick_module_file() else {
            return;
        };
        let path = path.to_string_lossy().into_owned();
        let _ = slint::invoke_from_event_loop(move || {
            let Some(b) = backend() else { return };
            b.call(Request::InspectModule { path: path.clone() }, move |r| {
                STATE.with(|s| {
                    let mut s = s.borrow_mut();
                    match r {
                        Ok(Reply::Package { package }) => {
                            s.registry.file = Some((path, package));
                            s.registry.file_error.clear();
                        }
                        Ok(_) => {}
                        Err(e) => s.registry.file_error = e,
                    }
                });
                render();
            });
        });
    });
}

pub fn file_answer(install: bool) {
    let file = STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.registry.file_error.clear();
        s.registry.file.take()
    });
    render();
    let (Some((path, package)), true) = (file, install) else {
        return;
    };
    let Some(b) = backend() else { return };
    set_busy(&package.id, Some("Installing…"));
    let id = package.id;
    b.call(
        Request::InstallModule {
            path,
            approve: true,
        },
        move |r| finish(&id, r.map(|_| ()), None),
    );
}

type Done = Box<dyn FnOnce(Result<(), String>)>;

thread_local! {
    /// What to run when a registry install finishes, by module id (UI thread).
    static DONE: std::cell::RefCell<HashMap<String, Done>> = std::cell::RefCell::new(HashMap::new());
}

#[cfg(test)]
mod tests {
    use super::*;
    use openperiph_registry::index::File;
    use openperiph_registry::HidToml;

    fn entry() -> Entry {
        let f = File {
            url: String::new(),
            sha256: String::new(),
            size: 0,
        };
        Entry {
            id: "razer".into(),
            name: "Razer".into(),
            version: "0.2.0".into(),
            description: String::new(),
            authors: vec![],
            licence: "MIT".into(),
            tier: Tier::Verified,
            min_host: "0.1.0".into(),
            hid: vec![HidToml {
                vendor_id: Some(0x1532),
                usage_page: Some(1),
                ..Default::default()
            }],
            toml: f.clone(),
            wasm: f,
            signature: String::new(),
        }
    }

    fn iface(pid: u16, page: u16, product: &str) -> HidInterface {
        HidInterface {
            vendor_id: 0x1532,
            product_id: pid,
            usage_page: page,
            usage: 2,
            product: product.into(),
        }
    }

    #[test]
    fn names_the_devices_a_module_is_for() {
        let here = [
            iface(0x00ab, 0x000c, "Razer Basilisk V3 Pro"),
            iface(0x00ab, 0x0001, ""),
            iface(0x00ab, 0x0001, "Razer Basilisk V3 Pro"),
            iface(0x00aa, 0x0001, ""),
        ];
        assert_eq!(
            fit_names(&entry(), &here),
            ["Razer Basilisk V3 Pro", "1532:00aa"]
        );
        assert_eq!(access_words(&entry()), "Razer devices (USB 1532)");
    }

    #[test]
    fn says_what_a_module_may_open_brand_first() {
        assert_eq!(
            permission_line("HID: vendor 1532, page ff00"),
            "Razer devices (USB 1532)"
        );
        assert_eq!(
            permission_line("HID: vendor abcd, product 0001"),
            "devices from USB abcd:0001"
        );
        assert_eq!(
            permission_line("HID: any vendor, page ff60, usage 0061"),
            "devices with HID page ff60, any maker"
        );
        assert_eq!(
            permission_line("Monitors over DDC/CI"),
            "Monitors over DDC/CI"
        );
        assert_eq!(permissions_text(&[]), "nothing");
    }

    #[test]
    fn offers_the_registry_module_that_fits_an_unknown_device() {
        let u = UnknownDevice {
            vendor_id: 0x1532,
            product_id: 0x00ab,
            name: "Razer Basilisk V3 Pro".into(),
            interfaces: vec!["if0 0001/0002".into(), "if1 000c/0001".into()],
            suggested_module: Some("razer".into()),
        };
        let mut r = Registry::default();
        assert_eq!(offer(&u, &r, &[]).state, "ask");
        r.state = "loading".into();
        assert_eq!(offer(&u, &r, &[]).state, "loading");
        r.state = "ready".into();
        r.index = Some(Index {
            format: 1,
            modules: vec![entry()],
        });
        let o = offer(&u, &r, &[]);
        assert_eq!(o.state, "found");
        assert_eq!(o.id, "razer");
        assert_eq!(o.access, "Razer devices (USB 1532)");
        // Another product's interfaces don't fit (page 000c only).
        let other = UnknownDevice {
            interfaces: vec!["if0 000c/0001".into()],
            ..u.clone()
        };
        assert_eq!(offer(&other, &r, &[]).state, "none");
    }

    #[test]
    fn offers_updates_only_for_newer_versions_of_installed_modules() {
        let r = Registry {
            index: Some(Index {
                format: 1,
                modules: vec![entry()],
            }),
            ..Default::default()
        };
        let mut m = ModuleInfo {
            id: "razer".into(),
            name: "Razer".into(),
            description: String::new(),
            builtin: false,
            permissions: vec![],
            devices: 1,
            version: "0.1.0".into(),
            origin: "verified".into(),
        };
        assert_eq!(installed_row(&m, &r).update, "0.2.0");
        assert_eq!(installed_row(&m, &r).tier, "Verified");
        m.version = "0.2.0".into();
        assert_eq!(installed_row(&m, &r).update, "");
        m.origin = "file".into();
        assert_eq!(installed_row(&m, &r).tier, "Unsigned");
    }
}

#[cfg(test)]
mod permission_tests {
    #[test]
    fn same_line_once() {
        let p = vec![
            "HID: vendor 46d, page ff00".to_string(),
            "HID: vendor 46d, page ff43".to_string(),
        ];
        assert_eq!(super::permissions_text(&p), "Logitech devices (USB 046d)");
    }
}
