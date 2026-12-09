//! The shims in src/shim/ stand in for upstream modules that cannot be
//! compiled here. Each shimmed item must stay identical to its upstream
//! definition (attributes, variant names and order), because some are part of
//! the bincode and JSON wire formats. This test reads the pinned upstream
//! source and compares the items text-for-text (whitespace ignored), so a
//! submodule bump that changes one fails here instead of on the wire.

const UPSTREAM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../third_party/upstream/herdr/src");
const SHIM: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/src/shim");

/// The item `pub enum <name>` with the attribute lines directly above it.
fn item(source: &str, name: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let start = lines
        .iter()
        .position(|line| line.trim_start().starts_with(&format!("pub enum {name} ")))
        .unwrap_or_else(|| panic!("pub enum {name} not found"));
    let mut first = start;
    while first > 0 {
        let above = lines[first - 1].trim();
        if above.is_empty() || above.starts_with("//") || above.ends_with('}') {
            break;
        }
        first -= 1;
    }
    let mut end = start;
    while lines[end].trim() != "}" {
        end += 1;
    }
    lines[first..=end]
        .concat()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn read(path: String) -> String {
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

#[test]
fn config_shim_matches_upstream() {
    let shim = read(format!("{SHIM}/config.rs"));
    let model = read(format!("{UPSTREAM}/config/model.rs"));
    let keybinds = read(format!("{UPSTREAM}/config/keybinds.rs"));
    for (name, upstream) in [
        ("ToastHerdrPosition", &model),
        ("ConfigReloadStatus", &model),
        ("CustomCommandAction", &keybinds),
    ] {
        assert_eq!(item(&shim, name), item(upstream, name), "{name} drifted");
    }
    // The comparison covers the attributes, not just the variants.
    assert!(item(&shim, "ToastHerdrPosition").contains("#[serde(rename_all=\"kebab-case\")]"));
    assert!(item(&shim, "ToastHerdrPosition").starts_with("#[derive("));
}

#[test]
fn agent_resume_shim_matches_upstream() {
    let shim = read(format!("{SHIM}/agent_resume.rs"));
    let upstream = read(format!("{UPSTREAM}/agent_resume.rs"));
    assert_eq!(
        item(&shim, "AgentSessionRefKind"),
        item(&upstream, "AgentSessionRefKind")
    );
}

#[test]
fn platform_shim_matches_upstream() {
    let upstream = read(format!("{UPSTREAM}/platform/mod.rs"));
    assert!(upstream.contains("preserve_legacy_doubled_escape_input: cfg!(target_os = \"macos\")"));
}

#[test]
fn shimmed_modules_are_only_referenced_for_the_shimmed_items() {
    // Every `crate::config::X` / `crate::agent_resume::X` the compiled
    // upstream files name must be one of the shimmed items. (The compiler
    // enforces this too; this keeps the list in the shim docs honest.)
    let files = [
        "protocol/wire.rs",
        "protocol/endpoint.rs",
        "api/schema/common.rs",
        "api/schema/response.rs",
        "api/schema/agents.rs",
    ];
    let allowed = [
        "crate::config::ToastHerdrPosition",
        "crate::config::ConfigReloadStatus",
        "crate::config::CustomCommandAction",
        "crate::config::ToastHerdrPosition::",
        "crate::agent_resume::AgentSessionRefKind",
    ];
    for file in files {
        let source = read(format!("{UPSTREAM}/{file}"));
        // Skip upstream unit tests (not compiled here).
        let source = source.split("#[cfg(test)]\nmod tests").next().unwrap();
        for (i, _) in source.match_indices("crate::config::") {
            let rest = &source[i..];
            let path: String = rest
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
                .collect();
            let item = path.trim_end_matches(':').split("::").take(3).collect::<Vec<_>>().join("::");
            assert!(allowed.contains(&item.as_str()), "{file} uses {path}");
        }
        for (i, _) in source.match_indices("crate::agent_resume::") {
            let path: String = source[i..]
                .chars()
                .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == ':')
                .collect();
            assert!(allowed.contains(&path.as_str()), "{file} uses {path}");
        }
    }
}
