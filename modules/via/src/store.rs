//! Files the VIA module keeps: keyboard definitions and keymap backups.
//!
//! - `<keyboards>\<vvvv>-<pppp>.json`: the definition for a VID:PID, and
//!   `<vvvv>-<pppp>.source` with one line saying where it came from.
//! - `<backups>\<device id>\original.json`: the keymap and macros as
//!   OpenPeriph first found them, written before its first change and
//!   **never overwritten**; `before-<time>.json`: before the first change of
//!   each connection (the last [`KEEP_BEFORE`] are kept);
//!   `manual-<time>.json`: on request.
//!
//! Every write goes to a temporary file first and is then renamed, so a
//! crash never leaves half a file.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{anyhow, bail, Context, Result};
use openperiph_core::BackupInfo;
use serde::{Deserialize, Serialize};

use crate::definition::{self, Definition};

pub const KEEP_BEFORE: usize = 10;

#[derive(Debug, Clone)]
pub struct Store {
    pub keyboards: PathBuf,
    pub backups: PathBuf,
}

/// What a keyboard stores, as saved in a backup file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub format: u32,
    pub device: String,
    pub kind: String,
    pub taken: u64,
    pub protocol: u16,
    pub layers: u8,
    pub rows: u8,
    pub cols: u8,
    /// Per layer, `rows × cols` keycodes in matrix order.
    pub keymap: Vec<Vec<u16>>,
    pub macro_count: u8,
    /// The whole macro buffer, hex.
    #[serde(default)]
    pub macros: String,
    #[serde(default)]
    pub layout_options: Option<u32>,
}

impl Snapshot {
    pub fn macro_bytes(&self) -> Result<Vec<u8>> {
        let s = self.macros.as_bytes();
        if !s.len().is_multiple_of(2) {
            bail!("bad macro bytes in backup");
        }
        s.chunks(2)
            .map(|c| {
                u8::from_str_radix(std::str::from_utf8(c).unwrap_or("zz"), 16)
                    .map_err(|_| anyhow!("bad macro bytes in backup"))
            })
            .collect()
    }

    pub fn set_macro_bytes(&mut self, b: &[u8]) {
        self.macros = b.iter().map(|x| format!("{x:02x}")).collect();
    }

    fn info(&self, name: &str) -> BackupInfo {
        BackupInfo {
            name: name.to_owned(),
            kind: self.kind.clone(),
            taken: self.taken,
        }
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Write `bytes` to `path` through a temporary file.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, bytes).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
}

/// A device id as a folder name (`:` and other unsafe characters → `-`).
fn safe(id: &str) -> String {
    id.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect()
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
}

impl Store {
    fn definition_path(&self, vid: u16, pid: u16, ext: &str) -> PathBuf {
        self.keyboards.join(format!("{vid:04x}-{pid:04x}.{ext}"))
    }

    /// The stored definition for a VID:PID, and its source line.
    /// `Ok(None)`: there is none. `Err`: there is one but it's unusable.
    pub fn load_definition(
        &self,
        vid: u16,
        pid: u16,
    ) -> Result<Option<(Definition, Option<String>)>> {
        let path = self.definition_path(vid, pid, "json");
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
        };
        let def = definition::parse(&text)?;
        check_ids(&def, vid, pid)?;
        let source = fs::read_to_string(self.definition_path(vid, pid, "source"))
            .ok()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        Ok(Some((def, source)))
    }

    /// Check and store a definition for a VID:PID. `source` is a short line
    /// such as "file qk75.json".
    pub fn save_definition(
        &self,
        vid: u16,
        pid: u16,
        text: &str,
        source: &str,
    ) -> Result<Definition> {
        let def = definition::parse(text)?;
        check_ids(&def, vid, pid)?;
        write_atomic(&self.definition_path(vid, pid, "json"), text.as_bytes())?;
        let line: String = source
            .chars()
            .filter(|c| !c.is_control())
            .take(120)
            .collect();
        write_atomic(&self.definition_path(vid, pid, "source"), line.as_bytes())?;
        Ok(def)
    }

    pub fn remove_definition(&self, vid: u16, pid: u16) -> Result<()> {
        for ext in ["json", "source"] {
            match fs::remove_file(self.definition_path(vid, pid, ext)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e.into()),
                _ => {}
            }
        }
        Ok(())
    }

    fn backup_dir(&self, device: &str) -> PathBuf {
        self.backups.join(safe(device))
    }

    pub fn has_original(&self, device: &str) -> bool {
        self.backup_dir(device).join("original.json").exists()
    }

    /// Save a snapshot. `kind` "original" is written only if there is none
    /// yet; "before-edit" keeps the newest [`KEEP_BEFORE`].
    pub fn save_backup(&self, snap: &Snapshot) -> Result<BackupInfo> {
        let dir = self.backup_dir(&snap.device);
        let base = match snap.kind.as_str() {
            "original" => "original".to_owned(),
            "before-edit" => format!("before-{}", snap.taken),
            _ => format!("manual-{}", snap.taken),
        };
        let mut name = base.clone();
        let mut path = dir.join(format!("{name}.json"));
        if snap.kind == "original" && path.exists() {
            bail!("the original backup already exists");
        }
        // Two backups in the same second keep both.
        let mut n = 2;
        while path.exists() {
            name = format!("{base}-{n}");
            path = dir.join(format!("{name}.json"));
            n += 1;
        }
        let text = serde_json::to_string_pretty(snap)?;
        write_atomic(&path, text.as_bytes())?;
        if snap.kind == "before-edit" {
            let mut before: Vec<_> = self
                .list(&snap.device)?
                .into_iter()
                .filter(|b| b.kind == "before-edit")
                .collect();
            before.sort_by(|a, b| {
                b.taken
                    .cmp(&a.taken)
                    .then(b.name.len().cmp(&a.name.len()))
                    .then(b.name.cmp(&a.name))
            });
            for old in before.into_iter().skip(KEEP_BEFORE) {
                let _ = fs::remove_file(dir.join(format!("{}.json", old.name)));
            }
        }
        Ok(snap.info(&name))
    }

    /// Every backup of a device, newest first (the original last).
    pub fn list(&self, device: &str) -> Result<Vec<BackupInfo>> {
        let dir = self.backup_dir(device);
        let mut out = Vec::new();
        let entries = match fs::read_dir(&dir) {
            Ok(e) => e,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(out),
            Err(e) => return Err(e.into()),
        };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            let Some(name) = p.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else {
                continue;
            };
            if let Ok(snap) = self.load_backup(device, &name) {
                out.push(snap.info(&name));
            }
        }
        // Newest first; within one second, the later file (longer name, `-2`).
        out.sort_by(|a, b| {
            (a.kind == "original")
                .cmp(&(b.kind == "original"))
                .then(b.taken.cmp(&a.taken))
                .then(b.name.len().cmp(&a.name.len()))
                .then(b.name.cmp(&a.name))
        });
        Ok(out)
    }

    pub fn load_backup(&self, device: &str, name: &str) -> Result<Snapshot> {
        if !valid_name(name) {
            bail!("no backup called '{name}'");
        }
        let path = self.backup_dir(device).join(format!("{name}.json"));
        let text = fs::read_to_string(&path).map_err(|_| anyhow!("no backup called '{name}'"))?;
        let snap: Snapshot =
            serde_json::from_str(&text).with_context(|| format!("reading {}", path.display()))?;
        if snap.device != device {
            bail!("backup '{name}' is for another device");
        }
        Ok(snap)
    }
}

