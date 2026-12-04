//! Property tests over random input (PLAN.md Phase 9): every line a client
//! or the service reads is decoded here. Garbage must be an error, never a
//! panic, and what decodes must encode back to the same message.

use proptest::prelude::*;
use serde_json::{json, Value as Json};

use crate::{decode, encode, ClientLine, ServiceLine};

const REQUESTS: &[&str] = &[
    "Hello",
    "ListDevices",
    "GetSettings",
    "Get",
    "Set",
    "ListModules",
    "InspectModule",
    "InstallModule",
    "RemoveModule",
    "GetConfig",
    "SetConfig",
    "Rescan",
    "ListInterfaces",
    "UseProfile",
    "NewProfile",
    "RenameProfile",
    "DeleteProfile",
    "SetDefinition",
    "RemoveDefinition",
    "ListBackups",
    "Backup",
    "RestoreBackup",
    "Nope",
];
const FIELDS: &[&str] = &[
    "device",
    "setting",
    "value",
    "name",
    "old",
    "new",
    "json",
    "source",
    "path",
    "approve",
    "id",
    "version",
    "client",
    "subscribe",
    "config",
];

fn leaf() -> impl Strategy<Value = Json> {
    prop_oneof![
        Just(Json::Null),
        any::<bool>().prop_map(Json::Bool),
        any::<i64>().prop_map(Json::from),
        any::<u64>().prop_map(Json::from),
        ".{0,10}".prop_map(Json::String),
        // Values the way they're tagged on the wire.
        any::<i64>().prop_map(|n| json!({ "Int": n })),
        any::<bool>().prop_map(|b| json!({ "Bool": b })),
        ".{0,6}".prop_map(|t| json!({ "Text": t })),
        any::<[u8; 3]>().prop_map(|c| json!({ "Color": c })),
        proptest::collection::vec(proptest::collection::vec(any::<u16>(), 0..3), 0..3)
            .prop_map(|k| json!({ "Keymap": k })),
        proptest::collection::vec(any::<u8>(), 0..4)
            .prop_map(|b| json!({ "Macros": [[{ "Raw": b }]] })),
    ]
}

fn any_json() -> impl Strategy<Value = Json> {
    leaf().prop_recursive(3, 16, 4, |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..4).prop_map(Json::Array),
            proptest::collection::btree_map(".{0,6}", inner, 0..4)
                .prop_map(|m| Json::Object(m.into_iter().collect())),
        ]
    })
}

/// Lines shaped like requests, with random fields and values.
fn request_line() -> impl Strategy<Value = String> {
    (
        any::<u64>(),
        proptest::sample::select(REQUESTS),
        proptest::collection::vec((proptest::sample::select(FIELDS), any_json()), 0..5),
    )
        .prop_map(|(id, kind, fields)| {
            let mut request = serde_json::Map::new();
            request.insert("type".into(), Json::from(kind));
            for (k, v) in fields {
                request.insert(k.into(), v);
            }
            json!({ "id": id, "request": request }).to_string()
        })
}

proptest! {
    #[test]
    fn fuzz_ipc_text(line in ".{0,120}") {
        let _ = decode::<ClientLine>(&line);
        let _ = decode::<ServiceLine>(&line);
    }

    #[test]
    fn fuzz_ipc_json(j in any_json()) {
        let line = j.to_string();
        let _ = decode::<ClientLine>(&line);
        let _ = decode::<ServiceLine>(&line);
    }

    #[test]
    fn fuzz_ipc_requests(line in request_line()) {
        if let Ok(msg) = decode::<ClientLine>(&line) {
            let again: ClientLine = decode(&encode(&msg)).unwrap();
            prop_assert_eq!(again, msg);
        }
    }
}
