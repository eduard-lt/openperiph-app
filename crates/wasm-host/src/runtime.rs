//! A WASM module as an ordinary [`Module`], and its devices as [`Device`]s.
//!
//! Each physical USB device (interfaces grouped by vendor, product and
//! serial) gets its own wasmtime store, so devices of one module run on their
//! own worker threads without waiting for each other. Devices found on the
//! same physical device (the slots of a wireless receiver) share its store.
//! A store lives as long as its devices; the compiled module lives as long as
//! any of its stores.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use openperiph_core::{
    Battery, Device, DeviceEvent, DeviceInfo, DeviceKind, HidCandidate, HidHost, HidTransport,
    LightingRole, Manifest, Module, SettingDescriptor, SettingKind, ShownWhen, Value,
};
use tracing::{debug, info, warn};
use wasmtime::component::{HasSelf, Linker, Resource, ResourceAny, ResourceTable};
use wasmtime::{Store, StoreLimits, StoreLimitsBuilder, UpdateDeadline};

use crate::engine::{self, Paused, Running};
use crate::intern;
use crate::storage::Storage;
use openperiph_registry::ModuleToml;

wasmtime::component::bindgen!({
    path: "../../wit",
    world: "periph-module-base",
    with: {
        "openperiph:module/hid.device-handle": HidHandle,
    },
});
type PeriphModule = PeriphModuleBase;
type PeriphModulePre<T> = PeriphModuleBasePre<T>;

/// The optional `lighting` export (wit/openperiph.wit), looked up on its own
/// so modules built before it keep loading.
mod lighting_ext {
    wasmtime::component::bindgen!({
        path: "../../wit",
        world: "lighting-roles",
    });
}
use lighting_ext::exports::openperiph::module::lighting::Role as WitRole;

use exports::openperiph::module::module as exp;

/// The core's view of a module.toml (strings interned for the process).
fn manifest_of(toml: &ModuleToml) -> Manifest {
    Manifest {
        id: intern::host(&toml.id),
        name: intern::host(&toml.name),
        description: intern::host(&toml.description),
        hid: toml.filters(),
        ddc: toml.ddc,
    }
}
use openperiph::module::types as wit;

/// Guest time one call may use before it is stopped.
pub const CALL_BUDGET: Duration = Duration::from_millis(500);
/// Longest single `sleep` a module gets.
pub const MAX_SLEEP_MS: u32 = 1000;
/// Longest single HID read wait a module gets.
pub const MAX_READ_WAIT_MS: i32 = 5000;
/// Largest report a module may read or write.
pub const MAX_REPORT: u32 = 4096;
/// Most HID handles one store may hold open.
pub const MAX_HANDLES: usize = 32;

/// An open HID interface, owned by the host on behalf of a module.
pub struct HidHandle(Box<dyn HidTransport>);

/// Per-store host state.
struct Ctx {
    module: &'static str,
    manifest: Arc<Manifest>,
    limits: StoreLimits,
    table: ResourceTable,
    handles: usize,
    /// The interfaces passed to `discover`, indexed by handle.
    granted: Vec<HidCandidate>,
    /// The HID host, only while `discover` runs.
    discovering: Option<HostRef>,
    storage: Arc<Storage>,
    call_start: Instant,
    host_time: Duration,
}

/// A borrowed [`HidHost`] for the length of one `discover` call.
struct HostRef(*const HidHost);
// SAFETY: set and cleared on the thread that calls `discover`, within that
// call; the store never leaves that thread while it is set.
unsafe impl Send for HostRef {}

impl Ctx {
    /// Time spent in host calls doesn't count against the CPU budget.
    fn host<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let _paused = Paused::start();
        let t = Instant::now();
        let r = f(self);
        self.host_time += t.elapsed();
        r
    }
}

impl openperiph::module::types::Host for Ctx {}

