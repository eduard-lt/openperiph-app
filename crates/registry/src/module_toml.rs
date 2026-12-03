//! `module.toml`: what a module is and which devices it may open.
//!
//! ```toml
//! id = "razer"
//! name = "Razer"
//! version = "0.1.0"
//! authors = ["OpenPeriph contributors"]
//! licence = "MIT OR Apache-2.0"
//! min_host = "0.1.0"
//! description = "Razer mice: battery, DPI, polling rate, lighting"
//! ddc = false
//!
//! [[hid]]            # the only interfaces this module may open
//! vendor_id = 0x1532 # every field optional; all given ones must match
//! usage_page = 0x0001
//! ```

use anyhow::{bail, Context, Result};
use openperiph_core::HidFilter;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModuleToml {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub authors: Vec<String>,
    pub licence: String,
    /// Oldest OpenPeriph version the module works with.
    pub min_host: String,
    #[serde(default)]
    pub description: String,
    /// Permission to talk to monitors over DDC/CI (not offered to WASM
    /// modules yet; a module asking for it is refused).
    #[serde(default)]
    pub ddc: bool,
    #[serde(default)]
    pub hid: Vec<HidToml>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HidToml {
    pub vendor_id: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_id: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_page: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<u16>,
}

impl HidToml {
    pub fn filter(&self) -> HidFilter {
        HidFilter {
            vendor_id: self.vendor_id,
            product_id: self.product_id,
            usage_page: self.usage_page,
            usage: self.usage,
        }
    }

    /// In words, for permission prompts: "1532, usage page 0001/0002".
    pub fn describe(&self) -> String {
        let mut s = format!("{:04x}", self.vendor_id.unwrap_or(0));
        if let Some(p) = self.product_id {
            s += &format!(":{p:04x}");
        }
        match (self.usage_page, self.usage) {
            (Some(p), Some(u)) => s += &format!(" {p:04x}/{u:04x}"),
            (Some(p), None) => s += &format!(" {p:04x}"),
            _ => {}
        }
        s
    }
}

/// The host's own version, compared with `min_host`.
pub const HOST_VERSION: &str = env!("CARGO_PKG_VERSION");

impl ModuleToml {
    pub fn parse(text: &str) -> Result<Self> {
        let m: ModuleToml = toml::from_str(text).context("reading module.toml")?;
        m.check()?;
        Ok(m)
    }

    fn check(&self) -> Result<()> {
        if !valid_id(&self.id) {
            bail!("module id '{}' must be 1–64 of a-z, 0-9 and '-'", self.id);
        }
        if self.name.trim().is_empty() || self.name.len() > 64 {
            bail!("module name must be 1–64 characters");
        }
        version(&self.version).context("version")?;
        let min = version(&self.min_host).context("min_host")?;
        if min > version(HOST_VERSION)? {
            bail!(
                "module '{}' needs OpenPeriph {} or newer (this is {HOST_VERSION})",
                self.id,
                self.min_host
            );
        }
        if self.ddc {
            bail!(
                "module '{}' asks for DDC/CI, which WASM modules can't use yet",
                self.id
            );
        }
        if self.hid.iter().any(|f| f.vendor_id.is_none()) {
            // A filter without a vendor would reach every keyboard on the PC.
            bail!("every [[hid]] filter of '{}' needs a vendor_id", self.id);
        }
        Ok(())
    }

    /// The permission filters, as the HID host checks them.
    pub fn filters(&self) -> Vec<HidFilter> {
        self.hid.iter().map(HidToml::filter).collect()
    }
}

/// Whether `id` is a valid module id: 1–64 of a-z, 0-9 and '-'.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `major.minor.patch` (a pre-release suffix is ignored).
pub fn version(v: &str) -> Result<(u64, u64, u64)> {
    let core = v.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<_> = core.split('.').map(str::parse::<u64>).collect();
    match parts.as_slice() {
        [Ok(a), Ok(b), Ok(c)] => Ok((*a, *b, *c)),
        _ => bail!("'{v}' is not a version like 1.2.3"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAZER: &str = r#"
id = "razer"
name = "Razer"
version = "0.1.0"
authors = ["OpenPeriph contributors"]
licence = "MIT OR Apache-2.0"
min_host = "0.1.0"

[[hid]]
vendor_id = 0x1532
usage_page = 0x0001
"#;

    #[test]
    fn parses_a_manifest() {
        let m = ModuleToml::parse(RAZER).unwrap();
        assert_eq!(m.id, "razer");
        let f = &m.filters()[0];
        assert_eq!(
            (f.vendor_id, f.usage_page, f.product_id),
            (Some(0x1532), Some(1), None)
        );
        assert_eq!(m.hid[0].describe(), "1532 0001");
    }

    #[test]
    fn refuses_bad_manifests() {
        let bad = |from: &str, to: &str| ModuleToml::parse(&RAZER.replace(from, to)).unwrap_err();
        assert!(bad("\"razer\"", "\"Razer!\"")
            .to_string()
            .contains("module id"));
        assert!(
            format!("{:#}", bad("min_host = \"0.1.0\"", "min_host = \"99.0.0\""))
                .contains("needs OpenPeriph")
        );
        assert!(bad("vendor_id = 0x1532\n", "")
            .to_string()
            .contains("vendor_id"));
        assert!(bad("[[hid]]", "ddc = true\n[[hid]]")
            .to_string()
            .contains("DDC"));
        assert!(format!("{:#}", bad("licence", "license")).contains("unknown field"));
        assert!(format!("{:#}", bad("\"0.1.0\"\nauthors", "\"one\"\nauthors")).contains("version"));
    }
}
