//! Runs OpenPeriph modules built as WebAssembly components (PLAN.md Phase 6,
//! D7). The interface is `wit/openperiph.wit`; a module is a directory with
//! `module.toml` (identity and HID permission) and `module.wasm`.
//!
//! - A module only sees, and can only open, the HID interfaces its
//!   `module.toml` filters allow, and only while `discover` runs.
//! - Each physical device gets its own store with a [`engine::MEMORY_CAP`]
//!   memory cap; each call has a [`runtime::CALL_BUDGET`] CPU budget.
//! - Nothing is compiled or kept in memory unless a matching device is present.

pub mod engine;
mod intern;
pub mod manifest;
pub mod runtime;
mod storage;
pub mod testing;

pub use manifest::ModuleToml;
pub use runtime::{DataDirs, WasmDevice, WasmModule};
