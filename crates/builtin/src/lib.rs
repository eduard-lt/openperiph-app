//! The modules OpenPeriph runs. Shared by the CLI and the service so both
//! always see the same devices:
//!
//! - built-in Rust modules (VIA, DDC/CI, generic HID battery), chosen by
//!   cargo features;
//! - vendor modules installed as WebAssembly components (`wasm` feature),
//!   each a folder with `module.toml` and `module.wasm` in
//!   `<exe dir>\modules\` (bundled) or `<config dir>\modules\` (installed;
//!   wins over a bundled module with the same id).

use std::path::PathBuf;

use openperiph_core::Module;

/// Where WASM modules and their data live.
#[derive(Debug, Clone, Default)]
pub struct ModuleDirs {
    /// Folders searched for `<id>/module.toml`, later ones winning.
    pub search: Vec<PathBuf>,
    /// Compiled-module cache.
    pub cache: Option<PathBuf>,
    /// Module key-value storage.
    pub storage: Option<PathBuf>,
}

impl ModuleDirs {
    /// The standard places (see the crate docs). `OPENPERIPH_HOME` moves the
    /// config and data dirs, like it does for the rest of OpenPeriph.
    pub fn detect() -> Self {
        let mut search = Vec::new();
        if let Some(exe_dir) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Into::into))
        {
            let exe_dir: PathBuf = exe_dir;
            search.push(exe_dir.join("modules"));
        }
        let (config, local) = match std::env::var_os("OPENPERIPH_HOME") {
            Some(home) => (Some(PathBuf::from(&home)), Some(PathBuf::from(home))),
            #[cfg(feature = "wasm")]
            None => (
                dirs::config_dir().map(|d| d.join("OpenPeriph")),
                dirs::data_local_dir().map(|d| d.join("OpenPeriph")),
            ),
            #[cfg(not(feature = "wasm"))]
            None => (None, None),
        };
        if let Some(c) = &config {
            search.push(c.join("modules"));
        }
        Self {
            search,
            cache: local.map(|l| l.join("cache").join("modules")),
            storage: config.map(|c| c.join("module-data")),
        }
    }
}

/// Every module, in discovery order: vendor (WASM) modules first so a device
/// with its own module is listed before the generic battery reader.
pub fn modules() -> Vec<Box<dyn Module>> {
    modules_in(&ModuleDirs::detect())
}

// Entries depend on cargo features, so the vec can't be built with `vec![]`.
#[allow(unused_mut, unused_variables, clippy::vec_init_then_push)]
pub fn modules_in(dirs: &ModuleDirs) -> Vec<Box<dyn Module>> {
    let mut v: Vec<Box<dyn Module>> = Vec::new();
    #[cfg(feature = "wasm")]
    v.extend(wasm_modules(dirs));
    #[cfg(feature = "via")]
    v.push(Box::new(openperiph_module_via::ViaModule::default()));
    #[cfg(feature = "ddc")]
    v.push(Box::new(openperiph_module_ddc::DdcModule::default()));
    #[cfg(feature = "hid-battery")]
    v.push(Box::new(
        openperiph_module_hid_battery::HidBatteryModule::default(),
    ));
    v
}

/// The WASM modules found in `dirs.search`. Only `module.toml` is read here;
/// a module's code is loaded when one of its devices shows up.
#[cfg(feature = "wasm")]
pub fn wasm_modules(dirs: &ModuleDirs) -> Vec<Box<dyn Module>> {
    use std::collections::BTreeMap;

    use openperiph_wasm_host::{DataDirs, WasmModule};

    let data = DataDirs {
        cache: dirs.cache.clone(),
        storage: dirs.storage.clone(),
    };
    let mut by_id: BTreeMap<String, WasmModule> = BTreeMap::new();
    for dir in &dirs.search {
        let Ok(entries) = std::fs::read_dir(dir) else {
            continue;
        };
        let mut found: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.join("module.toml").is_file())
            .collect();
        found.sort();
        for path in found {
            match WasmModule::open(&path, &data) {
                Ok(m) => {
                    by_id.insert(m.toml().id.clone(), m);
                }
                Err(e) => tracing::warn!("skipping module {}: {e:#}", path.display()),
            }
        }
    }
    // Built-in ids can't be taken over by a WASM module.
    const BUILT_IN: &[&str] = &["via", "ddc", "hid-battery"];
    by_id
        .into_values()
        .filter(|m| !BUILT_IN.contains(&m.toml().id.as_str()))
        .map(|m| Box::new(m) as Box<dyn Module>)
        .collect()
}
