//! Saved settings per device (PLAN.md Phase 5): `profiles/<device-id>.toml`.
//!
//! Each device has one or more named profiles ("Default", "Work", "Game")
//! and one of them is active. Every value set from a client, or noticed
//! changing on the device, is written to the active profile; when the device
//! appears again (service start, replug, rescan, resume) the active profile
//! is applied to it. Many devices forget their settings when they lose
//! power, and some (the Arctis Nova 7's auto-off) can't be read back at all.
//!
//! ```toml
//! device = "razer:1532:00ab:0"
//! name = "Basilisk V3 Pro"
//! active = "Game"
//!
//! [[profile]]
//! name = "Default"
//! [profile.values]
//! dpi = 1600
//! polling_rate = "1000 Hz"
//!
//! [[profile]]
//! name = "Game"
//! [profile.values]
//! dpi = 2200
//! polling_rate = "1000 Hz"
//! ```
//!
//! Writes are batched: a slider drag changes a value many times a second, so
//! files are saved at most once per [`SAVE_DELAY`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use openperiph_core::{parse_color, SettingKind, Value};
use serde::{Deserialize, Serialize};
use tracing::warn;

pub use openperiph_ipc::Profiles;

/// The profile every device starts with.
pub const DEFAULT: &str = "Default";
/// How long after a change the file is written.
pub const SAVE_DELAY: Duration = Duration::from_secs(1);
const MAX_PROFILES: usize = 16;
const MAX_NAME: usize = 32;

const HEADER: &str = "# OpenPeriph profiles for one device. Written by the service; \
edit only while it is stopped.\n\n";

/// A saved value. Colours are stored as `"#RRGGBB"`; the setting's kind
/// says how to read a value back ([`Saved::to_value`]).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Saved {
    Bool(bool),
    Int(i64),
    Text(String),
}

impl Saved {
    /// `None` for keymaps and macros: the device keeps those itself, so
    /// profiles don't (PLAN.md Phase 8).
    pub fn of(v: &Value) -> Option<Self> {
        Some(match v {
            Value::Bool(b) => Saved::Bool(*b),
            Value::Int(i) => Saved::Int(*i),
            Value::Text(t) => Saved::Text(t.clone()),
            Value::Color(_) => Saved::Text(v.to_string()),
            Value::Keymap(_) | Value::Macros(_) => return None,
        })
    }

    /// The value for a setting of this kind, or `None` if it doesn't fit
    /// (the module changed the setting since it was saved). Info settings
    /// are never applied.
    pub fn to_value(&self, kind: &SettingKind) -> Option<Value> {
        let v = match (kind, self) {
            (SettingKind::Range { .. }, Saved::Int(i)) => Value::Int(*i),
            (SettingKind::Toggle, Saved::Bool(b)) => Value::Bool(*b),
            (SettingKind::Choice(_), Saved::Text(t)) => Value::Text(t.clone()),
            (SettingKind::Color, Saved::Text(t)) => Value::Color(parse_color(t).ok()?),
            _ => return None,
        };
        v.check_for(kind).ok()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    #[serde(default)]
    pub values: BTreeMap<String, Saved>,
}

/// One device's file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeviceProfiles {
    pub device: String,
    /// The device's name when last seen, for people reading the file.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub active: String,
    #[serde(rename = "profile", default)]
    pub profiles: Vec<Profile>,
}

impl DeviceProfiles {
    fn new(device: &str, name: &str) -> Self {
        Self {
            device: device.into(),
            name: name.into(),
            active: DEFAULT.into(),
            profiles: vec![Profile {
                name: DEFAULT.into(),
                values: BTreeMap::new(),
            }],
        }
    }

    /// Fix what a hand-edited file may get wrong: no profiles, a missing
    /// active one, duplicate names.
    fn normalize(&mut self) {
        let mut seen = HashSet::new();
        self.profiles
            .retain(|p| !p.name.trim().is_empty() && seen.insert(p.name.to_lowercase()));
        if self.profiles.is_empty() {
            self.profiles.push(Profile {
                name: DEFAULT.into(),
                values: BTreeMap::new(),
            });
        }
        if !self.profiles.iter().any(|p| p.name == self.active) {
            self.active = self.profiles[0].name.clone();
        }
    }

