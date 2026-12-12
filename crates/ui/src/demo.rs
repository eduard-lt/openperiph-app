//! `openperiph-ui --demo`: the mockups' sample data (design/mockups/data.js),
//! answered in-process instead of by the service. Used to compare the Slint
//! app with the mockups screen by screen, and to try the UI without devices.

use openperiph_ipc::keycodes::Table;
use openperiph_ipc::{
    macros, BackupInfo, Battery, Config, DefinitionStatus, DeviceKind, DeviceSummary, KeySpec,
    KeycodeSet, KeymapSpec, LightingRole, MacroSpec, ModuleInfo, Profiles, Reply, Request, Setting,
    SettingKind, SettingState, UnknownDevice, Value,
};

pub struct Demo {
    pub devices: Vec<(DeviceSummary, Vec<SettingState>)>,
    pub unknown: Vec<UnknownDevice>,
    pub config: Config,
    pub backups: Vec<BackupInfo>,
    /// `--state swap`: the mouse while it's away.
    pub parked: Option<(DeviceSummary, Vec<SettingState>)>,
}

/// A 75% VIA keyboard with a definition, for the Keymap and Macros pages.
fn keyboard() -> (DeviceSummary, Vec<SettingState>) {
    let rows: [&[(&str, f32)]; 6] = [
        &[
            ("ESC", 1.0),
            ("F1", 1.0),
            ("F2", 1.0),
            ("F3", 1.0),
            ("F4", 1.0),
            ("F5", 1.0),
            ("F6", 1.0),
            ("F7", 1.0),
            ("F8", 1.0),
            ("F9", 1.0),
            ("F10", 1.0),
            ("F11", 1.0),
            ("F12", 1.0),
            ("DEL", 1.0),
            ("MUTE", 1.0),
        ],
        &[
            ("GRV", 1.0),
            ("1", 1.0),
            ("2", 1.0),
            ("3", 1.0),
            ("4", 1.0),
            ("5", 1.0),
            ("6", 1.0),
            ("7", 1.0),
            ("8", 1.0),
            ("9", 1.0),
            ("0", 1.0),
            ("MINS", 1.0),
            ("EQL", 1.0),
            ("BSPC", 2.0),
            ("HOME", 1.0),
        ],
        &[
            ("TAB", 1.5),
            ("Q", 1.0),
            ("W", 1.0),
            ("E", 1.0),
            ("R", 1.0),
            ("T", 1.0),
            ("Y", 1.0),
            ("U", 1.0),
            ("I", 1.0),
            ("O", 1.0),
            ("P", 1.0),
            ("LBRC", 1.0),
            ("RBRC", 1.0),
            ("BSLS", 1.5),
            ("PGUP", 1.0),
        ],
        &[
            ("CAPS", 1.75),
            ("A", 1.0),
            ("S", 1.0),
            ("D", 1.0),
            ("F", 1.0),
            ("G", 1.0),
            ("H", 1.0),
            ("J", 1.0),
            ("K", 1.0),
            ("L", 1.0),
            ("SCLN", 1.0),
            ("QUOT", 1.0),
            ("ENT", 2.25),
            ("PGDN", 1.0),
        ],
        &[
            ("LSFT", 2.25),
            ("Z", 1.0),
            ("X", 1.0),
            ("C", 1.0),
            ("V", 1.0),
            ("B", 1.0),
            ("N", 1.0),
            ("M", 1.0),
            ("COMM", 1.0),
            ("DOT", 1.0),
            ("SLSH", 1.0),
            ("RSFT", 1.75),
            ("UP", 1.0),
            ("END", 1.0),
        ],
        &[
            ("LCTL", 1.25),
            ("LGUI", 1.25),
            ("LALT", 1.25),
            ("SPC", 6.25),
            ("RALT", 1.0),
            ("MO(1)", 1.0),
            ("RCTL", 1.0),
            ("LEFT", 1.0),
            ("DOWN", 1.0),
            ("RGHT", 1.0),
        ],
    ];
    let table = Table::for_protocol(12).expect("v12");
    let mut keys = vec![];
    let mut base = vec![];
    for (r, row) in rows.iter().enumerate() {
        let mut x = 0.0;
        for (c, (name, w)) in row.iter().enumerate() {
            keys.push(KeySpec {
                x: if r == 5 && c >= 7 { x + 0.25 } else { x },
                y: r as f32 + if r > 0 { 0.25 } else { 0.0 },
                w: *w,
                h: 1.0,
                row: r as u8,
                col: c as u8,
                label: None,
            });
            base.push(table.parse(name, &[]).unwrap_or(0));
            x += w;
        }
    }
    let n = keys.len();
    let mut fn_layer = vec![1u16; n];
    for (i, name) in ["MPLY", "MPRV", "MNXT", "VOLD", "VOLU"].iter().enumerate() {
        fn_layer[6 + i] = table.parse(name, &[]).unwrap_or(1);
    }
    let map = vec![base, fn_layer, vec![1; n], vec![1; n]];
    let mut keymap = s(
        "keymap",
        "Keymap",
        "Keys",
        SettingKind::Keymap(KeymapSpec {
            layers: 4,
            keys,
            keycodes: KeycodeSet::Qmk {
                protocol: 12,
                custom: vec![],
                macros: 16,
                lighting: true,
            },
        }),
    );
    keymap.description = Some("What each key does, on 4 layers".into());
    let mut m = vec![vec![]; 16];
    m[0] = macros::from_text("hi", table, &[]).unwrap_or_default();
    m[1] = macros::from_text("{KC_LCTL,KC_C}", table, &[]).unwrap_or_default();
    let macros_setting = s(
        "macros",
        "Macros",
        "Keys",
        SettingKind::Macro(MacroSpec {
            count: 16,
            bytes: 512,
            protocol: 12,
        }),
    );
    let mut d = dev(
        "via:320f:5055",
        "QwertyKey75",
        "RDR",
        DeviceKind::Keyboard,
        "via",
        Some((0x320f, 0x5055)),
        None,
    );
    d.definition = Some(DefinitionStatus {
        name: Some("QwertyKey75".into()),
        source: Some("file qk75.json 2026-12-03".into()),
        error: None,
    });
    (
        d,
        vec![
            v(
                s("protocol", "VIA protocol", "Keyboard", SettingKind::Info),
                Value::Int(12),
            ),
            v(keymap, Value::Keymap(map)),
            v(macros_setting, Value::Macros(m)),
        ],
    )
}