impl openperiph::module::hid::Host for Ctx {
    fn open(&mut self, handle: u32) -> Result<Resource<HidHandle>, String> {
        self.host(|c| {
            let Some(host) = &c.discovering else {
                return Err("devices can only be opened while discovering".into());
            };
            let Some(cand) = c.granted.get(handle as usize) else {
                warn!(
                    module = c.module,
                    handle, "module tried to open a device it wasn't given"
                );
                return Err(format!("no permission for HID handle {handle}"));
            };
            if c.handles >= MAX_HANDLES {
                return Err(format!("at most {MAX_HANDLES} open handles"));
            }
            // SAFETY: see `HostRef`.
            let host = unsafe { &*host.0 };
            let t = host
                .open_for(&c.manifest, cand)
                .map_err(|e| format!("{e:#}"))?;
            c.handles += 1;
            c.table.push(HidHandle(t)).map_err(|e| e.to_string())
        })
    }
}

fn handle<'a>(c: &'a mut Ctx, h: &Resource<HidHandle>) -> Result<&'a mut HidHandle, String> {
    c.table.get_mut(h).map_err(|e| e.to_string())
}

fn err(e: anyhow::Error) -> String {
    format!("{e:#}")
}

impl openperiph::module::hid::HostDeviceHandle for Ctx {
    fn write(&mut self, h: Resource<HidHandle>, data: Vec<u8>) -> Result<u32, String> {
        if data.len() > MAX_REPORT as usize {
            return Err(format!("reports are at most {MAX_REPORT} bytes"));
        }
        self.host(|c| Ok(handle(c, &h)?.0.write(&data).map_err(err)? as u32))
    }

    fn read_timeout(
        &mut self,
        h: Resource<HidHandle>,
        max_len: u32,
        timeout_ms: i32,
    ) -> Result<Vec<u8>, String> {
        // hidapi blocks forever on a negative timeout; never give a module that.
        let timeout = timeout_ms.clamp(0, MAX_READ_WAIT_MS);
        let mut buf = vec![0u8; max_len.min(MAX_REPORT) as usize];
        self.host(|c| {
            let n = handle(c, &h)?
                .0
                .read_timeout(&mut buf, timeout)
                .map_err(err)?;
            buf.truncate(n);
            Ok(buf)
        })
    }

    fn send_feature_report(&mut self, h: Resource<HidHandle>, data: Vec<u8>) -> Result<(), String> {
        if data.len() > MAX_REPORT as usize {
            return Err(format!("reports are at most {MAX_REPORT} bytes"));
        }
        self.host(|c| handle(c, &h)?.0.send_feature_report(&data).map_err(err))
    }

    fn get_feature_report(
        &mut self,
        h: Resource<HidHandle>,
        report_id: u8,
        max_len: u32,
    ) -> Result<Vec<u8>, String> {
        let mut buf = vec![0u8; max_len.clamp(1, MAX_REPORT) as usize];
        buf[0] = report_id;
        self.host(|c| {
            let n = handle(c, &h)?.0.get_feature_report(&mut buf).map_err(err)?;
            buf.truncate(n);
            Ok(buf)
        })
    }

    fn drop(&mut self, h: Resource<HidHandle>) -> wasmtime::Result<()> {
        self.table.delete(h)?;
        self.handles = self.handles.saturating_sub(1);
        Ok(())
    }
}

impl openperiph::module::host::Host for Ctx {
    fn log(&mut self, level: openperiph::module::host::Level, message: String) {
        use openperiph::module::host::Level;
        let msg: String = message.chars().take(1000).collect();
        let m = self.module;
        match level {
            Level::Error | Level::Warn => warn!(module = m, "{msg}"),
            Level::Info => info!(module = m, "{msg}"),
            Level::Debug => debug!(module = m, "{msg}"),
        }
    }

    fn now(&mut self) -> u64 {
        static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
        START.get_or_init(Instant::now).elapsed().as_millis() as u64
    }

    fn sleep(&mut self, ms: u32) {
        let ms = ms.min(MAX_SLEEP_MS);
        self.host(|_| std::thread::sleep(Duration::from_millis(ms as u64)));
    }
}

impl openperiph::module::storage::Host for Ctx {
    fn get(&mut self, key: String) -> Option<Vec<u8>> {
        self.storage.get(&key)
    }

