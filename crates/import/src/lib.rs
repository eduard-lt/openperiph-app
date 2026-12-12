//! Profiles exported from vendor apps, read into OpenPeriph setting values
//! (DESIGN.md › Profiles › Import). Shared by the service (which saves them
//! as profiles) and the windows that preview them.
//!
//! Supported: Razer Synapse 4 (`.synapse4`). Other apps' exports are
//! recognised and refused with a clear message until a real file of theirs
//! has been checked.

use anyhow::{bail, Result};
use openperiph_core::Value;

mod synapse;

/// Lighting a profile asks for: applied to every zone of the device, by
/// role (the service knows which settings are effect, colour, brightness).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Lighting {
    /// A common effect name ("Static", "Spectrum"), `None` to leave it.
    pub effect: Option<&'static str>,
    pub color: Option<[u8; 3]>,
    /// 0–100.
    pub brightness: Option<i64>,
}

/// One profile from a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Imported {
    pub name: String,
    /// Setting ids of the device's module and their values, in the order
    /// to apply them.
    pub values: Vec<(String, Value)>,
    pub lighting: Lighting,
    /// The on-board profile slot it is stored in on the device, if any.
    pub slot: Option<u8>,
    /// What came across and what didn't, one short phrase each
    /// ("DPI 1800", "Mouse button 5: KEY_F25 isn't known yet").
    pub notes: Vec<String>,
}

/// Read an export for a device of `module` ("razer"). `file_name` helps
/// tell formats apart.
pub fn read(module: &str, file_name: &str, text: &str) -> Result<Vec<Imported>> {
    let lower = file_name.to_lowercase();
    if lower.ends_with(".synapse4") || lower.ends_with(".synapse3") || synapse::looks_like(text) {
        if module != "razer" {
            bail!("This is a Razer Synapse export; it can only be imported for a Razer device.");
        }
        return synapse::read(text);
    }
    bail!(
        "OpenPeriph can't read this file yet. It imports Razer Synapse exports (.synapse4); \
         for other apps, share an export so its format can be added."
    )
}
