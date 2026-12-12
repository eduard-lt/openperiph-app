//! `config.toml`: the service's settings, shared with the UI's Settings page
//! (`GetConfig` / `SetConfig`). The service owns the file.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Start the service when you log in.
    pub start_at_login: bool,
    /// Warn once per discharge when a battery drops to this level. 0 = never.
    pub low_battery_percent: u8,
    /// Low-battery alerts on or off ("Low-battery alerts" in Settings).
    pub notifications: bool,
    /// error, warn, info, debug or trace. `OPENPERIPH_LOG` overrides it.
    pub log_level: String,
    /// Light, dark, or follow Windows.
    pub theme: ThemeChoice,
    /// OpenPeriph's indigo, or the Windows accent colour.
    pub accent: AccentChoice,
    /// The window's look: Clear (solid surfaces) or Glass (see-through
    /// sidebar and groups over a glow in the device's light colour).
    pub look: LookChoice,
    /// The window's sidebar shows names and levels (true) or only the
    /// rail of rings and icons.
    pub sidebar_open: bool,
    /// How alerts appear: the on-screen overlay or a Windows notification.
    pub alert_style: AlertStyle,
    /// Show the overlay when a device changes a setting itself (DPI button).
    pub show_device_changes: bool,
    /// Compare versions with GitHub once a day. Off by default (PLAN.md D9).
    /// The UI checks (never the service) and never downloads anything.
    pub check_updates: bool,
    /// First-run setup (onboarding) was shown. Until it is, the service
    /// opens it when it starts.
    pub onboarded: bool,
    /// One lighting for every device (the window's Lighting page). Kept
    /// last: it is a TOML table.
    pub lighting: AllLighting,
}

/// The window's "Lighting" page: one effect and colour for every device
/// that follows it. Writes still go to each device's active profile; this
/// only remembers the choice and who follows it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AllLighting {
    /// A common effect name ("Off", "Static", "Breathing", "Spectrum"),
    /// empty until one is chosen.
    pub effect: String,
    /// "#RRGGBB", empty until one is chosen.
    pub color: String,
    /// Device id → follows the all-device lighting. A device that isn't
    /// listed follows it; changing its own lighting sets it to false.
    pub follow: BTreeMap<String, bool>,
}

impl AllLighting {
    pub fn follows(&self, device: &str) -> bool {
        self.follow.get(device).copied().unwrap_or(true)
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            // Off until the user turns it on (from the tray, later the installer).
            start_at_login: false,
            low_battery_percent: 15,
            notifications: true,
            log_level: "warn".into(),
            theme: ThemeChoice::System,
            accent: AccentChoice::OpenPeriph,
            look: LookChoice::Clear,
            sidebar_open: true,
            alert_style: AlertStyle::OnScreen,
            show_device_changes: true,
            check_updates: false,
            onboarded: false,
            lighting: AllLighting::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemeChoice {
    #[default]
    System,
    Light,
    Dark,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccentChoice {
    #[default]
    OpenPeriph,
    Windows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LookChoice {
    #[default]
    Clear,
    Glass,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertStyle {
    #[default]
    OnScreen,
    Windows,
}
