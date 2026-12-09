//! Context occupancy: `info.context.used_tokens` with the window of the
//! model the conversation runs on, where the agent's records give no
//! window (03.04 "上下文占用", R80–R82).
//!
//! Every record and configuration file is CONSTRUCTED. The shapes: Claude
//! Code 2.1.332 (a test session: top-level `requestedModel` on assistant
//! records, `CLAUDE_CODE_MAX_CONTEXT_TOKENS` under `env` in
//! `settings.json`); pi's and omp's documented custom model files
//! (`models.json`, `models.yml`); opencode 2.5.0's `kv` catalog row (its
//! `base` gzip in base64). Model names, numbers and paths are invented.

use base64::Engine;
use rusqlite::{params, Connection};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use yahui_agents::{claude, opencode, pi, Follower, Update};
use yahui_protocol::agent::*;

fn lines(vals: &[Value]) -> String {
    vals.iter().map(|v| format!("{v}\n")).collect()
}

fn append(path: &Path, recs: &[Value]) {
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
    f.write_all(lines(recs).as_bytes()).unwrap();
}

fn drain(f: &mut Follower) {
    loop {
        match f.poll().unwrap() {
            Update::Nothing => return,
            _ => continue,
        }
    }
}

fn ctx(f: &Follower) -> ContextUsage {
    f.projection().info().context.clone().unwrap_or_default()
}

/// (used, window, estimated)
fn reading(f: &Follower) -> (Option<u64>, Option<u64>, Option<bool>) {
    let c = ctx(f);
    (c.used_tokens, c.window_tokens, c.window_estimated)
}

// ---------------------------------------------------------------------
// Claude Code

struct Cc {
    dir: tempfile::TempDir,
    path: PathBuf,
}

impl Cc {
    fn new() -> Cc {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config/projects/-Users-example-demo/s1.jsonl");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        Cc { dir, path }
    }

    fn settings(&self, v: Value) {
        std::fs::write(self.dir.path().join("config/settings.json"), v.to_string()).unwrap();
    }
}

fn cc(uuid: &str, extra: Value) -> Value {
    let mut v = json!({"parentUuid": null, "isSidechain": false, "uuid": uuid, "timestamp": "2026-12-01T10:00:00.000Z",
        "userType": "external", "entrypoint": "cli", "cwd": "/Users/example/demo", "sessionId": "s1", "version": "2.1.332", "gitBranch": "main"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn prompt(n: &str) -> Value {
    cc(&format!("u{n}"), json!({"type": "user", "message": {"role": "user", "content": "hello"}}))
}

/// A reply by `answered` to a request for `requested`, with its input tokens.
fn reply(n: &str, requested: &str, answered: &str, input: u64) -> Value {
    cc(&format!("a{n}"), json!({"type": "assistant", "requestedModel": requested,
        "message": {"id": format!("msg_{n}"), "role": "assistant", "model": answered, "content": [{"type": "text", "text": "ok"}],
            "stop_reason": "end_turn", "usage": {"input_tokens": input, "cache_read_input_tokens": 1000, "cache_creation_input_tokens": 0, "output_tokens": 5}}}))
}

/// `/model` answered in Claude Code's words, as its local command records it.
fn model_switch(n: &str, name: &str) -> Vec<Value> {
    vec![
        cc(&format!("m{n}"), json!({"type": "user", "message": {"role": "user", "content":
            "<command-name>/model</command-name>\n            <command-message>model</command-message>\n            <command-args></command-args>"}})),
        cc(&format!("m{n}o"), json!({"type": "user", "message": {"role": "user", "content":
            format!("<local-command-stdout>Set model to `{name}` for this session only</local-command-stdout>")}})),
    ]
}

/// The user's settings set the window (`CLAUDE_CODE_MAX_CONTEXT_TOKENS`,
/// as Claude Code reads it for a model not selected with `[1m]`): a
/// configured window, not an estimate.
#[test]
fn claude_window_from_its_settings() {
    let t = Cc::new();
    t.settings(json!({"env": {"CLAUDE_CODE_MAX_CONTEXT_TOKENS": "272000"}, "model": "gateway/model-x"}));
    append(&t.path, &[prompt("1"), reply("1", "gateway/model-x", "gateway/model-x", 9000)]);
    let mut f = Follower::new(&t.path, claude::factory);
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), Some(272_000), None));
}

