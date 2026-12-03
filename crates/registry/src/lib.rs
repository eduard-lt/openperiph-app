//! OpenPeriph's module registry (PLAN.md Phase 7).
//!
//! - [`module_toml`]: what a module is and which devices it may open.
//! - [`index`]: `index.json`, the list of modules the registry offers, and
//!   which of them fit the devices on this PC.
//! - [`verify`]: minisign signatures. CI in the registry repo signs every
//!   module and the index; the service checks a module's signature every
//!   time it loads it, not only when it is installed.
//! - [`fetch`] (feature `fetch`): downloading, used by the UI only. The
//!   service never touches the network.
//!
//! The registry is `github.com/eduard-lt/openperiph-modules`; its CI runs
//! this crate's `openperiph-registry` tool (feature `tool`).

pub mod index;
pub mod module_toml;
pub mod verify;

#[cfg(feature = "fetch")]
pub mod fetch;

pub use index::{Entry, Index, Interface, Tier};
pub use module_toml::{HidToml, ModuleToml, HOST_VERSION};
pub use verify::{Key, Signed};

/// Where the app looks for the registry. `OPENPERIPH_REGISTRY` overrides it
/// with another URL or a local folder (tests, mirrors, offline copies).
pub const INDEX_URL: &str =
    "https://github.com/eduard-lt/openperiph-modules/releases/latest/download/index.json";

/// The registry's public key (minisign). Its secret half is only in the
/// registry repo's Actions secrets and with the maintainer.
pub const PUBLIC_KEY: &str = "RWR+ELjgWBtMr38YL28EREu+wH/VJ/pF7wqES+tpOVxdv9Uluv0iNvSU";

/// Files in an installed module's folder.
pub mod files {
    pub const TOML: &str = "module.toml";
    pub const WASM: &str = "module.wasm";
    /// The registry's signature (a module from the registry).
    pub const SIGNATURE: &str = "module.minisig";
    /// The hash the user approved (a module installed from a file).
    pub const APPROVED: &str = "module.approved";
}
