//! Property tests over random input (PLAN.md Phase 9): the parsers that see
//! text from users, keyboards and modules must never panic, and what they
//! accept must survive a round trip. Run with more cases in CI's fuzz job
//! (`PROPTEST_CASES`).

use proptest::prelude::*;

use crate::keycodes::Table;
use crate::macros::{self, MacroStep};
use crate::{KeyAction, KeySpec, KeycodeSet, KeymapSpec, MacroSpec, SettingKind, Value};

fn table() -> impl Strategy<Value = Table> {
    prop_oneof![
        Just(Table::V10),
        Just(Table::V11),
        Just(Table::V12),
        Just(Table::V13)
    ]
}

/// Any kind, including ones no sane module sends (min > max, step 0).
pub fn any_kind() -> impl Strategy<Value = SettingKind> {
    let edge = prop_oneof![
        any::<i64>(),
        -5i64..5,
        Just(i64::MIN),
        Just(i64::MAX),
        0i64..30000
    ];
    prop_oneof![
        (edge.clone(), edge.clone(), edge).prop_map(|(min, max, step)| SettingKind::Range {
            min,
            max,
            step
        }),
        Just(SettingKind::Toggle),
        proptest::collection::vec(".{0,8}", 0..5).prop_map(SettingKind::Choice),
        Just(SettingKind::Info),
        Just(SettingKind::Color),
        (
            0u8..4,
            0usize..6,
            proptest::option::of(proptest::collection::vec(any::<u16>(), 0..4))
        )
            .prop_map(|(layers, keys, list)| {
                SettingKind::Keymap(KeymapSpec {
                    layers,
                    keys: (0..keys)
                        .map(|i| KeySpec {
                            row: 0,
                            col: i as u8,
                            x: i as f32,
                            y: 0.0,
                            w: 1.0,
                            h: 1.0,
                            label: None,
                        })
                        .collect(),
                    keycodes: match list {
                        Some(codes) => KeycodeSet::List(
                            codes
                                .into_iter()
                                .map(|code| KeyAction {
                                    code,
                                    label: "x".into(),
                                })
                                .collect(),
                        ),
                        None => KeycodeSet::Qmk {
                            protocol: 11,
                            custom: vec![],
                            macros: 0,
                            lighting: false,
                        },
                    },
                })
            }),
        (0u8..4, 0u16..64, 9u16..14).prop_map(|(count, bytes, protocol)| {
            SettingKind::Macro(MacroSpec {
                count,
                bytes,
                protocol,
            })
        }),
    ]
}

fn step() -> impl Strategy<Value = MacroStep> {
    prop_oneof![
        "[ -~]{0,6}".prop_map(MacroStep::Text),
        any::<u16>().prop_map(MacroStep::Tap),
        any::<u16>().prop_map(MacroStep::Down),
        any::<u16>().prop_map(MacroStep::Up),
        any::<u16>().prop_map(MacroStep::Delay),
        proptest::collection::vec(any::<u8>(), 0..4).prop_map(MacroStep::Raw),
    ]
}

pub fn any_value() -> impl Strategy<Value = Value> {
    prop_oneof![
        any::<i64>().prop_map(Value::Int),
        any::<bool>().prop_map(Value::Bool),
        ".{0,10}".prop_map(Value::Text),
        any::<[u8; 3]>().prop_map(Value::Color),
        proptest::collection::vec(proptest::collection::vec(any::<u16>(), 0..6), 0..4)
            .prop_map(Value::Keymap),
        proptest::collection::vec(proptest::collection::vec(step(), 0..3), 0..4)
            .prop_map(Value::Macros),
    ]
}

proptest! {
    #[test]
    fn fuzz_parse_for(kind in any_kind(), raw in ".{0,24}") {
        if let Ok(v) = Value::parse_for(&kind, &raw) {
            // What the CLI accepts, the service accepts unchanged.
            if let SettingKind::Range { step, min, .. } = kind {
                prop_assume!(step >= 1 && ((v_int(&v) as i128 - min as i128) % step as i128 == 0));
            }
            prop_assert_eq!(v.clone().check_for(&kind).unwrap(), v);
        }
    }

    #[test]
    fn fuzz_parse_for_numbers(kind in any_kind(), n in any::<i64>()) {
        let _ = Value::parse_for(&kind, &n.to_string());
    }

    #[test]
    fn fuzz_check_for(kind in any_kind(), value in any_value()) {
        if let Ok(v) = value.check_for(&kind) {
            if let (SettingKind::Range { min, max, .. }, Value::Int(n)) = (&kind, &v) {
                prop_assert!(min <= n && n <= max, "{n} outside {min}..={max}");
            }
        }
    }

    #[test]
    fn fuzz_keycode_parse(t in table(), s in ".{0,24}", custom in proptest::collection::vec("[A-Z0-9 ]{1,6}", 0..3)) {
        if let Ok(code) = t.parse(&s, &custom) {
            // A name it accepts formats to something that means the same.
            prop_assert_eq!(t.parse(&t.format(code), &custom).ok(), Some(code));
        }
    }

    #[test]
    fn fuzz_keycode_shapes(t in table(), f in "(LT|MO|TG|TO|OSL|LCTL|LSFT|MT|LM|RALT)", a in "[0-9A-Za-z_(),]{0,12}") {
        let _ = t.parse(&format!("{f}({a})"), &[]);
    }

    #[test]
    fn fuzz_keycode_format(t in table(), code in any::<u16>()) {
        let _ = t.label(code, &[]);
        let _ = t.format(code);
    }

    #[test]
    fn fuzz_macro_text(t in table(), text in ".{0,40}") {
        if let Ok(steps) = macros::from_text(&text, t, &[]) {
            let again = macros::to_text(&steps, t, &[]);
            prop_assert_eq!(macros::from_text(&again, t, &[]).unwrap(), steps);
        }
    }

    #[test]
    fn fuzz_macro_text_braces(t in table(), text in r"([a-z ]|\{[A-Z_,0-9()]{0,10}\}?|\}){0,10}") {
        let _ = macros::from_text(&text, t, &[]);
    }

    /// Whatever a keyboard's macro buffer holds (quirky firmware, a
    /// half-written buffer) decodes without panicking.
    #[test]
    fn fuzz_macro_buffer(buf in proptest::collection::vec(any::<u8>(), 0..96), count in 0usize..20, protocol in 9u16..14) {
        let m = macros::decode(&buf, count, protocol);
        prop_assert_eq!(m.len(), count);
        let _ = macros::encode(&m, protocol);
    }

    #[test]
    fn fuzz_fixture_text(text in "([DWPG][FI]? [0-9a-f*. >-]{0,30}\n){0,6}") {
        let _ = crate::capture::parse_fixture(&text);
    }
}

fn v_int(v: &Value) -> i64 {
    match v {
        Value::Int(n) => *n,
        _ => 0,
    }
}
