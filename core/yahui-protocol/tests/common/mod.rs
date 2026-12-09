#![allow(dead_code)]

use serde::de::DeserializeOwned;
use serde::Serialize;
use serde_json::Value;
use std::fmt::Debug;
use std::path::PathBuf;

pub fn fixture(name: &str) -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    let text =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()))
}

/// Decodes `v` as `T`, re-encodes it and requires the exact same JSON value;
/// also requires decode(encode(x)) == x.
pub fn exact<T: DeserializeOwned + Serialize + PartialEq + Debug>(v: &Value) -> T {
    let typed: T = serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("decode {v}: {e}"));
    let back = serde_json::to_value(&typed).expect("encode");
    assert_eq!(&back, v, "re-encoded JSON differs");
    let again: T = serde_json::from_value(back).expect("decode re-encoded");
    assert_eq!(again, typed);
    typed
}

/// Decode → encode → decode is stable (for inputs that omit defaulted fields).
pub fn stable<T: DeserializeOwned + Serialize + PartialEq + Debug>(v: &Value) -> T {
    let typed: T = serde_json::from_value(v.clone()).unwrap_or_else(|e| panic!("decode {v}: {e}"));
    let again: T =
        serde_json::from_value(serde_json::to_value(&typed).unwrap()).expect("decode re-encoded");
    assert_eq!(again, typed);
    typed
}
