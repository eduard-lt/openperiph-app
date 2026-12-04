//! Property tests over random input (PLAN.md Phase 9): a definition file is
//! text from anywhere (a download, a file the user picked), and menu values
//! come from the keyboard's firmware. Neither may panic the service, and an
//! accepted definition must stay inside the keyboard's matrix.

use proptest::prelude::*;
use serde_json::Value as Json;

use crate::definition::{parse, tests::QK75};
use crate::menus;
use openperiph_core::Value;

/// Any JSON, a few levels deep.
fn json() -> impl Strategy<Value = Json> {
    let leaf = prop_oneof![
        Just(Json::Null),
        any::<bool>().prop_map(Json::Bool),
        any::<i64>().prop_map(Json::from),
        (-3i64..300).prop_map(Json::from),
        any::<f64>().prop_map(|f| serde_json::Number::from_f64(f).map_or(Json::Null, Json::Number)),
        ".{0,12}".prop_map(Json::String),
        "[0-9],[0-9]{1,2}(\n\n\n[0-9],[0-9])?".prop_map(Json::String),
        r"\{id_[a-z_]{1,8}\} (==|!=) [0-9]{1,2}".prop_map(Json::String),
    ];
    leaf.prop_recursive(3, 24, 4, |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..4).prop_map(Json::Array),
            proptest::collection::btree_map("[a-z]{1,8}", inner, 0..4)
                .prop_map(|m| Json::Object(m.into_iter().collect())),
        ]
    })
}

/// Every place in a JSON document, as a path of keys and indices.
fn paths(j: &Json, here: Vec<Json>, out: &mut Vec<Vec<Json>>) {
    out.push(here.clone());
    match j {
        Json::Array(a) => {
            for (i, v) in a.iter().enumerate() {
                let mut p = here.clone();
                p.push(Json::from(i));
                paths(v, p, out);
            }
        }
        Json::Object(o) => {
            for (k, v) in o {
                let mut p = here.clone();
                p.push(Json::String(k.clone()));
                paths(v, p, out);
            }
        }
        _ => {}
    }
}

fn at<'a>(j: &'a mut Json, path: &[Json]) -> &'a mut Json {
    path.iter().fold(j, |j, step| match step {
        Json::String(k) => &mut j[k.as_str()],
        n => &mut j[n.as_u64().unwrap() as usize],
    })
}

/// QK75 with a few places replaced by random JSON.
fn mutated() -> impl Strategy<Value = String> {
    let base: Json = serde_json::from_str(QK75).unwrap();
    let mut all = Vec::new();
    paths(&base, Vec::new(), &mut all);
    proptest::collection::vec((0..all.len(), json()), 1..4).prop_map(move |edits| {
        let mut j = base.clone();
        for (i, v) in edits {
            // A path an earlier edit removed is simply skipped.
            let p = &all[i];
            let valid = p.iter().try_fold(&j, |j, s| match s {
                Json::String(k) => j.get(k.as_str()),
                n => j.get(n.as_u64().unwrap() as usize),
            });
            if valid.is_some() {
                *at(&mut j, p) = v;
            }
        }
        j.to_string()
    })
}

fn check(text: &str) {
    let Ok(d) = parse(text) else { return };
    for k in &d.keys {
        assert!(
            k.key.row < d.rows && k.key.col < d.cols,
            "{k:?} outside {}×{}",
            d.rows,
            d.cols
        );
    }
    let Ok(settings) = menus::settings(&d.menus, "fuzz-definition") else {
        return;
    };
    for s in settings {
        let _ = s.decode(&[0xff; 8]);
        let _ = s.decode(&[]);
        let _ = s.encode(&Value::Int(i64::MAX));
        let _ = s.encode(&Value::Text(String::new()));
        let _ = s.encode(&Value::Color([1, 2, 3]));
    }
}

proptest! {
    #[test]
    fn fuzz_definition_text(text in ".{0,200}") {
        check(&text);
    }

    #[test]
    fn fuzz_definition_json(j in json()) {
        check(&j.to_string());
    }

    #[test]
    fn fuzz_definition_mutated(text in mutated()) {
        check(&text);
    }

    /// Menu values as the firmware answers them: any bytes.
    #[test]
    fn fuzz_menu_values(data in proptest::collection::vec(any::<u8>(), 0..8), v in any::<i64>(), t in ".{0,6}") {
        let d = parse(QK75).unwrap();
        for s in menus::settings(&d.menus, "fuzz-qk75").unwrap() {
            if let Ok(value) = s.decode(&data) {
                // A value read from the keyboard can be written back as is.
                prop_assert!(s.encode(&value).is_ok(), "{:?} {:?}", s.id, value);
            }
            let _ = s.encode(&Value::Int(v));
            let _ = s.encode(&Value::Text(t.clone()));
        }
    }
}
