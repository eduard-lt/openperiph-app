//! Installed WASM modules: loading them (each checked against the
//! registry's signature or the user's approval), installing and removing.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{bail, ensure, Context, Result};
use openperiph_registry::verify::{self, sha256_hex, Key};
use openperiph_registry::{files, ModuleToml, Tier};
use openperiph_wasm_host::{DataDirs, WasmModule};

use crate::{Found, ModuleDirs, Origin, BUILT_IN};

/// The WASM modules in `dirs` (see [`Store::wasm_modules`]).
pub fn wasm_modules(dirs: &ModuleDirs) -> Vec<Found> {
    Store::new(dirs.clone()).wasm_modules()
}

pub struct Store {
    pub dirs: ModuleDirs,
    /// Registry keys trusted for installed modules.
    pub keys: Vec<Key>,
}

/// A module package read and checked, ready to install or show.
pub struct Package {
    pub toml: ModuleToml,
    pub origin: Origin,
    toml_bytes: Vec<u8>,
    wasm: Vec<u8>,
    signature: Option<String>,
}

impl Store {
    /// A store trusting the registry's built-in key.
    pub fn new(dirs: ModuleDirs) -> Self {
        Self {
            dirs,
            keys: vec![Key::official()],
        }
    }

    fn data(&self) -> DataDirs {
        DataDirs {
            cache: self.dirs.cache.clone(),
            storage: self.dirs.storage.clone(),
        }
    }

    /// Bundled and installed modules, by id (installed wins). Only
    /// `module.toml` stays in memory; the code is loaded when one of the
    /// module's devices shows up, and only if it still has the hash that
    /// was checked here.
    pub fn wasm_modules(&self) -> Vec<Found> {
        let mut by_id: BTreeMap<String, Found> = BTreeMap::new();
        for dir in &self.dirs.bundled {
            for path in module_dirs(dir) {
                match WasmModule::open(&path, &self.data()) {
                    Ok(m) => {
                        let found = Found {
                            version: m.toml().version.clone(),
                            origin: Origin::Bundled,
                            module: Box::new(m),
                        };
                        by_id.insert(found.module.manifest().id.to_owned(), found);
                    }
                    Err(e) => tracing::warn!("skipping module {}: {e:#}", path.display()),
                }
            }
        }
        if let Some(dir) = &self.dirs.installed {
            for path in module_dirs(dir) {
                match self.open_installed(&path) {
                    Ok(found) => {
                        by_id.insert(found.module.manifest().id.to_owned(), found);
                    }
                    Err(e) => tracing::warn!("refusing module {}: {e:#}", path.display()),
                }
            }
        }
        by_id
            .into_values()
            .filter(|f| !BUILT_IN.contains(&f.module.manifest().id))
            .collect()
    }

    fn open_installed(&self, dir: &Path) -> Result<Found> {
        let p = self.read(dir.join(files::TOML), dir.join(files::WASM), {
            let sig = dir.join(files::SIGNATURE);
            sig.is_file().then_some(sig)
        })?;
        if p.origin == Origin::File {
            let approved = fs::read_to_string(dir.join(files::APPROVED)).unwrap_or_default();
            ensure!(
                approved == verify::approval(&p.toml_bytes, &p.wasm),
                "it isn't signed by the OpenPeriph registry, and its files aren't the ones you approved"
            );
        }
        let wasm_path = dir.join(files::WASM);
        let module =
            WasmModule::new(p.toml.clone(), wasm_path, &self.data()).pinned(sha256_hex(&p.wasm));
        Ok(Found {
            version: p.toml.version.clone(),
            origin: p.origin,
            module: Box::new(module),
        })
    }