    fn set(&mut self, key: String, value: Vec<u8>) -> Result<(), String> {
        self.host(|c| c.storage.set(&key, value).map_err(err))
    }

    fn remove(&mut self, key: String) {
        let _ = self.host(|c| c.storage.remove(&key));
    }
}

// ---------------------------------------------------------------------------
// Modules
// ---------------------------------------------------------------------------

/// The compiled module, shared by its stores.
struct Loaded {
    pre: PeriphModulePre<Ctx>,
    /// The module exports lighting roles.
    lighting: Option<lighting_ext::LightingRolesIndices>,
}

/// A module installed as `module.toml` + `module.wasm`.
pub struct WasmModule {
    toml: ModuleToml,
    manifest: Arc<Manifest>,
    wasm: PathBuf,
    /// sha256 (hex) the `.wasm` must have when it is loaded: the one whose
    /// signature or approval was checked.
    pinned: Option<String>,
    cache_dir: Option<PathBuf>,
    storage: Arc<Storage>,
    loaded: Mutex<Weak<Loaded>>,
}

/// Where the host keeps compiled modules and module storage.
#[derive(Debug, Clone, Default)]
pub struct DataDirs {
    /// Compiled modules (`.cwasm`); `None` compiles every time.
    pub cache: Option<PathBuf>,
    /// `<id>.json` storage per module; `None` keeps it in memory.
    pub storage: Option<PathBuf>,
}

impl WasmModule {
    /// Read `dir/module.toml`; `dir/module.wasm` is loaded only when one of
    /// the module's devices is present.
    pub fn open(dir: &Path, data: &DataDirs) -> Result<Self> {
        let text = std::fs::read_to_string(dir.join("module.toml"))
            .with_context(|| format!("reading {}", dir.join("module.toml").display()))?;
        let toml = ModuleToml::parse(&text)?;
        let wasm = dir.join("module.wasm");
        if !wasm.is_file() {
            bail!("{} is missing", wasm.display());
        }
        Ok(Self::new(toml, wasm, data))
    }

    pub fn new(toml: ModuleToml, wasm: PathBuf, data: &DataDirs) -> Self {
        let storage = Storage::new(
            data.storage
                .as_ref()
                .map(|d| d.join(format!("{}.json", toml.id))),
        );
        Self {
            manifest: Arc::new(manifest_of(&toml)),
            toml,
            wasm,
            pinned: None,
            cache_dir: data.cache.clone(),
            storage: Arc::new(storage),
            loaded: Mutex::new(Weak::new()),
        }
    }

    /// Load the `.wasm` only if its sha256 (hex) is still `sha256`, the hash
    /// that was checked when the module was opened; a file changed since is
    /// refused rather than run.
    pub fn pinned(mut self, sha256: String) -> Self {
        self.pinned = Some(sha256);
        self
    }

    pub fn toml(&self) -> &ModuleToml {
        &self.toml
    }

    /// Whether the compiled module is in memory (some device of it is open).
    pub fn is_loaded(&self) -> bool {
        self.loaded
            .lock()
            .map(|w| w.strong_count() > 0)
            .unwrap_or(false)
    }

    fn load(&self) -> Result<Arc<Loaded>> {
        let mut slot = self.loaded.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(l) = slot.upgrade() {
            return Ok(l);
        }
        let t = Instant::now();
        let bytes = std::fs::read(&self.wasm)
            .with_context(|| format!("reading {}", self.wasm.display()))?;
        if let Some(want) = &self.pinned {
            if &openperiph_registry::verify::sha256_hex(&bytes) != want {
                bail!(
                    "module '{}' changed since it was checked; it won't be run until it is installed again",
                    self.toml.id
                );
            }
        }
        let component = engine::component(&bytes, self.cache_dir.as_deref())
            .with_context(|| format!("compiling module '{}'", self.toml.id))?;
        let mut linker: Linker<Ctx> = Linker::new(engine::engine());
        PeriphModule::add_to_linker::<Ctx, HasSelf<Ctx>>(&mut linker, |c| c)?;
        define_wasi_basics(&mut linker, &component)?;
        // Anything else the module imports (WASI from Rust's std) traps if
        // called: no files, environment, clocks or network.
        linker.define_unknown_imports_as_traps(&component)?;
        let pre = PeriphModulePre::new(linker.instantiate_pre(&component)?)?;
        let lighting = lighting_ext::LightingRolesIndices::new(pre.instance_pre()).ok();
        info!(module = %self.toml.id, ms = t.elapsed().as_millis() as u64, "module loaded");
        let l = Arc::new(Loaded { pre, lighting });
        *slot = Arc::downgrade(&l);
        Ok(l)
    }

