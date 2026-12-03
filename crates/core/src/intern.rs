//! Strings from modules and keyboard definitions, made `&'static` for the
//! core schema.
//!
//! The core's settings schema uses `&'static str` (built-in modules write
//! literals). Text a WASM module sends, or a VIA definition file holds, is
//! stored here once per distinct string, so replugging a device doesn't
//! grow memory, and each owner (a module id, a keyboard) may add at most
//! [`MODULE_BUDGET`] bytes, so a hostile one can't grow it without limit.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use anyhow::{bail, Result};

/// Most new text one module may intern, in bytes.
pub const MODULE_BUDGET: usize = 256 * 1024;

#[derive(Default)]
struct Interner {
    strings: HashSet<&'static str>,
    lists: HashSet<&'static [&'static str]>,
    used: HashMap<String, usize>,
}

fn interner() -> &'static Mutex<Interner> {
    static I: OnceLock<Mutex<Interner>> = OnceLock::new();
    I.get_or_init(Default::default)
}

impl Interner {
    fn charge(&mut self, module: &str, bytes: usize) -> Result<()> {
        let used = self.used.entry(module.to_owned()).or_default();
        if *used + bytes > MODULE_BUDGET {
            bail!("module '{module}' sent more than {MODULE_BUDGET} bytes of setting text");
        }
        *used += bytes;
        Ok(())
    }

    fn string(&mut self, module: Option<&str>, s: &str) -> Result<&'static str> {
        if let Some(found) = self.strings.get(s) {
            return Ok(found);
        }
        if let Some(m) = module {
            self.charge(m, s.len())?;
        }
        let leaked: &'static str = Box::leak(s.to_owned().into_boxed_str());
        self.strings.insert(leaked);
        Ok(leaked)
    }
}

/// Text the host itself trusts (module.toml fields, checked for length).
pub fn host(s: &str) -> &'static str {
    let mut i = interner().lock().unwrap_or_else(|e| e.into_inner());
    i.string(None, s).expect("host strings are not charged")
}

/// Text a module sent, charged to that module.
pub fn module(module: &str, s: &str) -> Result<&'static str> {
    let mut i = interner().lock().unwrap_or_else(|e| e.into_inner());
    i.string(Some(module), s)
}

/// A list of strings a module sent (its watched settings).
pub fn list(module: &str, items: &[String]) -> Result<&'static [&'static str]> {
    let mut i = interner().lock().unwrap_or_else(|e| e.into_inner());
    let mut v = Vec::with_capacity(items.len());
    for s in items {
        v.push(i.string(Some(module), s)?);
    }
    if let Some(found) = i.lists.get(v.as_slice()) {
        return Ok(found);
    }
    i.charge(module, v.len() * std::mem::size_of::<&str>())?;
    let leaked: &'static [&'static str] = Box::leak(v.into_boxed_slice());
    i.lists.insert(leaked);
    Ok(leaked)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_text_is_stored_once() {
        let a = module("t-once", "logo_effect").unwrap();
        let b = module("t-once", &String::from("logo_effect")).unwrap();
        assert!(std::ptr::eq(a, b));
        let l1 = list("t-once", &["dpi".into()]).unwrap();
        let l2 = list("t-once", &["dpi".into()]).unwrap();
        assert!(std::ptr::eq(l1, l2));
    }

    #[test]
    fn a_module_cant_grow_it_without_limit() {
        let chunk = "x".repeat(64 * 1024);
        for n in 0..4 {
            module("t-greedy", &format!("{n}{chunk}")[..64 * 1024]).unwrap();
        }
        let err = module("t-greedy", "one more").unwrap_err();
        assert!(err.to_string().contains("more than"), "{err}");
        // Text already stored costs nothing.
        assert!(module("t-greedy", &format!("0{chunk}")[..64 * 1024]).is_ok());
        // Other modules are not affected.
        assert!(module("t-other", "one more").is_ok());
    }
}
