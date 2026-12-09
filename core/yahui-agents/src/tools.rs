//! Helpers the readers share for tool display data: diffs, patches, MCP
//! names, plan entries. Brand-free: each reader decides which of its tools
//! use them.

use serde_json::Value;
use yahui_protocol::agent::{FileChange, FileOp, PlanEntry, PlanStatus, ToolDisplay};

/// `mcp__<server>__<tool>` → (server, tool).
pub fn mcp_name(name: &str) -> Option<(String, String)> {
    let rest = name.strip_prefix("mcp__")?;
    let (server, tool) = rest.split_once("__")?;
    (!server.is_empty() && !tool.is_empty()).then(|| (server.to_owned(), tool.to_owned()))
}

pub fn mcp_display(name: &str) -> Option<ToolDisplay> {
    mcp_name(name).map(|(server, tool)| ToolDisplay::Mcp {
        server,
        tool,
        resource_uri: None,
    })
}

/// A diff's file headers. An absolute path loses its leading slash after
/// `a/` and `b/`, as git writes it (`--- a/Users/example/f.rs`).
fn headers(path: &str) -> String {
    let p = path.trim_start_matches('/');
    format!("--- a/{p}\n+++ b/{p}\n")
}

/// A unified diff from hunks `{oldStart, oldLines, newStart, newLines,
/// lines[]}` (lines carry their own ' ', '+', '-' prefix). Returns the diff
/// text and the added/removed counts.
pub fn diff_from_hunks(path: &str, hunks: &[Value]) -> (String, u32, u32) {
    let mut out = headers(path);
    let (mut added, mut removed) = (0u32, 0u32);
    for h in hunks {
        let n = |k: &str| h.get(k).and_then(Value::as_u64).unwrap_or(0);
        out.push_str(&format!(
            "@@ -{},{} +{},{} @@\n",
            n("oldStart"),
            n("oldLines"),
            n("newStart"),
            n("newLines")
        ));
        for l in h.get("lines").and_then(Value::as_array).into_iter().flatten() {
            let Some(s) = l.as_str() else { continue };
            if s.starts_with('+') {
                added += 1;
            } else if s.starts_with('-') {
                removed += 1;
            }
            out.push_str(s);
            out.push('\n');
        }
    }
    (out, added, removed)
}

/// Counts of a unified diff text.
pub fn diff_counts(diff: &str) -> (u32, u32) {
    let (mut a, mut r) = (0, 0);
    for l in diff.lines() {
        if l.starts_with("+++") || l.starts_with("---") {
            continue;
        }
        if l.starts_with('+') {
            a += 1;
        } else if l.starts_with('-') {
            r += 1;
        }
    }
    (a, r)
}

/// A diff computed by the source from old and new text (whole-text
/// replacement: every old line removed, every new line added). Used only
/// when the record has both texts and no structure of its own.
pub fn replace_diff(path: &str, old: &str, new: &str) -> (String, u32, u32) {
    let mut out = headers(path);
    let (a, r) = push_hunk(&mut out, old, new, Some(1));
    (out, a, r)
}

/// A diff of a replaced passage: `old` and `new` are part of the file, not
/// the whole of it (an edit call's target and replacement). `start`: the
/// file's line where `old` begins, when the record says; without it the
/// hunk has no line numbers (`@@` alone, as Codex's apply_patch writes a
/// hunk), never numbers counted from the passage's own first line.
pub fn snippet_diff(path: &str, old: &str, new: &str, start: Option<u32>) -> (String, u32, u32) {
    snippets_diff(path, &[(old, new, start)])
}

/// A diff of several replaced passages of one file (an edit call's chunks,
/// in the call's order): one hunk each, numbered as `snippet_diff` numbers
/// one passage.
pub fn snippets_diff(path: &str, passages: &[(&str, &str, Option<u32>)]) -> (String, u32, u32) {
    let mut out = headers(path);
    let (mut added, mut removed) = (0, 0);
    for (old, new, start) in passages {
        let (a, r) = push_hunk(&mut out, old, new, start.map(|s| s as usize));
        added += a;
        removed += r;
    }
    (out, added, removed)
}