    fn discover_group(
        &self,
        host: &HidHost,
        group: Vec<HidCandidate>,
    ) -> Result<Vec<Box<dyn Device>>> {
        let loaded = self.load()?;
        let ctx = Ctx {
            module: self.manifest.id,
            manifest: self.manifest.clone(),
            limits: StoreLimitsBuilder::new()
                .memory_size(engine::MEMORY_CAP)
                .table_elements(10_000)
                .instances(32)
                .tables(32)
                .memories(4)
                .trap_on_grow_failure(true)
                .build(),
            table: ResourceTable::new(),
            handles: 0,
            granted: group.clone(),
            discovering: None,
            storage: self.storage.clone(),
            call_start: Instant::now(),
            host_time: Duration::ZERO,
        };
        let mut store = Store::new(engine::engine(), ctx);
        store.limiter(|c| &mut c.limits);
        store.epoch_deadline_callback(|ctx| {
            let c = ctx.data();
            let used = c.call_start.elapsed().saturating_sub(c.host_time);
            if used > CALL_BUDGET {
                return Err(wasmtime::Error::msg(format!(
                    "module '{}' used more than {} ms of CPU in one call",
                    c.module,
                    CALL_BUDGET.as_millis()
                )));
            }
            Ok(UpdateDeadline::Continue(1))
        });
        let mut group_store = Group {
            store,
            inst: None,
            lighting: None,
            loaded,
            dead: None,
        };
        let instance = {
            let g = &mut group_store;
            begin_call(&mut g.store);
            let _running = Running::start();
            let raw = g.loaded.pre.instance_pre().instantiate(&mut g.store)?;
            g.lighting = match &g.loaded.lighting {
                Some(ix) => Some(ix.load(&mut g.store, &raw)?),
                None => None,
            };
            PeriphModule::new(&mut g.store, &raw)?
        };
        group_store.inst = Some(instance);

        let id =
            group_store.call(|store, inst| inst.openperiph_module_module().call_manifest(store))?;
        if id.id != self.toml.id {
            bail!(
                "module.wasm says it is '{}', module.toml says '{}'",
                id.id,
                self.toml.id
            );
        }

        let candidates: Vec<wit::HidCandidate> = group
            .iter()
            .enumerate()
            .map(|(i, c)| wit::HidCandidate {
                handle: i as u32,
                vendor_id: c.vendor_id,
                product_id: c.product_id,
                usage_page: c.usage_page,
                usage: c.usage,
                interface_number: c.interface_number,
                manufacturer: c.manufacturer.clone(),
                product: c.product.clone(),
                serial: c.serial.clone(),
            })
            .collect();
        group_store.store.data_mut().discovering = Some(HostRef(host));
        let found = group_store.call(|store, inst| {
            inst.openperiph_module_module()
                .call_discover(store, &candidates)
        });
        group_store.store.data_mut().discovering = None;
        let found = found?.map_err(|e| anyhow!(e))?;

        let group = Arc::new(Mutex::new(group_store));
        let mut out: Vec<Box<dyn Device>> = Vec::new();
        for res in found {
            match WasmDevice::new(group.clone(), res, &self.manifest) {
                Ok(d) => out.push(Box::new(d)),
                Err(e) => warn!(module = %self.toml.id, "device dropped: {e:#}"),
            }
        }
        Ok(out)
    }
}

