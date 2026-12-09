//! Reads every Claude Code session file on this machine (live check, ignored
//! by default): no panic, every record accounted for (mapped, merged,
//! hidden with a named reason, unsupported or malformed), every body valid
//! and every referenced body readable with the size the item states. Prints
//! a histogram of structure and counts only — never content.
//!
//! `cargo test -p yahui-agents --test real_claude -- --ignored --nocapture`
//! (`YAHUI_CLAUDE_PROJECTS` overrides `~/.claude/projects`).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use yahui_agents::{claude, read_all, Follower, Stats, Update};
use yahui_protocol::agent::{Block, Body, ItemBody, ToolDisplay};

fn files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            files(&p, out);
        } else if p.extension().is_some_and(|x| x == "jsonl") {
            out.push(p);
        }
    }
}

fn bodies(b: &ItemBody) -> Vec<&Body> {
    let mut v = Vec::new();
    match b {
        ItemBody::UserMessage(m) => m.blocks.iter().for_each(|x| if let Block::Text { body } = x { v.push(body) }),
        ItemBody::AssistantMessage(m) => m.blocks.iter().for_each(|x| if let Block::Text { body } = x { v.push(body) }),
        ItemBody::Reasoning(r) => v.extend(r.body.iter()),
        ItemBody::ToolCall(t) => {
            v.extend(t.input.iter());
            v.extend(t.output.iter());
        }
        ItemBody::Compaction(c) => v.extend(c.summary.iter()),
        ItemBody::Command(c) => v.extend(c.output.iter()),
        ItemBody::Hook(h) => v.extend(h.output.iter()),
        ItemBody::Recap(r) => v.push(&r.body),
        ItemBody::PeerMessage(p) => v.extend(p.body.iter()),
        ItemBody::TaskNotice(t) => v.extend(t.summary.iter()),
        _ => {}
    }
    v
}

