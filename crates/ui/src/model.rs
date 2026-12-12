//! Turns protocol data into what the Slint UI shows. Pure functions, no I/O:
//! the generic schema goes in, rows and sections come out. This is where the
//! "one component per SettingKind" contract (DESIGN.md › Components) lives on
//! the Rust side.

use std::collections::HashMap;

use openperiph_ipc::{
    AccentChoice, AlertStyle, Config, DeviceKind, DeviceSummary, LookChoice, Setting, SettingKind,
    SettingState, ThemeChoice, UnknownDevice, Value,
};
use slint::{Color, ModelRc, SharedString, VecModel};

use crate::{DeviceData, PageState, ProfileData, SectionData, SettingData, UnknownData};

/// Device id used for the app's own settings (Settings page).
pub const APP: &str = "@app";
/// Setting id of the "Active profile" row (device page, tray popup).
pub const PROFILE: &str = "@profile";

pub fn kind_name(k: DeviceKind) -> &'static str {
    match k {
        DeviceKind::Mouse => "Mouse",
        DeviceKind::Keyboard => "Keyboard",
        DeviceKind::Headset => "Headset",
        DeviceKind::Monitor => "Monitor",
        DeviceKind::Receiver => "Receiver",
        DeviceKind::Other => "Device",
    }
}

/// "mouse", "headset"… for sentences.
pub fn kind_word(k: DeviceKind) -> &'static str {
    match k {
        DeviceKind::Mouse => "mouse",
        DeviceKind::Keyboard => "keyboard",
        DeviceKind::Headset => "headset",
        DeviceKind::Monitor => "monitor",
        DeviceKind::Receiver => "receiver",
        DeviceKind::Other => "device",
    }
}

/// 30000 → "30,000".
pub fn thousands(v: i64) -> String {
    let s = v.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    if v < 0 {
        out.insert(0, '-');
    }
    out
}

fn ss(s: impl AsRef<str>) -> SharedString {
    SharedString::from(s.as_ref())
}

fn strings(v: &[String]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(v.iter().map(ss).collect::<Vec<_>>()))
}

fn rows(v: Vec<SettingData>) -> ModelRc<SettingData> {
    ModelRc::new(VecModel::from(v))
}

pub fn hex(c: [u8; 3]) -> String {
    format!("#{:02X}{:02X}{:02X}", c[0], c[1], c[2])
}

pub fn device_data(d: &DeviceSummary) -> DeviceData {
    let b = d.battery;
    DeviceData {
        id: ss(&d.id),
        name: ss(&d.name),
        short: ss(short_name(&d.name, d.manufacturer.as_deref())),
        maker: ss(d.manufacturer.as_deref().unwrap_or("")),
        kind: ss(kind_name(d.kind)),
        module: ss(&d.module),
        usb: ss(usb(d.usb_id)),
        has_battery: b.is_some() || d.offline,
        percent: b.map(|b| b.percent as i32).unwrap_or(0),
        charging: b.is_some_and(|b| b.charging),
        offline: d.offline,
        // Only what we know: a USB id says nothing about wired vs a wireless
        // dongle, so HID devices get no connection label.
        connection: ss(if d.kind == DeviceKind::Monitor {
            "DDC/CI"
        } else {
            ""
        }),
        uses_definition: d.definition.is_some(),
        definition: ss(d
            .definition
            .as_ref()
            .and_then(|x| x.name.as_deref())
            .unwrap_or("")),
        definition_source: ss(d
            .definition
            .as_ref()
            .and_then(|x| x.source.as_deref())
            .map(crate::keymap::source_text)
            .unwrap_or_default()),
        definition_error: ss(d
            .definition
            .as_ref()
            .and_then(|x| x.error.as_deref())
            .unwrap_or("")),
    }
}

/// The name without its maker in front, for the sidebar, where the maker
/// only pushes the model out of view ("Razer Basilisk V3 Pro" → "Basilisk
/// V3 Pro"). The full name stays in the header and the accessible name.
pub fn short_name(name: &str, maker: Option<&str>) -> String {
    let Some(maker) = maker.map(str::trim).filter(|m| !m.is_empty()) else {
        return name.to_owned();
    };
    match name.get(..maker.len()) {
        Some(head) if head.eq_ignore_ascii_case(maker) => {
            let rest = name[maker.len()..].trim_start();
            if rest.is_empty() || !name[maker.len()..].starts_with(' ') {
                name.to_owned()
            } else {
                rest.to_owned()
            }
        }
        _ => name.to_owned(),
    }
}

fn usb(id: Option<(u16, u16)>) -> String {
    id.map(|(v, p)| format!("{v:04x}:{p:04x}"))
        .unwrap_or_default()
}