/// Appends one hunk of `old` → `new`; returns its added and removed counts.
fn push_hunk(out: &mut String, old: &str, new: &str, start: Option<usize>) -> (u32, u32) {
    let ol: Vec<&str> = old.lines().collect();
    let nl: Vec<&str> = new.lines().collect();
    // Trim the common prefix and suffix so the hunk shows what changed.
    let mut pre = 0;
    while pre < ol.len() && pre < nl.len() && ol[pre] == nl[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < ol.len() - pre && suf < nl.len() - pre && ol[ol.len() - 1 - suf] == nl[nl.len() - 1 - suf] {
        suf += 1;
    }
    let o = &ol[pre..ol.len() - suf];
    let n = &nl[pre..nl.len() - suf];
    match start {
        Some(first) => out.push_str(&format!("@@ -{},{} +{},{} @@\n", first + pre, o.len(), first + pre, n.len())),
        None => out.push_str("@@\n"),
    }
    for l in o {
        out.push('-');
        out.push_str(l);
        out.push('\n');
    }
    for l in n {
        out.push('+');
        out.push_str(l);
        out.push('\n');
    }
    (n.len() as u32, o.len() as u32)
}

/// One file of an `apply_patch` envelope (`*** Begin Patch` … `*** End
/// Patch`): path, operation, move target and its section as diff text. An
/// added file's lines are the new file from its first line: its section
/// gets that hunk header (`@@ -0,0 +1,N @@`). An updated file's hunks keep
/// the envelope's `@@` lines, which give no line numbers.
pub fn parse_patch(text: &str) -> Vec<(FileChange, String)> {
    let mut out: Vec<(FileChange, String)> = Vec::new();
    for line in text.lines() {
        let header = [
            ("*** Add File: ", FileOp::Add),
            ("*** Update File: ", FileOp::Modify),
            ("*** Delete File: ", FileOp::Delete),
        ]
        .into_iter()
        .find_map(|(p, op)| line.strip_prefix(p).map(|rest| (rest.trim().to_owned(), op)));
        if let Some((path, op)) = header {
            out.push((
                FileChange {
                    path,
                    op,
                    move_to: None,
                    added: Some(0),
                    removed: Some(0),
                    diff: None,
                },
                String::new(),
            ));
            continue;
        }
        let Some((fc, body)) = out.last_mut() else { continue };
        if let Some(to) = line.strip_prefix("*** Move to: ") {
            fc.move_to = Some(to.trim().to_owned());
            fc.op = FileOp::Move;
            continue;
        }
        if line.starts_with("*** End Patch") || line.starts_with("*** End of File") {
            continue;
        }
        if line.starts_with('+') {
            *fc.added.get_or_insert(0) += 1;
        } else if line.starts_with('-') {
            *fc.removed.get_or_insert(0) += 1;
        }
        body.push_str(line);
        body.push('\n');
    }
    for (fc, body) in &mut out {
        if fc.op == FileOp::Add && !body.is_empty() && !body.starts_with("@@") {
            *body = format!("@@ -0,0 +1,{} @@\n{body}", fc.added.unwrap_or(0));
        }
    }
    out
}

/// Plan entries from `[{content|step, status, activeForm?, priority?, id?}]`.
pub fn plan_entries(v: &Value, text_keys: &[&str]) -> Vec<PlanEntry> {
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| {
            let content = text_keys
                .iter()
                .find_map(|k| e.get(*k).and_then(Value::as_str))?
                .to_owned();
            let status = e
                .get("status")
                .and_then(Value::as_str)
                .map(|s| PlanStatus::from(normalize_status(s)))
                .unwrap_or(PlanStatus::Pending);
            Some(PlanEntry {
                content,
                status,
                id: e.get("id").and_then(Value::as_str).map(str::to_owned),
                priority: e.get("priority").and_then(Value::as_str).map(str::to_owned),
                active_form: e.get("activeForm").and_then(Value::as_str).map(str::to_owned),
                note: None,
            })
        })
        .collect()
}