/// A first-party model without settings: the window by the rule (1M for
/// the 1M families, else 200k), marked estimated; `[1m]` gives 1M even over
/// the settings.
#[test]
fn claude_window_from_the_model() {
    let t = Cc::new();
    append(&t.path, &[prompt("1"), reply("1", "claude-sonnet-4-6", "claude-sonnet-4-6", 9000)]);
    let mut f = Follower::new(&t.path, claude::factory);
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), Some(200_000), Some(true)));

    let t = Cc::new();
    t.settings(json!({"env": {"CLAUDE_CODE_MAX_CONTEXT_TOKENS": "272000"}}));
    append(&t.path, &[prompt("1"), reply("1", "claude-sonnet-4-6[1m]", "claude-sonnet-4-6", 9000)]);
    let mut f = Follower::new(&t.path, claude::factory);
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), Some(1_000_000), Some(true)));

    // An alias requested: the model that answered names the family.
    let t = Cc::new();
    append(&t.path, &[prompt("1"), reply("1", "opus", "claude-opus-5-5", 9000)]);
    let mut f = Follower::new(&t.path, claude::factory);
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), Some(1_000_000), Some(true)));
}

/// A gateway model without settings: no window, nothing guessed.
#[test]
fn claude_unknown_model_has_no_window() {
    let t = Cc::new();
    append(&t.path, &[prompt("1"), reply("1", "gateway/model-x", "gateway/model-x", 9000)]);
    let mut f = Follower::new(&t.path, claude::factory);
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), None, None));
}

/// `/model` changes the window at once (the context is the same, the room
/// is not), before the next reply.
#[test]
fn claude_window_follows_a_model_switch() {
    let t = Cc::new();
    append(&t.path, &[prompt("1"), reply("1", "claude-sonnet-4-6", "claude-sonnet-4-6", 9000)]);
    let mut f = Follower::new(&t.path, claude::factory);
    drain(&mut f);
    assert_eq!(reading(&f).1, Some(200_000));
    append(&t.path, &model_switch("2", "Opus 4.6 (1M context)"));
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), Some(1_000_000), Some(true)));
    append(&t.path, &[prompt("3"), reply("3", "claude-opus-4-6[1m]", "claude-opus-4-6", 19_000)]);
    drain(&mut f);
    assert_eq!(reading(&f), (Some(20_000), Some(1_000_000), Some(true)));
    // To a model nothing gives a window for: the old window goes.
    append(&t.path, &model_switch("4", "gateway/model-y"));
    drain(&mut f);
    assert_eq!(reading(&f), (Some(20_000), None, None));
}

// ---------------------------------------------------------------------
// pi and omp