/// Per-row state the UI keeps between refreshes.
#[derive(Debug, Default, Clone)]
pub struct RowState {
    /// Setting id → inline error after a failed write.
    pub failed: HashMap<String, String>,
    /// Setting ids with a write on its way.
    pub pending: Vec<String>,
    /// Setting ids whose last write the device took, shown as "Saved" for
    /// a moment (DESIGN.md › Row states).
    pub saved: Vec<String>,
    /// The profile changes go to ("Saved to Default"); "" = none.
    pub saved_to: String,
    /// Device id → Lighting in Advanced (true) or Basic (false), as the
    /// user last picked it. Kept while the window is open.
    pub advanced: HashMap<String, bool>,
}

/// The status beside a row's label: "Applying…" while a write is out,
/// "Saved to Default" just after, else "".
pub fn row_status(rs: &RowState, id: &str) -> String {
    if rs.pending.iter().any(|p| p == id) {
        "Applying…".into()
    } else if rs.saved.iter().any(|p| p == id) {
        if rs.saved_to.is_empty() {
            "Saved".into()
        } else {
            format!("Saved to {}", rs.saved_to)
        }
    } else {
        String::new()
    }
}

/// One row from one setting.
pub fn setting_data(device: &str, st: &SettingState, enabled: bool, rs: &RowState) -> SettingData {
    let s = &st.setting;
    let mut d = SettingData {
        device: ss(device),
        id: ss(&s.id),
        label: ss(&s.label),
        description: ss(s.description.as_deref().unwrap_or("")),
        unit: ss(s.unit.as_deref().unwrap_or("")),
        live: s.live,
        has_value: st.value.is_some(),
        enabled,
        pending: rs.pending.contains(&s.id),
        status: ss(row_status(rs, &s.id)),
        failed: ss(rs.failed.get(&s.id).map(String::as_str).unwrap_or("")),
        selected: -1,
        ..Default::default()
    };
    match &s.kind {
        SettingKind::Range { min, max, step } => {
            d.kind = ss("range");
            d.min = *min as i32;
            d.max = *max as i32;
            d.step = *step as i32;
            d.min_text = ss(thousands(*min));
            d.max_text = ss(thousands(*max));
            d.value = match st.value {
                Some(Value::Int(v)) => v as i32,
                _ => *min as i32,
            };
        }
        SettingKind::Toggle => {
            d.kind = ss("toggle");
            d.on = matches!(st.value, Some(Value::Bool(true)));
        }
        SettingKind::Choice(opts) => {
            d.kind = ss("choice");
            d.options = strings(opts);
            d.selected = match &st.value {
                Some(Value::Text(t)) => opts.iter().position(|o| o == t).map_or(-1, |i| i as i32),
                _ => -1,
            };
            let max_chars = opts.iter().map(|o| o.chars().count()).max().unwrap_or(0);
            d.segmented = opts.len() <= 4 && max_chars <= 10;
            d.max_chars = max_chars as i32;
        }
        SettingKind::Info => {
            d.kind = ss("info");
            d.text = ss(st
                .value
                .as_ref()
                .map(Value::to_string)
                .unwrap_or_else(|| "–".into()));
        }
        SettingKind::Color => {
            d.kind = ss("color");
            let c = match st.value {
                Some(Value::Color(c)) => c,
                _ => [0, 0, 0],
            };
            d.color = Color::from_rgb_u8(c[0], c[1], c[2]);
            d.text = ss(hex(c));
        }
        // A summary and a button to their page (DESIGN.md › Keymaps and
        // macros).
        SettingKind::Keymap(_) | SettingKind::Macro(_) => {
            d.kind = ss(if matches!(s.kind, SettingKind::Keymap(_)) {
                "keymap"
            } else {
                "macro"
            });
            if d.description.is_empty() {
                d.description = ss(crate::keymap::row_summary(&s.kind, st.value.as_ref()));
            }
        }
    }
    // A setting the device couldn't read (and isn't merely write-only).
    if st.value.is_none() && !s.write_only && d.failed.is_empty() {
        d.failed = ss("Couldn't read this setting.");
    }
    d
}

/// Whether a setting's row shows: hidden while the setting its
/// `shown_when` names has another value.
pub fn shown(states: &[SettingState], st: &SettingState) -> bool {
    let Some(w) = &st.setting.shown_when else {
        return true;
    };
    let other = states.iter().find(|x| x.setting.id == w.setting);
    w.shows(other.and_then(|x| x.value.as_ref()))
}