fn s(id: &str, label: &str, section: &str, kind: SettingKind) -> Setting {
    Setting {
        section: section.into(),
        ..Setting::new(id, label, kind)
    }
}

fn v(setting: Setting, value: Value) -> SettingState {
    SettingState {
        setting,
        value: Some(value),
        error: None,
    }
}

fn choice(opts: &[&str]) -> SettingKind {
    SettingKind::Choice(opts.iter().map(|o| o.to_string()).collect())
}

fn dev(
    id: &str,
    name: &str,
    maker: &str,
    kind: DeviceKind,
    module: &str,
    usb: Option<(u16, u16)>,
    battery: Option<(u8, bool)>,
) -> DeviceSummary {
    DeviceSummary {
        id: id.into(),
        name: name.into(),
        manufacturer: Some(maker.into()),
        kind,
        module: module.into(),
        battery: battery.map(|(percent, charging)| Battery { percent, charging }),
        offline: false,
        usb_id: usb,
        quick: vec![],
        profiles: None,
        definition: None,
        busy: false,
        lighting: Vec::new(),
    }
}

fn profiles(active: &str, names: &[&str]) -> Option<Profiles> {
    Some(Profiles {
        active: active.into(),
        names: names.iter().map(|n| n.to_string()).collect(),
    })
}

