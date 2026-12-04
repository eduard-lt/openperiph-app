//! The modules OpenPeriph runs. Shared by the CLI and the service so both
//! always see the same devices:
//!
//! - built-in Rust modules (VIA, DDC/CI, generic HID battery), chosen by
//!   cargo features;
//! - vendor modules as WebAssembly components (`wasm` feature), each a
//!   folder with `module.toml` and `module.wasm`:
//!   - **installed** in `<config dir>\modules\<id>\`, from the registry
//!     (with the registry's signature, `module.minisig`) or from a file
//!     (with the hashes the user approved, `module.approved`). Both are
//!     checked every time the module is loaded; anything else is refused.
//!   - **bundled** in `<exe dir>\modules\<id>\`, shipped with the app
//!     itself (development builds; trusted like the app's own files). An
//!     installed module wins over a bundled one with the same id.

use std::path::PathBuf;

use openperiph_core::Module;

#[cfg(feature = "wasm")]
pub mod store;

/// Where WASM modules and their data live.
#[derive(Debug, Clone, Default)]
pub struct ModuleDirs {
    /// Folders of modules shipped with the app (trusted).
    pub bundled: Vec<PathBuf>,
    /// The folder modules are installed into (checked on every load).
    pub installed: Option<PathBuf>,
    /// Compiled-module cache.
    pub cache: Option<PathBuf>,
    /// Module key-value storage.
    pub storage: Option<PathBuf>,
    /// VIA keyboard definitions (`<vvvv>-<pppp>.json`).
    pub keyboards: Option<PathBuf>,
    /// Keymap backups, one folder per device.
    pub backups: Option<PathBuf>,
}

impl ModuleDirs {
    /// The standard places (see the crate docs). `OPENPERIPH_HOME` moves the
    /// config and data dirs, like it does for the rest of OpenPeriph.
    pub fn detect() -> Self {
        let bundled = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|d| d.join("modules")))
            .into_iter()
            .collect();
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
        Self {
            bundled,
            installed: config.as_ref().map(|c| c.join("modules")),
            cache: local.map(|l| l.join("cache").join("modules")),
            storage: config.as_ref().map(|c| c.join("module-data")),
            keyboards: config.as_ref().map(|c| c.join("keyboards")),
            backups: config.map(|c| c.join("backups")),
        }
    }
}

/// Where a module comes from, and so how far it is trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Compiled into OpenPeriph.
    BuiltIn,
    /// Shipped next to the app (`<exe dir>\modules`).
    Bundled,
    /// From the registry, reviewed by the maintainers.
    Verified,
    /// From the registry, not reviewed.
    Community,
    /// Installed by the user from a file, unsigned.
    File,
}

impl Origin {
    /// For clients: "built-in", "bundled", "verified", "community", "file".
    pub fn as_str(self) -> &'static str {
        match self {
            Origin::BuiltIn => "built-in",
            Origin::Bundled => "bundled",
            Origin::Verified => "verified",
            Origin::Community => "community",
            Origin::File => "file",
        }
    }

    /// Whether the user can remove it (only what they installed).
    pub fn removable(self) -> bool {
        matches!(self, Origin::Verified | Origin::Community | Origin::File)
    }
}

/// A module and what is known about where it came from.
pub struct Found {
    pub module: Box<dyn Module>,
    pub version: String,
    pub origin: Origin,
}

/// Ids of the built-in modules; no WASM module may take one.
pub const BUILT_IN: &[&str] = &["via", "ddc", "hid-battery"];

/// The VIA module's files, if both folders are known.
#[cfg(feature = "via")]
pub fn via_store(dirs: &ModuleDirs) -> Option<via::Store> {
    Some(via::Store {
        keyboards: dirs.keyboards.clone()?,
        backups: dirs.backups.clone()?,
    })
}

#[cfg(feature = "ddc")]
pub use openperiph_module_ddc as ddc;
#[cfg(feature = "via")]
pub use openperiph_module_via as via;

/// Every module, in discovery order (the CLI's view).
pub fn modules() -> Vec<Box<dyn Module>> {
    let mut v: Vec<Box<dyn Module>> = Vec::new();
    #[cfg(feature = "wasm")]
    v.extend(
        store::wasm_modules(&ModuleDirs::detect())
            .into_iter()
            .map(|f| f.module),
    );
    v.extend(builtin_modules());
    v
}

/// The modules compiled into OpenPeriph. They come after the WASM modules
/// in discovery, so a device with its own module is listed before the
/// generic battery reader.
pub fn builtin_modules() -> Vec<Box<dyn Module>> {
    builtin_modules_in(&ModuleDirs::detect())
}

/// [`builtin_modules`] with their files in `dirs` (VIA definitions and
/// keymap backups).
// Entries depend on cargo features, so the vec can't be built with `vec![]`.
#[allow(unused_mut, clippy::vec_init_then_push, unused_variables)]
pub fn builtin_modules_in(dirs: &ModuleDirs) -> Vec<Box<dyn Module>> {
    let mut v: Vec<Box<dyn Module>> = Vec::new();
    #[cfg(feature = "via")]
    v.push(Box::new(openperiph_module_via::ViaModule::with_store(
        via_store(dirs),
    )));
    #[cfg(feature = "ddc")]
    v.push(Box::new(openperiph_module_ddc::DdcModule::default()));
    #[cfg(feature = "hid-battery")]
    v.push(Box::new(
        openperiph_module_hid_battery::HidBatteryModule::default(),
    ));
    v
}