fn pi_entry(t: &str, id: &str, parent: Option<&str>, extra: Value) -> Value {
    let mut v = json!({"type": t, "id": id, "parentId": parent, "timestamp": "2026-01-01T00:00:00.000Z"});
    for (k, x) in extra.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

fn pi_reply(id: &str, parent: &str, provider: &str, model: &str, input: u64) -> Value {
    pi_entry("message", id, Some(parent), json!({"message": {"role": "assistant", "content": [{"type": "text", "text": "ok"}],
        "provider": provider, "model": model, "usage": {"input": input, "output": 5, "cacheRead": 1000, "cacheWrite": 0, "totalTokens": input + 1005},
        "stopReason": "stop", "timestamp": 2}}))
}

/// A session file under `<agent>/sessions/<dir>/`.
fn agent_session(agent: &Path) -> PathBuf {
    let p = agent.join("sessions/--Users-example-demo--/2026-01-01T00-00-00-000Z_abc.jsonl");
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    p
}

/// pi: the window is the model's `contextWindow` in `models.json`; it
/// follows `model_change`, and a model the file does not list has none.
#[test]
fn pi_window_from_models_json() {
    let dir = tempfile::tempdir().unwrap();
    let agent = dir.path().join("agent");
    let path = agent_session(&agent);
    std::fs::write(agent.join("models.json"), json!({"providers": {"router": {"baseUrl": "https://relay.example.com/v1", "api": "openai-completions",
        "models": [{"id": "team/model-a", "name": "Model A", "contextWindow": 400000}, {"id": "model-b", "contextWindow": 128000}]}}}).to_string()).unwrap();
    append(&path, &[
        json!({"type": "session", "version": 3, "id": "abc", "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/Users/example/demo"}),
        pi_entry("model_change", "m0", None, json!({"provider": "router", "modelId": "team/model-a"})),
        pi_entry("message", "u1", Some("m0"), json!({"message": {"role": "user", "content": "hello", "timestamp": 1}})),
        pi_reply("a1", "u1", "router", "team/model-a", 9000),
    ]);
    let mut f = Follower::new(&path, pi::factory);
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), Some(400_000), None));
    append(&path, &[pi_entry("model_change", "m1", Some("a1"), json!({"provider": "router", "modelId": "model-b"}))]);
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), Some(128_000), None));
    append(&path, &[pi_entry("model_change", "m2", Some("m1"), json!({"provider": "builtin", "modelId": "model-c"}))]);
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), None, None));
}

/// omp: the same from `models.yml` (`model_change.model` is
/// `provider/id`).
#[test]
fn omp_window_from_models_yml() {
    let dir = tempfile::tempdir().unwrap();
    let agent = dir.path().join("agent");
    let path = agent_session(&agent);
    std::fs::write(agent.join("models.yml"), "providers:\n  router:\n    baseUrl: https://relay.example.com/v1\n    models:\n      - contextWindow: 1000000\n        id: team/model-a\n        name: Model A\n      - id: model-b\n        contextWindow: 256000\n").unwrap();
    append(&path, &[
        json!({"type": "session", "version": 3, "id": "abc", "timestamp": "2026-01-01T00:00:00.000Z", "cwd": "/Users/example/demo"}),
        pi_entry("model_change", "m0", None, json!({"model": "router/team/model-a", "role": "default"})),
        pi_entry("message", "u1", Some("m0"), json!({"message": {"role": "user", "content": "hello", "timestamp": 1}})),
        pi_reply("a1", "u1", "router", "team/model-a", 9000),
    ]);
    let mut f = Follower::new(&path, pi::factory);
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), Some(1_000_000), None));
    append(&path, &[pi_entry("model_change", "m1", Some("a1"), json!({"model": "router/model-b", "role": "default"}))]);
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), Some(256_000), None));
}

// ---------------------------------------------------------------------
// opencode

const OC_SCHEMA: &str = "
CREATE TABLE session_v2 (id text PRIMARY KEY, project_id text NOT NULL, parent_id text, fork_session_id text,
  slug text NOT NULL, directory text NOT NULL, title text, version text NOT NULL, cost real DEFAULT 0 NOT NULL,
  tokens_input integer DEFAULT 0 NOT NULL, tokens_output integer DEFAULT 0 NOT NULL, tokens_reasoning integer DEFAULT 0 NOT NULL,
  tokens_cache_read integer DEFAULT 0 NOT NULL, tokens_cache_write integer DEFAULT 0 NOT NULL, revert text, agent text, model text,
  time_created integer NOT NULL, time_updated integer NOT NULL, time_archived integer);
CREATE TABLE session_message (id text PRIMARY KEY, session_id text NOT NULL, type text NOT NULL, seq integer NOT NULL,
  time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL);