/// Group settings by `section` (sections in the order they first appear),
/// sort by `order` within a section (ties keep module order), and move
/// `advanced` ones under "More settings".
pub fn sections(
    device: &DeviceSummary,
    states: &[SettingState],
    enabled: bool,
    rs: &RowState,
) -> Vec<SectionData> {
    let mut order: Vec<&str> = Vec::new();
    for st in states {
        if !order.contains(&st.setting.section.as_str()) {
            order.push(&st.setting.section);
        }
    }
    let out = order
        .into_iter()
        .map(|name| {
            let mut items: Vec<&SettingState> = states
                .iter()
                .filter(|s| s.setting.section == name && shown(states, s))
                .collect();
            items.sort_by_key(|s| s.setting.order);
            let write_only = items.iter().any(|s| s.setting.write_only);
            let mut out = SectionData::default();
            let items = crate::buttons::take(&device.id, items, enabled, rs, &mut out);
            let (more, main): (Vec<_>, Vec<_>) = items.into_iter().partition(|s| s.setting.advanced);
            let to_rows = |v: Vec<&SettingState>| {
                rows(v.into_iter().map(|s| setting_data(&device.id, s, enabled, rs)).collect())
            };
            SectionData {
                title: ss(name),
                rows: to_rows(main),
                more: to_rows(more),
                foot: if write_only {
                    let word = kind_word(device.kind);
                    ss(format!(
                        "This {word} can't report this setting, so it shows the value OpenPeriph last set. It's set again whenever the {word} connects."
                    ))
                } else {
                    ss("")
                },
                ..out
            }
        })
        .collect();
    // Several lighting zones become one "Lighting" section.
    crate::lighting::combine(device, states, out, enabled, rs)
}

/// The "Active profile" Choice row for a device, or `None` if it has no
/// profiles. `label`/`description` differ between the window and the tray.
pub fn profile_row(
    d: &DeviceSummary,
    label: &str,
    description: &str,
    enabled: bool,
) -> Option<SettingData> {
    let p = d.profiles.as_ref()?;
    let st = SettingState {
        setting: Setting {
            description: Some(description.to_owned()),
            ..Setting::new(PROFILE, label, SettingKind::Choice(p.names.clone()))
        },
        value: Some(Value::Text(p.active.clone())),
        error: None,
    };
    Some(setting_data(&d.id, &st, enabled, &RowState::default()))
}

/// What the actions row of the Profile group shows, and its last error.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct ProfileUi {
    /// "" | "new" | "rename" | "delete"
    pub mode: String,
    pub error: String,
    pub busy: bool,
    /// What the last import added ("" = none).
    pub note: String,
}

