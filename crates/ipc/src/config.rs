//! `config.toml`: the service's settings, shared with the UI's Settings page
//! (`GetConfig` / `SetConfig`). The service owns the file.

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
            alert_style: AlertStyle::OnScreen,
            show_device_changes: true,
            check_updates: false,
            onboarded: false,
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
pub enum AlertStyle {
    #[default]
    OnScreen,
    Windows,
}
