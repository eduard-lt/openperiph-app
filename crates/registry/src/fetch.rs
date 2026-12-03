//! Downloading from the registry (the UI process; the service never uses
//! the network). Only when the user asks: onboarding, "Check for updates",
//! the Available tab. Nothing is sent but the requests for these files.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{bail, ensure, Context, Result};

use crate::files;
use crate::index::{Entry, Index};
use crate::verify::{self, sha256_hex, Key};

const MAX_INDEX: u64 = 1024 * 1024;
const MAX_TOML: u64 = 64 * 1024;
const MAX_WASM: u64 = 16 * 1024 * 1024;
const MAX_SIGNATURE: u64 = 4 * 1024;

/// Download one file over HTTPS, at most `max` bytes (keyboard
/// definitions from the VIA library). Only when the user asks.
pub fn fetch_https(url: &str, max: u64) -> Result<Vec<u8>> {
    ensure!(url.starts_with("https://"), "only HTTPS downloads: {url}");
    Source::Http(String::new()).get(url, max)
}

/// Where the registry is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    /// `index.json` at this HTTPS URL; module files at the URLs it lists.
    Http(String),
    /// A local copy: a folder with `index.json`, `index.json.minisig` and
    /// the files the index lists (found by file name).
    Dir(PathBuf),
}

impl Source {
    /// [`crate::INDEX_URL`], or `OPENPERIPH_REGISTRY` (a URL or a folder).
    pub fn detect() -> Self {
        match std::env::var("OPENPERIPH_REGISTRY") {
            Ok(v) if v.starts_with("https://") || v.starts_with("http://") => Source::Http(v),
            Ok(v) if !v.is_empty() => Source::Dir(v.into()),
            _ => Source::Http(crate::INDEX_URL.into()),
        }
    }

    fn get(&self, url: &str, max: u64) -> Result<Vec<u8>> {
        match self {
            Source::Dir(dir) => {
                let name = url.rsplit('/').next().unwrap_or(url);
                ensure!(
                    !name.is_empty() && !name.contains(['\\', ':']) && name != "..",
                    "bad file name in the registry: {url}"
                );
                let path = dir.join(name);
                let data =
                    std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
                ensure!(data.len() as u64 <= max, "{name} is too large");
                Ok(data)
            }
            Source::Http(_) => {
                ensure!(
                    url.starts_with("https://"),
                    "the registry only serves files over HTTPS: {url}"
                );
                let agent: ureq::Agent = ureq::Agent::config_builder()
                    .timeout_global(Some(Duration::from_secs(60)))
                    .user_agent(concat!("OpenPeriph/", env!("CARGO_PKG_VERSION")))
                    .build()
                    .into();
                let mut response = agent
                    .get(url)
                    .call()
                    .with_context(|| format!("downloading {url}"))?;
                response
                    .body_mut()
                    .with_config()
                    .limit(max)
                    .read_to_vec()
                    .with_context(|| format!("downloading {url}"))
            }
        }
    }

    fn index_url(&self) -> String {
        match self {
            Source::Http(url) => url.clone(),
            Source::Dir(_) => "index.json".into(),
        }
    }

    /// The registry's index, signature checked.
    pub fn index(&self, keys: &[Key]) -> Result<Index> {
        let url = self.index_url();
        if let Source::Http(u) = self {
            ensure!(
                u.starts_with("https://"),
                "the registry index must be on HTTPS"
            );
        }
        let json = self.get(&url, MAX_INDEX)?;
        let sig = self.get(&format!("{url}.minisig"), MAX_SIGNATURE)?;
        verify::verify_index(keys, &json, std::str::from_utf8(&sig)?)
    }

