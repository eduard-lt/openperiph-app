//! The shared wasmtime engine, the CPU limit and the compile cache.
//!
//! **CPU limit.** Epoch interruption: a ticker thread advances the engine's
//! epoch every [`TICK`], and a guest that passes its deadline calls back into
//! [`crate::runtime`], which traps the call once it has spent more than the
//! budget *in guest code* (time blocked in host calls doesn't count). The
//! ticker only runs while some guest code is actually running, so an idle
//! service has no extra wake-ups.

use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::Duration;

use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use wasmtime::component::Component;
use wasmtime::{Config, Engine};

/// How often the epoch advances while guest code runs.
pub const TICK: Duration = Duration::from_millis(10);
/// Most linear memory one store may use.
pub const MEMORY_CAP: usize = 16 << 20;

static RUNNING: AtomicUsize = AtomicUsize::new(0);
static WAKE: (Mutex<()>, Condvar) = (Mutex::new(()), Condvar::new());

/// The engine, created the first time a module is needed.
pub fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut c = Config::new();
        c.epoch_interruption(true)
            // Reserve only what a store may use, not the default 4 GiB.
            .memory_reservation(MEMORY_CAP as u64)
            .memory_reservation_for_growth(0)
            .memory_guard_size(64 << 10)
            .cranelift_opt_level(wasmtime::OptLevel::SpeedAndSize);
        let engine = Engine::new(&c).expect("wasmtime engine config");
        let ticker = engine.clone();
        std::thread::Builder::new()
            .name("wasm-epoch".into())
            .stack_size(64 * 1024)
            .spawn(move || tick(ticker))
            .expect("starting the epoch ticker");
        engine
    })
}

fn tick(engine: Engine) {
    let (lock, cv) = &WAKE;
    loop {
        {
            let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
            while RUNNING.load(Ordering::Acquire) == 0 {
                g = cv.wait(g).unwrap_or_else(|e| e.into_inner());
            }
        }
        std::thread::sleep(TICK);
        engine.increment_epoch();
    }
}

fn resume() {
    if RUNNING.fetch_add(1, Ordering::AcqRel) == 0 {
        let (lock, cv) = &WAKE;
        let _g = lock.lock().unwrap_or_else(|e| e.into_inner());
        cv.notify_one();
    }
}

fn pause() {
    RUNNING.fetch_sub(1, Ordering::AcqRel);
}

/// Marks guest code as running while alive (see the module docs).
pub struct Running(());

impl Running {
    pub fn start() -> Self {
        resume();
        Running(())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        pause();
    }
}

/// Inside a [`Running`] call: the guest is paused while the host works.
pub struct Paused(());

impl Paused {
    pub fn start() -> Self {
        pause();
        Paused(())
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        resume();
    }
}

/// Compile `wasm`, or map the copy compiled earlier from `cache_dir`.
pub fn component(wasm: &[u8], cache_dir: Option<&Path>) -> Result<Component> {
    let engine = engine();
    let Some(dir) = cache_dir else {
        return Ok(Component::new(engine, wasm)?);
    };
    let mut h = Sha256::new();
    h.update(wasm);
    let mut compat = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&engine.precompile_compatibility_hash(), &mut compat);
    let key = format!(
        "{:x}-{:016x}.cwasm",
        h.finalize(),
        std::hash::Hasher::finish(&compat)
    );
    let path = dir.join(key);
    if path.exists() {
        // SAFETY: the file was written by `Component::serialize` below into
        // the user's own cache directory, and is keyed by the wasm's hash and
        // the engine's compatibility hash. Anyone able to replace it can
        // already run code as this user.
        match unsafe { Component::deserialize_file(engine, &path) } {
            Ok(c) => return Ok(c),
            Err(e) => tracing::info!("compiling again, cached module unusable: {e:#}"),
        }
    }
    let c = Component::new(engine, wasm)?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, c.serialize()?).is_ok() {
        let _ = std::fs::rename(&tmp, &path);
    }
    Ok(c)
}