/// The few WASI functions Rust's std calls on its own, answered harmlessly:
/// `HashMap` seeds itself from `wasi:random/insecure-seed`, and errors look
/// at the environment (`RUST_BACKTRACE`), which modules see as empty.
/// Everything else in WASI traps (see `load`).
fn define_wasi_basics(
    linker: &mut Linker<Ctx>,
    component: &wasmtime::component::Component,
) -> Result<()> {
    let engine = engine::engine();
    let names: Vec<String> = component
        .component_type()
        .imports(engine)
        .map(|(name, _)| name.to_string())
        .collect();
    for name in names {
        if name.starts_with("wasi:random/insecure-seed@") {
            linker
                .instance(&name)?
                .func_wrap("insecure-seed", |_, (): ()| {
                    use std::hash::{BuildHasher, RandomState};
                    let s = RandomState::new();
                    Ok(((s.hash_one(1u8), s.hash_one(2u8)),))
                })?;
        } else if name.starts_with("wasi:cli/environment@") {
            let mut i = linker.instance(&name)?;
            i.func_wrap("get-environment", |_, (): ()| {
                Ok((Vec::<(String, String)>::new(),))
            })?;
            i.func_wrap("get-arguments", |_, (): ()| Ok((Vec::<String>::new(),)))?;
            i.func_wrap("initial-cwd", |_, (): ()| Ok((None::<String>,)))?;
        }
    }
    Ok(())
}

/// Group candidates by physical USB device.
fn groups(candidates: Vec<HidCandidate>) -> Vec<Vec<HidCandidate>> {
    let mut by: BTreeMap<(u16, u16, Option<String>), Vec<HidCandidate>> = BTreeMap::new();
    for c in candidates {
        by.entry((c.vendor_id, c.product_id, c.serial.clone()))
            .or_default()
            .push(c);
    }
    by.into_values().collect()
}

impl Module for WasmModule {
    fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    fn discover(&self, host: &HidHost) -> Result<Vec<Box<dyn Device>>> {
        let ours: Vec<HidCandidate> = host.candidates_for(&self.manifest).cloned().collect();
        let mut out = Vec::new();
        // Nothing present: the module is not even compiled.
        for group in groups(ours) {
            let (vid, pid) = (group[0].vendor_id, group[0].product_id);
            match self.discover_group(host, group) {
                Ok(d) => out.extend(d),
                Err(e) => {
                    warn!(module = %self.toml.id, "discover on {vid:04x}:{pid:04x} failed: {e:#}")
                }
            }
        }
        Ok(out)
    }
}

// ---------------------------------------------------------------------------
// Devices
// ---------------------------------------------------------------------------

struct Group {
    store: Store<Ctx>,
    inst: Option<PeriphModule>,
    /// The optional lighting export, if the module has it.
    lighting: Option<lighting_ext::LightingRoles>,
    /// Keeps the compiled module while this store lives.
    loaded: Arc<Loaded>,
    /// Why the store stopped (a trap); every later call fails with it.
    dead: Option<String>,
}

fn begin_call(store: &mut Store<Ctx>) {
    let c = store.data_mut();
    c.call_start = Instant::now();
    c.host_time = Duration::ZERO;
    store.set_epoch_deadline(1);
}

impl Group {
    /// Call into the guest. A trap stops this store for good.
    fn call<R>(
        &mut self,
        f: impl FnOnce(&mut Store<Ctx>, &PeriphModule) -> wasmtime::Result<R>,
    ) -> Result<R> {
        if let Some(why) = &self.dead {
            bail!("module stopped: {why}");
        }
        let Some(inst) = &self.inst else {
            bail!("module not instantiated");
        };
        begin_call(&mut self.store);
        let r = {
            let _running = Running::start();
            f(&mut self.store, inst)
        };
        r.map_err(|e| {
            let why = format!("{e:#}");
            warn!(module = self.store.data().module, "module stopped: {why}");
            self.dead = Some(why);
            anyhow::Error::from(e)
        })
    }
}