impl Demo {
    pub fn new() -> Self {
        let dpi = |max| {
            let mut x = s(
                "dpi",
                "DPI",
                "Sensor",
                SettingKind::Range {
                    min: 100,
                    max,
                    step: 50,
                },
            );
            x.unit = Some("DPI".into());
            x.description = Some("Pointer speed of the sensor".into());
            x
        };
        let pct = |id: &str, label: &str, quick: bool| {
            let mut x = s(
                id,
                label,
                "Display",
                SettingKind::Range {
                    min: 0,
                    max: 100,
                    step: 1,
                },
            );
            x.unit = Some("%".into());
            x.quick = quick;
            x
        };
        let mut sidetone = s(
            "sidetone",
            "Sidetone",
            "Audio",
            choice(&["Off", "Low", "Medium", "High"]),
        );
        sidetone.description = Some("How much of your own voice you hear".into());
        sidetone.quick = true;
        let mut mic = s(
            "mic_volume",
            "Microphone volume",
            "Audio",
            SettingKind::Range {
                min: 0,
                max: 100,
                step: 1,
            },
        );
        mic.unit = Some("%".into());
        mic.description = Some("How loud you sound to others; 0 mutes the mic".into());
        let mut auto_off = s(
            "auto_off",
            "Turn off when idle",
            "Power",
            choice(&[
                "Never", "1 min", "5 min", "10 min", "15 min", "30 min", "60 min",
            ]),
        );
        auto_off.write_only = true;
        let mut polling = s(
            "polling_rate",
            "Polling rate",
            "Sensor",
            choice(&["125 Hz", "500 Hz", "1000 Hz"]),
        );
        polling.description = Some("Higher is smoother and uses more battery".into());

        // Basilisk lighting: three zones (sections) with role settings, as
        // the Razer module describes them. Logo and wheel match, the
        // underglow differs, so the device starts in Advanced.
        let zone = |key: &str, section: &str, effect: &str, color: [u8; 3], level: i64| {
            let role = |mut x: Setting, r: LightingRole| {
                x.lighting = Some(r);
                x
            };
            let mut bright = s(
                &format!("{key}_brightness"),
                "Brightness",
                section,
                SettingKind::Range {
                    min: 0,
                    max: 100,
                    step: 1,
                },
            );
            bright.unit = Some("%".into());
            vec![
                v(
                    role(
                        s(
                            &format!("{key}_effect"),
                            "Effect",
                            section,
                            choice(&["Off", "Static", "Breathing", "Spectrum"]),
                        ),
                        LightingRole::Effect,
                    ),
                    Value::Text(effect.into()),
                ),
                v(
                    role(
                        s(
                            &format!("{key}_color"),
                            "Colour",
                            section,
                            SettingKind::Color,
                        ),
                        LightingRole::Color,
                    ),
                    Value::Color(color),
                ),
                v(role(bright, LightingRole::Brightness), Value::Int(level)),
            ]
        };
        let mut onboard = s(
            "onboard_profile",
            "On-board profile",
            "On-board profiles",
            choice(&[
                "Profile 1 (white)",
                "EDUARD-PC-Default (red)",
                "POE2 (green)",
            ]),
        );
        onboard.description = Some("Stored in the mouse, with the colour it flashes when you switch. Buttons and DPI follow the profile in use".into());
        let mut basilisk = vec![
            v(onboard, Value::Text("POE2 (green)".into())),
            v(dpi(30000), Value::Int(1600)),
            v(polling, Value::Text("1000 Hz".into())),
        ];
        // Buttons as the Razer module describes them: one choice per
        // button, options named "Category › Action".
        let mut layer = s(
            "button_layer",
            "Layer",
            "Buttons",
            choice(&["Standard", "Hypershift"]),
        );
        layer.description =
            Some("Hypershift: what buttons do while the Hypershift button is held".into());
        basilisk.push(v(layer, Value::Text("Standard".into())));
        let mut actions: Vec<String> = [
            "Mouse › Left click",
            "Mouse › Right click",
            "Mouse › Middle click",
            "Mouse › Back (button 4)",
            "Mouse › Forward (button 5)",
            "Mouse › Scroll up",
            "Mouse › Scroll down",
            "Mouse › Scroll left",
            "Mouse › Scroll right",
            "Mouse › Switch scroll mode",
            "Sensitivity › Sensitivity clutch (400 DPI while held)",
            "Sensitivity › Cycle up DPI stages",
        ]
        .iter()
        .map(|a| a.to_string())
        .collect();
        actions.extend(
            [
                "Ctrl", "Shift", "Alt", "Win", "Space", "Enter", "Esc", "Tab",
            ]
            .iter()
            .map(|k| format!("Keyboard › {k}")),
        );
        actions.extend(('A'..='Z').map(|c| format!("Keyboard › {c}")));
        actions.extend((1..=24).map(|n| format!("Keyboard › F{n}")));
        actions.extend(
            [
                "Switch profile › Next on-board profile",
                "Switch profile › Previous on-board profile",
                "Multimedia › Volume up",
                "Multimedia › Volume down",
                "Multimedia › Mute",
                "Multimedia › Play / pause",
                "Multimedia › Next track",
                "Multimedia › Previous track",
                "Windows shortcuts › Copy (Ctrl+C)",
                "Windows shortcuts › Paste (Ctrl+V)",
                "Windows shortcuts › Switch app (Alt+Tab)",
                "Windows shortcuts › Show desktop (Win+D)",
                "Windows shortcuts › Screenshot (Win+Shift+S)",
                "Other › Disabled",
                "Other › Set elsewhere (macro or combination)",
            ]
            .iter()
            .map(|a| a.to_string()),
        );
        for (id, label, now) in [
            ("btn_right", "Right click", "Mouse › Right click"),
            ("btn_wheel", "Scroll click", "Mouse › Middle click"),
            ("btn_scroll_up", "Scroll up", "Mouse › Scroll up"),
            ("btn_scroll_down", "Scroll down", "Mouse › Scroll down"),
            ("btn_tilt_left", "Wheel tilt left", "Mouse › Scroll left"),
            ("btn_tilt_right", "Wheel tilt right", "Mouse › Scroll right"),
            ("btn_back", "Mouse button 4", "Mouse › Back (button 4)"),
            (
                "btn_forward",
                "Mouse button 5",
                "Mouse › Forward (button 5)",
            ),
            ("btn_clutch", "Sensitivity clutch", "Keyboard › Ctrl"),
            (
                "btn_scroll_mode",
                "Scroll mode button",
                "Mouse › Switch scroll mode",
            ),
            ("btn_dpi", "DPI button", "Sensitivity › Cycle up DPI stages"),
            (
                "btn_profile",
                "Profile button",
                "Switch profile › Next on-board profile",
            ),
        ] {
            basilisk.push(v(
                s(id, label, "Buttons", SettingKind::Choice(actions.clone())),
                Value::Text(now.into()),
            ));
        }
        basilisk.extend(zone(
            "logo",
            "Logo lighting",
            "Static",
            [0xBF, 0x5A, 0xF2],
            80,
        ));
        basilisk.extend(zone(
            "wheel",
            "Scroll wheel lighting",
            "Static",
            [0xBF, 0x5A, 0xF2],
            80,
        ));
        basilisk.extend(zone(
            "underglow",
            "Underglow lighting",
            "Breathing",
            [0x0A, 0x84, 0xFF],
            60,
        ));

        let devices = vec![
            (
                dev(
                    "steelseries:1038:22a1",
                    "Arctis Nova 7",
                    "SteelSeries",
                    DeviceKind::Headset,
                    "steelseries",
                    Some((0x1038, 0x22a1)),
                    Some((14, false)),
                ),
                vec![
                    v(sidetone, Value::Text("Low".into())),
                    v(mic, Value::Int(71)),
                    v(auto_off, Value::Text("30 min".into())),
                ],
            ),
            (
                dev(
                    "razer:1532:00ab",
                    "Basilisk V3 Pro",
                    "Razer",
                    DeviceKind::Mouse,
                    "razer",
                    Some((0x1532, 0x00ab)),
                    Some((71, true)),
                ),
                basilisk,
            ),
            (
                dev(
                    "logitech-hidpp:046d:c08b:ff",
                    "G502 HERO",
                    "Logitech",
                    DeviceKind::Mouse,
                    "logitech-hidpp",
                    Some((0x046d, 0xc08b)),
                    None,
                ),
                vec![v(dpi(25600), Value::Int(2400))],
            ),
            (
                dev(
                    "logitech-hidpp:046d:c333:ff",
                    "G610 Orion",
                    "Logitech",
                    DeviceKind::Keyboard,
                    "logitech-hidpp",
                    Some((0x046d, 0xc333)),
                    None,
                ),
                vec![],
            ),
            keyboard(),
            (
                dev(
                    "ddc:monitor-1",
                    "Monitor 1",
                    "DDC/CI",
                    DeviceKind::Monitor,
                    "ddc",
                    None,
                    None,
                ),
                vec![
                    v(pct("brightness", "Brightness", true), Value::Int(70)),
                    v(pct("contrast", "Contrast", false), Value::Int(75)),
                ],
            ),
            (
                dev(
                    "ddc:monitor-2",
                    "Monitor 2",
                    "DDC/CI",
                    DeviceKind::Monitor,
                    "ddc",
                    None,
                    None,
                ),
                vec![
                    v(pct("brightness", "Brightness", true), Value::Int(55)),
                    v(pct("contrast", "Contrast", false), Value::Int(75)),
                ],
            ),
        ];
        // Profiles as in design/mockups/data.js.
        let saved = [
            (
                "steelseries:1038:22a1",
                profiles("Default", &["Default", "Music"]),
            ),
            (
                "razer:1532:00ab",
                profiles("Game", &["Default", "Work", "Game"]),
            ),
            (
                "logitech-hidpp:046d:c08b:ff",
                profiles("Default", &["Default"]),
            ),
            ("ddc:monitor-1", profiles("Day", &["Day", "Evening"])),
            ("ddc:monitor-2", profiles("Default", &["Default"])),
        ];
        let devices = devices
            .into_iter()
            .map(|(mut d, settings): (DeviceSummary, Vec<SettingState>)| {
                d.profiles = saved
                    .iter()
                    .find(|(id, _)| *id == d.id)
                    .and_then(|(_, p)| p.clone());
                d.lighting = settings
                    .iter()
                    .filter(|s| s.setting.lighting.is_some())
                    .map(|s| s.setting.clone())
                    .collect();
                d.quick = settings
                    .iter()
                    .filter(|s| s.setting.quick)
                    .map(|s| s.setting.clone())
                    .collect();
                (d, settings)
            })
            .collect();
        Self {
            devices,
            unknown: vec![UnknownDevice {
                vendor_id: 0x1462,
                product_id: 0x7d77,
                name: "MSI MYSTIC LIGHT".into(),
                interfaces: vec!["if0 ff00/0001".into()],
                suggested_module: None,
            }],
            config: Config::default(),
            backups: vec![BackupInfo {
                name: "original".into(),
                kind: "original".into(),
                taken: 1_796_000_000,
            }],
            parked: None,
        }
    }

