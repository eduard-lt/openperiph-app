//! Run a module's own tests against its WASM build (`--features wasm-tests`
//! on a module crate): build it to `wasm32-wasip2` once per test process and
//! load it with its `module.toml`.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use crate::{DataDirs, ModuleToml, WasmModule};

/// Build the crate in `crate_dir` (package `package`) to WASM (release) and
/// return the `.wasm` path. It gets its own target dir (`CARGO_TARGET_DIR`,
/// else one under the temp dir), so it doesn't wait on the `cargo test` that
/// runs it.
pub fn build(crate_dir: &Path, package: &str) -> PathBuf {
    static BUILT: OnceLock<Mutex<HashMap<String, PathBuf>>> = OnceLock::new();
    let mut built = BUILT
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if let Some(p) = built.get(package) {
        return p.clone();
    }
    let target = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join("openperiph-wasm-tests"))
        .join("wasm-tests");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args([
            "rustc",
            "--release",
            "--target",
            "wasm32-wasip2",
            "--crate-type",
            "cdylib",
            "-p",
            package,
        ])
        .arg("--manifest-path")
        .arg(crate_dir.join("Cargo.toml"))
        .arg("--target-dir")
        .arg(&target)
        // Same stack size as scripts/build-modules.ps1.
        .args(["--", "-C", "link-arg=-zstack-size=65536"])
        .status()
        .expect("running cargo");
    assert!(
        status.success(),
        "building {package} to wasm32-wasip2 failed"
    );
    let wasm = target
        .join("wasm32-wasip2/release")
        .join(format!("{}.wasm", package.replace('-', "_")));
    assert!(wasm.is_file(), "{} missing", wasm.display());
    built.insert(package.into(), wasm.clone());
    wasm
}

/// The module in `crate_dir` (its `module.toml`), loaded from its WASM build.
pub fn module(crate_dir: &str, package: &str) -> WasmModule {
    let dir = Path::new(crate_dir);
    let text = std::fs::read_to_string(dir.join("module.toml")).expect("module.toml");
    let toml = ModuleToml::parse(&text).expect("valid module.toml");
    WasmModule::new(toml, build(dir, package), &DataDirs::default())
}
