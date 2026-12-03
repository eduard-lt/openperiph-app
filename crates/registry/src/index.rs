//! `index.json`: every module the registry offers.
//!
//! ```json
//! {
//!   "format": 1,
//!   "modules": [{
//!     "id": "razer", "name": "Razer", "version": "0.1.0",
//!     "description": "…", "authors": ["…"], "licence": "MIT OR Apache-2.0",
//!     "tier": "verified", "min_host": "0.1.0",
//!     "hid": [{ "vendor_id": 5426, "usage_page": 1, "usage": 2 }],
//!     "toml": { "url": "https://…/razer-0.1.0.toml", "sha256": "…", "size": 312 },
//!     "wasm": { "url": "https://…/razer-0.1.0.wasm", "sha256": "…", "size": 190000 },
//!     "signature": "https://…/razer-0.1.0.minisig"
//!   }]
//! }
//! ```
//!
//! The index itself is signed (`index.json.minisig`), so its tiers and
//! permissions can't be changed on the way; each module also carries its
//! own signature, which the service checks again on every load.

use std::collections::HashSet;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::module_toml::{valid_id, version, HidToml, HOST_VERSION};

/// The index format this app reads.
pub const FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Index {
    pub format: u32,
    pub modules: Vec<Entry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub authors: Vec<String>,
    pub licence: String,
    pub tier: Tier,
    pub min_host: String,
    pub hid: Vec<HidToml>,
    pub toml: File,
    pub wasm: File,
    /// URL of the module's minisign signature.
    pub signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct File {
    pub url: String,
    pub sha256: String,
    pub size: u64,
}

/// How far a module is trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Tier {
    /// Reviewed by the OpenPeriph maintainers.
    Verified,
    /// In the registry, built and signed by its CI, but not reviewed.
    Community,
}

impl Tier {
    pub fn as_str(self) -> &'static str {
        match self {
            Tier::Verified => "verified",
            Tier::Community => "community",
        }
    }

    pub fn parse(s: &str) -> Result<Self> {
        Ok(match s {
            "verified" => Tier::Verified,
            "community" => Tier::Community,
            _ => bail!("unknown tier '{s}' (verified or community)"),
        })
    }
}

/// One HID interface on this PC, as the service reports it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Interface {
    pub vendor_id: u16,
    pub product_id: u16,
    pub usage_page: u16,
    pub usage: u16,
}

impl Index {
    pub fn parse(json: &[u8]) -> Result<Self> {
        let index: Index = serde_json::from_slice(json)?;
        if index.format != FORMAT {
            bail!(
                "the registry uses index format {}; this OpenPeriph reads {FORMAT}. A newer OpenPeriph may be needed.",
                index.format
            );
        }
        let mut seen = HashSet::new();
        for e in &index.modules {
            if !valid_id(&e.id) || !seen.insert(&e.id) {
                bail!(
                    "the registry index has a bad or repeated module id '{}'",
                    e.id
                );
            }
            version(&e.version)?;
            version(&e.min_host)?;
            if e.hid.is_empty() || e.hid.iter().any(|h| h.vendor_id.is_none()) {
                bail!(
                    "registry module '{}' has a HID filter without a vendor",
                    e.id
                );
            }
        }
        Ok(index)
    }

    /// Modules this app can run (`min_host` met), by id.
    pub fn usable(&self) -> impl Iterator<Item = &Entry> {
        let host = version(HOST_VERSION).unwrap_or_default();
        self.modules
            .iter()
            .filter(move |e| version(&e.min_host).is_ok_and(|v| v <= host))
    }

    pub fn get(&self, id: &str) -> Option<&Entry> {
        self.modules.iter().find(|e| e.id == id)
    }
}