impl Group {
    /// Lighting roles by setting id; empty for modules without them.
    fn lighting_roles(&mut self) -> Result<Vec<(String, LightingRole)>> {
        let Some(l) = self.lighting.take() else {
            return Ok(Vec::new());
        };
        let r = self.call(|s, _| l.openperiph_module_lighting().call_roles(s));
        self.lighting = Some(l);
        Ok(r?
            .into_iter()
            .map(|(id, r)| {
                let role = match r {
                    WitRole::Effect => LightingRole::Effect,
                    WitRole::Color => LightingRole::Color,
                    WitRole::Brightness => LightingRole::Brightness,
                };
                (id, role)
            })
            .collect())
    }
}

pub struct WasmDevice {
    group: Arc<Mutex<Group>>,
    res: ResourceAny,
    info: DeviceInfo,
    has_events: bool,
    watched: &'static [&'static str],
    module: &'static str,
}

impl WasmDevice {
    fn new(group: Arc<Mutex<Group>>, res: ResourceAny, manifest: &Manifest) -> Result<Self> {
        let module = manifest.id;
        let mut g = group.lock().unwrap_or_else(|e| e.into_inner());
        let wi = g.call(|s, i| i.openperiph_module_module().device().call_info(s, res))?;
        let has_events = g.call(|s, i| {
            i.openperiph_module_module()
                .device()
                .call_has_events(s, res)
        })?;
        let watched = g.call(|s, i| i.openperiph_module_module().device().call_watched(s, res))?;
        drop(g);
        let info = DeviceInfo {
            id: wi.id,
            name: wi.name,
            manufacturer: wi.manufacturer,
            kind: match wi.kind {
                wit::DeviceKind::Mouse => DeviceKind::Mouse,
                wit::DeviceKind::Keyboard => DeviceKind::Keyboard,
                wit::DeviceKind::Headset => DeviceKind::Headset,
                wit::DeviceKind::Monitor => DeviceKind::Monitor,
                wit::DeviceKind::Receiver => DeviceKind::Receiver,
                wit::DeviceKind::Other => DeviceKind::Other,
            },
            module,
            usb_id: wi.usb_id,
        };
        // Ids are what profiles are saved under; a module may not use
        // another module's. `logitech-hidpp` devices are `logitech:…`.
        let prefix = info.id.split(':').next().unwrap_or("");
        if info.id.len() > 200 || (prefix != module && Some(prefix) != module.split('-').next()) {
            bail!("device id '{}' must start with '{module}:'", info.id);
        }
        Ok(Self {
            group,
            res,
            info,
            has_events,
            watched: intern::list(module, &watched)?,
            module,
        })
    }

