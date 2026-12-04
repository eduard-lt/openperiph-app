//! Property tests over the host side of the module interface (PLAN.md
//! Phase 9). Everything a module returns crosses here: settings schemas,
//! values, battery readings, storage writes. A hostile or buggy module may
//! send anything; the host must refuse what doesn't fit, never panic, and
//! hand the core only schemas it can work with.

use proptest::prelude::*;

use super::*;

fn text() -> impl Strategy<Value = String> {
    prop_oneof![".{0,12}", "[a-z_]{1,6}", Just(String::new())]
}

fn kind() -> impl Strategy<Value = wit::SettingKind> {
    let n = prop_oneof![any::<i64>(), -3i64..3, Just(i64::MIN), Just(i64::MAX)];
    prop_oneof![
        (n.clone(), n.clone(), n)
            .prop_map(|(min, max, step)| wit::SettingKind::Range(wit::Range { min, max, step })),
        Just(wit::SettingKind::Toggle),
        proptest::collection::vec(text(), 0..4).prop_map(wit::SettingKind::Choice),
        Just(wit::SettingKind::Info),
        Just(wit::SettingKind::Color),
    ]
}

prop_compose! {
    fn setting()(
        id in text(), label in text(), kind in kind(), section in text(),
        order in any::<i32>(), unit in proptest::option::of(text()),
        description in proptest::option::of(text()), icon in proptest::option::of(text()),
        flags in any::<[bool; 4]>(),
        shown in proptest::option::of((text(), proptest::collection::vec(text(), 0..3))),
    ) -> wit::Setting {
        wit::Setting {
            id, label, kind, section, order, unit, description,
            advanced: flags[0], icon, quick: flags[1], write_only: flags[2], live: flags[3],
            shown_when: shown.map(|(setting, values)| wit::ShownWhen { setting, values }),
        }
    }
}

fn wit_value() -> impl Strategy<Value = wit::Value> {
    prop_oneof![
        any::<i64>().prop_map(wit::Value::Int),
        any::<bool>().prop_map(wit::Value::Boolean),
        ".{0,10}".prop_map(wit::Value::Text),
        any::<[u8; 3]>().prop_map(|[r, g, b]| wit::Value::Color(wit::Rgb { r, g, b })),
    ]
}

#[derive(Debug, Clone)]
enum Op {
    Set(String, Vec<u8>),
    Remove(String),
    Get(String),
}

fn op() -> impl Strategy<Value = Op> {
    let key = prop_oneof!["k[0-9]{1,3}", ".{0,140}"];
    prop_oneof![
        (key.clone(), proptest::collection::vec(any::<u8>(), 0..2048))
            .prop_map(|(k, v)| Op::Set(k, v)),
        (key.clone(), 0usize..70_000).prop_map(|(k, n)| Op::Set(k, vec![7; n])),
        key.clone().prop_map(Op::Remove),
        key.prop_map(Op::Get),
    ]
}

proptest! {
    #[test]
    fn fuzz_module_settings(s in setting(), value in wit_value()) {
        if let Ok(d) = setting_from("fuzz-module", s) {
            if let SettingKind::Range { min, max, step } = d.kind {
                prop_assert!(min <= max && step >= 1);
            }
            // A value a client sends for it is checked, never a panic.
            let _ = value_from(value).check_for(&d.kind);
        }
    }

    #[test]
    fn fuzz_module_values(v in wit_value()) {
        let core = value_from(v);
        let back = value_to(&core).unwrap();
        prop_assert_eq!(value_from(back), core);
    }

    #[test]
    fn fuzz_module_battery(percent in any::<u8>(), charging in any::<bool>()) {
        let b = battery(wit::Battery { percent, charging });
        prop_assert!(b.percent <= 100);
    }

    #[test]
    fn fuzz_module_storage(ops in proptest::collection::vec(op(), 1..40)) {
        use crate::storage::{MAX_BYTES, MAX_KEYS};
        let s = Storage::new(None);
        let mut model: BTreeMap<String, Vec<u8>> = BTreeMap::new();
        for op in ops {
            match op {
                Op::Set(k, v) => {
                    if s.set(&k, v.clone()).is_ok() {
                        model.insert(k, v);
                    }
                }
                Op::Remove(k) => {
                    let _ = s.remove(&k);
                    model.remove(&k);
                }
                Op::Get(k) => prop_assert_eq!(s.get(&k), model.get(&k).cloned()),
            }
            prop_assert!(model.len() <= MAX_KEYS);
            prop_assert!(model.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() <= MAX_BYTES);
        }
        for (k, v) in &model {
            prop_assert_eq!(s.get(k), Some(v.clone()));
        }
    }

    /// A storage file someone edited (or a crash cut short) loads as
    /// whatever parses, without a panic.
    #[test]
    fn fuzz_module_storage_file(text in prop_oneof![".{0,80}", r#"\{("[a-z]{1,3}": "[0-9a-fé]{0,7}",? ?){0,4}\}"#]) {
        let dir = std::env::temp_dir().join(format!("openperiph-fuzz-storage-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("m.json");
        std::fs::write(&file, &text).unwrap();
        let s = Storage::new(Some(file));
        let _ = s.get("a");
        let _ = s.set("b", vec![1]);
    }
}