CREATE TABLE session_part (message_id text NOT NULL, session_id text NOT NULL, ordinal integer NOT NULL, type text NOT NULL,
  call_id text, time_created integer NOT NULL, time_updated integer NOT NULL, data text NOT NULL,
  CONSTRAINT session_part_pk PRIMARY KEY(message_id, ordinal));
CREATE TABLE session_inbox (id text PRIMARY KEY, session_id text NOT NULL, type text NOT NULL, payload text NOT NULL,
  delivery text NOT NULL, enqueued_seq integer NOT NULL, time_created integer NOT NULL);
CREATE TABLE kv (key text PRIMARY KEY, value text NOT NULL, time_created integer NOT NULL, time_updated integer NOT NULL);
";
const T0: i64 = 1_790_000_000_000;

/// A gzip member (stored as opencode stores its catalog's `base`).
fn gzip(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3];
    out.extend(miniz_oxide::deflate::compress_to_vec(data, 6));
    out.extend_from_slice(&[0; 8]);
    out
}

/// opencode: the window is the model's `limit.context` in the catalog
/// opencode keeps in its database; it follows a `model-switched` row, and a
/// model the catalog does not list (a plugin's) has none.
#[test]
fn opencode_window_from_its_catalog() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("opencode.db");
    let c = Connection::open(&db).unwrap();
    c.execute_batch("PRAGMA journal_mode=WAL;").unwrap();
    c.execute_batch(OC_SCHEMA).unwrap();
    let catalog = json!([
        {"info": {"id": "prov"}, "models": [
            {"id": "model-a", "providerID": "prov", "limit": {"context": 400000, "output": 32000}},
            {"id": "team/model-b", "providerID": "prov", "limit": {"context": 262144, "output": 8192}}],
         "environment": []},
    ]);
    let base = base64::engine::general_purpose::STANDARD.encode(gzip(catalog.to_string().as_bytes()));
    c.execute("insert into kv (key, value, time_created, time_updated) values ('models-dev:v5:catalog', ?1, ?2, ?2)",
        params![json!({"updatedAt": T0, "digest": "d1", "version": "2.5.0", "base": base, "dateCosts": {}}).to_string(), T0]).unwrap();
    c.execute(
        "insert into session_v2 (id, project_id, slug, directory, title, version, agent, model, time_created, time_updated)
         values ('ses_w', 'p1', 'calm-otter', '/w/demo', 'A title', '2.5.0', 'build', ?1, ?2, ?2)",
        params![json!({"id": "model-a", "providerID": "prov"}).to_string(), T0],
    ).unwrap();
    let msg = |id: &str, seq: i64, ty: &str, data: Value| {
        c.execute("insert into session_message (id, session_id, type, seq, time_created, time_updated, data) values (?1, 'ses_w', ?2, ?3, ?4, ?4, ?5)",
            params![id, ty, seq, T0 + seq, data.to_string()]).unwrap();
    };
    msg("msg_u1", 1, "user", json!({"text": "hello", "files": [], "agents": [], "time": {"created": T0 + 1}}));
    msg("msg_a1", 2, "assistant", json!({"agent": "build", "model": {"id": "model-a", "providerID": "prov"}, "content": [], "finish": "stop",
        "tokens": {"input": 9000, "output": 5, "reasoning": 0, "cache": {"read": 1000, "write": 0}}, "cost": 0.0, "time": {"created": T0 + 2}}));
    let mut f = Follower::opencode(&db, "ses_w", opencode::factory, "gw".into());
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), Some(400_000), None));
    msg("msg_s1", 3, "model-switched", json!({"model": {"id": "team/model-b", "providerID": "prov"}, "time": {"created": T0 + 3}}));
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), Some(262_144), None));
    msg("msg_s2", 4, "model-switched", json!({"model": {"id": "model-x", "providerID": "plugin"}, "time": {"created": T0 + 4}}));
    drain(&mut f);
    assert_eq!(reading(&f), (Some(10_000), None, None));
}
