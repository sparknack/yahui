//! Bundles the Test Run data into the binary: `data/matrix.json` and every
//! recording of `data/recordings/`, with each screen a recording names read
//! from its file (the adapter's screen fixtures under
//! `core/yahui-agents/tests/fixtures/screens/`, or Test Run's own frames
//! under `data/screens/`). The result is one JSON document,
//! `$OUT_DIR/bundle.json`, that `src/bundle.rs` includes. What Test Run
//! shows for each type (`coverage/<group>.json`) is merged into the matrix.

use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};

fn main() {
    let here = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let data = here.join("data");
    let fixtures = here.join("../yahui-agents/tests/fixtures/screens");
    println!("cargo:rerun-if-changed={}", data.display());
    println!("cargo:rerun-if-changed={}", data.join("recordings").display());
    println!("cargo:rerun-if-changed={}", data.join("screens").display());
    println!("cargo:rerun-if-changed={}", fixtures.display());

    let mut matrix: Value = read_json(&data.join("matrix.json"));
    // What Test Run shows for each type: coverage/<group>.json.
    println!("cargo:rerun-if-changed={}", data.join("coverage").display());
    for g in matrix["groups"].as_array_mut().expect("matrix groups") {
        let group = g["group"].as_str().expect("group name").to_owned();
        let file = data.join("coverage").join(format!("{group}.json"));
        let cov = if file.exists() {
            println!("cargo:rerun-if-changed={}", file.display());
            read_json(&file)
        } else {
            json!({})
        };
        let cov = cov.as_object().expect("coverage is an object").clone();
        for t in g["types"].as_array_mut().expect("types") {
            let id = t["id"].as_str().expect("type id").to_owned();
            if let Some(c) = cov.get(&id) {
                t["result"] = c.get("result").cloned().unwrap_or(Value::Null);
                t["note"] = c.get("note").cloned().unwrap_or(json!(""));
            }
        }
        for id in cov.keys() {
            assert!(g["types"].as_array().unwrap().iter().any(|t| t["id"] == id.as_str()), "{}: {id} is not a type of {group}", file.display());
        }
    }
    let mut names: Vec<PathBuf> = std::fs::read_dir(data.join("recordings"))
        .expect("data/recordings")
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    names.sort();
    let mut recordings = Vec::new();
    for p in names {
        println!("cargo:rerun-if-changed={}", p.display());
        let mut rec = read_json(&p);
        let screens = rec.get("screens").cloned().unwrap_or(json!({}));
        let mut out = Map::new();
        for (name, spec) in screens.as_object().expect("screens is an object") {
            let text = if let Some(t) = spec.as_str() {
                t.to_owned()
            } else if let Some(f) = spec.get("fixture").and_then(Value::as_str) {
                read_text(&fixtures.join(f))
            } else if let Some(f) = spec.get("file").and_then(Value::as_str) {
                read_text(&data.join(f))
            } else if let Some(t) = spec.get("text").and_then(Value::as_str) {
                t.to_owned()
            } else if let Some(lines) = spec.get("lines").and_then(Value::as_array) {
                lines.iter().map(|l| l.as_str().unwrap_or_default()).collect::<Vec<_>>().join("\n")
            } else {
                panic!("{}: screen {name}: give fixture, file, text or lines", p.display());
            };
            out.insert(name.clone(), Value::String(text));
        }
        rec["screens"] = Value::Object(out);
        recordings.push(rec);
    }
    let bundle = json!({"matrix": matrix, "recordings": recordings});
    let dest = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("bundle.json");
    std::fs::write(dest, serde_json::to_vec(&bundle).unwrap()).unwrap();
}

fn read_json(p: &Path) -> Value {
    let bytes = std::fs::read(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    serde_json::from_slice(&bytes).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn read_text(p: &Path) -> String {
    println!("cargo:rerun-if-changed={}", p.display());
    let s = std::fs::read_to_string(p).unwrap_or_else(|e| panic!("{}: {e}", p.display()));
    // A fixture file ends with the newline the capture tool wrote.
    s.strip_suffix('\n').map(str::to_owned).unwrap_or(s)
}
