//! The title an agent sets on its terminal, as the catalog carries it
//! (`AgentDef::terminal_title`): the backend's stripped title (a leading
//! status glyph already taken out) → the agent's own title. Shapes observed
//! in test sessions; the words are made up.

use yahui_agents::agents;

fn title(kind: &str, s: &str) -> Option<String> {
    agents::find(kind).unwrap().terminal_title.and_then(|f| f(s))
}

/// omp writes `π <mark> <title>`: `>` at rest, a spinner frame while it
/// works, so the stripped title changed with every frame. Its title is the
/// folder's name until the session has one, then the session's (with the
/// symbol omp puts first).
#[test]
fn omps_title_leaves_out_its_mark() {
    assert_eq!(title("omp", "π > work-a").as_deref(), Some("work-a"));
    assert_eq!(title("omp", "π ⠙ work-a").as_deref(), Some("work-a"));
    assert_eq!(title("omp", "π ⡆ 📄 FILE: Write the notes").as_deref(), Some("📄 FILE: Write the notes"));
    assert_eq!(title("omp", "π > 📄 FILE: Write the notes").as_deref(), Some("📄 FILE: Write the notes"));
    // Not omp's form: kept as it is.
    assert_eq!(title("omp", "zsh"), None);
    assert_eq!(title("omp", "π >"), None);
    assert_eq!(title("omp", "π work a"), None);
}

/// Codex and Claude Code put their glyph first, which the backend strips:
/// their titles are their own as they are.
#[test]
fn a_title_with_its_glyph_first_is_kept() {
    assert!(agents::find("codex").unwrap().terminal_title.is_none());
    assert!(agents::find("claude").unwrap().terminal_title.is_none());
}
