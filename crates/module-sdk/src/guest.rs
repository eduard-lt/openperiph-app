//! The guest side of `wit/openperiph.wit` (wasm32 only).

use std::cell::RefCell;
use std::ffi::{CStr, CString};

use anyhow::{anyhow, bail, Result};
use openperiph_core as core_api;
use openperiph_core::{HidBackend, HidCandidate, HidHost, HidTransport, Module};

#[doc(hidden)]
pub mod bindings {
    wit_bindgen::generate!({
        path: "../../wit",
        world: "periph-module",
        pub_export_macro: true,
        export_macro_name: "__export_periph_module",
        default_bindings_module: "openperiph_module_sdk::bindings",
    });
}

use bindings::exports::openperiph::module::module as exp;
use bindings::openperiph::module::{hid, host, storage, types as wit};

// ---------------------------------------------------------------------------
// Host services for module code
// ---------------------------------------------------------------------------

/// Log a line to the service's log file.
pub fn log(level: host::Level, message: &str) {
    host::log(level, message);
}

pub use host::Level;

/// Monotonic milliseconds from the host.
pub fn now_ms() -> u64 {
    host::now()
}

/// Sleep; the host caps it at one second.
pub fn sleep_ms(ms: u32) {
    host::sleep(ms);
}

/// Small key-value storage kept by the host for this module.
pub mod kv {
    use super::storage;

    pub fn get(key: &str) -> Option<Vec<u8>> {
        storage::get(key)
    }
    pub fn set(key: &str, value: &[u8]) -> Result<(), String> {
        storage::set(key, value)
    }
    pub fn remove(key: &str) {
        storage::remove(key)
    }
}

// ---------------------------------------------------------------------------
// HID through the host
// ---------------------------------------------------------------------------

const PATH_PREFIX: &str = "host:";

struct HostBackend;

impl HidBackend for HostBackend {
    fn open(&self, path: &CStr) -> Result<Box<dyn HidTransport>> {
        let handle = path
            .to_str()
            .ok()
            .and_then(|p| p.strip_prefix(PATH_PREFIX))
            .and_then(|h| h.parse::<u32>().ok())
            .ok_or_else(|| anyhow!("not a host HID path: {path:?}"))?;
        let h = hid::open(handle).map_err(|e| anyhow!(e))?;
        Ok(Box::new(HostHid(h)))
    }

    fn enumerate(&mut self) -> Result<Vec<HidCandidate>> {
        bail!("modules can't enumerate; the host passes candidates to discover")
    }
}

struct HostHid(hid::DeviceHandle);

// SAFETY: a component instance is single-threaded; the handle never leaves it.
unsafe impl Send for HostHid {}

fn copy_into(src: &[u8], buf: &mut [u8]) -> usize {
    let n = src.len().min(buf.len());
    buf[..n].copy_from_slice(&src[..n]);
    n
}

impl HidTransport for HostHid {
    fn write(&mut self, data: &[u8]) -> Result<usize> {
        Ok(self.0.write(data).map_err(|e| anyhow!(e))? as usize)
    }
    fn read_timeout(&mut self, buf: &mut [u8], timeout_ms: i32) -> Result<usize> {
        let r = self
            .0
            .read_timeout(buf.len() as u32, timeout_ms)
            .map_err(|e| anyhow!(e))?;
        Ok(copy_into(&r, buf))
    }
    fn send_feature_report(&mut self, data: &[u8]) -> Result<()> {
        self.0.send_feature_report(data).map_err(|e| anyhow!(e))
    }
    fn get_feature_report(&mut self, buf: &mut [u8]) -> Result<usize> {
        let id = buf.first().copied().unwrap_or(0);
        let r = self
            .0
            .get_feature_report(id, buf.len() as u32)
            .map_err(|e| anyhow!(e))?;
        Ok(copy_into(&r, buf))
    }
    fn get_input_report(&mut self, _buf: &mut [u8]) -> Result<usize> {
        bail!("get_input_report is not available to modules")
    }
    fn get_report_descriptor(&mut self, _buf: &mut [u8]) -> Result<usize> {
        bail!("report descriptors are not available to modules")
    }
}