    fn call<R>(
        &self,
        f: impl FnOnce(&mut Store<Ctx>, exp::GuestDevice<'_>, ResourceAny) -> wasmtime::Result<R>,
    ) -> Result<R> {
        let mut g = self.group.lock().unwrap_or_else(|e| e.into_inner());
        let res = self.res;
        g.call(|s, i| f(s, i.openperiph_module_module().device(), res))
    }
}

impl Drop for WasmDevice {
    fn drop(&mut self) {
        let mut g = self.group.lock().unwrap_or_else(|e| e.into_inner());
        if g.dead.is_none() {
            begin_call(&mut g.store);
            let _running = Running::start();
            let _ = self.res.resource_drop(&mut g.store);
        }
    }
}

fn battery(b: wit::Battery) -> Battery {
    Battery {
        percent: b.percent.min(100),
        charging: b.charging,
    }
}

fn value_from(v: wit::Value) -> Value {
    match v {
        wit::Value::Int(i) => Value::Int(i),
        wit::Value::Boolean(b) => Value::Bool(b),
        wit::Value::Text(t) => Value::Text(t),
        wit::Value::Color(c) => Value::Color([c.r, c.g, c.b]),
    }
}

fn value_to(v: &Value) -> Result<wit::Value> {
    Ok(match v {
        Value::Int(i) => wit::Value::Int(*i),
        Value::Bool(b) => wit::Value::Boolean(*b),
        Value::Text(t) => wit::Value::Text(t.clone()),
        Value::Color([r, g, b]) => wit::Value::Color(wit::Rgb {
            r: *r,
            g: *g,
            b: *b,
        }),
        // The module interface (WIT 0.1.0) has no keymaps or macros yet.
        Value::Keymap(_) | Value::Macros(_) => {
            bail!("WASM modules can't take keymaps or macros yet")
        }
    })
}

fn setting_from(module: &str, s: wit::Setting) -> Result<SettingDescriptor> {
    let i = |t: &str| intern::module(module, t);
    let opt = |t: &Option<String>| t.as_deref().map(|t| intern::module(module, t)).transpose();
    let kind = match s.kind {
        wit::SettingKind::Range(r) => {
            if r.min > r.max || r.step < 1 {
                bail!("setting '{}' has a bad range", s.id);
            }
            SettingKind::Range {
                min: r.min,
                max: r.max,
                step: r.step,
            }
        }
        wit::SettingKind::Toggle => SettingKind::Toggle,
        wit::SettingKind::Choice(o) => SettingKind::Choice(o),
        wit::SettingKind::Info => SettingKind::Info,
        wit::SettingKind::Color => SettingKind::Color,
    };
    let mut d = SettingDescriptor::new(i(&s.id)?, i(&s.label)?, kind);
    d.section = i(&s.section)?;
    d.order = s.order;
    d.unit = opt(&s.unit)?;
    d.description = opt(&s.description)?;
    d.advanced = s.advanced;
    d.icon = opt(&s.icon)?;
    d.quick = s.quick;
    d.write_only = s.write_only;
    d.live = s.live;
    d.shown_when = match s.shown_when {
        Some(w) => Some(ShownWhen {
            setting: i(&w.setting)?,
            values: intern::list(module, &w.values)?,
        }),
        None => None,
    };
    Ok(d)
}

impl Device for WasmDevice {
    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn battery(&mut self) -> Result<Option<Battery>> {
        let r = self.call(|s, d, r| d.call_battery(s, r))?;
        Ok(r.map_err(|e| anyhow!(e))?.map(battery))
    }

    fn has_events(&self) -> bool {
        self.has_events
    }

    fn wait_event(&mut self, timeout_ms: i32) -> Result<Option<DeviceEvent>> {
        let r = self.call(|s, d, r| d.call_wait_event(s, r, timeout_ms))?;
        Ok(match r.map_err(|e| anyhow!(e))? {
            None => None,
            Some(wit::DeviceEvent::Battery(b)) => Some(DeviceEvent::Battery(battery(b))),
            Some(wit::DeviceEvent::Offline) => Some(DeviceEvent::Offline),
            Some(wit::DeviceEvent::Setting((id, v))) => Some(DeviceEvent::Setting {
                id: intern::module(self.module, &id)?,
                value: value_from(v),
            }),
        })
    }

    fn settings(&self) -> Vec<SettingDescriptor> {
        let r = self.call(|s, d, r| d.call_settings(s, r)).and_then(|list| {
            let mut out = list
                .into_iter()
                .map(|s| setting_from(self.module, s))
                .collect::<Result<Vec<_>>>()?;
            let roles = self
                .group
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .lighting_roles()?;
            // Built before lighting roles: work them out from the settings.
            let roles = if roles.is_empty() {
                openperiph_core::lighting::infer_roles(&out)
                    .into_iter()
                    .map(|(id, r)| (id.to_owned(), r))
                    .collect()
            } else {
                roles
            };
            for d in &mut out {
                d.lighting = roles.iter().find(|(id, _)| id == d.id).map(|r| r.1);
            }
            Ok(out)
        });
        match r {
            Ok(v) => v,
            Err(e) => {
                warn!(device = %self.info.id, "settings unavailable: {e:#}");
                Vec::new()
            }
        }
    }

    fn watched(&self) -> &'static [&'static str] {
        self.watched
    }

    fn get(&mut self, id: &str) -> Result<Value> {
        let r = self.call(|s, d, r| d.call_get(s, r, id))?;
        Ok(value_from(r.map_err(|e| anyhow!(e))?))
    }

    fn set(&mut self, id: &str, value: Value) -> Result<()> {
        let v = value_to(&value)?;
        let r = self.call(|s, d, r| d.call_set(s, r, id, &v))?;
        r.map_err(|e| anyhow!(e))
    }
}

#[cfg(test)]
mod fuzz;
