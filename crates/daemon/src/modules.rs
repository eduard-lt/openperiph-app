//! The service's installed modules: `openperiph_builtin::store::Store`
//! behind the service's [`ModuleStore`].

use std::path::Path;

use anyhow::Result;
use openperiph_builtin::store::Store;
use openperiph_builtin::ModuleDirs;
use openperiph_ipc::PackageInfo;

use crate::service::{permission_words, Installed, ModuleStore};

pub struct Modules(pub Store);

impl Modules {
    pub fn detect() -> Self {
        Self(Store::new(ModuleDirs::detect()))
    }
}

impl ModuleStore for Modules {
    fn load(&self) -> Vec<Installed> {
        self.0
            .wasm_modules()
            .into_iter()
            .map(|f| Installed {
                version: f.version,
                origin: f.origin.as_str(),
                removable: f.origin.removable(),
                module: f.module,
            })
            .collect()
    }

    fn inspect(&self, path: &Path) -> Result<PackageInfo> {
        let p = self.0.inspect(path)?;
        Ok(PackageInfo {
            id: p.toml.id.clone(),
            name: p.toml.name.clone(),
            version: p.toml.version.clone(),
            description: p.toml.description.clone(),
            origin: p.origin.as_str().into(),
            permissions: permission_words(&p.toml.filters(), p.toml.ddc),
            installed: None,
        })
    }

    fn install(&self, path: &Path, approve: bool) -> Result<String> {
        Ok(self.0.install(path, approve)?.toml.id)
    }

    fn remove(&self, id: &str) -> Result<()> {
        self.0.remove(id)
    }
}

/// Keyboard definitions: the VIA module's store, in the config folder.
pub struct Definitions(pub openperiph_builtin::via::Store);

impl Definitions {
    pub fn detect() -> Option<Self> {
        openperiph_builtin::via_store(&ModuleDirs::detect()).map(Self)
    }
}

impl crate::service::DefinitionStore for Definitions {
    fn save(&self, vid: u16, pid: u16, json: &str, source: &str) -> Result<()> {
        self.0.save_definition(vid, pid, json, source).map(|_| ())
    }

    fn remove(&self, vid: u16, pid: u16) -> Result<()> {
        self.0.remove_definition(vid, pid)
    }
}
