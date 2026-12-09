//! The context window of the model a conversation runs on, where the
//! agent's records give the used tokens but not the window (03.04, "上下文占用"):
//!
//! - Claude Code: a `[1m]` model (or " (1M context)" name) has 1M; else
//!   `CLAUDE_CODE_MAX_CONTEXT_TOKENS` from its settings' `env`; else a
//!   minimal rule for first-party model ids (estimated).
//! - pi and omp: the model's `contextWindow` in the agent's custom model
//!   file (`models.json`; omp: `models.yml`).
//! - opencode: the model's `limit.context` in the models.dev catalog
//!   opencode keeps in its database.
//!
//! A model none of these names has no window: the window is absent, never
//! guessed. Every read is of the agent's own files, never written.

use crate::projection::Projection;
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use yahui_protocol::agent::ContextUsage;

/// A window and whether it is derived by Yahui rather than stated by the
/// agent's own records or configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Window {
    pub tokens: u64,
    pub estimated: bool,
}

/// Sets `info.context`'s window to `w` (absent: no window). An unknown
/// window on a conversation without a context reading adds nothing.
pub fn apply(p: &mut Projection, w: Option<Window>) {
    if w.is_none() && p.info().context.is_none() {
        return;
    }
    p.set_info(|i| {
        let c = i.context.get_or_insert_with(ContextUsage::default);
        c.window_tokens = w.map(|w| w.tokens);
        c.window_estimated = w.and_then(|w| w.estimated.then_some(true));
    });
}

/// Files above this size are not read.
const MAX_FILE: u64 = 4 * 1024 * 1024;

fn read_text(p: &Path) -> Option<String> {
    let m = std::fs::metadata(p).ok()?;
    if m.len() > MAX_FILE {
        return None;
    }
    std::fs::read_to_string(p).ok()
}

fn json_file(p: &Path) -> Option<Value> {
    serde_json::from_str(&read_text(p)?).ok()
}

/// A token count as configured: a number, or a string of digits
/// (`"272000"`, `1_000_000`).
fn count(v: &Value) -> Option<u64> {
    let n = match v {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => digits(s),
        _ => None,
    }?;
    (n > 0).then_some(n)
}

fn digits(s: &str) -> Option<u64> {
    let s: String = s.trim().chars().filter(|c| *c != '_').collect();
    s.parse().ok().filter(|n| *n > 0)
}

/// The directory above the nearest ancestor of `path` named `name`
/// (`<config>/projects/<dir>/<id>.jsonl` → `<config>`).
pub fn above(path: &Path, name: &str) -> Option<PathBuf> {
    path.ancestors().find(|a| a.file_name().is_some_and(|n| n == name)).and_then(Path::parent).map(Path::to_path_buf)
}

// ---------------------------------------------------------------------
// Claude Code

/// The 1M window Claude Code gives a model selected with `[1m]`.
const ONE_M: u64 = 1_000_000;
/// First-party model families Claude Code runs with a 1M window without
/// the `[1m]` suffix (its compiled model registry, 2.1.318); every other
/// `claude-…` id has 200k.
const CLAUDE_1M: &[&str] = &["claude-opus-4-7", "claude-opus-4-8", "claude-opus-5", "claude-sonnet-5", "claude-haiku-5", "claude-fable-5", "claude-mythos-5"];
const CLAUDE_DEFAULT: u64 = 200_000;
/// The setting that sets the window of every model not selected with `[1m]`.
const CLAUDE_MAX_ENV: &str = "CLAUDE_CODE_MAX_CONTEXT_TOKENS";

/// The model a string names was selected with the 1M window: the id's
/// `[1m]` suffix, or the name's " (1M context)" (the `/model` answer).
fn claude_one_m(model: &str) -> bool {
    let m = model.trim().to_ascii_lowercase();
    m.ends_with("[1m]") || m.ends_with("(1m context)")
}

/// A model string as a first-party id: lower case, `[1m]` / " (1M
/// context)" off, a name ("Opus 5.5") spelled as an id, dotted versions
/// with hyphens, a date suffix off. `None`: not a first-party model.
fn claude_id(model: &str) -> Option<String> {
    let mut m = model.trim().to_ascii_lowercase();
    for s in ["[1m]", "(1m context)"] {
        if let Some(x) = m.strip_suffix(s) {
            m = x.trim().to_owned();
        }
    }
    if !m.starts_with("claude-") {
        if m.contains(' ') && m.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) {
            m = format!("claude-{}", m.replace(' ', "-"));
        } else {
            return None;
        }
    }
    let m = m.replace('.', "-");
    let m = match m.rsplit_once('-') {
        Some((head, date)) if date.len() == 8 && date.chars().all(|c| c.is_ascii_digit()) => head.to_owned(),
        _ => m,
    };
    m.chars().all(|c| c.is_ascii_alphanumeric() || c == '-').then_some(m)
}

