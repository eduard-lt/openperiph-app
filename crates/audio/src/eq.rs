//! Equalizer through Equalizer APO (open source, GPL, a separate install):
//! a system-wide effect that runs inside Windows' audio engine for the
//! devices picked in its Configurator, set by plain-text config files that
//! it reloads as soon as they change.
//!
//! OpenPeriph owns one file, `openperiph.txt`, next to Equalizer APO's
//! `config.txt`, and adds `Include: openperiph.txt` to `config.txt` once.
//! The file holds one block per device that has a curve:
//!
//! ```text
//! Device: {c86d6928-1d86-4f3b-b107-a1bf4641d71b}
//! Preamp: -4 dB
//! GraphicEQ: 31 4; 62 3; 125 1; 250 0; 500 0; 1000 0; 2000 0; 4000 1; 8000 2; 16000 3
//! Device: all
//! ```
//!
//! `Device` matches the endpoint's GUID, so each curve stays on its device.
//! Reading the file back is how the app knows a device's curve: nothing is
//! stored anywhere else.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

/// Ten octave bands, Hz.
pub const BANDS: [u32; 10] = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000];
/// Each band's range, dB.
pub const MAX_DB: i8 = 12;

pub type Gains = [i8; 10];
pub const FLAT: Gains = [0; 10];

/// Starting points; any change makes the curve "Custom".
pub const PRESETS: [(&str, Gains); 6] = [
    ("Flat", FLAT),
    ("Bass boost", [6, 5, 4, 2, 0, 0, 0, 0, 0, 0]),
    ("Treble boost", [0, 0, 0, 0, 0, 0, 1, 3, 4, 5]),
    ("Loudness", [5, 4, 2, 0, -1, -1, 0, 2, 3, 4]),
    ("Voice", [-3, -2, -1, 0, 2, 3, 3, 2, 0, -1]),
    ("Night", [-4, -3, -1, 0, 0, 0, 0, -1, -2, -3]),
];

pub fn preset_of(g: &Gains) -> Option<usize> {
    PRESETS.iter().position(|(_, p)| p == g)
}

pub const FILE: &str = "openperiph.txt";
const INCLUDE: &str = "Include: openperiph.txt";

/// Equalizer APO's config folder, when it is installed.
#[derive(Debug, Clone, PartialEq)]
pub struct Apo {
    pub config_dir: PathBuf,
}

/// The endpoint's GUID: `{0.0.0.00000000}.{guid}` → `{guid}`.
pub fn guid(endpoint_id: &str) -> &str {
    endpoint_id.rsplit('.').next().unwrap_or(endpoint_id)
}

/// Curves by device GUID (lower case), from our file's text.
pub fn parse(text: &str) -> BTreeMap<String, Gains> {
    let mut out = BTreeMap::new();
    let mut device: Option<String> = None;
    for line in text.lines() {
        let Some((cmd, rest)) = line.split_once(':') else {
            continue;
        };
        match cmd.trim() {
            "Device" => {
                let d = rest.trim().to_ascii_lowercase();
                device = (d != "all").then_some(d);
            }
            "GraphicEQ" => {
                let Some(d) = &device else { continue };
                let mut g = FLAT;
                for pair in rest.split(';') {
                    let mut it = pair.split_whitespace();
                    let (Some(f), Some(v)) = (it.next(), it.next()) else {
                        continue;
                    };
                    let (Ok(f), Ok(v)) = (f.parse::<f32>(), v.parse::<f32>()) else {
                        continue;
                    };
                    if let Some(i) = BANDS.iter().position(|b| (*b as f32 - f).abs() < 0.5) {
                        g[i] = v.round().clamp(-(MAX_DB as f32), MAX_DB as f32) as i8;
                    }
                }
                out.insert(d.clone(), g);
            }
            _ => {}
        }
    }
    out
}

/// Our file's text. Flat curves are left out.
pub fn render(curves: &BTreeMap<String, Gains>) -> String {
    let mut s = String::from(
        "# Written by OpenPeriph (Sound page). Edits here are replaced when you\n\
         # change the equalizer in OpenPeriph.\n",
    );
    for (dev, g) in curves {
        if *g == FLAT {
            continue;
        }
        // Headroom so boosts don't clip.
        let top = g.iter().copied().max().unwrap_or(0).max(0);
        let bands: Vec<String> = BANDS
            .iter()
            .zip(g)
            .map(|(f, v)| format!("{f} {v}"))
            .collect();
        s.push_str(&format!(
            "Device: {dev}\nPreamp: -{top} dB\nGraphicEQ: {}\n",
            bands.join("; ")
        ));
    }
    s.push_str("Device: all\n");
    s
}