    /// Read and check a package. With a signature it must be the registry's
    /// for exactly these files; without one it is a file the user installs.
    fn read(&self, toml: PathBuf, wasm: PathBuf, signature: Option<PathBuf>) -> Result<Package> {
        let toml_bytes = fs::read(&toml).with_context(|| format!("reading {}", toml.display()))?;
        let wasm_bytes = fs::read(&wasm).with_context(|| format!("reading {}", wasm.display()))?;
        let parsed = ModuleToml::parse(
            std::str::from_utf8(&toml_bytes).context("module.toml isn't UTF-8")?,
        )?;
        ensure!(
            !BUILT_IN.contains(&parsed.id.as_str()),
            "'{}' is the id of a built-in module",
            parsed.id
        );
        let (origin, signature) = match signature {
            Some(sig) => {
                let text = fs::read_to_string(&sig)?;
                let s = verify::verify_module(&self.keys, &toml_bytes, &wasm_bytes, &text)?;
                ensure!(
                    s.id == parsed.id && s.version == parsed.version,
                    "the signature is for {} {}, but module.toml says {} {}",
                    s.id,
                    s.version,
                    parsed.id,
                    parsed.version
                );
                let origin = match s.tier {
                    Tier::Verified => Origin::Verified,
                    Tier::Community => Origin::Community,
                };
                (origin, Some(text))
            }
            None => (Origin::File, None),
        };
        Ok(Package {
            toml: parsed,
            origin,
            toml_bytes,
            wasm: wasm_bytes,
            signature,
        })
    }

    /// Read and check what `path` holds: a folder with `module.toml`,
    /// `module.wasm` and, from the registry, `module.minisig`; or a `.wasm`
    /// file with its `module.toml` next to it.
    pub fn inspect(&self, path: &Path) -> Result<Package> {
        if path.is_dir() {
            let sig = path.join(files::SIGNATURE);
            self.read(
                path.join(files::TOML),
                path.join(files::WASM),
                sig.is_file().then_some(sig),
            )
        } else {
            ensure!(
                path.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("wasm")),
                "choose a module's .wasm file"
            );
            let toml = path.with_file_name(files::TOML);
            ensure!(
                toml.is_file(),
                "a module needs its module.toml next to the .wasm file; it says which devices the module may open"
            );
            self.read(toml, path.to_owned(), None)
        }
    }

    /// Install (or replace) a module. An unsigned one needs `approve`: the
    /// user saw its permissions and said yes.
    pub fn install(&self, path: &Path, approve: bool) -> Result<Package> {
        let p = self.inspect(path)?;
        if p.origin == Origin::File && !approve {
            bail!("'{}' isn't signed by the OpenPeriph registry; install it only if you trust where it came from", p.toml.id);
        }
        let root = self
            .dirs
            .installed
            .as_ref()
            .context("no folder to install modules into")?;
        fs::create_dir_all(root)?;
        let dest = root.join(&p.toml.id);
        let new = root.join(format!(".{}.new", p.toml.id));
        let _ = fs::remove_dir_all(&new);
        fs::create_dir_all(&new)?;
        fs::write(new.join(files::TOML), &p.toml_bytes)?;
        fs::write(new.join(files::WASM), &p.wasm)?;
        match &p.signature {
            Some(sig) => fs::write(new.join(files::SIGNATURE), sig)?,
            None => fs::write(
                new.join(files::APPROVED),
                verify::approval(&p.toml_bytes, &p.wasm),
            )?,
        }
        if dest.exists() {
            fs::remove_dir_all(&dest).with_context(|| format!("replacing {}", dest.display()))?;
        }
        fs::rename(&new, &dest).with_context(|| format!("installing into {}", dest.display()))?;
        Ok(p)
    }

    /// Remove an installed module. Its saved data and the device profiles
    /// are kept, so installing it again brings everything back.
    pub fn remove(&self, id: &str) -> Result<()> {
        let dir = self
            .dirs
            .installed
            .as_ref()
            .map(|r| r.join(id))
            .filter(|d| {
                d.join(files::TOML).is_file() && openperiph_registry::module_toml::valid_id(id)
            });
        match dir {
            Some(d) => fs::remove_dir_all(&d).with_context(|| format!("removing {}", d.display())),
            None if BUILT_IN.contains(&id) => bail!("'{id}' is built in and can't be removed"),
            None => bail!("no installed module '{id}'"),
        }
    }
}

impl Package {
    pub fn wasm_sha256(&self) -> String {
        sha256_hex(&self.wasm)
    }
}

fn module_dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.join(files::TOML).is_file())
        .filter(|p| {
            !p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        })
        .collect();
    found.sort();
    found
}
