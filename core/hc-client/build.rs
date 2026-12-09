//! Generates Rust types for the herdr-core API from the pinned OpenRPC
//! document (`third_party/upstream/herdr-core/schema/hc.openrpc.json`).
//!
//! - every `components/schemas/*` entry becomes a type (typify);
//! - every method's by-name params become a `<Method>Params` struct;
//! - every method becomes a marker type implementing `Method` with its
//!   name, params and result types.
//!
//! Event notifications and the attach stream are not in the OpenRPC document
//! (schema/README.md describes them in prose); see src/events.rs.

use std::{env, fs, path::PathBuf};

use serde_json::{Map, Value, json};

const OPENRPC: &str = "../../third_party/upstream/herdr-core/schema/hc.openrpc.json";

fn pascal(method: &str) -> String {
    method
        .split(['.', '_'])
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(|c| c.to_ascii_uppercase().to_string() + chars.as_str())
                .unwrap_or_default()
        })
        .collect()
}

fn rewrite_refs(value: &mut Value) {
    match value {
        Value::Object(object) => {
            if let Some(Value::String(reference)) = object.get_mut("$ref") {
                if let Some(name) = reference.strip_prefix("#/components/schemas/") {
                    *reference = format!("#/definitions/{name}");
                }
            }
            object.values_mut().for_each(rewrite_refs);
        }
        Value::Array(items) => items.iter_mut().for_each(rewrite_refs),
        _ => {}
    }
}

fn main() {
    println!("cargo:rerun-if-changed={OPENRPC}");
    println!("cargo:rerun-if-changed=build.rs");
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let path = manifest.join(OPENRPC);
    let text = fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "{}: {e}; run `git submodule update --init --depth 1`",
            path.display()
        )
    });
    let mut doc: Value = serde_json::from_str(&text).unwrap();
    rewrite_refs(&mut doc);

    let mut defs: Map<String, Value> = doc["components"]["schemas"].as_object().unwrap().clone();
    let mut methods = Vec::new();
    for method in doc["methods"].as_array().unwrap() {
        let name = method["name"].as_str().unwrap();
        let ident = pascal(name);
        let mut properties = Map::new();
        let mut required = Vec::new();
        for param in method["params"].as_array().unwrap() {
            let pname = param["name"].as_str().unwrap();
            properties.insert(pname.into(), param["schema"].clone());
            if param["required"].as_bool().unwrap_or(false) {
                required.push(json!(pname));
            }
        }
        let params = format!("{ident}Params");
        defs.insert(
            params.clone(),
            json!({"type": "object", "properties": properties, "required": required}),
        );
        let result = match method["result"]["schema"]["$ref"].as_str() {
            Some(r) if r.starts_with("#/definitions/") => {
                r.trim_start_matches("#/definitions/").to_string()
            }
            // `rpc.discover` returns the OpenRPC document itself.
            _ => "::serde_json::Value".to_string(),
        };
        methods.push((name.to_string(), ident, params, result));
    }

    // typify's defaults derive Serialize, Deserialize, Clone, Debug and,
    // where the type allows, PartialEq/Eq/Hash/Default.
    let settings = typify::TypeSpaceSettings::default();
    let mut space = typify::TypeSpace::new(&settings);
    let defs = defs.into_iter().map(|(name, schema)| {
        let schema: schemars::schema::Schema = serde_json::from_value(schema)
            .unwrap_or_else(|e| panic!("schema {name}: {e}"));
        (name, schema)
    });
    space.add_ref_types(defs).expect("typify could not convert hc.openrpc.json");
    let file: syn::File = syn::parse2(space.to_stream().expect("typify output")).unwrap();
    let mut out = prettyplease::unparse(&file);

    out.push_str("\n/// One marker type per OpenRPC method.\npub mod methods {\n");
    for (name, ident, params, result) in &methods {
        let result = if result.starts_with("::") {
            result.clone()
        } else {
            format!("super::{result}")
        };
        out.push_str(&format!(
            "    /// `{name}`\n    pub struct {ident};\n    impl crate::Method for {ident} {{\n        const NAME: &'static str = \"{name}\";\n        type Params = super::{params};\n        type Result = {result};\n    }}\n"
        ));
    }
    out.push_str("}\n\n/// Every method name in the pinned OpenRPC document, in its order.\npub const METHOD_NAMES: &[&str] = &[\n");
    for (name, ..) in &methods {
        out.push_str(&format!("    \"{name}\",\n"));
    }
    out.push_str("];\n");

    let dest = PathBuf::from(env::var("OUT_DIR").unwrap()).join("hc_types.rs");
    fs::write(dest, out).unwrap();
}
