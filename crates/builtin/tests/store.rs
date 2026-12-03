//! Installed modules are checked on every load: the registry's signature,
//! or the hashes the user approved.

use std::fs;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use minisign::KeyPair;
use openperiph_builtin::store::Store;
use openperiph_builtin::{ModuleDirs, Origin};
use openperiph_registry::verify::{module_comment, Key};
use openperiph_registry::{files, Tier};

const TOML: &str = include_str!("../../wasm-host/test-module/module.toml");

fn wasm() -> Vec<u8> {
    let path = openperiph_wasm_host::testing::build(
        Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../wasm-host/test-module"
        )),
        "openperiph-test-module",
    );
    fs::read(path).unwrap()
}

struct Fixture {
    root: PathBuf,
    pair: KeyPair,
    wasm: Vec<u8>,
}

impl Fixture {
    fn new(name: &str) -> Self {
        let root =
            std::env::temp_dir().join(format!("openperiph-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Self {
            root,
            pair: KeyPair::generate_unencrypted_keypair().unwrap(),
            wasm: wasm(),
        }
    }

    fn store(&self) -> Store {
        Store {
            dirs: ModuleDirs {
                bundled: vec![self.root.join("bundled")],
                installed: Some(self.root.join("installed")),
                cache: None,
                storage: None,
                keyboards: None,
                backups: None,
            },
            keys: vec![Key::from_base64(&self.pair.pk.to_base64()).unwrap()],
        }
    }

    fn sign(&self, toml: &str, wasm: &[u8], tier: Tier) -> String {
        let comment = module_comment("test-module", "0.1.0", tier, toml.as_bytes());
        minisign::sign(
            Some(&self.pair.pk),
            &self.pair.sk,
            Cursor::new(wasm),
            Some(&comment),
            None,
        )
        .unwrap()
        .into_string()
    }

    /// A downloaded package: a folder with the three files.
    fn package(&self, name: &str, signature: Option<String>) -> PathBuf {
        let dir = self.root.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(files::TOML), TOML).unwrap();
        fs::write(dir.join(files::WASM), &self.wasm).unwrap();
        if let Some(s) = signature {
            fs::write(dir.join(files::SIGNATURE), s).unwrap();
        }
        dir
    }

    fn installed(&self, file: &str) -> PathBuf {
        self.root.join("installed/test-module").join(file)
    }

    fn loaded(&self) -> Vec<(String, Origin)> {
        self.store()
            .wasm_modules()
            .into_iter()
            .map(|f| (f.module.manifest().id.to_owned(), f.origin))
            .collect()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn err(r: anyhow::Result<impl Sized>) -> String {
    match r {
        Ok(_) => panic!("expected an error"),
        Err(e) => format!("{e:#}"),
    }
}

#[test]
fn a_signed_module_installs_and_loads_with_its_tier() {
    let f = Fixture::new("signed");
    let pkg = f.package("dl", Some(f.sign(TOML, &f.wasm, Tier::Community)));
    let p = f.store().install(&pkg, false).unwrap();
    assert_eq!(
        (p.toml.id.as_str(), p.origin),
        ("test-module", Origin::Community)
    );
    assert_eq!(f.loaded(), [("test-module".into(), Origin::Community)]);
    assert!(f.installed(files::SIGNATURE).is_file());
}

#[test]
fn a_module_changed_after_install_is_refused() {
    let f = Fixture::new("tampered");
    let pkg = f.package("dl", Some(f.sign(TOML, &f.wasm, Tier::Verified)));
    f.store().install(&pkg, false).unwrap();

    // More permissions in module.toml.
    let wider = TOML.replace("vendor_id = 0x1234", "vendor_id = 0x320f");
    fs::write(f.installed(files::TOML), &wider).unwrap();
    assert!(f.loaded().is_empty(), "wider permissions refused");

    fs::write(f.installed(files::TOML), TOML).unwrap();
    assert_eq!(f.loaded().len(), 1);
    let mut evil = f.wasm.clone();
    evil.extend_from_slice(b"\0");
    fs::write(f.installed(files::WASM), evil).unwrap();
    assert!(f.loaded().is_empty(), "changed code refused");

    // Dropping the signature doesn't make it a "file" module either.
    fs::write(f.installed(files::WASM), &f.wasm).unwrap();
    fs::remove_file(f.installed(files::SIGNATURE)).unwrap();
    assert!(f.loaded().is_empty(), "unsigned and unapproved refused");
}

#[test]
fn bad_signatures_are_refused_at_install() {
    let f = Fixture::new("badsig");
    let other = Fixture::new("badsig-other");
    let wrong_key = f.package("a", Some(other.sign(TOML, &f.wasm, Tier::Verified)));
    assert!(err(f.store().install(&wrong_key, false)).contains("doesn't match"));

    let wider = TOML.replace("0x1234", "0x320f");
    let for_other_toml = f.package("b", Some(f.sign(&wider, &f.wasm, Tier::Verified)));
    assert!(err(f.store().install(&for_other_toml, true)).contains("module.toml"));
    assert!(f.loaded().is_empty());
}

#[test]
fn an_unsigned_module_needs_the_users_approval() {
    let f = Fixture::new("file");
    let dir = f.package("build", None);
    let wasm_file = dir.join("openperiph_test_module.wasm");
    fs::rename(dir.join(files::WASM), &wasm_file).unwrap();

    assert!(err(f.store().install(&wasm_file, false)).contains("isn't signed"));
    assert!(f.loaded().is_empty());
    let p = f.store().install(&wasm_file, true).unwrap();
    assert_eq!(p.origin, Origin::File);
    assert_eq!(f.loaded(), [("test-module".into(), Origin::File)]);

    // Approval covers these exact files.
    fs::write(f.installed(files::WASM), b"\0asm").unwrap();
    assert!(f.loaded().is_empty());

    // A .wasm without its module.toml can't say what it may open.
    fs::remove_file(dir.join(files::TOML)).unwrap();
    assert!(err(f.store().inspect(&wasm_file)).contains("module.toml"));
}

#[test]
fn installed_wins_over_bundled_and_can_be_removed() {
    let f = Fixture::new("remove");
    let bundled = f.root.join("bundled/test-module");
    fs::create_dir_all(&bundled).unwrap();
    fs::write(bundled.join(files::TOML), TOML).unwrap();
    fs::write(bundled.join(files::WASM), &f.wasm).unwrap();
    assert_eq!(f.loaded(), [("test-module".into(), Origin::Bundled)]);

    let pkg = f.package("dl", Some(f.sign(TOML, &f.wasm, Tier::Verified)));
    f.store().install(&pkg, false).unwrap();
    assert_eq!(f.loaded(), [("test-module".into(), Origin::Verified)]);
    // Installing again replaces it.
    f.store().install(&pkg, false).unwrap();

    f.store().remove("test-module").unwrap();
    assert_eq!(f.loaded(), [("test-module".into(), Origin::Bundled)]);
    assert!(err(f.store().remove("test-module")).contains("no installed module"));
    assert!(err(f.store().remove("via")).contains("built in"));
    assert!(err(f.store().remove("../bundled")).contains("no installed module"));
}
