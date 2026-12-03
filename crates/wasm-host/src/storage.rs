//! Small key-value storage per module, kept in `module-data/<id>.json`.

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::Mutex;

use anyhow::{bail, Context, Result};

/// Most bytes (keys + values) one module may keep.
pub const MAX_BYTES: usize = 64 * 1024;
/// Most keys one module may keep.
pub const MAX_KEYS: usize = 256;
const MAX_KEY_LEN: usize = 128;

pub struct Storage {
    /// `None` = in memory only (tests).
    file: Option<PathBuf>,
    data: Mutex<Option<BTreeMap<String, Vec<u8>>>>,
}

impl Storage {
    pub fn new(file: Option<PathBuf>) -> Self {
        Self {
            file,
            data: Mutex::new(None),
        }
    }

    fn with<R>(&self, f: impl FnOnce(&mut BTreeMap<String, Vec<u8>>) -> R) -> R {
        let mut guard = self.data.lock().unwrap_or_else(|e| e.into_inner());
        let data = guard.get_or_insert_with(|| self.load().unwrap_or_default());
        f(data)
    }

    fn load(&self) -> Option<BTreeMap<String, Vec<u8>>> {
        let text = fs::read_to_string(self.file.as_ref()?).ok()?;
        let hex: BTreeMap<String, String> = serde_json::from_str(&text).ok()?;
        Some(
            hex.into_iter()
                .filter_map(|(k, v)| Some((k, from_hex(&v)?)))
                .collect(),
        )
    }

    fn save(&self, data: &BTreeMap<String, Vec<u8>>) -> Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let hex: BTreeMap<&String, String> = data.iter().map(|(k, v)| (k, to_hex(v))).collect();
        if let Some(dir) = file.parent() {
            fs::create_dir_all(dir)?;
        }
        let tmp = file.with_extension("json.tmp");
        fs::write(&tmp, serde_json::to_vec(&hex)?)?;
        fs::rename(&tmp, file).with_context(|| format!("saving {}", file.display()))
    }

    pub fn get(&self, key: &str) -> Option<Vec<u8>> {
        self.with(|d| d.get(key).cloned())
    }

    pub fn set(&self, key: &str, value: Vec<u8>) -> Result<()> {
        if key.is_empty() || key.len() > MAX_KEY_LEN {
            bail!("storage keys are 1–{MAX_KEY_LEN} bytes");
        }
        self.with(|d| {
            let size = |d: &BTreeMap<String, Vec<u8>>| {
                d.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>()
            };
            let old = d.insert(key.to_owned(), value);
            if d.len() > MAX_KEYS || size(d) > MAX_BYTES {
                match old {
                    Some(v) => d.insert(key.to_owned(), v),
                    None => d.remove(key),
                };
                bail!("module storage is full ({MAX_KEYS} keys, {MAX_BYTES} bytes)");
            }
            self.save(d)
        })
    }

    pub fn remove(&self, key: &str) -> Result<()> {
        self.with(|d| {
            if d.remove(key).is_some() {
                self.save(d)?;
            }
            Ok(())
        })
    }
}

fn to_hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn from_hex(s: &str) -> Option<Vec<u8>> {
    if !s.len().is_multiple_of(2) {
        return None;
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_values_across_restarts_and_enforces_limits() {
        let dir = std::env::temp_dir().join(format!("openperiph-storage-{}", std::process::id()));
        let file = dir.join("m.json");
        let s = Storage::new(Some(file.clone()));
        s.set("a", vec![1, 2, 0xff]).unwrap();
        assert_eq!(
            Storage::new(Some(file.clone())).get("a"),
            Some(vec![1, 2, 0xff])
        );

        assert!(s.set("big", vec![0; MAX_BYTES]).is_err());
        assert_eq!(s.get("big"), None, "a refused value is not kept");
        for i in 0..MAX_KEYS - 1 {
            s.set(&format!("k{i}"), vec![]).unwrap();
        }
        assert!(s.set("one-too-many", vec![]).is_err());
        assert!(s.set("", vec![]).is_err());
        s.remove("a").unwrap();
        assert_eq!(Storage::new(Some(file)).get("a"), None);
        let _ = fs::remove_dir_all(dir);
    }
}