impl Entry {
    /// The USB products among `interfaces` this module would drive, in
    /// order, without repeats.
    pub fn fits(&self, interfaces: &[Interface]) -> Vec<(u16, u16)> {
        let mut out = Vec::new();
        for i in interfaces {
            let hit = self.hid.iter().any(|h| {
                h.vendor_id.is_none_or(|v| v == i.vendor_id)
                    && h.product_id.is_none_or(|v| v == i.product_id)
                    && h.usage_page.is_none_or(|v| v == i.usage_page)
                    && h.usage.is_none_or(|v| v == i.usage)
            });
            if hit && !out.contains(&(i.vendor_id, i.product_id)) {
                out.push((i.vendor_id, i.product_id));
            }
        }
        out
    }

    /// Whether this version is newer than `installed`.
    pub fn newer_than(&self, installed: &str) -> bool {
        match (version(&self.version), version(installed)) {
            (Ok(a), Ok(b)) => a > b,
            _ => false,
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn entry(id: &str, tier: Tier, hid: Vec<HidToml>) -> Entry {
        let file = |ext: &str| File {
            url: format!("https://example.invalid/{id}.{ext}"),
            sha256: "00".repeat(32),
            size: 1,
        };
        Entry {
            id: id.into(),
            name: id.into(),
            version: "0.1.0".into(),
            description: String::new(),
            authors: vec![],
            licence: "MIT".into(),
            tier,
            min_host: "0.1.0".into(),
            hid,
            toml: file("toml"),
            wasm: file("wasm"),
            signature: format!("https://example.invalid/{id}.minisig"),
        }
    }

    fn filter(vendor: u16, page: Option<u16>) -> HidToml {
        HidToml {
            vendor_id: Some(vendor),
            usage_page: page,
            ..Default::default()
        }
    }

    fn iface(vendor_id: u16, product_id: u16, usage_page: u16) -> Interface {
        Interface {
            vendor_id,
            product_id,
            usage_page,
            usage: 1,
        }
    }

    #[test]
    fn matches_modules_to_the_devices_present() {
        let razer = entry("razer", Tier::Verified, vec![filter(0x1532, Some(1))]);
        let here = [
            iface(0x1532, 0x00ab, 0x000c), // consumer page: not this module's
            iface(0x1532, 0x00ab, 0x0001),
            iface(0x1532, 0x00ab, 0x0001),
            iface(0x1532, 0x00aa, 0x0001),
            iface(0x046d, 0xc08b, 0x0001),
        ];
        assert_eq!(razer.fits(&here), [(0x1532, 0x00ab), (0x1532, 0x00aa)]);
        assert!(razer.fits(&here[..1]).is_empty());
    }

    #[test]
    fn parses_and_checks_an_index() {
        let index = Index {
            format: FORMAT,
            modules: vec![entry("razer", Tier::Verified, vec![filter(0x1532, None)])],
        };
        let json = serde_json::to_vec(&index).unwrap();
        assert_eq!(Index::parse(&json).unwrap(), index);
        assert!(json.windows(10).any(|w| w == b"\"verified\""));

        let mut bad = index.clone();
        bad.format = 2;
        let err = Index::parse(&serde_json::to_vec(&bad).unwrap()).unwrap_err();
        assert!(err.to_string().contains("newer OpenPeriph"));

        let mut twice = index.clone();
        twice.modules.push(twice.modules[0].clone());
        assert!(Index::parse(&serde_json::to_vec(&twice).unwrap()).is_err());

        let mut anyone = index.clone();
        anyone.modules[0].hid[0].vendor_id = None;
        assert!(Index::parse(&serde_json::to_vec(&anyone).unwrap()).is_err());
    }

    #[test]
    fn skips_modules_for_a_newer_app_and_compares_versions() {
        let mut future = entry("future", Tier::Community, vec![filter(1, None)]);
        future.min_host = "99.0.0".into();
        let index = Index {
            format: FORMAT,
            modules: vec![entry("now", Tier::Verified, vec![filter(1, None)]), future],
        };
        let ids: Vec<_> = index.usable().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["now"]);
        let e = index.get("now").unwrap();
        assert!(e.newer_than("0.0.9"));
        assert!(!e.newer_than("0.1.0"));
        assert!(!e.newer_than("0.2.0"));
    }
}