/// `config.txt` with our Include added at the end (None: already there).
pub fn with_include(config: &str) -> Option<String> {
    let has = config
        .lines()
        .any(|l| l.trim().eq_ignore_ascii_case(INCLUDE));
    if has {
        return None;
    }
    let mut s = config.to_owned();
    if !s.is_empty() && !s.ends_with('\n') {
        s.push('\n');
    }
    // Back to all devices first, in case config.txt ends inside a Device block.
    s.push_str("Device: all\n");
    s.push_str(INCLUDE);
    s.push('\n');
    Some(s)
}

impl Apo {
    fn ours(&self) -> PathBuf {
        self.config_dir.join(FILE)
    }

    pub fn curves(&self) -> BTreeMap<String, Gains> {
        std::fs::read_to_string(self.ours())
            .map(|t| parse(&t))
            .unwrap_or_default()
    }

    /// This device's curve (flat when it has none).
    pub fn get(&self, endpoint_id: &str) -> Gains {
        self.curves()
            .get(&guid(endpoint_id).to_ascii_lowercase())
            .copied()
            .unwrap_or(FLAT)
    }

    /// Set this device's curve; Equalizer APO picks it up at once.
    pub fn set(&self, endpoint_id: &str, gains: Gains) -> Result<()> {
        let mut c = self.curves();
        c.insert(guid(endpoint_id).to_ascii_lowercase(), gains);
        write(&self.ours(), &render(&c))?;
        let config = self.config_dir.join("config.txt");
        let text = std::fs::read_to_string(&config).unwrap_or_default();
        if let Some(new) = with_include(&text) {
            write(&config, &new)?;
        }
        Ok(())
    }
}

/// Write via a temporary file, so Equalizer APO never reads half a file.
fn write(path: &Path, text: &str) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, text)
        .and_then(|_| std::fs::rename(&tmp, path))
        .with_context(|| {
            format!(
                "couldn't write {}: Equalizer APO's config folder isn't writable",
                path.display()
            )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "{0.0.0.00000000}.{C86D6928-1D86-4F3B-B107-A1BF4641D71B}";

    #[test]
    fn the_guid_is_the_endpoint_ids_last_part() {
        assert_eq!(guid(ID), "{C86D6928-1D86-4F3B-B107-A1BF4641D71B}");
    }

    #[test]
    fn curves_survive_a_round_trip_and_flat_ones_are_dropped() {
        let mut c = BTreeMap::new();
        c.insert("{a}".to_owned(), PRESETS[1].1);
        c.insert("{b}".to_owned(), FLAT);
        let text = render(&c);
        assert!(text.contains("Device: {a}\nPreamp: -6 dB\nGraphicEQ: 31 6; 62 5;"));
        assert!(!text.contains("{b}"));
        assert!(text.ends_with("Device: all\n"));
        let back = parse(&text);
        assert_eq!(back.len(), 1);
        assert_eq!(back["{a}"], PRESETS[1].1);
    }

    #[test]
    fn cuts_need_no_preamp() {
        let mut c = BTreeMap::new();
        c.insert("{a}".to_owned(), PRESETS[5].1);
        assert!(render(&c).contains("Preamp: -0 dB"));
    }

    #[test]
    fn the_include_is_added_once() {
        let first = with_include("Preamp: -3 dB").unwrap();
        assert_eq!(
            first,
            "Preamp: -3 dB\nDevice: all\nInclude: openperiph.txt\n"
        );
        assert_eq!(with_include(&first), None);
        assert_eq!(
            with_include("").unwrap(),
            "Device: all\nInclude: openperiph.txt\n"
        );
    }

    #[test]
    fn other_lines_and_odd_values_are_tolerated() {
        let t = "# hi\nDevice: {X}\nFilter: ON PK Fc 50 Hz Gain 3 dB Q 1\nGraphicEQ: 31 40; 1000 -2.4; 77 5; junk\n";
        let c = parse(t);
        let g = c["{x}"];
        assert_eq!((g[0], g[5], g[1]), (12, -2, 0));
        assert_eq!(preset_of(&FLAT), Some(0));
        assert_eq!(preset_of(&g), None);
    }

    #[test]
    fn a_device_curve_is_written_and_read_back() {
        let dir = std::env::temp_dir().join(format!("op-eq-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("config.txt"), "Preamp: -1 dB\n").unwrap();
        let apo = Apo {
            config_dir: dir.clone(),
        };
        assert_eq!(apo.get(ID), FLAT);
        apo.set(ID, PRESETS[3].1).unwrap();
        assert_eq!(apo.get(ID), PRESETS[3].1);
        let cfg = std::fs::read_to_string(dir.join("config.txt")).unwrap();
        assert!(cfg.ends_with("Include: openperiph.txt\n"));
        apo.set(ID, PRESETS[3].1).unwrap();
        let cfg2 = std::fs::read_to_string(dir.join("config.txt")).unwrap();
        assert_eq!(cfg, cfg2);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