/// Claude Code's `CLAUDE_CODE_MAX_CONTEXT_TOKENS` as its settings set it:
/// the project's local settings, the project's, then the user's (the
/// order Claude Code applies them in). A value in the process's own
/// environment is not visible here.
fn claude_env_max(config: Option<&Path>, cwd: Option<&str>) -> Option<u64> {
    let mut files: Vec<PathBuf> = Vec::new();
    if let Some(c) = cwd.filter(|c| !c.is_empty()) {
        files.push(Path::new(c).join(".claude/settings.local.json"));
        files.push(Path::new(c).join(".claude/settings.json"));
    }
    if let Some(c) = config {
        files.push(c.join("settings.json"));
    }
    files.iter().find_map(|f| json_file(f).and_then(|v| v.get("env").and_then(|e| e.get(CLAUDE_MAX_ENV)).and_then(count)))
}

/// Claude Code's window for the model it requested (`requested`, the
/// top-level `requestedModel` or a `/model` answer's name) and, failing a
/// first-party id there, the model that answered: `[1m]` gives 1M (stated
/// by the selection, but derived here); else the settings' maximum
/// (configured); else the first-party rule (estimated); else none.
pub fn claude(config: Option<&Path>, cwd: Option<&str>, requested: Option<&str>, answered: Option<&str>) -> Option<Window> {
    if requested.is_some_and(claude_one_m) {
        return Some(Window { tokens: ONE_M, estimated: true });
    }
    if let Some(n) = claude_env_max(config, cwd) {
        return Some(Window { tokens: n, estimated: false });
    }
    let id = requested.and_then(claude_id).or_else(|| answered.and_then(claude_id))?;
    let tokens = if CLAUDE_1M.iter().any(|f| id == *f || id.starts_with(&format!("{f}-"))) { ONE_M } else { CLAUDE_DEFAULT };
    Some(Window { tokens, estimated: true })
}

// ---------------------------------------------------------------------
// pi and omp

/// `provider/id` → (provider, id): the provider is the first segment (ids
/// may hold slashes: `router/team/model-a`).
fn split_model(model: &str) -> Option<(&str, &str)> {
    model.split_once('/').filter(|(p, m)| !p.is_empty() && !m.is_empty())
}

/// pi's and omp's window for `provider/id`: the model's `contextWindow` in
/// the agent's custom model file under `agent_dir` (`models.yml`, omp; then
/// `models.json`, pi: `providers.<provider>.models[]`). A built-in model
/// is not on disk: none.
pub fn pi_like(agent_dir: &Path, model: &str) -> Option<Window> {
    let (provider, id) = split_model(model)?;
    let from_yml = read_text(&agent_dir.join("models.yml")).and_then(|t| yml_windows(&t).remove(&(provider.to_owned(), id.to_owned())));
    let tokens = from_yml.or_else(|| {
        let v = json_file(&agent_dir.join("models.json"))?;
        v.get("providers")?.get(provider)?.get("models")?.as_array()?.iter().find(|m| m.get("id").and_then(Value::as_str) == Some(id))?.get("contextWindow").and_then(count)
    })?;
    Some(Window { tokens, estimated: false })
}