// ---------------------------------------------------------------------------
// Exports
// ---------------------------------------------------------------------------

/// Point `openperiph_core::clock` at the host (std's clocks trap here).
fn use_host_clock() {
    core_api::clock::set(core_api::clock::Clock {
        now: || std::time::Duration::from_millis(host::now()),
        sleep: |d| host::sleep(d.as_millis().min(u32::MAX as u128) as u32),
    });
}

#[doc(hidden)]
pub fn manifest_of(m: &dyn Module) -> wit::ModuleManifest {
    let m = m.manifest();
    wit::ModuleManifest {
        id: m.id.into(),
        name: m.name.into(),
        description: m.description.into(),
    }
}

#[doc(hidden)]
pub fn discover_with(
    m: &dyn Module,
    candidates: Vec<wit::HidCandidate>,
) -> Result<Vec<exp::Device>, String> {
    let candidates = candidates
        .into_iter()
        .map(|c| HidCandidate {
            vendor_id: c.vendor_id,
            product_id: c.product_id,
            usage_page: c.usage_page,
            usage: c.usage,
            interface_number: c.interface_number,
            manufacturer: c.manufacturer,
            product: c.product,
            serial: c.serial,
            path: CString::new(format!("{PATH_PREFIX}{}", c.handle)).expect("no NUL"),
        })
        .collect();
    use_host_clock();
    let host = HidHost::with_backend(candidates, Box::new(HostBackend));
    let devices = m.discover(&host).map_err(|e| format!("{e:#}"))?;
    Ok(devices
        .into_iter()
        .map(|d| exp::Device::new(GuestDevice(RefCell::new(d))))
        .collect())
}

/// A device found by the module, exported as the `device` resource.
#[doc(hidden)]
pub struct GuestDevice(RefCell<Box<dyn core_api::Device>>);

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

impl exp::GuestDevice for GuestDevice {
    fn info(&self) -> wit::DeviceInfo {
        let d = self.0.borrow();
        let i = d.info();
        wit::DeviceInfo {
            id: i.id.clone(),
            name: i.name.clone(),
            manufacturer: i.manufacturer.clone(),
            kind: kind_to_wit(i.kind),
            usb_id: i.usb_id,
        }
    }

    fn battery(&self) -> Result<Option<wit::Battery>, String> {
        Ok(self
            .0
            .borrow_mut()
            .battery()
            .map_err(err)?
            .map(battery_to_wit))
    }

    fn has_events(&self) -> bool {
        self.0.borrow().has_events()
    }

    fn wait_event(&self, timeout_ms: i32) -> Result<Option<wit::DeviceEvent>, String> {
        let e = self.0.borrow_mut().wait_event(timeout_ms).map_err(err)?;
        Ok(e.and_then(|e| match e {
            core_api::DeviceEvent::Battery(b) => Some(wit::DeviceEvent::Battery(battery_to_wit(b))),
            core_api::DeviceEvent::Offline => Some(wit::DeviceEvent::Offline),
            core_api::DeviceEvent::Setting { id, value } => {
                value_to_wit(value).map(|v| wit::DeviceEvent::Setting((id.into(), v)))
            }
        }))
    }

    fn settings(&self) -> Vec<wit::Setting> {
        self.0
            .borrow()
            .settings()
            .into_iter()
            .filter_map(setting_to_wit)
            .collect()
    }

    fn watched(&self) -> Vec<String> {
        self.0
            .borrow()
            .watched()
            .iter()
            .map(|s| s.to_string())
            .collect()
    }

    fn get(&self, id: String) -> Result<wit::Value, String> {
        let v = self.0.borrow_mut().get(&id).map_err(err)?;
        value_to_wit(v).ok_or_else(|| NO_KEYMAPS.to_string())
    }

    fn set(&self, id: String, value: wit::Value) -> Result<(), String> {
        self.0
            .borrow_mut()
            .set(&id, value_from_wit(value))
            .map_err(err)
    }
}

