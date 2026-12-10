//! Where OpenPeriph keeps its files, and `config.toml`.
//!
//! Windows: config in `%APPDATA%\OpenPeriph`, logs in `%LOCALAPPDATA%\OpenPeriph\logs`.
//! Linux/macOS: the platform's config and data dirs. `OPENPERIPH_HOME`
//! overrides both (useful for testing and portable installs).

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};

#[derive(Debug, Clone)]
pub struct Paths {
    /// `config.toml`, `profiles/`, `modules/`.
    pub config_dir: PathBuf,
    /// Machine-local state: logs and the single-instance lock.
    pub local_dir: PathBuf,
}

impl Paths {
    pub fn detect() -> Result<Self> {
        if let Some(home) = std::env::var_os("OPENPERIPH_HOME") {
            let home = PathBuf::from(home);
            return Ok(Self {
                config_dir: home.clone(),
                local_dir: home,
            });
        }
        let config = dirs::config_dir().ok_or_else(|| anyhow!("no config directory"))?;
        let local = dirs::data_local_dir().ok_or_else(|| anyhow!("no local data directory"))?;
        Ok(Self {
            config_dir: config.join("OpenPeriph"),
            local_dir: local.join("OpenPeriph"),
        })
    }

    pub fn config_file(&self) -> PathBuf {
        self.config_dir.join("config.toml")
    }

    /// One `<device-id>.toml` per device (Phase 5 profiles).
    pub fn profiles_dir(&self) -> PathBuf {
        self.config_dir.join("profiles")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.local_dir.join("logs")
    }

    pub fn lock_file(&self) -> PathBuf {
        self.local_dir.join("openperiphd.lock")
    }

    /// Create every directory the service and later phases use.
    pub fn create_all(&self) -> Result<()> {
        for dir in [
            self.config_dir.clone(),
            self.profiles_dir(),
            self.config_dir.join("modules"),
            self.logs_dir(),
        ] {
            fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
        }
        Ok(())
    }
}

pub use openperiph_ipc::Config;

const HEADER: &str = "# OpenPeriph settings. Changes apply when the service restarts.\n\n";

/// `Ok(None)` if the file doesn't exist yet.
pub fn load(path: &Path) -> Result<Option<Config>> {
    let text = match fs::read_to_string(path) {
        Ok(t) => t,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let mut c: Config =
        toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
    c.low_battery_percent = c.low_battery_percent.min(100);
    Ok(Some(c))
}

/// Write atomically, so a crash never leaves a half-written file.
pub fn save(config: &Config, path: &Path) -> Result<()> {
    let text = format!("{HEADER}{}", toml::to_string(config)?);
    let tmp = path.with_extension("toml.tmp");
    fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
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

    #[test]
    fn missing_file_is_none_and_round_trip() {
        let dir = temp_dir("config");
        let path = dir.join("config.toml");
        assert_eq!(load(&path).unwrap(), None);

        let c = Config {
            start_at_login: true,
            low_battery_percent: 20,
            ..Default::default()
        };
        save(&c, &path).unwrap();
        assert_eq!(load(&path).unwrap(), Some(c));
        assert!(fs::read_to_string(&path)
            .unwrap()
            .starts_with("# OpenPeriph"));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn all_device_lighting_round_trips() {
        let dir = temp_dir("lighting-config");
        let path = dir.join("config.toml");
        let mut c = Config::default();
        c.lighting.effect = "Static".into();
        c.lighting.color = "#BF5AF2".into();
        c.lighting.follow.insert("via:320f:5055:0".into(), false);
        save(&c, &path).unwrap();
        let back = load(&path).unwrap().unwrap();
        assert_eq!(back, c);
        assert!(!back.lighting.follows("via:320f:5055:0"));
        assert!(
            back.lighting.follows("razer:1532:00ab:1"),
            "unlisted follows"
        );
        // Files written before it still load.
        let old: Config = toml::from_str("notifications = true").unwrap();
        assert!(old.lighting.effect.is_empty() && old.lighting.follow.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn partial_file_uses_defaults() {
        let c: Config = toml::from_str("notifications = false").unwrap();
        assert!(!c.notifications);
        assert_eq!(c.low_battery_percent, 15);
        assert!(!c.start_at_login);
    }

    #[test]
    fn invalid_file_is_an_error() {
        let dir = temp_dir("bad-config");
        let path = dir.join("config.toml");
        fs::write(&path, "low_battery_percent = \"lots\"").unwrap();
        assert!(load(&path).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn create_all_makes_the_layout() {
        let dir = temp_dir("paths");
        let p = Paths {
            config_dir: dir.join("cfg"),
            local_dir: dir.join("local"),
        };
        p.create_all().unwrap();
        for sub in ["cfg/profiles", "cfg/modules", "local/logs"] {
            assert!(dir.join(sub).is_dir(), "{sub}");
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