/// Agents spell statuses differently (`in-progress`, `inProgress`).
pub fn normalize_status(s: &str) -> String {
    match s {
        "in-progress" | "inProgress" | "active" => "in_progress".into(),
        "done" | "complete" => "completed".into(),
        "abandoned" | "dropped" => "cancelled".into(),
        other => other.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn hunks_become_a_unified_diff() {
        let (d, a, r) = diff_from_hunks(
            "f.rs",
            &[json!({"oldStart":1,"oldLines":2,"newStart":1,"newLines":2,"lines":[" a","-b","+c"]})],
        );
        assert_eq!((a, r), (1, 1));
        assert!(d.starts_with("--- a/f.rs\n+++ b/f.rs\n"), "{d}");
        assert!(d.contains("@@ -1,2 +1,2 @@\n a\n-b\n+c\n"));
        let (d, _, _) = replace_diff("/Users/example/f.rs", "a\n", "b\n");
        assert!(d.starts_with("--- a/Users/example/f.rs\n+++ b/Users/example/f.rs\n"), "{d}");
    }

    #[test]
    fn patch_envelope_is_parsed_per_file() {
        let p = "*** Begin Patch\n*** Update File: a.rs\n@@\n-x\n+y\n+z\n*** Add File: b.rs\n+new\n*** Delete File: c.rs\n*** Update File: d.rs\n*** Move to: e.rs\n*** End Patch\n";
        let files = parse_patch(p);
        assert_eq!(files.len(), 4);
        assert_eq!((files[0].0.added, files[0].0.removed), (Some(2), Some(1)));
        assert_eq!(files[1].0.op, FileOp::Add);
        assert_eq!(files[2].0.op, FileOp::Delete);
        assert_eq!(files[3].0.op, FileOp::Move);
        assert_eq!(files[3].0.move_to.as_deref(), Some("e.rs"));
    }

    #[test]
    fn an_added_file_is_numbered_from_its_first_line() {
        let p = "*** Begin Patch\n*** Add File: b.csv\n+day,done\n+mon,3\n*** Update File: a.rs\n@@ fn main\n-x\n+y\n*** End Patch\n";
        let files = parse_patch(p);
        assert_eq!(files[0].1, "@@ -0,0 +1,2 @@\n+day,done\n+mon,3\n");
        assert_eq!((files[0].0.added, files[0].0.removed), (Some(2), Some(0)));
        assert_eq!(files[1].1, "@@ fn main\n-x\n+y\n", "an update keeps the envelope's hunks");
    }

    #[test]
    fn a_passage_is_numbered_only_from_the_file_line_it_starts_at() {
        let (d, a, r) = snippet_diff("f", "    keep\n", "    keep\n    added\n", None);
        assert_eq!((a, r), (1, 0));
        assert!(d.ends_with("+++ b/f\n@@\n+    added\n"), "no numbers counted from the passage: {d}");
        let (d, _, _) = snippet_diff("f", "    keep\n", "    keep\n    added\n", Some(8));
        assert!(d.ends_with("@@ -9,0 +9,1 @@\n+    added\n"), "{d}");
    }

    #[test]
    fn replace_diff_trims_common_lines() {
        let (d, a, r) = replace_diff("f", "a\nb\nc\n", "a\nX\nc\n");
        assert_eq!((a, r), (1, 1));
        assert!(d.contains("@@ -2,1 +2,1 @@\n-b\n+X\n"));
    }

    #[test]
    fn mcp_names_split() {
        assert_eq!(mcp_name("mcp__gh__get_issue"), Some(("gh".into(), "get_issue".into())));
        assert_eq!(mcp_name("Bash"), None);
    }
}