/// What an import added, for the line under the profile actions:
/// "Added League and POE2. League: DPI 1800, Sensitivity clutch: Middle
/// click. POE2: …"
pub fn import_note(imported: &[openperiph_ipc::ImportedProfile]) -> String {
    let names: Vec<&str> = imported.iter().map(|p| p.name.as_str()).collect();
    let list = match names.as_slice() {
        [] => return "The file had no profiles to add.".into(),
        [one] => format!("“{one}”"),
        [rest @ .., last] => format!(
            "{} and “{last}”",
            rest.iter()
                .map(|n| format!("“{n}”"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    let mut out = format!("Added {list}. Pick one in the menu above to use it.");
    for p in imported {
        if !p.notes.is_empty() {
            out += &format!(" {}: {}.", p.name, p.notes.join(", "));
        }
    }
    out
}

/// The device page's Profile group (DESIGN.md › Profiles).
pub fn profile_data(d: &DeviceSummary, ui: &ProfileUi, enabled: bool) -> ProfileData {
    let word = kind_word(d.kind);
    let Some(choice) = profile_row(
        d,
        "Active profile",
        &format!("Changes are saved to it and put back when the {word} reconnects"),
        enabled && !ui.busy,
    ) else {
        return ProfileData::default();
    };
    let p = d.profiles.as_ref().expect("profile_row checked");
    ProfileData {
        show: true,
        device: ss(&d.id),
        choice,
        mode: ss(if enabled { ui.mode.as_str() } else { "" }),
        active: ss(&p.active),
        next: ss(p
            .names
            .iter()
            .find(|n| **n != p.active)
            .map_or("", |n| n.as_str())),
        can_delete: p.names.len() > 1,
        word: ss(word),
        error: ss(&ui.error),
        note: ss(&ui.note),
        busy: ui.busy,
        enabled,
    }
}

fn info_row(label: &str, value: &str, description: &str, mono: bool, copy: bool) -> SettingData {
    SettingData {
        id: ss(label),
        label: ss(label),
        description: ss(description),
        kind: ss("info"),
        text: ss(value),
        has_value: true,
        mono,
        copy,
        enabled: true,
        selected: -1,
        ..Default::default()
    }
}

fn section(title: &str, r: Vec<SettingData>) -> SectionData {
    SectionData {
        title: ss(title),
        rows: rows(r),
        more: rows(vec![]),
        foot: ss(""),
        ..Default::default()
    }
}

/// "About this device": module, device ID, USB ID, all copyable.
pub fn about(d: &DeviceSummary) -> Vec<SectionData> {
    let mut r = vec![
        info_row("Module", &d.module, "", true, false),
        info_row("Device ID", &d.id, "", true, true),
    ];
    if let Some(id) = d.usb_id {
        r.push(info_row("USB ID", &usb(Some(id)), "", true, true));
    }
    if let Some(def) = &d.definition {
        r.push(SettingData {
            device: ss(&d.id),
            id: ss("definition"),
            label: ss("Keyboard definition"),
            description: ss(match &def.name {
                Some(n) => match &def.source {
                    Some(src) => format!("{n} · {}", crate::keymap::source_text(src)),
                    None => n.clone(),
                },
                None => "None loaded".into(),
            }),
            kind: ss("definition"),
            has_value: def.name.is_some(),
            enabled: true,
            selected: -1,
            ..Default::default()
        });
    }
    vec![section("About this device", r)]
}

/// The device page's state (DESIGN.md › States) once settings arrived, or
/// failed to.
///
/// `app` is a vendor app running now that drives this device: named in the
/// busy banner, or shown in its own banner ("may change its settings too").
pub fn page_state(
    d: &DeviceSummary,
    settings: Option<&Result<Vec<SettingState>, String>>,
    app: Option<&crate::vendors::VendorApp>,
) -> PageState {
    let word = kind_word(d.kind);
    let (app_title, app_text) = match app {
        Some(a) => (
            format!("{} is running", a.name),
            format!(
                "It may change this {word}’s settings too, so yours may not stick. {}",
                a.how
            ),
        ),
        None => Default::default(),
    };
    let state = |state: &str, title: String, message: String| PageState {
        state: ss(state),
        title: ss(title),
        message: ss(message),
        app_title: ss(&app_title),
        app_text: ss(&app_text),
        expected: 2,
    };
    let busy_state = || {
        match app {
        Some(a) => state(
            "busy",
            format!("{} is using this {word}", a.name),
            format!(
                "While it runs, OpenPeriph can’t read or change settings. {} Then choose Try again.",
                a.how
            ),
        ),
        None => state(
            "busy",
            format!("Another app is using this {word}"),
            "While it runs, OpenPeriph can’t read or change settings. Quit it from its tray icon, or stop it starting with Windows in Task Manager › Startup apps. Then choose Try again.".into(),
        ),
    }
    };
    // Known busy from the service: no need to wait for settings.
    if d.busy {
        return busy_state();
    }
    let Some(settings) = settings else {
        let message = if d.kind == DeviceKind::Monitor {
            "Monitors answer over DDC/CI, which can take a few seconds."
        } else {
            ""
        };
        return state("loading", String::new(), message.into());
    };
    let errors: Vec<&str> = match settings {
        Err(e) => vec![e.as_str()],
        Ok(v) => v
            .iter()
            .filter(|s| !s.setting.write_only)
            .filter_map(|s| s.error.as_deref())
            .collect(),
    };
    let readable = match settings {
        Err(_) => 0,
        Ok(v) => v.iter().filter(|s| !s.setting.write_only).count(),
    };
    if d.offline {
        let message = if d.kind == DeviceKind::Headset {
            "The wireless receiver is connected, but the headset isn't. Turn it on to change its settings."
                .to_owned()
        } else {
            format!("Turn the {word} on, or move it, to change its settings.")
        };
        return state("off", format!("The {word} is off"), message);
    }
    let busy = errors
        .iter()
        .any(|e| openperiph_ipc::is_busy_text(e) || e.to_ascii_lowercase().contains("busy"));
    if busy {
        return busy_state();
    }
    if !errors.is_empty() && errors.len() == readable.max(1) {
        let asleep = errors
            .iter()
            .any(|e| e.contains("asleep") || e.contains("out of range"));
        let message = if asleep {
            format!("The {word} didn't answer. It may be asleep or out of range: move it or turn it on, then try again.")
        } else {
            format!("The {word} didn't answer. Unplug it and plug it back in, then try again. If it keeps happening, the log shows what went wrong.")
        };
        return state(
            "error",
            format!("Couldn't read settings from {}", d.name),
            message,
        );
    }
    if matches!(settings, Ok(v) if v.is_empty()) {
        return state(
            "empty",
            String::new(),
            format!(
                "The {} module recognises this {word} but doesn't describe any settings for it yet.",
                d.module
            ),
        );
    }
    state("ready", String::new(), String::new())
}

/// The Settings page, drawn with the same rows as a device.
pub fn app_sections(c: &Config, rs: &RowState) -> Vec<SectionData> {
    let choice =
        |id: &str, label: &str, desc: Option<&str>, opts: &[&str], sel: &str| SettingState {
            setting: Setting {
                description: desc.map(str::to_owned),
                ..Setting::new(
                    id,
                    label,
                    SettingKind::Choice(opts.iter().map(|s| s.to_string()).collect()),
                )
            },
            value: Some(Value::Text(sel.into())),
            error: None,
        };
    let toggle = |id: &str, label: &str, desc: Option<&str>, on: bool| SettingState {
        setting: Setting {
            description: desc.map(str::to_owned),
            ..Setting::new(id, label, SettingKind::Toggle)
        },
        value: Some(Value::Bool(on)),
        error: None,
    };
    let row = |s: SettingState| setting_data(APP, &s, true, rs);
    let updates = row(toggle(
        "check_updates",
        "Check for app updates",
        Some("Off by default. When on, compares versions with GitHub once a day. Never downloads by itself."),
        c.check_updates,
    ));
    vec![
        // Appearance first (mockups: Settings): the look as two cards, then
        // light/dark and the accent.
        section(
            "Appearance",
            vec![
                row(choice(
                    "look",
                    "Look",
                    Some("Glass adds see-through panels and a glow in your device's light colour"),
                    &["Clear", "Glass"],
                    match c.look {
                        LookChoice::Clear => "Clear",
                        LookChoice::Glass => "Glass",
                    },
                )),
                row(choice(
                    "theme",
                    "Theme",
                    None,
                    &["System", "Light", "Dark"],
                    match c.theme {
                        ThemeChoice::System => "System",
                        ThemeChoice::Light => "Light",
                        ThemeChoice::Dark => "Dark",
                    },
                )),
                row(choice(
                    "accent",
                    "Accent colour",
                    Some("Use your Windows accent colour instead"),
                    &["OpenPeriph", "Windows"],
                    match c.accent {
                        AccentChoice::OpenPeriph => "OpenPeriph",
                        AccentChoice::Windows => "Windows",
                    },
                )),
            ],
        ),
        section(
            "General",
            vec![row(toggle(
                "start_at_login",
                "Start with Windows",
                Some("Runs the background service when you sign in"),
                c.start_at_login,
            ))],
        ),
        section(
            "Notifications",
            vec![
                row(toggle(
                    "notifications",
                    "Low-battery alerts",
                    Some("One alert per discharge"),
                    c.notifications,
                )),
                row(SettingState {
                    setting: Setting {
                        unit: Some("%".into()),
                        ..Setting::new(
                            "low_battery_percent",
                            "Alert at",
                            SettingKind::Range {
                                min: 5,
                                max: 50,
                                step: 5,
                            },
                        )
                    },
                    value: Some(Value::Int(c.low_battery_percent.clamp(5, 50) as i64)),
                    error: None,
                }),
                row(choice(
                    "alert_style",
                    "Show alerts as",
                    Some("An overlay above the taskbar, or a Windows notification"),
                    &["On screen", "Windows"],
                    match c.alert_style {
                        AlertStyle::OnScreen => "On screen",
                        AlertStyle::Windows => "Windows",
                    },
                )),
                row(toggle(
                    "show_device_changes",
                    "Show changes made on the device",
                    Some("For example DPI when you press the mouse's DPI button"),
                    c.show_device_changes,
                )),
            ],
        ),
        section("Updates", vec![updates]),
    ]
}

/// Apply one change from the Settings page to the config.
pub fn apply_app_setting(c: &mut Config, id: &str, v: &Value) -> bool {
    match (id, v) {
        ("start_at_login", Value::Bool(b)) => c.start_at_login = *b,
        ("notifications", Value::Bool(b)) => c.notifications = *b,
        ("show_device_changes", Value::Bool(b)) => c.show_device_changes = *b,
        ("check_updates", Value::Bool(b)) => c.check_updates = *b,
        ("low_battery_percent", Value::Int(i)) => c.low_battery_percent = (*i).clamp(5, 50) as u8,
        ("theme", Value::Text(t)) => {
            c.theme = match t.as_str() {
                "Light" => ThemeChoice::Light,
                "Dark" => ThemeChoice::Dark,
                _ => ThemeChoice::System,
            }
        }
        ("look", Value::Text(t)) => {
            c.look = if t == "Glass" {
                LookChoice::Glass
            } else {
                LookChoice::Clear
            }
        }
        ("accent", Value::Text(t)) => {
            c.accent = if t == "Windows" {
                AccentChoice::Windows
            } else {
                AccentChoice::OpenPeriph
            }
        }
        ("alert_style", Value::Text(t)) => {
            c.alert_style = if t == "Windows" {
                AlertStyle::Windows
            } else {
                AlertStyle::OnScreen
            }
        }
        _ => return false,
    }
    true
}

/// Options of a Choice on the Settings page, to turn an index into a value.
pub fn app_choice_options(id: &str) -> &'static [&'static str] {
    match id {
        "theme" => &["System", "Light", "Dark"],
        "look" => &["Clear", "Glass"],
        "accent" => &["OpenPeriph", "Windows"],
        "alert_style" => &["On screen", "Windows"],
        _ => &[],
    }
}

pub fn unknown_data(u: &UnknownDevice) -> UnknownData {
    let (maker, name) = split_maker(&u.name);
    UnknownData {
        name: ss(if name.is_empty() {
            "Unknown device"
        } else {
            name
        }),
        maker: ss(maker),
        usb: ss(usb(Some((u.vendor_id, u.product_id)))),
        usage_page: ss(vendor_pages(u).join(", ")),
        interfaces: ss(u.interfaces.len().to_string()),
        suggested: ss(u.suggested_module.as_deref().unwrap_or("")),
        command: ss(format!(
            "openperiph capture {:04x}:{:04x}",
            u.vendor_id, u.product_id
        )),
    }
}

/// "MSI MYSTIC LIGHT" → ("MSI", "MYSTIC LIGHT"): the HID strings come as
/// "manufacturer product".
fn split_maker(name: &str) -> (&str, &str) {
    match name.split_once(' ') {
        Some((m, rest)) if !rest.is_empty() => (m, rest),
        _ => ("", name),
    }
}

fn vendor_pages(u: &UnknownDevice) -> Vec<String> {
    let mut pages: Vec<String> = u
        .interfaces
        .iter()
        .filter_map(|i| i.split_whitespace().nth(1))
        .filter_map(|up| up.split('/').next())
        .filter(|p| p.starts_with("ff"))
        .map(|p| format!("0x{p}"))
        .collect();
    pages.dedup();
    pages
}

pub fn unknown_sections(u: &UnknownDevice) -> Vec<SectionData> {
    let d = unknown_data(u);
    vec![section(
        "Identification",
        vec![
            info_row("USB ID", &d.usb, "Vendor ID and product ID", true, true),
            info_row("Usage page", &d.usage_page, "", true, false),
            info_row("Interfaces", &d.interfaces, "", false, false),
        ],
    )]
}

/// True if any device is at or below the alert level and not charging.
pub fn any_low(devices: &[DeviceSummary], threshold: u8) -> bool {
    threshold > 0
        && devices.iter().any(|d| {
            !d.offline
                && d.battery
                    .is_some_and(|b| !b.charging && b.percent <= threshold)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use openperiph_ipc::{Battery, SettingKind};
    use slint::Model;

    fn device(kind: DeviceKind) -> DeviceSummary {
        DeviceSummary {
            id: "dev".into(),
            name: "Basilisk V3 Pro".into(),
            manufacturer: Some("Razer".into()),
            kind,
            module: "razer".into(),
            battery: Some(Battery {
                percent: 71,
                charging: true,
            }),
            offline: false,
            usb_id: Some((0x1532, 0x00ab)),
            quick: vec![],
            profiles: None,
            definition: None,
            busy: false,
            lighting: Vec::new(),
        }
    }

    fn st(s: Setting, v: Option<Value>) -> SettingState {
        SettingState {
            setting: s,
            value: v,
            error: None,
        }
    }

    fn setting(id: &str, section: &str, kind: SettingKind) -> Setting {
        Setting {
            section: section.into(),
            ..Setting::new(id, id, kind)
        }
    }

    #[test]
    fn thousands_separators() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(100), "100");
        assert_eq!(thousands(30000), "30,000");
        assert_eq!(thousands(1234567), "1,234,567");
        assert_eq!(thousands(-2500), "-2,500");
    }

    #[test]
    fn each_kind_gets_its_component() {
        let rs = RowState::default();
        let range = setting_data(
            "d",
            &st(
                Setting {
                    unit: Some("DPI".into()),
                    ..Setting::new(
                        "dpi",
                        "DPI",
                        SettingKind::Range {
                            min: 100,
                            max: 30000,
                            step: 50,
                        },
                    )
                },
                Some(Value::Int(1600)),
            ),
            true,
            &rs,
        );
        assert_eq!(range.kind, "range");
        assert_eq!(
            (
                range.value,
                range.min_text.as_str(),
                range.max_text.as_str()
            ),
            (1600, "100", "30,000")
        );
        assert_eq!(range.unit, "DPI");

        let polling = SettingKind::Choice(vec!["125 Hz".into(), "500 Hz".into(), "1000 Hz".into()]);
        let c = setting_data(
            "d",
            &st(
                Setting::new("p", "P", polling),
                Some(Value::Text("1000 Hz".into())),
            ),
            true,
            &rs,
        );
        assert_eq!(
            (c.kind.as_str(), c.selected, c.segmented),
            ("choice", 2, true)
        );

        // 7 options → a menu.
        let auto_off: Vec<String> = [
            "Never", "1 min", "5 min", "10 min", "15 min", "30 min", "60 min",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let c = setting_data(
            "d",
            &st(Setting::new("a", "A", SettingKind::Choice(auto_off)), None),
            true,
            &rs,
        );
        assert!(!c.segmented);
        assert_eq!(c.selected, -1);

        let t = setting_data(
            "d",
            &st(
                Setting::new("t", "T", SettingKind::Toggle),
                Some(Value::Bool(true)),
            ),
            true,
            &rs,
        );
        assert!(t.on);
        let i = setting_data(
            "d",
            &st(
                Setting::new("i", "I", SettingKind::Info),
                Some(Value::Int(11)),
            ),
            true,
            &rs,
        );
        assert_eq!(i.text, "11");
        let col = setting_data(
            "d",
            &st(
                Setting::new("c", "C", SettingKind::Color),
                Some(Value::Color([0, 255, 106])),
            ),
            true,
            &rs,
        );
        assert_eq!(col.text, "#00FF6A");
        assert_eq!(col.color, Color::from_rgb_u8(0, 255, 106));
    }

    #[test]
    fn write_only_values_are_not_errors_but_unreadable_ones_are() {
        let rs = RowState::default();
        let mut s = Setting::new("sidetone", "Sidetone", SettingKind::Toggle);
        s.write_only = true;
        let never_set = SettingState {
            setting: s.clone(),
            value: None,
            error: Some("the headset does not report this; set it once".into()),
        };
        assert_eq!(setting_data("d", &never_set, true, &rs).failed, "");
        s.write_only = false;
        let unreadable = SettingState {
            setting: s,
            ..never_set
        };
        assert_eq!(
            setting_data("d", &unreadable, true, &rs).failed,
            "Couldn't read this setting."
        );
    }

    #[test]
    fn sections_keep_module_order_and_hide_advanced() {
        let d = device(DeviceKind::Headset);
        let mut adv = setting("eq", "Audio", SettingKind::Toggle);
        adv.advanced = true;
        let mut late = setting("mic", "Audio", SettingKind::Toggle);
        late.order = 5;
        let mut wo = setting("auto_off", "Power", SettingKind::Toggle);
        wo.write_only = true;
        let states = vec![
            st(late, None),
            st(setting("sidetone", "Audio", SettingKind::Toggle), None),
            st(wo, None),
            st(adv, None),
        ];
        let secs = sections(&d, &states, true, &RowState::default());
        let titles: Vec<_> = secs.iter().map(|s| s.title.to_string()).collect();
        assert_eq!(titles, ["Audio", "Power"]);
        let ids: Vec<_> = secs[0].rows.iter().map(|r| r.id.to_string()).collect();
        assert_eq!(
            ids,
            ["sidetone", "mic"],
            "sorted by order, ties keep module order"
        );
        assert_eq!(secs[0].more.row_count(), 1);
        assert_eq!(secs[0].foot, "");
        assert!(secs[1]
            .foot
            .contains("This headset can't report this setting"));
    }

    #[test]
    fn a_colour_row_shows_only_for_effects_that_use_it() {
        let d = device(DeviceKind::Mouse);
        let effect = setting(
            "logo_effect",
            "Logo lighting",
            SettingKind::Choice(vec!["Static".into(), "Spectrum".into()]),
        );
        let mut color = setting("logo_color", "Logo lighting", SettingKind::Color);
        color.shown_when = Some(openperiph_ipc::ShownWhen {
            setting: "logo_effect".into(),
            values: vec!["Static".into(), "Breathing".into()],
        });
        let ids = |effect_value: Option<&str>| {
            let states = vec![
                st(effect.clone(), effect_value.map(|v| Value::Text(v.into()))),
                st(color.clone(), Some(Value::Color([0, 80, 255]))),
            ];
            sections(&d, &states, true, &RowState::default())[0]
                .rows
                .iter()
                .map(|r| r.id.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(ids(Some("Static")), ["logo_effect", "logo_color"]);
        assert_eq!(ids(Some("Spectrum")), ["logo_effect"]);
        // Effect unknown (couldn't be read): shown, rather than lost.
        assert_eq!(ids(None), ["logo_effect", "logo_color"]);
    }

    #[test]
    fn page_states() {
        let d = device(DeviceKind::Mouse);
        assert_eq!(page_state(&d, None, None).state, "loading");
        let mon = device(DeviceKind::Monitor);
        assert!(page_state(&mon, None, None).message.contains("DDC/CI"));

        let dpi = setting("dpi", "Sensor", SettingKind::Toggle);
        let ok = Ok(vec![st(dpi.clone(), Some(Value::Bool(true)))]);
        assert_eq!(page_state(&d, Some(&ok), None).state, "ready");
        assert_eq!(page_state(&d, Some(&Ok(vec![])), None).state, "empty");

        let asleep = Ok(vec![SettingState {
            setting: dpi.clone(),
            value: None,
            error: Some("mouse did not answer (asleep or out of range)".into()),
        }]);
        let p = page_state(&d, Some(&asleep), None);
        assert_eq!(p.state, "error");
        assert_eq!(p.title, "Couldn't read settings from Basilisk V3 Pro");
        assert!(p.message.contains("asleep"));

        let busy = Err("HID open failed: Access is denied.".to_owned());
        assert_eq!(page_state(&d, Some(&busy), None).state, "busy");
        // Busy as the service lists it, naming the app that runs.
        let synapse = crate::vendors::detect(&["RazerAppEngine.exe"]);
        let mut held = device(DeviceKind::Mouse);
        held.busy = true;
        let p = page_state(&held, None, synapse.first().copied());
        assert_eq!(p.state, "busy");
        assert_eq!(p.title, "Razer Synapse is using this mouse");
        assert!(
            p.message.contains("Task Manager › Startup apps"),
            "{}",
            p.message
        );
        assert!(p.message.ends_with("Then choose Try again."));
        let p = page_state(&held, None, None);
        assert_eq!(p.title, "Another app is using this mouse");
        // Not busy, but the app runs: a note, and the page works.
        let p = page_state(&d, Some(&ok), synapse.first().copied());
        assert_eq!(p.state, "ready");
        assert_eq!(p.app_title, "Razer Synapse is running");
        assert!(p
            .app_text
            .starts_with("It may change this mouse’s settings too"));
        assert_eq!(page_state(&d, Some(&ok), None).app_title, "");

        let mut off = device(DeviceKind::Headset);
        off.offline = true;
        let p = page_state(&off, Some(&ok), None);
        assert_eq!(
            (p.state.as_str(), p.title.as_str()),
            ("off", "The headset is off")
        );
    }

    #[test]
    fn app_settings_round_trip() {
        let mut c = Config::default();
        let secs = app_sections(&c, &RowState::default());
        assert_eq!(secs.len(), 4);
        assert_eq!(secs[0].title, "Appearance");
        assert!(apply_app_setting(
            &mut c,
            "theme",
            &Value::Text("Dark".into())
        ));
        assert_eq!(c.theme, ThemeChoice::Dark);
        assert!(apply_app_setting(
            &mut c,
            "low_battery_percent",
            &Value::Int(90)
        ));
        assert_eq!(c.low_battery_percent, 50);
        assert!(apply_app_setting(
            &mut c,
            "alert_style",
            &Value::Text("Windows".into())
        ));
        assert_eq!(c.alert_style, AlertStyle::Windows);
        assert!(!apply_app_setting(&mut c, "nope", &Value::Bool(true)));
        assert_eq!(app_choice_options("accent"), ["OpenPeriph", "Windows"]);
    }

    #[test]
    fn unknown_devices() {
        let u = UnknownDevice {
            vendor_id: 0x1462,
            product_id: 0x7d77,
            name: "MSI MYSTIC LIGHT".into(),
            interfaces: vec!["if0 ff00/0001".into(), "if0 0001/0000".into()],
            suggested_module: None,
        };
        let d = unknown_data(&u);
        assert_eq!((d.maker.as_str(), d.name.as_str()), ("MSI", "MYSTIC LIGHT"));
        assert_eq!(d.usb, "1462:7d77");
        assert_eq!(d.usage_page, "0xff00");
        assert_eq!(d.command, "openperiph capture 1462:7d77");
    }

    #[test]
    fn low_battery_ignores_charging_and_offline() {
        let mut d = device(DeviceKind::Headset);
        d.battery = Some(Battery {
            percent: 14,
            charging: false,
        });
        assert!(any_low(&[d.clone()], 15));
        assert!(!any_low(&[d.clone()], 0));
        d.offline = true;
        assert!(!any_low(&[d.clone()], 15));
        d.offline = false;
        d.battery = Some(Battery {
            percent: 14,
            charging: true,
        });
        assert!(!any_low(&[d], 15));
    }

    #[test]
    fn profile_group() {
        let mut d = device(DeviceKind::Mouse);
        assert!(!profile_data(&d, &ProfileUi::default(), true).show);
        d.profiles = Some(openperiph_ipc::Profiles {
            active: "Game".into(),
            names: vec!["Default".into(), "Work".into(), "Game".into()],
        });
        let p = profile_data(&d, &ProfileUi::default(), true);
        assert!(p.show && p.can_delete);
        assert_eq!((p.active.as_str(), p.next.as_str()), ("Game", "Default"));
        assert_eq!(p.choice.id, PROFILE);
        assert_eq!((p.choice.selected, p.choice.segmented), (2, true));
        assert!(p.choice.description.contains("mouse reconnects"));

        // Busy or off: no editing, whatever was open.
        let editing = ProfileUi {
            mode: "rename".into(),
            ..Default::default()
        };
        assert_eq!(profile_data(&d, &editing, true).mode, "rename");
        assert_eq!(profile_data(&d, &editing, false).mode, "");

        d.profiles = Some(openperiph_ipc::Profiles {
            active: "Default".into(),
            names: vec!["Default".into()],
        });
        assert!(!profile_data(&d, &ProfileUi::default(), true).can_delete);
    }

    #[test]
    fn sidebar_names_drop_the_maker() {
        assert_eq!(
            short_name("Razer Basilisk V3 Pro", Some("Razer")),
            "Basilisk V3 Pro"
        );
        assert_eq!(short_name("RAZER Basilisk", Some("Razer")), "Basilisk");
        // Not a word of its own, or nothing left: kept.
        assert_eq!(short_name("Razerblade 15", Some("Razer")), "Razerblade 15");
        assert_eq!(short_name("Razer", Some("Razer")), "Razer");
        assert_eq!(short_name("G502 HERO", Some("Logitech")), "G502 HERO");
        assert_eq!(short_name("G502 HERO", None), "G502 HERO");
    }

    #[test]
    fn rows_say_applying_then_saved() {
        let mut rs = RowState::default();
        assert_eq!(row_status(&rs, "dpi"), "");
        rs.pending.push("dpi".into());
        assert_eq!(row_status(&rs, "dpi"), "Applying…");
        rs.pending.clear();
        rs.saved.push("dpi".into());
        assert_eq!(row_status(&rs, "dpi"), "Saved");
        rs.saved_to = "Game".into();
        assert_eq!(row_status(&rs, "dpi"), "Saved to Game");
        assert_eq!(row_status(&rs, "polling"), "");
    }
}
