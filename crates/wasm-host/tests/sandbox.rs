//! The sandbox, tested with a module that misbehaves on purpose
//! (`crates/wasm-host/test-module`, built to WASM on first use).

use std::ffi::CStr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use openperiph_core::testing::{candidate, ScriptedBackend, ScriptedHid};
use openperiph_core::{Device, HidBackend, HidCandidate, HidHost, HidTransport, Module, Value};
use openperiph_wasm_host::{testing, WasmModule};

fn rogue() -> WasmModule {
    testing::module(
        concat!(env!("CARGO_MANIFEST_DIR"), "/test-module"),
        "openperiph-test-module",
    )
}

/// Records which paths the host really opened.
struct Spy {
    inner: ScriptedBackend,
    opened: Arc<Mutex<Vec<String>>>,
}

impl HidBackend for Spy {
    fn open(&self, path: &CStr) -> Result<Box<dyn HidTransport>> {
        self.opened
            .lock()
            .unwrap()
            .push(path.to_string_lossy().into_owned());
        self.inner.open(path)
    }
    fn enumerate(&mut self) -> Result<Vec<HidCandidate>> {
        self.inner.enumerate()
    }
}

/// A host with the module's own device (vendor 0x1234) and a keyboard it has
/// no permission for.
fn host() -> (HidHost, Arc<Mutex<Vec<String>>>) {
    let opened = Arc::new(Mutex::new(Vec::new()));
    let spy = Spy {
        inner: ScriptedBackend::new()
            .with_device("ours", ScriptedHid::default())
            .with_device("keyboard", ScriptedHid::default()),
        opened: opened.clone(),
    };
    let candidates = vec![
        candidate("keyboard", 0x320f, 0x5055, 0xff60, 0x61),
        candidate("ours", 0x1234, 0x0001, 0xff00, 0x01),
    ];
    (HidHost::with_backend(candidates, Box::new(spy)), opened)
}

fn text(d: &mut Box<dyn Device>, id: &str) -> String {
    match d.get(id).unwrap() {
        Value::Text(t) => t,
        v => panic!("{v:?}"),
    }
}

#[test]
fn a_module_cannot_open_a_device_outside_its_manifest() {
    let (host, opened) = host();
    let mut devs = rogue().discover(&host).unwrap();
    assert_eq!(devs.len(), 1);
    let d = &mut devs[0];
    // It was shown only its own device, and only that one opened, although
    // it tried handles 0..16.
    assert_eq!(text(d, "seen"), "1");
    assert_eq!(text(d, "opened"), "[0]");
    let refused = text(d, "refused");
    assert!(
        refused.contains("1: no permission for HID handle 1"),
        "{refused}"
    );
    assert_eq!(refused.matches("no permission").count(), 15);
    assert_eq!(
        *opened.lock().unwrap(),
        ["ours"],
        "the keyboard was never opened"
    );
}

#[test]
fn devices_are_opened_only_while_discovering() {
    let (host, opened) = host();
    let mut devs = rogue().discover(&host).unwrap();
    let late = text(&mut devs[0], "late-open");
    assert!(late.contains("only be opened while discovering"), "{late}");
    assert_eq!(opened.lock().unwrap().len(), 1);
}

#[test]
fn a_busy_loop_is_stopped_and_the_module_stays_stopped() {
    let (host, _) = host();
    let mut devs = rogue().discover(&host).unwrap();
    let t = Instant::now();
    let err = format!("{:#}", devs[0].get("spin").unwrap_err());
    assert!(err.contains("CPU"), "{err}");
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    let err = format!("{:#}", devs[0].get("seen").unwrap_err());
    assert!(err.contains("module stopped"), "{err}");
}

#[test]
fn memory_is_capped() {
    let (host, _) = host();
    let mut devs = rogue().discover(&host).unwrap();
    // 64 MiB against a 16 MiB cap.
    assert!(devs[0].get("grow").is_err());
}

#[test]
fn sleep_is_capped() {
    let (host, _) = host();
    let mut devs = rogue().discover(&host).unwrap();
    let t = Instant::now();
    assert_eq!(text(&mut devs[0], "sleep"), "slept");
    assert!(
        t.elapsed() < Duration::from_millis(1500),
        "{:?}",
        t.elapsed()
    );
}

#[test]
fn storage_round_trips() {
    let (host, _) = host();
    let mut devs = rogue().discover(&host).unwrap();
    assert_eq!(text(&mut devs[0], "store"), "v1");
}

#[test]
fn loaded_only_while_a_matching_device_is_present() {
    let m = rogue();
    let nothing =
        ScriptedBackend::new().into_host(vec![candidate("kb", 0x320f, 0x5055, 0xff60, 0x61)]);
    assert!(m.discover(&nothing).unwrap().is_empty());
    assert!(!m.is_loaded(), "no device: not compiled");

    let (host, _) = host();
    let devs = m.discover(&host).unwrap();
    assert!(m.is_loaded());
    drop(devs);
    assert!(!m.is_loaded(), "unloaded with its last device");
}

#[test]
fn each_physical_device_gets_its_own_store() {
    // Two devices of the module: each discover call sees only its own.
    let host = ScriptedBackend::new()
        .with_device("a", ScriptedHid::default())
        .with_device("b", ScriptedHid::default())
        .into_host(vec![
            candidate("a", 0x1234, 0x0001, 0xff00, 0x01),
            candidate("b", 0x1234, 0x0002, 0xff00, 0x01),
        ]);
    let mut devs = rogue().discover(&host).unwrap();
    assert_eq!(devs.len(), 2);
    for d in &mut devs {
        assert_eq!(text(d, "seen"), "1");
    }
    // One trapping doesn't stop the other.
    assert!(devs[0].get("spin").is_err());
    assert_eq!(text(&mut devs[1], "seen"), "1");
}

#[test]
fn a_module_changed_after_it_was_checked_is_not_run() {
    let (host, opened) = host();
    let changed = rogue().pinned("00".repeat(32));
    let found = changed.discover(&host).map(|d| d.len()).unwrap_or(0);
    assert_eq!(found, 0);
    assert!(opened.lock().unwrap().is_empty(), "nothing was opened");

    let wasm = testing::build(
        std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/test-module")),
        "openperiph-test-module",
    );
    let hash = openperiph_registry::verify::sha256_hex(&std::fs::read(wasm).unwrap());
    assert_eq!(rogue().pinned(hash).discover(&host).unwrap().len(), 1);
}

#[test]
fn lighting_roles_cross_the_optional_export() {
    let (host, _) = host();
    let devs = rogue().discover(&host).unwrap();
    let s = devs[0].settings();
    let role = |id: &str| s.iter().find(|x| x.id == id).unwrap().lighting;
    assert_eq!(role("glow"), Some(openperiph_core::LightingRole::Color));
    assert_eq!(role("seen"), None);
}
