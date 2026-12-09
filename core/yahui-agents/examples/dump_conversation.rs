//! Reads one session file whole and prints what the source would serve for
//! it, as one JSON object: the items and turns in order, the session
//! information, the live facts, and every referenced body (`contents`, by
//! content id). A development aid for the chat renderer's local harness
//! (`apple/Packages/YahuiApp/Scripts/chat_harness.mjs`) and for checking
//! a constructed fixture; not part of the source.
//!
//!   cargo run -q -p yahui-agents --example dump_conversation -- claude|codex|pi <file> > out.json

use serde_json::{json, Value};
use std::path::Path;
use yahui_agents::{claude, codex, pi, read_all};

fn refs(v: &Value, out: &mut Vec<(String, String, u64)>) {
    match v {
        Value::Object(m) => {
            if let (Some(Value::String(id)), Some(Value::String(ver)), Some(Value::Number(size))) = (m.get("id"), m.get("version"), m.get("size")) {
                if m.len() <= 4 {
                    out.push((id.clone(), ver.clone(), size.as_u64().unwrap_or(0)));
                }
            }
            m.values().for_each(|x| refs(x, out));
        }
        Value::Array(a) => a.iter().for_each(|x| refs(x, out)),
        _ => {}
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (kind, path) = (args.get(1).expect("agent kind"), Path::new(args.get(2).expect("session file")));
    let factory = match kind.as_str() {
        "claude" => claude::factory,
        "codex" => codex::factory,
        "pi" => pi::factory,
        other => panic!("unknown agent kind {other}"),
    };
    let mut f = read_all(path, factory).expect("readable session file");
    let p = f.projection();
    let items: Vec<Value> = p.items_in_order().into_iter().map(|i| serde_json::to_value(i).unwrap()).collect();
    let turns: Vec<Value> = p.turns_in_order().into_iter().map(|t| serde_json::to_value(t).unwrap()).collect();
    let info = serde_json::to_value(p.info()).unwrap();
    let facts = p.facts().clone();
    let generation = p.generation().to_owned();
    let mut found = Vec::new();
    for i in &items {
        refs(i, &mut found);
    }
    found.sort();
    found.dedup();
    let mut contents = serde_json::Map::new();
    for (id, ver, size) in found {
        let mut data = Vec::new();
        let mut off = 0u64;
        while off < size {
            match f.read_content(&id, &ver, off, 32 * 1024) {
                Ok((chunk, _)) if !chunk.is_empty() => {
                    off += chunk.len() as u64;
                    data.extend_from_slice(&chunk);
                }
                _ => break,
            }
        }
        contents.insert(id, Value::String(String::from_utf8_lossy(&data).into_owned()));
    }
    let live = json!({
        "activity": {"state": "idle", "observed_at": "2026-11-26T12:00:00Z", "freshness": "live"},
        "requests": [], "queue": facts.queue, "plan": facts.plan,
        "tasks": facts.tasks.values().collect::<Vec<_>>(), "goal": facts.goal, "schedules": [],
        "limit": facts.limit, "retry": facts.retry,
    });
    let out = json!({"generation": generation, "items": items, "turns": turns, "info": info, "live": live, "contents": contents});
    println!("{out}");
}
