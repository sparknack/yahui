//! Reads session files whole and prints, per file, what became of their
//! records: counts per record label, mapped / merged / hidden (by reason) /
//! unsupported (by label) / malformed, and the item kinds produced. No
//! content is printed, so it can be run over real sessions to look for
//! reader gaps.
//!
//!   cargo run -q -p yahui-agents --example record_stats -- claude|codex|pi|agy <file>...

use std::collections::BTreeMap;
use std::path::Path;
use yahui_agents::{agy, claude, codex, pi, read_all};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let factory = match args.get(1).map(String::as_str) {
        Some("claude") => claude::factory,
        Some("codex") => codex::factory,
        Some("pi") | Some("omp") => pi::factory,
        Some("agy") => agy::factory,
        other => panic!("unknown agent kind {other:?}"),
    };
    for path in &args[2..] {
        let f = match read_all(Path::new(path), factory) {
            Ok(f) => f,
            Err(e) => {
                println!("{path}: unreadable: {e}");
                continue;
            }
        };
        let s = f.stats();
        let mut kinds: BTreeMap<String, u64> = BTreeMap::new();
        for i in f.projection().items_in_order() {
            let v = serde_json::to_value(i).unwrap();
            let mut k = v["kind"].as_str().unwrap_or("?").to_owned();
            if k == "tool_call" {
                k = format!("tool_call:{}:{}:{}", v["tool_kind"].as_str().unwrap_or("-"), v["display"]["type"].as_str().unwrap_or("-"), v["state"].as_str().unwrap_or("-"));
            }
            *kinds.entry(k).or_default() += 1;
        }
        println!(
            "{path}\n  records {} mapped {} merged {} malformed {} balanced {}\n  hidden {:?}\n  unsupported {:?}\n  labels {:?}\n  items {:?}",
            s.records,
            s.mapped,
            s.merged,
            s.malformed,
            s.balanced(),
            s.hidden,
            s.unsupported,
            s.labels,
            kinds
        );
    }
}