    /// Download one module's package into `into` (a folder the service can
    /// install from), checked against the index and its own signature.
    pub fn download(&self, entry: &Entry, keys: &[Key], into: &Path) -> Result<()> {
        let toml = self.get(&entry.toml.url, MAX_TOML)?;
        let wasm = self.get(&entry.wasm.url, MAX_WASM)?;
        let sig = self.get(&entry.signature, MAX_SIGNATURE)?;
        for (name, data, f) in [
            ("module.toml", &toml, &entry.toml),
            ("module.wasm", &wasm, &entry.wasm),
        ] {
            if sha256_hex(data) != f.sha256 || data.len() as u64 != f.size {
                bail!(
                    "{}: the downloaded {name} isn't the one the registry lists",
                    entry.id
                );
            }
        }
        let sig = String::from_utf8(sig).context("unreadable signature")?;
        let s = verify::verify_module(keys, &toml, &wasm, &sig)?;
        ensure!(
            s.id == entry.id && s.version == entry.version && s.tier == entry.tier,
            "{}: the signature and the registry index disagree",
            entry.id
        );
        std::fs::create_dir_all(into)?;
        std::fs::write(into.join(files::TOML), toml)?;
        std::fs::write(into.join(files::WASM), wasm)?;
        std::fs::write(into.join(files::SIGNATURE), sig)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::{tests::entry, File, Index, Tier, FORMAT};
    use crate::verify::tests::TestKey;
    use crate::verify::{module_comment, INDEX_COMMENT};
    use crate::HidToml;

    fn registry(dir: &Path, k: &TestKey) -> Entry {
        std::fs::create_dir_all(dir).unwrap();
        let toml = b"id = \"razer\"\n".to_vec();
        let wasm = b"\0asm".to_vec();
        let mut e = entry(
            "razer",
            Tier::Verified,
            vec![HidToml {
                vendor_id: Some(0x1532),
                ..Default::default()
            }],
        );
        let file = |name: &str, data: &[u8]| File {
            url: format!("https://example.invalid/r1/{name}"),
            sha256: sha256_hex(data),
            size: data.len() as u64,
        };
        e.toml = file("razer-0.1.0.toml", &toml);
        e.wasm = file("razer-0.1.0.wasm", &wasm);
        e.signature = "https://example.invalid/r1/razer-0.1.0.minisig".into();
        std::fs::write(dir.join("razer-0.1.0.toml"), &toml).unwrap();
        std::fs::write(dir.join("razer-0.1.0.wasm"), &wasm).unwrap();
        let comment = module_comment("razer", "0.1.0", Tier::Verified, &toml);
        std::fs::write(dir.join("razer-0.1.0.minisig"), k.sign(&wasm, &comment)).unwrap();
        let json = serde_json::to_vec(&Index {
            format: FORMAT,
            modules: vec![e.clone()],
        })
        .unwrap();
        std::fs::write(dir.join("index.json"), &json).unwrap();
        std::fs::write(dir.join("index.json.minisig"), k.sign(&json, INDEX_COMMENT)).unwrap();
        e
    }

    #[test]
    fn downloads_and_checks_a_module_from_a_local_registry() {
        let root = std::env::temp_dir().join(format!("openperiph-fetch-{}", std::process::id()));
        let k = TestKey::new();
        let e = registry(&root.join("reg"), &k);
        let src = Source::Dir(root.join("reg"));
        let index = src.index(&[k.key()]).unwrap();
        assert_eq!(index.modules, std::slice::from_ref(&e));

        src.download(&e, &[k.key()], &root.join("pkg")).unwrap();
        assert!(root.join("pkg").join(files::SIGNATURE).is_file());

        // A file swapped on the server is caught by the index's hash.
        std::fs::write(root.join("reg/razer-0.1.0.wasm"), b"\0evil").unwrap();
        let err = format!(
            "{:#}",
            src.download(&e, &[k.key()], &root.join("pkg2"))
                .unwrap_err()
        );
        assert!(err.contains("isn't the one"), "{err}");
        // Someone else's key: the index itself is refused.
        assert!(src.index(&[TestKey::new().key()]).is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn only_https() {
        let src = Source::Http("http://example.invalid/index.json".into());
        assert!(format!("{:#}", src.index(&[]).unwrap_err()).contains("HTTPS"));
        let src = Source::Http("https://example.invalid/index.json".into());
        assert!(
            format!("{:#}", src.get("http://example.invalid/x", 10).unwrap_err()).contains("HTTPS")
        );
    }
}
