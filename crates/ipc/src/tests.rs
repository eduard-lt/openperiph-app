use super::*;
use std::sync::atomic::{AtomicU32, Ordering};

fn round_trip<T: Serialize + for<'a> Deserialize<'a> + PartialEq + std::fmt::Debug>(v: T) {
    let line = encode(&v);
    assert!(line.ends_with('\n') && !line[..line.len() - 1].contains('\n'));
    assert_eq!(decode::<T>(&line).unwrap(), v, "{line}");
}

/// The wire format is a contract with other builds of the UI and the CLI:
/// these lines must keep parsing.
#[test]
fn golden_lines() {
    let hello: ClientLine = decode(
        r#"{"id":1,"request":{"type":"Hello","version":1,"client":"openperiph-ui","subscribe":true}}"#,
    )
    .unwrap();
    assert_eq!(
        hello.request,
        Request::Hello {
            version: 1,
            client: "openperiph-ui".into(),
            subscribe: true
        }
    );

    // `subscribe` is optional.
    let hello: ClientLine =
        decode(r#"{"id":1,"request":{"type":"Hello","version":1,"client":"cli"}}"#).unwrap();
    assert!(matches!(
        hello.request,
        Request::Hello {
            subscribe: false,
            ..
        }
    ));

    let set: ClientLine = decode(
        r#"{"id":2,"request":{"type":"Set","device":"razer:1532:00ab","setting":"dpi","value":{"Int":1600}}}"#,
    )
    .unwrap();
    assert_eq!(
        set.request,
        Request::Set {
            device: "razer:1532:00ab".into(),
            setting: "dpi".into(),
            value: Value::Int(1600)
        }
    );

    assert_eq!(
        encode(&ServiceLine::Reply {
            id: 2,
            result: Ok(Reply::Done)
        }),
        "{\"reply\":{\"id\":2,\"result\":{\"Ok\":{\"type\":\"Done\"}}}}\n"
    );
    assert_eq!(
        encode(&ServiceLine::Reply {
            id: 3,
            result: Err("no device 'x'".into())
        }),
        "{\"reply\":{\"id\":3,\"result\":{\"Err\":\"no device 'x'\"}}}\n"
    );
    assert_eq!(
        encode(&ServiceLine::Event(Event::BatteryChanged {
            device: "d".into(),
            battery: Some(Battery {
                percent: 14,
                charging: false
            })
        })),
        "{\"event\":{\"type\":\"BatteryChanged\",\"device\":\"d\",\"battery\":{\"percent\":14,\"charging\":false}}}\n"
    );
}

fn profiles() -> Profiles {
    Profiles {
        active: "Game".into(),
        names: vec!["Default".into(), "Game".into()],
    }
}

/// Phase 5 additions: older lines (no `profiles`) still parse.
#[test]
fn profile_lines() {
    let use_: ClientLine =
        decode(r#"{"id":4,"request":{"type":"UseProfile","device":"d","name":"Game"}}"#).unwrap();
    assert_eq!(
        use_.request,
        Request::UseProfile {
            device: "d".into(),
            name: "Game".into()
        }
    );
    assert_eq!(
        encode(&Event::ProfilesChanged {
            device: "d".into(),
            profiles: profiles()
        }),
        "{\"type\":\"ProfilesChanged\",\"device\":\"d\",\"profiles\":{\"active\":\"Game\",\"names\":[\"Default\",\"Game\"]}}
"
    );
    let old: DeviceSummary =
        decode(r#"{"id":"d","name":"N","kind":"Mouse","module":"razer"}"#).unwrap();
    assert_eq!(old.profiles, None);
    assert!(!old.busy);
}

#[test]
fn every_message_round_trips() {
    let device = DeviceSummary {
        id: "steelseries:1038:22a1".into(),
        name: "Arctis Nova 7".into(),
        manufacturer: Some("SteelSeries".into()),
        kind: DeviceKind::Headset,
        module: "steelseries".into(),
        battery: Some(Battery {
            percent: 14,
            charging: false,
        }),
        offline: false,
        usb_id: Some((0x1038, 0x22a1)),
        quick: vec![Setting::new("sidetone", "Sidetone", SettingKind::Toggle)],
        profiles: Some(profiles()),
        definition: Some(DefinitionStatus {
            name: Some("QwertyKey75".into()),
            source: Some("file qk75.json 2026-12-03".into()),
            error: None,
        }),
        busy: true,
        lighting: Vec::new(),
    };
    let requests = [
        Request::ListDevices,
        Request::GetSettings { device: "d".into() },
        Request::Get {
            device: "d".into(),
            setting: "s".into(),
        },
        Request::Set {
            device: "d".into(),
            setting: "s".into(),
            value: Value::Text("High".into()),
        },
        Request::ListModules,
        Request::InspectModule {
            path: "m.wasm".into(),
        },
        Request::InstallModule {
            path: "m.wasm".into(),
            approve: true,
        },
        Request::ListInterfaces,
        Request::RemoveModule { id: "razer".into() },
        Request::GetConfig,
        Request::SetConfig {
            config: Config::default(),
        },
        Request::Rescan,
        Request::UseProfile {
            device: "d".into(),
            name: "Game".into(),
        },
        Request::NewProfile {
            device: "d".into(),
            name: "Work".into(),
        },
        Request::RenameProfile {
            device: "d".into(),
            from: "Work".into(),
            to: "Office".into(),
        },
        Request::DeleteProfile {
            device: "d".into(),
            name: "Office".into(),
        },
        Request::SetDefinition {
            device: "d".into(),
            json: "{}".into(),
            source: "file x.json".into(),
        },
        Request::RemoveDefinition { device: "d".into() },
        Request::ListBackups { device: "d".into() },
        Request::Backup { device: "d".into() },
        Request::RestoreBackup {
            device: "d".into(),
            name: "original".into(),
        },
        Request::Set {
            device: "d".into(),
            setting: "keymap".into(),
            value: Value::Keymap(vec![vec![0x29, 0x5221]]),
        },
        Request::Set {
            device: "d".into(),
            setting: "macros".into(),
            value: Value::Macros(vec![vec![
                MacroStep::Text("Hi".into()),
                MacroStep::Tap(0x28),
                MacroStep::Delay(100),
                MacroStep::Raw(vec![1, 5]),
            ]]),
        },
    ];
    for (id, request) in requests.into_iter().enumerate() {
        round_trip(ClientLine {
            id: id as u64,
            request,
        });
    }

    let replies = [
        Reply::Hello {
            version: PROTOCOL_VERSION,
            service: "0.1.0".into(),
        },
        Reply::Devices {
            devices: vec![device.clone()],
            unknown: vec![UnknownDevice {
                vendor_id: 0x1462,
                product_id: 0x7d77,
                name: "MSI MYSTIC LIGHT".into(),
                interfaces: vec!["if0 ff00/0001".into()],
                suggested_module: None,
            }],
        },
        Reply::Settings {
            settings: vec![
                SettingState {
                    setting: Setting::from(
                        &openperiph_core::SettingDescriptor::new(
                            "dpi",
                            "DPI",
                            SettingKind::Range {
                                min: 100,
                                max: 30000,
                                step: 50,
                            },
                        )
                        .section("Sensor")
                        .unit("DPI")
                        .describe("Pointer speed")
                        .quick(),
                    ),
                    value: Some(Value::Int(1600)),
                    error: None,
                },
                SettingState {
                    setting: Setting::new(
                        "sidetone",
                        "Sidetone",
                        SettingKind::Choice(vec!["Off".into(), "High".into()]),
                    ),
                    value: None,
                    error: Some("device is off".into()),
                },
                SettingState {
                    setting: Setting::new(
                        "keymap",
                        "Keymap",
                        SettingKind::Keymap(KeymapSpec {
                            layers: 1,
                            keys: vec![KeySpec {
                                x: 0.0,
                                y: 0.0,
                                w: 1.25,
                                h: 1.0,
                                row: 0,
                                col: 1,
                                label: None,
                            }],
                            keycodes: KeycodeSet::Qmk {
                                protocol: 11,
                                custom: vec![CustomKey {
                                    name: "BT1".into(),
                                    title: "Bluetooth 1".into(),
                                }],
                                macros: 16,
                                lighting: true,
                            },
                        }),
                    ),
                    value: Some(Value::Keymap(vec![vec![0x29]])),
                    error: None,
                },
                SettingState {
                    setting: Setting::new(
                        "buttons",
                        "Buttons",
                        SettingKind::Keymap(KeymapSpec {
                            layers: 1,
                            keys: vec![],
                            keycodes: KeycodeSet::List(vec![KeyAction {
                                code: 1,
                                label: "Left click".into(),
                            }]),
                        }),
                    ),
                    value: None,
                    error: None,
                },
                SettingState {
                    setting: Setting::new(
                        "macros",
                        "Macros",
                        SettingKind::Macro(MacroSpec {
                            count: 16,
                            bytes: 1024,
                            protocol: 11,
                        }),
                    ),
                    value: Some(Value::Macros(vec![vec![]])),
                    error: None,
                },
            ],
        },
        Reply::Backups {
            backups: vec![BackupInfo {
                name: "original".into(),
                kind: "original".into(),
                taken: 1_764_790_000,
            }],
        },
        Reply::Value {
            value: Value::Bool(true),
        },
        Reply::Modules {
            modules: vec![ModuleInfo {
                id: "via".into(),
                name: "VIA keyboards".into(),
                description: "".into(),
                builtin: true,
                permissions: vec!["HID page ff60".into()],
                devices: 1,
                version: "0.1.0".into(),
                origin: "built-in".into(),
            }],
        },
        Reply::Package {
            package: crate::PackageInfo {
                id: "razer".into(),
                name: "Razer".into(),
                version: "0.1.0".into(),
                description: String::new(),
                origin: "verified".into(),
                permissions: vec!["HID: vendor 1532".into()],
                installed: None,
            },
        },
        Reply::Interfaces {
            interfaces: vec![crate::HidInterface {
                vendor_id: 0x1532,
                product_id: 0x00ab,
                usage_page: 1,
                usage: 2,
                product: "Basilisk".into(),
            }],
        },
        Reply::Config {
            config: Config::default(),
        },
        Reply::Profiles {
            profiles: profiles(),
        },
        Reply::Done,
    ];
    for (id, r) in replies.into_iter().enumerate() {
        round_trip(ServiceLine::Reply {
            id: id as u64,
            result: Ok(r),
        });
    }

    let events = [
        Event::DeviceAdded { device },
        Event::DeviceRemoved { id: "d".into() },
        Event::ProfilesChanged {
            device: "d".into(),
            profiles: profiles(),
        },
        Event::BatteryChanged {
            device: "d".into(),
            battery: None,
        },
        Event::SettingChanged {
            device: "d".into(),
            setting: "dpi".into(),
            value: Value::Int(2200),
            source: ChangeSource::Device,
        },
        Event::ModuleChanged { id: "razer".into() },
        Event::ConfigChanged {
            config: Config::default(),
        },
    ];
    for e in events {
        round_trip(ServiceLine::Event(e));
    }
}

#[test]
fn unknown_fields_are_ignored_and_missing_ones_default() {
    // A newer service may add fields; an older one may lack them.
    let d: DeviceSummary =
        decode(r#"{"id":"x","name":"X","kind":"Mouse","module":"m","future_field":[1,2]}"#)
            .unwrap();
    assert_eq!(d.battery, None);
    assert!(!d.offline);

    // A Phase-4-start setting without the schema fields.
    let s: Setting = decode(r#"{"id":"dpi","label":"DPI","kind":"Toggle"}"#).unwrap();
    assert_eq!(s.section, "Settings");
    assert!(!s.quick && s.unit.is_none());
    let c: Value = decode(r#"{"Color":[0,255,106]}"#).unwrap();
    assert_eq!(c, Value::Color([0, 255, 106]));

    let c: Config = decode(r#"{"low_battery_percent":20}"#).unwrap();
    assert_eq!(c.low_battery_percent, 20);
    assert_eq!(c.alert_style, AlertStyle::OnScreen);
    assert!(!c.check_updates);
}

#[test]
fn garbage_is_an_error() {
    assert!(decode::<ClientLine>("not json").is_err());
    assert!(decode::<ClientLine>(r#"{"id":1,"request":{"type":"Reboot"}}"#).is_err());
}

static NEXT: AtomicU32 = AtomicU32::new(0);

fn unique_name() -> String {
    format!(
        "openperiph-test-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    )
}

/// A tiny service: answers Hello, echoes Get as a value, pushes one event
/// before each reply to subscribers, and rejects other versions.
fn spawn_server(name: &str) {
    let listener = bind(name).unwrap();
    std::thread::spawn(move || {
        while let Ok(Connection {
            mut reader,
            mut writer,
        }) = listener.accept()
        {
            std::thread::spawn(move || {
                let mut subscribed = false;
                while let Some(line) = reader.next() {
                    let line = line.unwrap();
                    let result = match line.request {
                        Request::Hello {
                            version, subscribe, ..
                        } if version == PROTOCOL_VERSION => {
                            subscribed = subscribe;
                            Ok(Reply::Hello {
                                version,
                                service: "test".into(),
                            })
                        }
                        Request::Hello { version, .. } => {
                            Err(format!("protocol version {version} not supported"))
                        }
                        Request::Get { setting, .. } => {
                            if subscribed {
                                writer
                                    .send(&ServiceLine::Event(Event::ModuleChanged {
                                        id: setting.clone(),
                                    }))
                                    .unwrap();
                            }
                            Ok(Reply::Value {
                                value: Value::Text(setting),
                            })
                        }
                        _ => Err("unsupported".into()),
                    };
                    writer
                        .send(&ServiceLine::Reply {
                            id: line.id,
                            result,
                        })
                        .unwrap();
                }
            });
        }
    });
}

#[test]
fn conversation_over_a_real_pipe() {
    let name = unique_name();
    spawn_server(&name);

    let c = Client::connect_to(&name, "test", true).unwrap();
    assert_eq!(c.service_version(), "test");
    let events = c.take_events().unwrap();

    assert_eq!(c.get("d", "dpi").unwrap(), Value::Text("dpi".into()));
    assert_eq!(
        events
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap(),
        Event::ModuleChanged { id: "dpi".into() }
    );
    let err = c.list_modules().unwrap_err().to_string();
    assert_eq!(err, "unsupported");

    // Several requests in flight from several threads.
    let c = std::sync::Arc::new(c);
    let handles: Vec<_> = (0..8)
        .map(|i| {
            let c = c.clone();
            std::thread::spawn(move || c.get("d", &format!("s{i}")).unwrap())
        })
        .collect();
    for (i, h) in handles.into_iter().enumerate() {
        assert_eq!(h.join().unwrap(), Value::Text(format!("s{i}")));
    }
}

#[test]
fn connecting_without_a_service_fails_fast() {
    let start = std::time::Instant::now();
    assert!(Client::connect_to(&unique_name(), "test", false).is_err());
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
}

#[test]
fn lighting_role_is_optional_on_the_wire() {
    let mut s = Setting::new(
        "logo_effect",
        "Effect",
        SettingKind::Choice(vec!["Off".into()]),
    );
    let plain = serde_json::to_string(&s).unwrap();
    assert!(!plain.contains("lighting"), "{plain}");
    // A service that predates the field.
    let back: Setting = serde_json::from_str(&plain).unwrap();
    assert_eq!(back.lighting, None);
    s.lighting = Some(LightingRole::Effect);
    let line = serde_json::to_string(&s).unwrap();
    assert!(line.contains(r#""lighting":"effect""#), "{line}");
    assert_eq!(serde_json::from_str::<Setting>(&line).unwrap(), s);
}