fn check_ids(def: &Definition, vid: u16, pid: u16) -> Result<()> {
    if (def.vendor_id, def.product_id) != (vid, pid) {
        bail!(
            "this definition is for {:04x}:{:04x}, not this keyboard ({vid:04x}:{pid:04x})",
            def.vendor_id,
            def.product_id
        );
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::definition::tests::QK75;

    pub fn temp_store(tag: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("openperiph-via-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Store {
            keyboards: dir.join("keyboards"),
            backups: dir.join("backups"),
        }
    }

    fn snap(kind: &str, taken: u64) -> Snapshot {
        Snapshot {
            format: 1,
            device: "via:320f:5055:0".into(),
            kind: kind.into(),
            taken,
            protocol: 11,
            layers: 1,
            rows: 1,
            cols: 2,
            keymap: vec![vec![4, 5]],
            macro_count: 0,
            macros: String::new(),
            layout_options: None,
        }
    }

    #[test]
    fn definitions_are_checked_and_stored() {
        let s = temp_store("defs");
        assert!(s.load_definition(0x320f, 0x5055).unwrap().is_none());
        let e = s
            .save_definition(0x1234, 0x5678, QK75, "file x.json")
            .unwrap_err();
        assert!(e.to_string().contains("not this keyboard"), "{e}");
        assert!(s.save_definition(0x320f, 0x5055, "{", "file").is_err());
        s.save_definition(0x320f, 0x5055, QK75, "file qk75.json\n")
            .unwrap();
        let (d, src) = s.load_definition(0x320f, 0x5055).unwrap().unwrap();
        assert_eq!(d.name, "Test75");
        assert_eq!(src.as_deref(), Some("file qk75.json"));
        s.remove_definition(0x320f, 0x5055).unwrap();
        assert!(s.load_definition(0x320f, 0x5055).unwrap().is_none());
        s.remove_definition(0x320f, 0x5055).unwrap();
    }

    #[test]
    fn the_original_is_never_overwritten_and_old_session_backups_go() {
        let s = temp_store("backups");
        s.save_backup(&snap("original", 1)).unwrap();
        let mut again = snap("original", 2);
        again.keymap = vec![vec![9, 9]];
        assert!(s.save_backup(&again).is_err());
        assert_eq!(
            s.load_backup("via:320f:5055:0", "original").unwrap().keymap,
            [[4, 5]]
        );
        for t in 10..10 + KEEP_BEFORE as u64 + 3 {
            s.save_backup(&snap("before-edit", t)).unwrap();
        }
        let list = s.list("via:320f:5055:0").unwrap();
        assert_eq!(list.len(), KEEP_BEFORE + 1);
        assert_eq!(list[0].name, format!("before-{}", 12 + KEEP_BEFORE));
        assert_eq!(list.last().unwrap().name, "original");
        assert!(s.load_backup("via:320f:5055:0", "../x").is_err());
        assert!(s.load_backup("via:other", "original").is_err());
    }

    #[test]
    fn macro_bytes_round_trip() {
        let mut sn = snap("manual", 1);
        sn.set_macro_bytes(&[0, 1, 0xab]);
        assert_eq!(sn.macros, "0001ab");
        assert_eq!(sn.macro_bytes().unwrap(), [0, 1, 0xab]);
    }
}