/// `(provider, id) → contextWindow` from omp's `models.yml`
/// (`providers: <provider>: models: - id: …  contextWindow: …`), block
/// style as omp's docs write it. Only those two keys of each list item
/// are read, at the item's own level; flow style (`{…}`, `[…]`) and
/// anything else is passed over.
pub fn yml_windows(text: &str) -> HashMap<(String, String), u64> {
    struct Item {
        dash: usize,
        col: usize,
        provider: String,
        id: Option<String>,
        window: Option<u64>,
    }
    let mut out = HashMap::new();
    let mut path: Vec<(usize, String)> = Vec::new();
    let mut item: Option<Item> = None;
    let flush = |item: &mut Option<Item>, out: &mut HashMap<(String, String), u64>| {
        if let Some(Item { provider, id: Some(id), window: Some(w), .. }) = item.take() {
            out.insert((provider, id), w);
        }
    };
    let scalar = |v: &str| -> String {
        let v = v.trim();
        let v = match v.find(" #") {
            Some(i) => v[..i].trim_end(),
            None => v,
        };
        let q = v.len() >= 2 && ((v.starts_with('"') && v.ends_with('"')) || (v.starts_with('\'') && v.ends_with('\'')));
        if q { v[1..v.len() - 1].to_owned() } else { v.to_owned() }
    };
    for line in text.lines() {
        let body = line.trim_start();
        if body.is_empty() || body.starts_with('#') {
            continue;
        }
        let indent = line.len() - body.len();
        // A list item: `- key: value` (its keys at the column after "- ").
        let (col, rest, dash) = match body.strip_prefix('-').filter(|r| r.is_empty() || r.starts_with(' ')) {
            Some(r) => {
                let r2 = r.trim_start();
                // A bare "-": the item's keys start on the next line.
                (if r2.is_empty() { usize::MAX } else { indent + 1 + (r.len() - r2.len()) }, r2, true)
            }
            None => (indent, body, false),
        };
        if item.as_ref().is_some_and(|it| indent <= it.dash) {
            flush(&mut item, &mut out);
        }
        if let Some(it) = item.as_mut().filter(|it| it.col == usize::MAX && !dash) {
            it.col = indent;
        }
        if dash {
            // The list's key may sit at the items' own indent (`models:`
            // then `- id: …` under its first letter).
            while path.last().is_some_and(|(i, _)| *i > indent) {
                path.pop();
            }
            let under = path.len() == 3 && path[0].1 == "providers" && path[2].1 == "models";
            if under {
                item = Some(Item { dash: indent, col, provider: path[1].1.clone(), id: None, window: None });
            }
        }
        let Some((key, value)) = rest.split_once(':') else { continue };
        let key = scalar(key);
        let value = value.trim();
        if let Some(it) = item.as_mut() {
            if col == it.col {
                match key.as_str() {
                    "id" => it.id = Some(scalar(value)).filter(|s| !s.is_empty()),
                    "contextWindow" => it.window = digits(&scalar(value)),
                    _ => {}
                }
            }
            continue;
        }
        if !dash && (value.is_empty() || value.starts_with('#')) {
            while path.last().is_some_and(|(i, _)| *i >= indent) {
                path.pop();
            }
            path.push((indent, key));
        }
    }
    flush(&mut item, &mut out);
    out
}

// ---------------------------------------------------------------------
// opencode

/// The catalog opencode keeps in its database's `kv` table (2.5.0:
/// `models-dev:v5:catalog`, a JSON object whose `base` is the models.dev
/// catalog, gzip in base64: a list of providers with `models[]` of
/// `providerID`, `id`, `limit.context`). Read once per change of the row.
type Catalog = Arc<HashMap<String, u64>>;

static CATALOGS: Mutex<Option<HashMap<PathBuf, (String, i64, Catalog)>>> = Mutex::new(None);

/// opencode's window for `provider/id` from its catalog (its models.dev
/// data, the limit opencode itself counts against). A model the catalog
/// does not list (a custom or plugin model): none.
pub fn opencode(db: &Path, model: &str) -> Option<Window> {
    let cat = opencode_catalog(db)?;
    cat.get(model).map(|&tokens| Window { tokens, estimated: false })
}