    pub fn summary(&self) -> Profiles {
        Profiles {
            active: self.active.clone(),
            names: self.profiles.iter().map(|p| p.name.clone()).collect(),
        }
    }

    fn active_mut(&mut self) -> &mut Profile {
        let i = self
            .profiles
            .iter()
            .position(|p| p.name == self.active)
            .unwrap_or(0);
        &mut self.profiles[i]
    }

    pub fn active_values(&self) -> Vec<(String, Saved)> {
        self.profiles
            .iter()
            .find(|p| p.name == self.active)
            .map(|p| {
                p.values
                    .iter()
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.profiles.iter().position(|p| p.name == name)
    }

    /// Fails if another profile already has this name, in any case.
    fn check_free(&self, name: &str, except: Option<usize>) -> Result<()> {
        match self
            .profiles
            .iter()
            .enumerate()
            .find(|(i, p)| Some(*i) != except && p.name.eq_ignore_ascii_case(name))
        {
            Some((_, p)) => bail!("There's already a profile called “{}”.", p.name),
            None => Ok(()),
        }
    }
}

/// Trim a profile name and check it.
pub fn clean_name(name: &str) -> Result<String> {
    let name = name.trim();
    if name.is_empty() {
        bail!("Give the profile a name.");
    }
    if name.chars().count() > MAX_NAME {
        bail!("Use at most {MAX_NAME} characters.");
    }
    if name.chars().any(char::is_control) {
        bail!("The name can't contain control characters.");
    }
    Ok(name.to_owned())
}

/// A device id as a file name: `razer:1532:00ab:0` → `razer-1532-00ab-0`.
/// Anything but letters, digits, `.`, `_` and `-` becomes `-`.
pub fn file_stem(device: &str) -> String {
    let s: String = device
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                c
            } else {
                '-'
            }
        })
        .collect();
    if s.is_empty() {
        "device".into()
    } else {
        s
    }
}

/// FNV-1a, for a stable suffix when two ids map to the same file name.
fn short_hash(s: &str) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for b in s.bytes() {
        h ^= b as u32;
        h = h.wrapping_mul(0x0100_0193);
    }
    format!("{h:08x}")
}

fn read(path: &Path) -> Result<Option<DeviceProfiles>> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let p = toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    Ok(Some(p))
}

fn write(p: &DeviceProfiles, path: &Path) -> Result<()> {
    let text = format!("{HEADER}{}", toml::to_string(p)?);
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
}

/// All devices' profiles, loaded when a device first appears.
pub struct Store {
    /// `None` keeps everything in memory (tests).
    dir: Option<PathBuf>,
    devices: HashMap<String, (PathBuf, DeviceProfiles)>,
    dirty: HashSet<String>,
    save_due: Option<Instant>,
}