#[test]
#[ignore = "reads the session files of this machine"]
fn every_claude_session_file_on_this_machine() {
    let root = std::env::var_os("YAHUI_CLAUDE_PROJECTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(".claude/projects"));
    let mut all = Vec::new();
    files(&root, &mut all);
    all.sort();
    assert!(!all.is_empty(), "no session files under {}", root.display());

    let mut stats = Stats::default();
    let mut kinds: BTreeMap<String, u64> = BTreeMap::new();
    let mut tool_states: BTreeMap<String, u64> = BTreeMap::new();
    let mut displays: BTreeMap<String, u64> = BTreeMap::new();
    let mut turn_states: BTreeMap<String, u64> = BTreeMap::new();
    let mut unsupported_items = 0u64;
    let (mut refs, mut refs_read, mut children) = (0u64, 0u64, 0u64);
    let mut bytes = 0u64;
    for f in &all {
        let mut fl = read_all(f, claude::factory).unwrap_or_else(|e| panic!("{}: {e}", f.display()));
        let s = fl.stats().clone();
        assert!(s.balanced(), "{}: unbalanced outcomes {s:?}", f.display());
        stats.add(&s);
        bytes += fl.read_bytes();
        children += fl.children().len() as u64;
        let mut to_read = Vec::new();
        for it in fl.projection().items_in_order() {
            *kinds.entry(it.kind().to_owned()).or_default() += 1;
            if let ItemBody::Unsupported(_) = &it.body {
                unsupported_items += 1;
            }
            if let ItemBody::ToolCall(t) = &it.body {
                *tool_states.entry(t.state.as_str().to_owned()).or_default() += 1;
                let d = match &t.display {
                    None => "generic",
                    Some(ToolDisplay::Shell { .. }) => "shell",
                    Some(ToolDisplay::Diff { .. }) => "diff",
                    Some(ToolDisplay::Read { .. }) => "read",
                    Some(ToolDisplay::Search { .. }) => "search",
                    Some(ToolDisplay::Web { .. }) => "web",
                    Some(ToolDisplay::Todo { .. }) => "todo",
                    Some(ToolDisplay::Task { .. }) => "task",
                    Some(ToolDisplay::Question { .. }) => "question",
                    Some(ToolDisplay::Plan { .. }) => "plan",
                    Some(ToolDisplay::Mcp { .. }) => "mcp",
                    Some(ToolDisplay::Skill { .. }) => "skill",
                };
                *displays.entry(d.to_owned()).or_default() += 1;
            }
            for b in bodies(&it.body) {
                assert!(b.is_valid(), "{}: invalid body in item {}", f.display(), it.id);
                if let Some(c) = &b.content {
                    refs += 1;
                    to_read.push(c.clone());
                }
            }
        }
        for t in fl.projection().turns_in_order() {
            *turn_states.entry(format!("{:?}/{}", t.state, t.outcome.as_ref().map(|o| o.as_str()).unwrap_or("-"))).or_default() += 1;
        }
        // Every reference reads back with its stated size (first and last
        // chunk only, to keep the run short).
        for c in to_read {
            let (chunk, size) = fl.read_content(c.id.as_str(), &c.version, 0, 32 * 1024).expect("content readable");
            assert_eq!(size, c.size, "{}: content {} size", f.display(), c.id);
            assert!(!chunk.is_empty());
            let (_, size2) = fl.read_content(c.id.as_str(), &c.version, size.saturating_sub(10), 32 * 1024).unwrap();
            assert_eq!(size2, size);
            refs_read += 1;
        }
    }
    println!("files: {}  bytes: {bytes}  sub-agent transcripts found: {children}", all.len());
    println!(
        "records: {}  mapped: {}  merged: {}  hidden: {}  unsupported: {}  malformed: {}",
        stats.records,
        stats.mapped,
        stats.merged,
        stats.hidden.values().sum::<u64>(),
        stats.unsupported.values().sum::<u64>(),
        stats.malformed
    );
    println!("items per kind: {kinds:?}");
    println!("tool states: {tool_states:?}");
    println!("tool displays: {displays:?}");
    println!("turns (state/outcome): {turn_states:?}");
    println!("hidden reasons: {:?}", stats.hidden);
    println!("unsupported labels: {:?}", stats.unsupported);
    println!("records per label: {:?}", stats.labels);
    println!("referenced bodies: {refs} (read back: {refs_read})");
    println!("unsupported items (records and unknown blocks): {unsupported_items}");
}

/// The largest file, grown in uneven chunks while it is followed, ends in
/// the same projection as a single read.
#[test]
#[ignore = "reads the session files of this machine"]
fn growing_real_file_converges_to_the_full_read() {
    let root = std::env::var_os("YAHUI_CLAUDE_PROJECTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap()).join(".claude/projects"));
    let mut all = Vec::new();
    files(&root, &mut all);
    let Some(big) = all.iter().max_by_key(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)) else {
        return;
    };
    let data = std::fs::read(big).unwrap();
    // Cut at a complete line so the copy equals a prefix the full read saw.
    let end = data.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    let data = &data[..end];
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("s.jsonl");
    std::fs::write(&copy, b"").unwrap();
    let mut fl = Follower::new(&copy, claude::factory);
    let mut at = 0usize;
    let mut step = 997usize;
    let mut patches = 0;
    while at < data.len() {
        let next = (at + step).min(data.len());
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(&copy).unwrap();
        f.write_all(&data[at..next]).unwrap();
        at = next;
        step = step * 3 % 200_003 + 1;
        match fl.poll().unwrap() {
            Update::Changes(_) => patches += 1,
            Update::Nothing => {}
            Update::Reset(r) => panic!("unexpected reset: {r}"),
        }
    }
    let full = read_all(&copy, claude::factory).unwrap();
    let a: Vec<_> = fl.projection().items_in_order().into_iter().map(|i| (i.id.clone(), i.position.clone(), i.body.clone())).collect();
    let b: Vec<_> = full.projection().items_in_order().into_iter().map(|i| (i.id.clone(), i.position.clone(), i.body.clone())).collect();
    assert_eq!(a.len(), b.len());
    assert!(a == b, "incremental and full reads differ");
    println!("followed {} bytes in {patches} patches; {} items", data.len(), a.len());
}
