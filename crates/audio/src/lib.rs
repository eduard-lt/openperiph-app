//! Sound devices: the speakers, headphones and microphones Windows knows
//! about, which one is the default, its volume, and turning one off or on.
//!
//! Everything goes through Windows' own audio endpoints (Core Audio), so it
//! works the same for Realtek, USB headsets, HDMI and virtual devices. The
//! one undocumented piece is `IPolicyConfig`, the interface the Sound
//! control panel itself uses to set the default device and to disable one;
//! SoundSwitch, EarTrumpet and AudioDeviceCmdlets rely on it too, and it has
//! kept its layout since Windows 7.
//!
//! Calls block for a few milliseconds (setting the default can take longer),
//! so callers run them off the UI thread. Each thread that calls in must
//! have COM initialised; [`com_init`] does that.

use anyhow::Result;

/// Output (speakers, headphones) or input (microphones).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Flow {
    Output,
    Input,
}

/// One sound device as Windows lists it.
#[derive(Debug, Clone, PartialEq)]
pub struct Endpoint {
    /// Windows' endpoint id (`{0.0.0.00000000}.{guid}`), stable across boots.
    pub id: String,
    /// The name Windows shows: "Speakers (Realtek(R) Audio)".
    pub name: String,
    /// The endpoint's own name: "Speakers".
    pub short: String,
    /// The hardware it belongs to: "Realtek(R) Audio".
    pub adapter: String,
    pub flow: Flow,
    /// False: turned off ("Disabled" in the Sound control panel).
    pub enabled: bool,
    /// The default device for apps (console and multimedia roles).
    pub default: bool,
    /// The default for calls (communications role).
    pub default_comms: bool,
}

impl Endpoint {
    /// "Realtek" for Realtek hardware: the one place vendor-specific
    /// extras (its own Audio Console) may be offered.
    pub fn is_realtek(&self) -> bool {
        self.adapter.to_ascii_lowercase().contains("realtek")
    }
}

/// Volume of one device, 0–100, and whether it is muted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    pub percent: u8,
    pub muted: bool,
}

/// Which page of the Sound control panel to open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Panel {
    Playback,
    Recording,
}

#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use win::*;

#[cfg(not(windows))]
mod other {
    use super::*;
    const NO: &str = "Sound devices are only supported on Windows for now";
    pub fn com_init() {}
    pub fn endpoints(_: Flow) -> Result<Vec<Endpoint>> {
        anyhow::bail!(NO)
    }
    pub fn set_default(_: &str) -> Result<()> {
        anyhow::bail!(NO)
    }
    pub fn set_enabled(_: &str, _: bool) -> Result<()> {
        anyhow::bail!(NO)
    }
    pub fn volume(_: &str) -> Result<Volume> {
        anyhow::bail!(NO)
    }
    pub fn set_volume(_: &str, _: u8) -> Result<()> {
        anyhow::bail!(NO)
    }
    pub fn set_muted(_: &str, _: bool) -> Result<()> {
        anyhow::bail!(NO)
    }
    pub fn open_panel(_: Panel) -> Result<()> {
        anyhow::bail!(NO)
    }
    pub fn open_realtek_console() -> Result<()> {
        anyhow::bail!(NO)
    }
    pub fn realtek_console_installed() -> bool {
        false
    }
}
#[cfg(not(windows))]
pub use other::*;

/// Outputs then inputs, each sorted: the default first, then by name,
/// turned-off devices last.
pub fn sorted(mut list: Vec<Endpoint>) -> Vec<Endpoint> {
    list.sort_by(|a, b| {
        (
            a.flow == Flow::Input,
            !a.enabled,
            !a.default,
            a.name.to_lowercase(),
        )
            .cmp(&(
                b.flow == Flow::Input,
                !b.enabled,
                !b.default,
                b.name.to_lowercase(),
            ))
    });
    list
}

/// Find a device by id, or by a piece of its name (case ignored), for the
/// CLI: `openperiph sound default realtek`.
pub fn find<'a>(list: &'a [Endpoint], what: &str) -> Result<&'a Endpoint> {
    if let Some(e) = list.iter().find(|e| e.id == what) {
        return Ok(e);
    }
    let w = what.to_lowercase();
    let hits: Vec<&Endpoint> = list
        .iter()
        .filter(|e| e.name.to_lowercase().contains(&w))
        .collect();
    match hits.as_slice() {
        [one] => Ok(one),
        [] => anyhow::bail!("no sound device matches '{what}'"),
        many => {
            let names: Vec<&str> = many.iter().map(|e| e.name.as_str()).collect();
            anyhow::bail!("'{what}' matches {}: {}", many.len(), names.join(", "))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ep(name: &str, flow: Flow, enabled: bool, default: bool) -> Endpoint {
        Endpoint {
            id: name.to_lowercase(),
            name: name.into(),
            short: name.into(),
            adapter: String::new(),
            flow,
            enabled,
            default,
            default_comms: false,
        }
    }

    #[test]
    fn default_first_then_names_then_turned_off() {
        let list = sorted(vec![
            ep("Mic", Flow::Input, true, true),
            ep("Zeta", Flow::Output, true, false),
            ep("Off", Flow::Output, false, false),
            ep("Speakers", Flow::Output, true, true),
            ep("alpha", Flow::Output, true, false),
        ]);
        let names: Vec<&str> = list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Speakers", "alpha", "Zeta", "Off", "Mic"]);
    }

    #[test]
    fn find_by_id_or_a_unique_piece_of_the_name() {
        let list = vec![
            ep("Speakers (Realtek(R) Audio)", Flow::Output, true, false),
            ep("Headphones (Arctis Nova 7)", Flow::Output, true, true),
            ep("Microphone (Arctis Nova 7)", Flow::Input, true, true),
        ];
        assert_eq!(find(&list, "realtek").unwrap().short, list[0].short);
        assert_eq!(find(&list, &list[1].id).unwrap().name, list[1].name);
        let many = find(&list, "arctis").unwrap_err().to_string();
        assert!(many.contains("matches 2"), "{many}");
        assert!(find(&list, "hdmi").is_err());
    }

    #[test]
    fn realtek_is_spotted_by_its_adapter() {
        let mut e = ep("Speakers", Flow::Output, true, true);
        assert!(!e.is_realtek());
        e.adapter = "Realtek(R) Audio".into();
        assert!(e.is_realtek());
    }
}