impl Store {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self {
            dir,
            devices: HashMap::new(),
            dirty: HashSet::new(),
            save_due: None,
        }
    }

    /// Where a device's file lives. Two ids that clean up to the same name
    /// (`a:b` and `a-b`) get a hash suffix instead of sharing a file.
    fn path_for(dir: &Path, device: &str) -> PathBuf {
        let plain = dir.join(format!("{}.toml", file_stem(device)));
        match read(&plain) {
            Ok(Some(p)) if p.device != device => {
                dir.join(format!("{}-{}.toml", file_stem(device), short_hash(device)))
            }
            _ => plain,
        }
    }

    /// The device's profiles, read from its file the first time (or made
    /// fresh if there is none). A file that can't be read is left alone and
    /// the device runs on a fresh profile kept in memory only, so a typo
    /// never loses what the user wrote.
    pub fn open(&mut self, device: &str, name: &str) -> &DeviceProfiles {
        if !self.devices.contains_key(device) {
            // An empty path means "keep in memory only".
            let (path, profiles) = match &self.dir {
                Some(dir) => {
                    let path = Self::path_for(dir, device);
                    match read(&path) {
                        Ok(Some(mut p)) => {
                            p.normalize();
                            (path, p)
                        }
                        Ok(None) => (path, DeviceProfiles::new(device, name)),
                        Err(e) => {
                            warn!(%device, "profiles: {e:#}; not saving changes this session");
                            (PathBuf::new(), DeviceProfiles::new(device, name))
                        }
                    }
                }
                None => (PathBuf::new(), DeviceProfiles::new(device, name)),
            };
            self.devices.insert(device.to_owned(), (path, profiles));
        }
        let entry = self.devices.get_mut(device).expect("just inserted");
        if entry.1.name != name && !name.is_empty() {
            entry.1.name = name.to_owned();
        }
        &self.devices[device].1
    }

    pub fn get(&self, device: &str) -> Option<&DeviceProfiles> {
        self.devices.get(device).map(|e| &e.1)
    }

    fn get_mut(&mut self, device: &str) -> Result<&mut DeviceProfiles> {
        match self.devices.get_mut(device) {
            Some(e) => Ok(&mut e.1),
            None => bail!("no profiles for '{device}'"),
        }
    }

    fn touch(&mut self, device: &str) {
        self.dirty.insert(device.to_owned());
        if self.save_due.is_none() {
            self.save_due = Some(Instant::now() + SAVE_DELAY);
        }
    }

    /// Save a value to the device's active profile. Returns true if it was
    /// new.
    pub fn record(&mut self, device: &str, setting: &str, value: &Value) -> bool {
        let Ok(p) = self.get_mut(device) else {
            return false;
        };
        let Some(saved) = Saved::of(value) else {
            return false;
        };
        let profile = p.active_mut();
        if profile.values.get(setting) == Some(&saved) {
            return false;
        }
        profile.values.insert(setting.to_owned(), saved);
        self.touch(device);
        true
    }

    /// Values read from the device for settings no profile has yet (a new
    /// device, or a setting a module added): every profile that lacks one
    /// starts from what the device has now.
    pub fn fill_missing(&mut self, device: &str, values: &[(String, Value)]) {
        let Ok(p) = self.get_mut(device) else { return };
        let mut changed = false;
        for profile in &mut p.profiles {
            for (id, v) in values {
                if !profile.values.contains_key(id) {
                    if let Some(saved) = Saved::of(v) {
                        profile.values.insert(id.clone(), saved);
                        changed = true;
                    }
                }
            }
        }
        if changed {
            self.touch(device);
        }
    }

    /// Switch the active profile. Returns the values to apply.
    pub fn use_profile(&mut self, device: &str, name: &str) -> Result<Vec<(String, Saved)>> {
        let p = self.get_mut(device)?;
        let Some(i) = p.find(name) else {
            bail!("no profile '{name}'");
        };
        p.active = p.profiles[i].name.clone();
        let values = p.active_values();
        self.touch(device);
        Ok(values)
    }

    /// A copy of the active profile under a new name, made active. The
    /// device already has these values, so nothing needs applying.
    pub fn create(&mut self, device: &str, name: &str) -> Result<()> {
        let name = clean_name(name)?;
        let p = self.get_mut(device)?;
        if p.profiles.len() >= MAX_PROFILES {
            bail!("A device can have at most {MAX_PROFILES} profiles.");
        }
        p.check_free(&name, None)?;
        let values = p.active_mut().values.clone();
        p.profiles.push(Profile {
            name: name.clone(),
            values,
        });
        p.active = name;
        self.touch(device);
        Ok(())
    }

    /// Add a profile with these values over a copy of the active one's
    /// (so settings the file doesn't mention keep today's values). A name
    /// in use gets " (2)", " (3)"… The active profile stays. Returns the
    /// name it was saved under.
    pub fn add(&mut self, device: &str, name: &str, values: &[(String, Value)]) -> Result<String> {
        let base = clean_name(name).unwrap_or_else(|_| "Imported".into());
        let p = self.get_mut(device)?;
        if p.profiles.len() >= MAX_PROFILES {
            bail!("A device can have at most {MAX_PROFILES} profiles.");
        }
        let mut name = base.clone();
        let mut n = 2;
        while p.check_free(&name, None).is_err() {
            let suffix = format!(" ({n})");
            let keep = MAX_NAME.saturating_sub(suffix.chars().count());
            name = base.chars().take(keep).collect::<String>() + &suffix;
            n += 1;
        }
        let mut saved = p.active_mut().values.clone();
        for (id, v) in values {
            if let Some(s) = Saved::of(v) {
                saved.insert(id.clone(), s);
            }
        }
        p.profiles.push(Profile {
            name: name.clone(),
            values: saved,
        });
        self.touch(device);
        Ok(name)
    }

    /// The profile to switch to when the device's `setting` became
    /// `value` by itself: the one other profile that names that value, or,
    /// if several do, the one called like it ("POE2" for the on-board
    /// profile "POE2", as an import names them). `None` when the active
    /// profile names it already or nothing fits. A mouse's on-board
    /// profile button picks the OpenPeriph profile this way.
    pub fn linked(&self, device: &str, setting: &str, value: &Value) -> Option<String> {
        let p = self.get(device)?;
        let want = Saved::of(value)?;
        let active = p.profiles.iter().find(|x| x.name == p.active)?;
        if active.values.get(setting) == Some(&want) {
            return None;
        }
        let candidates: Vec<&Profile> = p
            .profiles
            .iter()
            .filter(|x| x.name != p.active && x.values.get(setting) == Some(&want))
            .collect();
        match candidates.as_slice() {
            [one] => Some(one.name.clone()),
            many => {
                let Value::Text(t) = value else { return None };
                let named: Vec<_> = many
                    .iter()
                    .filter(|x| x.name.eq_ignore_ascii_case(t))
                    .collect();
                match named.as_slice() {
                    [one] => Some(one.name.clone()),
                    _ => None,
                }
            }
        }
    }

    pub fn rename(&mut self, device: &str, from: &str, to: &str) -> Result<()> {
        let to = clean_name(to)?;
        let p = self.get_mut(device)?;
        let Some(i) = p.find(from) else {
            bail!("no profile '{from}'");
        };
        p.check_free(&to, Some(i))?;
        if p.active == from {
            p.active = to.clone();
        }
        p.profiles[i].name = to;
        self.touch(device);
        Ok(())
    }

    /// Delete a profile (never the last one). If it was active, the first
    /// remaining one becomes active and its values are returned to apply.
    pub fn delete(&mut self, device: &str, name: &str) -> Result<Option<Vec<(String, Saved)>>> {
        let p = self.get_mut(device)?;
        let Some(i) = p.find(name) else {
            bail!("no profile '{name}'");
        };
        if p.profiles.len() == 1 {
            bail!("A device always keeps one profile.");
        }
        p.profiles.remove(i);
        let switched = if p.active == name {
            p.active = p.profiles[0].name.clone();
            Some(p.active_values())
        } else {
            None
        };
        self.touch(device);
        Ok(switched)
    }

    /// When [`Store::flush`] should run.
    pub fn deadline(&self) -> Option<Instant> {
        self.save_due
    }

    /// Write every changed file.
    pub fn flush(&mut self) {
        self.save_due = None;
        for device in std::mem::take(&mut self.dirty) {
            let Some((path, p)) = self.devices.get(&device) else {
                continue;
            };
            if path.as_os_str().is_empty() {
                continue; // in memory only
            }
            if let Err(e) = write(p, path) {
                warn!(%device, "saving profiles: {e:#}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("openperiph-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const DPI: SettingKind = SettingKind::Range {
        min: 100,
        max: 3200,
        step: 100,
    };

    #[test]
    fn values_round_trip_through_their_kind() {
        let choice = SettingKind::Choice(vec!["Off".into(), "High".into()]);
        for (v, kind) in [
            (Value::Int(1600), DPI),
            (Value::Bool(true), SettingKind::Toggle),
            (Value::Text("High".into()), choice.clone()),
            (Value::Color([0, 0xff, 0x6a]), SettingKind::Color),
        ] {
            assert_eq!(Saved::of(&v).unwrap().to_value(&kind), Some(v));
        }
        // Saved values that no longer fit are dropped, never sent.
        assert_eq!(Saved::Text("Loud".into()).to_value(&choice), None);
        assert_eq!(Saved::Int(1).to_value(&SettingKind::Toggle), None);
        assert_eq!(Saved::Int(1).to_value(&SettingKind::Info), None);
        assert_eq!(Saved::Int(9999).to_value(&DPI), Some(Value::Int(3200)));
    }

    #[test]
    fn imported_profiles_are_added_beside_the_active_one() {
        let mut s = Store::new(None);
        let d = "razer:1532:00ab:0";
        s.open(d, "Basilisk V3 Pro");
        s.record(d, "dpi", &Value::Int(800));
        s.record(d, "polling_rate", &Value::Text("500 Hz".into()));
        let poe = [
            ("onboard_profile".to_owned(), Value::Text("POE2".into())),
            ("dpi".to_owned(), Value::Int(1600)),
        ];
        assert_eq!(s.add(d, "POE2", &poe).unwrap(), "POE2");
        // A second import of the same name doesn't replace it.
        assert_eq!(s.add(d, "POE2", &poe).unwrap(), "POE2 (2)");
        let p = s.get(d).unwrap();
        assert_eq!(p.active, DEFAULT);
        let added = &p.profiles[1].values;
        assert_eq!(added.get("dpi"), Some(&Saved::Int(1600)));
        // What the file doesn't say comes from the active profile.
        assert_eq!(
            added.get("polling_rate"),
            Some(&Saved::Text("500 Hz".into()))
        );
    }

    #[test]
    fn the_onboard_profile_picks_the_profile_that_names_it() {
        let mut s = Store::new(None);
        let d = "m";
        s.open(d, "Mouse");
        s.record(d, "onboard_profile", &Value::Text("Desktop-Default".into()));
        let poe = [("onboard_profile".to_owned(), Value::Text("POE2".into()))];
        s.add(d, "POE2", &poe).unwrap();
        let poe2 = Value::Text("POE2".into());
        assert_eq!(s.linked(d, "onboard_profile", &poe2), Some("POE2".into()));
        // Nobody names profile 1: stay, and record it as usual.
        assert_eq!(
            s.linked(d, "onboard_profile", &Value::Text("Profile 1".into())),
            None
        );
        // Two profiles naming it: the one called like it.
        s.add(d, "League", &poe).unwrap();
        assert_eq!(s.linked(d, "onboard_profile", &poe2), Some("POE2".into()));
        s.add(
            d,
            "Other",
            &[(
                "onboard_profile".to_owned(),
                Value::Text("Profile 3".into()),
            )],
        )
        .unwrap();
        s.add(
            d,
            "Other 2",
            &[(
                "onboard_profile".to_owned(),
                Value::Text("Profile 3".into()),
            )],
        )
        .unwrap();
        assert_eq!(
            s.linked(d, "onboard_profile", &Value::Text("Profile 3".into())),
            None
        );
        // The active one names it already: nothing to switch.
        s.use_profile(d, "POE2").unwrap();
        assert_eq!(s.linked(d, "onboard_profile", &poe2), None);
    }

    #[test]
    fn file_names_are_safe() {
        assert_eq!(file_stem("razer:1532:00ab:0"), "razer-1532-00ab-0");
        assert_eq!(
            file_stem(r"ddc:\\.\DISPLAY1:ABC 123"),
            "ddc---.-DISPLAY1-ABC-123"
        );
        assert_eq!(file_stem(""), "device");
    }

    #[test]
    fn changes_are_saved_and_read_back() {
        let dir = temp_dir("profiles");
        let mut s = Store::new(Some(dir.clone()));
        let p = s.open("razer:1532:00ab:0", "Basilisk");
        assert_eq!(p.summary().names, [DEFAULT]);
        assert!(s.record("razer:1532:00ab:0", "dpi", &Value::Int(1600)));
        assert!(!s.record("razer:1532:00ab:0", "dpi", &Value::Int(1600)));
        assert!(s.deadline().is_some());
        s.flush();
        assert!(s.deadline().is_none());
        let file = dir.join("razer-1532-00ab-0.toml");
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("# OpenPeriph profiles"), "{text}");
        assert!(text.contains("dpi = 1600"), "{text}");

        let mut again = Store::new(Some(dir.clone()));
        let p = again.open("razer:1532:00ab:0", "Basilisk");
        assert_eq!(p.active_values(), [("dpi".into(), Saved::Int(1600))]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn named_profiles() {
        let mut s = Store::new(None);
        let d = "m";
        s.open(d, "Mouse");
        s.record(d, "dpi", &Value::Int(800));
        s.create(d, " Game ").unwrap();
        assert_eq!(s.get(d).unwrap().summary().active, "Game");
        s.record(d, "dpi", &Value::Int(2400));
        let err = s.create(d, "game").unwrap_err().to_string();
        assert_eq!(err, "There's already a profile called “Game”.", "any case");
        assert!(s.create(d, "  ").is_err());

        assert_eq!(
            s.use_profile(d, DEFAULT).unwrap(),
            [("dpi".into(), Saved::Int(800))]
        );
        assert!(s.use_profile(d, "Nope").is_err());

        s.rename(d, "Game", "Play").unwrap();
        assert!(s.rename(d, "Play", "default").is_err());
        s.rename(d, DEFAULT, "Work").unwrap();
        assert_eq!(s.get(d).unwrap().summary().active, "Work");

        // Deleting the active one switches and hands back its values.
        assert_eq!(
            s.delete(d, "Work").unwrap(),
            Some(vec![("dpi".into(), Saved::Int(2400))])
        );
        assert_eq!(
            s.get(d).unwrap().summary(),
            Profiles {
                active: "Play".into(),
                names: vec!["Play".into()]
            }
        );
        assert!(s.delete(d, "Play").is_err(), "the last one stays");
    }

    #[test]
    fn missing_values_come_from_the_device() {
        let mut s = Store::new(None);
        s.open("m", "Mouse");
        s.record("m", "dpi", &Value::Int(800));
        s.create("m", "Game").unwrap();
        s.fill_missing(
            "m",
            &[
                ("dpi".into(), Value::Int(1600)),
                ("rate".into(), Value::Text("1000 Hz".into())),
            ],
        );
        for name in [DEFAULT, "Game"] {
            let values = s.use_profile("m", name).unwrap();
            assert_eq!(
                values,
                [
                    ("dpi".into(), Saved::Int(800)),
                    ("rate".into(), Saved::Text("1000 Hz".into()))
                ]
            );
        }
    }

    #[test]
    fn hand_edited_files_are_repaired_or_left_alone() {
        let dir = temp_dir("profiles-bad");
        fs::write(
            dir.join("m.toml"),
            "device = \"m\"\nactive = \"Gone\"\n[[profile]]\nname = \"A\"\n[[profile]]\nname = \"a\"\n",
        )
        .unwrap();
        fs::write(dir.join("broken.toml"), "device = ").unwrap();
        let mut s = Store::new(Some(dir.clone()));
        assert_eq!(
            s.open("m", "Mouse").summary(),
            Profiles {
                active: "A".into(),
                names: vec!["A".into()]
            }
        );
        // A file that doesn't parse is never overwritten.
        s.open("broken", "B");
        s.record("broken", "dpi", &Value::Int(1));
        s.flush();
        assert_eq!(
            fs::read_to_string(dir.join("broken.toml")).unwrap(),
            "device = "
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn ids_that_clean_up_alike_get_their_own_files() {
        let dir = temp_dir("profiles-clash");
        let mut s = Store::new(Some(dir.clone()));
        s.open("a:b", "One");
        s.record("a:b", "x", &Value::Int(1));
        s.flush();
        s.open("a-b", "Two");
        s.record("a-b", "x", &Value::Int(2));
        s.flush();
        let mut files: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort();
        assert_eq!(files.len(), 2, "{files:?}");
        assert_eq!(files[0], format!("a-b-{}.toml", short_hash("a-b")));
        assert_eq!(files[1], "a-b.toml");
        fs::remove_dir_all(dir).unwrap();
    }
}