fn kind_to_wit(k: core_api::DeviceKind) -> wit::DeviceKind {
    use core_api::DeviceKind as K;
    match k {
        K::Mouse => wit::DeviceKind::Mouse,
        K::Keyboard => wit::DeviceKind::Keyboard,
        K::Headset => wit::DeviceKind::Headset,
        K::Monitor => wit::DeviceKind::Monitor,
        K::Receiver => wit::DeviceKind::Receiver,
        K::Other => wit::DeviceKind::Other,
    }
}

fn battery_to_wit(b: core_api::Battery) -> wit::Battery {
    wit::Battery {
        percent: b.percent,
        charging: b.charging,
    }
}

/// `None` for keymaps and macros: the module interface (WIT 0.1.0) can't
/// carry them yet (PLAN.md Phase 8).
fn value_to_wit(v: core_api::Value) -> Option<wit::Value> {
    use core_api::Value as V;
    Some(match v {
        V::Int(i) => wit::Value::Int(i),
        V::Bool(b) => wit::Value::Boolean(b),
        V::Text(t) => wit::Value::Text(t),
        V::Color([r, g, b]) => wit::Value::Color(wit::Rgb { r, g, b }),
        V::Keymap(_) | V::Macros(_) => return None,
    })
}

const NO_KEYMAPS: &str = "keymaps and macros can't cross the module interface yet";

fn value_from_wit(v: wit::Value) -> core_api::Value {
    use core_api::Value as V;
    match v {
        wit::Value::Int(i) => V::Int(i),
        wit::Value::Boolean(b) => V::Bool(b),
        wit::Value::Text(t) => V::Text(t),
        wit::Value::Color(c) => V::Color([c.r, c.g, c.b]),
    }
}

thread_local! {
    /// Lighting roles of the settings described so far, by id.
    static ROLES: RefCell<Vec<(String, core_api::LightingRole)>> = const { RefCell::new(Vec::new()) };
}

/// The `lighting.roles` export: the roles of every setting described so far.
pub fn lighting_roles() -> Vec<(
    String,
    bindings::exports::openperiph::module::lighting::Role,
)> {
    use bindings::exports::openperiph::module::lighting::Role;
    ROLES.with(|r| {
        r.borrow()
            .iter()
            .map(|(id, role)| {
                let role = match role {
                    core_api::LightingRole::Effect => Role::Effect,
                    core_api::LightingRole::Color => Role::Color,
                    core_api::LightingRole::Brightness => Role::Brightness,
                };
                (id.clone(), role)
            })
            .collect()
    })
}

/// `None` for kinds WIT 0.1.0 doesn't have (keymaps, macros).
fn setting_to_wit(s: core_api::SettingDescriptor) -> Option<wit::Setting> {
    use core_api::SettingKind as K;
    if let Some(role) = s.lighting {
        ROLES.with(|r| {
            let mut r = r.borrow_mut();
            match r.iter_mut().find(|(id, _)| id == s.id) {
                Some(x) => x.1 = role,
                None => r.push((s.id.to_owned(), role)),
            }
        });
    }
    Some(wit::Setting {
        id: s.id.into(),
        label: s.label.into(),
        kind: match s.kind {
            K::Range { min, max, step } => wit::SettingKind::Range(wit::Range { min, max, step }),
            K::Toggle => wit::SettingKind::Toggle,
            K::Choice(o) => wit::SettingKind::Choice(o),
            K::Info => wit::SettingKind::Info,
            K::Color => wit::SettingKind::Color,
            K::Keymap(_) | K::Macro(_) => return None,
        },
        section: s.section.into(),
        order: s.order,
        unit: s.unit.map(Into::into),
        description: s.description.map(Into::into),
        advanced: s.advanced,
        icon: s.icon.map(Into::into),
        quick: s.quick,
        write_only: s.write_only,
        live: s.live,
        shown_when: s.shown_when.map(|w| wit::ShownWhen {
            setting: w.setting.into(),
            values: w.values.iter().map(|v| v.to_string()).collect(),
        }),
    })
}