fn opencode_catalog(db: &Path) -> Option<Catalog> {
    let c = crate::opencode::open(db).ok()?;
    let (key, updated): (String, i64) = c
        .query_row("select key, time_updated from kv where key like 'models-dev:%:catalog' order by key desc limit 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .ok()?;
    {
        let g = CATALOGS.lock().ok()?;
        if let Some((k, u, cat)) = g.as_ref().and_then(|m| m.get(db)) {
            if *k == key && *u == updated {
                return Some(cat.clone());
            }
        }
    }
    let value: String = c.query_row("select value from kv where key = ?1", [&key], |r| r.get(0)).ok()?;
    drop(c);
    let cat: Catalog = Arc::new(catalog_windows(&value).unwrap_or_default());
    let mut g = CATALOGS.lock().ok()?;
    g.get_or_insert_with(HashMap::new).insert(db.to_path_buf(), (key, updated, cat.clone()));
    Some(cat)
}

/// `provider/id → limit.context` from the catalog row's value.
pub fn catalog_windows(value: &str) -> Option<HashMap<String, u64>> {
    use base64::Engine;
    let v: Value = serde_json::from_str(value).ok()?;
    let base = v.get("base")?;
    let list = match base {
        Value::String(s) => {
            let gz = base64::engine::general_purpose::STANDARD.decode(s.trim()).ok()?;
            serde_json::from_slice::<Value>(&gunzip(&gz)?).ok()?
        }
        other => other.clone(),
    };
    let mut out = HashMap::new();
    for p in list.as_array()? {
        for m in p.get("models").and_then(Value::as_array).into_iter().flatten() {
            let (Some(provider), Some(id)) = (m.get("providerID").and_then(Value::as_str), m.get("id").and_then(Value::as_str)) else { continue };
            if let Some(n) = m.get("limit").and_then(|l| l.get("context")).and_then(count) {
                out.insert(format!("{provider}/{id}"), n);
            }
        }
    }
    Some(out)
}

/// Most bytes a catalog inflates to.
const MAX_CATALOG: usize = 64 * 1024 * 1024;

/// A gzip member's data (RFC 1952: the header's optional fields skipped,
/// the deflate stream inflated; the trailer is not checked).
fn gunzip(b: &[u8]) -> Option<Vec<u8>> {
    if b.len() < 18 || b[0] != 0x1f || b[1] != 0x8b || b[2] != 8 {
        return None;
    }
    let flags = b[3];
    let mut i = 10;
    if flags & 4 != 0 {
        let n = u16::from_le_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
        i += 2 + n;
    }
    for bit in [8u8, 16] {
        if flags & bit != 0 {
            i += b.get(i..)?.iter().position(|&c| c == 0)? + 1;
        }
    }
    if flags & 2 != 0 {
        i += 2;
    }
    miniz_oxide::inflate::decompress_to_vec_with_limit(b.get(i..)?, MAX_CATALOG).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claude_ids_from_ids_and_names() {
        assert_eq!(claude_id("claude-opus-5-5").as_deref(), Some("claude-opus-5-5"));
        assert_eq!(claude_id("claude-sonnet-4-20250514").as_deref(), Some("claude-sonnet-4"));
        assert_eq!(claude_id("claude-opus-5.5[1m]").as_deref(), Some("claude-opus-5-5"));
        assert_eq!(claude_id("Opus 5.5 (1M context)").as_deref(), Some("claude-opus-5-5"));
        assert_eq!(claude_id("Sonnet 4.6").as_deref(), Some("claude-sonnet-4-6"));
        assert_eq!(claude_id("gateway/model-x"), None);
        assert_eq!(claude_id("opus"), None);
    }

    #[test]
    fn claude_windows_by_the_rule() {
        let w = |r: Option<&str>, a: Option<&str>| claude(None, None, r, a);
        assert_eq!(w(Some("claude-opus-5-5"), None), Some(Window { tokens: 1_000_000, estimated: true }));
        assert_eq!(w(Some("claude-opus-4-6"), None), Some(Window { tokens: 200_000, estimated: true }));
        assert_eq!(w(Some("claude-opus-4-6[1m]"), None), Some(Window { tokens: 1_000_000, estimated: true }));
        assert_eq!(w(Some("opus"), Some("claude-sonnet-4-5-20250929")), Some(Window { tokens: 200_000, estimated: true }));
        assert_eq!(w(Some("gateway/model-x"), Some("gateway/model-x")), None);
        assert_eq!(w(Some("gateway/model-x[1m]"), None), Some(Window { tokens: 1_000_000, estimated: true }));
    }

    #[test]
    fn yml_reads_ids_and_windows_at_the_items_level() {
        let t = "# models\nproviders:\n  router:\n    baseUrl: https://relay.example.com\n    models:\n      - id: model-a\n        name: \"Model A\"\n        contextWindow: 1000000\n        cost:\n          contextWindow: 5\n      - contextWindow: 256000 # comment\n        id: 'team/model-b'\n      - id: model-c\n  other:\n    models:\n      - id: model-a\n        contextWindow: 128000\nsettings:\n  models:\n    - id: x\n      contextWindow: 9\n";
        let m = yml_windows(t);
        assert_eq!(m.get(&("router".into(), "model-a".into())), Some(&1_000_000));
        assert_eq!(m.get(&("router".into(), "team/model-b".into())), Some(&256_000));
        assert_eq!(m.get(&("other".into(), "model-a".into())), Some(&128_000));
        assert_eq!(m.len(), 3);
    }

    #[test]
    fn gunzip_reads_a_member_with_a_name() {
        let data = br#"[{"models":[{"providerID":"p","id":"m","limit":{"context":4096}}]}]"#;
        let mut gz = vec![0x1f, 0x8b, 8, 8, 0, 0, 0, 0, 0, 3];
        gz.extend_from_slice(b"catalog.json\0");
        gz.extend(miniz_oxide::deflate::compress_to_vec(data, 6));
        gz.extend_from_slice(&[0; 8]);
        assert_eq!(gunzip(&gz).as_deref(), Some(&data[..]));
    }
}
