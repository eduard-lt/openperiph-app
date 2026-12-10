//! Build an OpenPeriph module as a WebAssembly component.
//!
//! A module is an ordinary [`openperiph_core::Module`]: the same code runs
//! natively in tests and inside the host's sandbox. This crate is the glue for
//! the sandbox. It gives the module an [`HidHost`] whose handles are opened by
//! the host (which checks them against `module.toml`), and exports the module
//! through the interface in `wit/openperiph.wit`:
//!
//! ```ignore
//! #[cfg(target_arch = "wasm32")]
//! openperiph_module_sdk::export_module!(MyModule);
//! ```
//!
//! `MyModule` must implement `Module + Default`. Build with
//! `cargo build --release --target wasm32-wasip2`.

#[cfg(target_arch = "wasm32")]
mod guest;

#[cfg(target_arch = "wasm32")]
pub use guest::*;

/// Export a module type (`Module + Default`) as the component's `module`
/// interface. Use once, in the module's crate, on `wasm32` only.
#[macro_export]
macro_rules! export_module {
    ($module:ty) => {
        #[doc(hidden)]
        pub struct __OpenPeriphExport;

        impl $crate::bindings::exports::openperiph::module::module::Guest for __OpenPeriphExport {
            type Device = $crate::GuestDevice;

            fn manifest() -> $crate::bindings::openperiph::module::types::ModuleManifest {
                $crate::manifest_of(&<$module as ::core::default::Default>::default())
            }

            fn discover(
                candidates: ::std::vec::Vec<$crate::bindings::openperiph::module::types::HidCandidate>,
            ) -> ::core::result::Result<
                ::std::vec::Vec<$crate::bindings::exports::openperiph::module::module::Device>,
                ::std::string::String,
            > {
                $crate::discover_with(&<$module as ::core::default::Default>::default(), candidates)
            }
        }

        impl $crate::bindings::exports::openperiph::module::lighting::Guest for __OpenPeriphExport {
            fn roles() -> ::std::vec::Vec<(
                ::std::string::String,
                $crate::bindings::exports::openperiph::module::lighting::Role,
            )> {
                $crate::lighting_roles()
            }
        }

        $crate::bindings::__export_periph_module!(__OpenPeriphExport with_types_in $crate::bindings);
    };
}