    pub fn answer(&mut self, request: Request) -> Result<Reply, String> {
        match request {
            Request::ListDevices => Ok(Reply::Devices {
                devices: self.devices.iter().map(|d| d.0.clone()).collect(),
                unknown: self.unknown.clone(),
            }),
            Request::GetSettings { device } => self
                .devices
                .iter()
                .find(|d| d.0.id == device)
                .map(|d| Reply::Settings {
                    settings: d.1.clone(),
                })
                .ok_or_else(|| format!("no device '{device}'")),
            Request::Set {
                device,
                setting,
                value,
            } => {
                let d = self
                    .devices
                    .iter_mut()
                    .find(|d| d.0.id == device)
                    .ok_or_else(|| format!("no device '{device}'"))?;
                let s =
                    d.1.iter_mut()
                        .find(|s| s.setting.id == setting)
                        .ok_or_else(|| format!("no setting '{setting}'"))?;
                s.value = Some(
                    value
                        .check_for(&s.setting.kind)
                        .map_err(|e| e.to_string())?,
                );
                Ok(Reply::Done)
            }
            Request::ListModules => Ok(Reply::Modules {
                modules: [
                    (
                        "steelseries",
                        "SteelSeries",
                        "HID: vendor 1038, page ffc0",
                        1,
                    ),
                    ("razer", "Razer", "HID: vendor 1532", 1),
                    (
                        "logitech-hidpp",
                        "Logitech HID++",
                        "HID: vendor 046d, page ff00; HID: vendor 046d, page ff43",
                        2,
                    ),
                    (
                        "via",
                        "VIA keyboards",
                        "HID: any vendor, page ff60, usage 0061",
                        1,
                    ),
                    ("ddc", "Monitors (DDC/CI)", "Monitors over DDC/CI", 2),
                    ("hid-battery", "Standard HID battery", "HID: any vendor", 0),
                ]
                .into_iter()
                .map(|(id, name, perm, devices)| {
                    let builtin = ["via", "ddc", "hid-battery"].contains(&id);
                    ModuleInfo {
                        id: id.into(),
                        name: name.into(),
                        description: String::new(),
                        builtin,
                        permissions: vec![perm.into()],
                        devices,
                        version: "0.1.0".into(),
                        origin: if builtin { "built-in" } else { "verified" }.into(),
                    }
                })
                .collect(),
            }),
            Request::GetConfig => Ok(Reply::Config {
                config: self.config.clone(),
            }),
            Request::SetConfig { config } => {
                self.config = config;
                Ok(Reply::Done)
            }
            Request::Rescan => Ok(Reply::Done),
            Request::ListBackups { .. } => Ok(Reply::Backups {
                backups: self.backups.clone(),
            }),
            Request::Backup { .. } => {
                self.backups.insert(
                    0,
                    BackupInfo {
                        name: "manual-1796334575".into(),
                        kind: "manual".into(),
                        taken: 1_796_334_575,
                    },
                );
                Ok(Reply::Backups {
                    backups: self.backups.clone(),
                })
            }
            Request::RestoreBackup { .. } => Ok(Reply::Done),
            // The demo's backups all hold the keymap it started with.
            Request::BackupValue { id, .. } if id == "keymap" => {
                let (_, states) = keyboard();
                states
                    .into_iter()
                    .find(|x| x.setting.id == "keymap")
                    .and_then(|x| x.value)
                    .map(|value| Reply::Value { value })
                    .ok_or_else(|| "no keymap".into())
            }
            Request::BackupValue { id, .. } => Err(format!("a backup's '{id}' can't be shown")),
            Request::UseProfile { device, name } => self.profiles(&device, |p| {
                if !p.names.contains(&name) {
                    return Err(format!("no profile '{name}'"));
                }
                p.active = name;
                Ok(())
            }),
            Request::NewProfile { device, name } => self.profiles(&device, |p| {
                let name = name.trim().to_owned();
                if name.is_empty() {
                    return Err("Give the profile a name.".into());
                }
                if let Some(n) = p.names.iter().find(|n| n.eq_ignore_ascii_case(&name)) {
                    return Err(format!("There's already a profile called “{n}”."));
                }
                p.names.push(name.clone());
                p.active = name;
                Ok(())
            }),
            Request::RenameProfile { device, from, to } => self.profiles(&device, |p| {
                let to = to.trim().to_owned();
                if to.is_empty() {
                    return Err("Give the profile a name.".into());
                }
                if let Some(n) = p
                    .names
                    .iter()
                    .find(|n| **n != from && n.eq_ignore_ascii_case(&to))
                {
                    return Err(format!("There's already a profile called “{n}”."));
                }
                for n in &mut p.names {
                    if *n == from {
                        *n = to.clone();
                    }
                }
                if p.active == from {
                    p.active = to;
                }
                Ok(())
            }),
            Request::DeleteProfile { device, name } => self.profiles(&device, |p| {
                if p.names.len() < 2 {
                    return Err("A device always keeps one profile.".into());
                }
                p.names.retain(|n| *n != name);
                if p.active == name {
                    p.active = p.names[0].clone();
                }
                Ok(())
            }),
            other => Err(format!("not in the demo: {other:?}")),
        }
    }
}

impl Demo {
    /// Change a device's profiles and answer with them.
    fn profiles(
        &mut self,
        device: &str,
        f: impl FnOnce(&mut Profiles) -> Result<(), String>,
    ) -> Result<Reply, String> {
        let p = self
            .devices
            .iter_mut()
            .find(|d| d.0.id == device)
            .and_then(|d| d.0.profiles.as_mut())
            .ok_or_else(|| format!("no device '{device}' with settings"))?;
        f(p)?;
        Ok(Reply::Profiles {
            profiles: p.clone(),
        })
    }
}
