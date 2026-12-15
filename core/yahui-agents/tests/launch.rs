//! Starting an agent in a shell (docs/03-agents/03.03 §2.2): each agent's
//! startup screens → what the launch shows, the answer to each ask → the
//! keys pressed, and the shell's own lines (not found, prompt back) in
//! zsh, bash and fish. The `launch-*` screens and Codex's `v177-*` are
//! written down by hand in the shapes observed in test sessions (Claude
//! Code 2.1.332, Codex 0.170 and 0.177.4, agy 1.5.25, pi 1.6.1, omp
//! 18.22.2, opencode 2.4.2): titles, option
//! labels, button rows and key hints as observed, the rest in our words.
//! `omp/launch-update.ansi` is the omp capture `idle-empty` with its banner
//! written out and the key hint added at the box's right edge in the
//! observed colours. The other screens are the captures `tests/screens.rs`
//! reads.

use std::path::Path;
use yahui_agents::agents;
use yahui_agents::launch::*;
use yahui_agents::screen::{codex, InputBox, Move, OptionAct, Screen, ScreenState, ScrollWalk, Walk};
use yahui_protocol::agent::{LaunchReason, NotSentReason, OptionKind, RequestId, RequestKind};

fn raw(agent: &str, name: &str, ext: &str) -> String {
    let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/screens").join(agent).join(format!("{name}.{ext}"));
    std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

fn text(agent: &str, name: &str) -> Screen {
    Screen::from_text(&raw(agent, name, "txt"))
}

fn ansi(agent: &str, name: &str) -> Screen {
    Screen::from_ansi(&raw(agent, name, "ansi"))
}

fn def(kind: &str) -> &'static LaunchDef {
    agents::find(kind).and_then(|d| d.launch).unwrap_or_else(|| panic!("{kind} has no launch"))
}

/// The agent's launch reader alone (no shell context).
fn seen(kind: &str, s: &Screen) -> LaunchScreen {
    (def(kind).screen)(s)
}

fn ask(l: LaunchScreen) -> LaunchAsk {
    match l {
        LaunchScreen::Ask(a) => a,
        other => panic!("not an ask: {other:?}"),
    }
}

fn offered(a: &LaunchAsk) -> Vec<(&str, &str, OptionKind)> {
    a.options.iter().map(|o| (o.id.as_str(), o.label.as_str(), o.kind.clone())).collect()
}

fn needs(reason: LaunchReason, detail: &str) -> LaunchScreen {
    LaunchScreen::NeedsTerminal { reason, detail: Some(detail.to_owned()) }
}

const READY: LaunchScreen = LaunchScreen::Ready { input: Some(InputBox::Empty) };

// ---------------------------------------------------------------------------
// Claude Code

#[test]
fn claude_folder_trust_offers_its_own_exit_as_the_decline() {
    let a = ask(seen("claude", &text("claude", "folder-trust")));
    assert_eq!(a.kind, RequestKind::Trust);
    assert_eq!(a.title, "Accessing workspace");
    assert_eq!(a.subject.paths, ["/Users/user/work/demo"]);
    let m = a.message.as_deref().unwrap();
    assert!(m.starts_with("Quick safety check: Is this a project you created or one you trust? (Like your own code, a well-known open source project,"), "{m}");
    assert!(m.contains("first.\n\nClaude Code'll be able to read, edit, and execute files here."), "{m}");
    assert_eq!(offered(&a), [("o1", "No, exit", OptionKind::Decline), ("o2", "Yes, I trust this folder", OptionKind::AllowAlways)]);
    // The cursor starts on "No, exit".
    assert_eq!(a.keys("o2").unwrap(), ["down", "enter"]);
    assert_eq!(a.keys("o1").unwrap(), ["enter"]);
    assert_eq!(a.keys("exit"), None, "Claude Code has its own exit: none added");
    // The cursor on "Yes": the same ask (the id is derived from it), other keys.
    let moved = ask(seen("claude", &ansi("claude", "folder-trust-yes-selected")));
    assert_eq!(moved.dialog.fingerprint(), a.dialog.fingerprint());
    assert_eq!(moved.keys("o1").unwrap(), ["up", "enter"]);
    assert_eq!(moved.keys("o2").unwrap(), ["enter"]);

    // As `Terminal.launch.ask` (protocol/agent-launch.md).
    let r = serde_json::to_value(a.request(RequestId::from("rq_1"))).unwrap();
    assert_eq!(r["kind"], "trust");
    assert_eq!(r["title"], "Accessing workspace");
    assert_eq!(r["subject"], serde_json::json!({"paths": ["/Users/user/work/demo"]}));
    assert_eq!(
        r["options"],
        serde_json::json!([{"id": "o1", "label": "No, exit", "kind": "decline"}, {"id": "o2", "label": "Yes, I trust this folder", "kind": "allow_always"}])
    );
    assert!(r.get("unavailable").is_none());
}

#[test]
fn claude_bypass_warning_is_the_yolo_confirmation() {
    let a = ask(seen("claude", &text("claude", "launch-bypass")));
    assert_eq!(a.kind, RequestKind::YoloConfirm);
    assert_eq!(a.title, "WARNING: Claude Code running in Bypass Permissions mode");
    assert!(a.subject.paths.is_empty());
    let m = a.message.as_deref().unwrap();
    assert!(m.starts_with("In this mode the agent runs commands") && m.contains("lasting harm.\n\nBy going on"), "{m}");
    assert_eq!(offered(&a), [("o1", "No, exit", OptionKind::Decline), ("o2", "Yes, I accept", OptionKind::AllowAlways)]);
    assert_eq!(a.keys("o2").unwrap(), ["down", "enter"]);
    assert_eq!(a.keys("o1").unwrap(), ["enter"]);
    // Numbered options read the same.
    let numbered = raw("claude", "launch-bypass", "txt").replace("❯ No, exit", "❯ 1. No, exit").replace("  Yes, I accept", "  2. Yes, I accept");
    let n = ask(seen("claude", &Screen::from_text(&numbered)));
    assert_eq!(offered(&n), offered(&a));
    // The trust dialog's own reader (a bound session's requests) is not
    // misled by it.
    assert_eq!(yahui_agents::screen::claude::read(&text("claude", "launch-bypass")).word(), "unknown");
}

#[test]
fn claude_sign_in_and_first_run_need_the_terminal() {
    assert_eq!(seen("claude", &text("claude", "launch-signed-out")), needs(LaunchReason::SignedOut, "Select login method:"));
    assert_eq!(seen("claude", &text("claude", "launch-security-notes")), needs(LaunchReason::FirstRunSetup, "Security notes:"));
    assert_eq!(
        seen("claude", &text("claude", "launch-theme")),
        needs(LaunchReason::FirstRunSetup, "Choose the text style that looks best with your terminal")
    );
    assert_eq!(seen("claude", &ansi("claude", "idle-empty")), READY);
    assert_eq!(seen("claude", &ansi("claude", "draft")), LaunchScreen::Ready { input: Some(InputBox::Draft) });
}

#[test]
fn claude_dialog_it_does_not_know_is_unknown_with_its_title() {
    let rule = "─".repeat(100);
    let raw = format!("{rule}\n Detected a custom API key in your environment\n\n Do you want to use this API key?\n\n ❯ 1. Yes\n   2. No (recommended)\n\n Enter to confirm · Esc to cancel\n");
    assert_eq!(
        seen("claude", &Screen::from_text(&raw)),
        LaunchScreen::Unknown { why: "unknown_dialog", detail: Some("Detected a custom API key in your environment".into()) }
    );
}

/// The usage-limit menu ends with the folder trust's hint row, but it is
/// a session's dialog, not a startup confirmation: never an ask, even
/// with "trust" and a `─` rule in the transcript above it. Before: the
/// folder trust.
#[test]
fn claude_usage_limit_menu_is_not_a_launch_ask() {
    let menu = raw("claude", "usage-limit-menu", "txt");
    let above = "─".repeat(80) + "\n⏺ Do you trust the test output?\n\n";
    for s in [Screen::from_text(&(above + &menu)), Screen::from_text(&menu), ansi("claude", "usage-limit-menu")] {
        assert_eq!(seen("claude", &s), LaunchScreen::Unknown { why: "unknown_dialog", detail: Some("What do you want to do?".into()) });
    }
}

// ---------------------------------------------------------------------------
// Codex

/// Codex 0.177.4's folder trust: its legend "enter continue · esc back · ⌃c
/// quit" names its own way out. Before: an exit Yahui added (Back, then
/// Ctrl+C).
#[test]
fn codex_folder_trust_quits_with_its_own_key() {
    let a = ask(seen("codex", &ansi("codex", "v177-folder-trust")));
    assert_eq!(a.kind, RequestKind::Trust);
    assert_eq!(a.title, "Folder access");
    assert_eq!(a.subject.paths, ["/Users/example/src/app"]);
    assert!(a.message.as_deref().unwrap().starts_with("Trust this folder? Codex can read, edit, and run files here"));
    // "Back to Agent Command Center" leaves for Codex's session list: not
    // offered. Codex's ⌃c quit is the decline; none is added.
    assert_eq!(offered(&a), [("o1", "Trust and continue", OptionKind::AllowAlways), ("ctrl+c", "Quit", OptionKind::Decline)]);
    assert!(a.option("o2").is_none() && a.option("exit").is_none());
    assert_eq!(a.keys("o1").unwrap(), ["enter"]);
    assert_eq!(a.keys("ctrl+c").unwrap(), ["ctrl+c"]);
    assert_eq!(a.form("ctrl+c"), Some(OptionAct::Key("ctrl+c")));
    assert_eq!(a.option("ctrl+c").unwrap().act.then, None);
    let r = serde_json::to_value(a.request(RequestId::from("rq_2"))).unwrap();
    assert_eq!(r["kind"], "trust");
    assert_eq!(r["subject"], serde_json::json!({"paths": ["/Users/example/src/app"]}));
    assert_eq!(
        r["options"],
        serde_json::json!([{"id": "o1", "label": "Trust and continue", "kind": "allow_always"}, {"id": "ctrl+c", "label": "Quit", "kind": "decline"}])
    );
}

#[test]
fn codex_trust_without_a_way_back_is_no_ask() {
    // Without a way out the dialog names, nothing would end Codex: Yahui
    // does not offer the ask (the user acts in the terminal). Codex 0.170's
    // prompt names none; 0.177's without its "⌃c quit" neither.
    for s in [text("codex", "folder-trust"), Screen::from_text(&ansi("codex", "v177-folder-trust").plain().replace(" · ⌃c quit", ""))] {
        let l = seen("codex", &s);
        assert_eq!(l, LaunchScreen::Unknown { why: "no_way_out", detail: Some("Folder access".into()) });
    }
}

#[test]
fn codex_update_menu_is_passed_with_esc() {
    assert_eq!(seen("codex", &text("codex", "launch-update")), LaunchScreen::Pass { keys: &["esc"], why: "update_prompt" });
    // The trust prompt's last row also starts with "enter continue".
    assert!(matches!(seen("codex", &ansi("codex", "v177-folder-trust")), LaunchScreen::Ask(_)));
}

/// Codex 0.177.4's hook prompt at launch (hooks new or changed since they
/// were trusted): a trust ask. Before: `ready` with a draft (the selected
/// option's `›` row at column 0 read as the input box).
#[test]
fn codex_hooks_prompt_is_a_trust_ask() {
    let a = ask(seen("codex", &ansi("codex", "v177-hooks-prompt")));
    assert_eq!((&a.kind, a.title.as_str()), (&RequestKind::Trust, "Hooks need review"));
    assert_eq!(a.message.as_deref(), Some("3 hooks are new or changed.\nHooks can run outside the sandbox after you trust them."));
    assert_eq!(a.subject, Default::default());
    assert_eq!(
        offered(&a),
        [("o1", "Review hooks", OptionKind::Open), ("o2", "Trust all and continue", OptionKind::AllowAlways), ("o3", "Continue without trusting (hooks won't run)", OptionKind::Skip)]
    );
    // The keys, from the cursor on 1 and on 2.
    assert_eq!(a.keys("o1").unwrap(), ["enter"]);
    assert_eq!(a.keys("o2").unwrap(), ["down", "enter"]);
    assert_eq!(a.keys("o3").unwrap(), ["down", "down", "enter"]);
    let moved = ask(seen("codex", &text("codex", "v177-hooks-prompt-2-selected")));
    assert_eq!(moved.dialog.fingerprint(), a.dialog.fingerprint());
    assert_eq!(moved.keys("o1").unwrap(), ["up", "enter"]);
    assert_eq!(moved.keys("o2").unwrap(), ["enter"]);
    assert_eq!(moved.keys("o3").unwrap(), ["down", "enter"]);
    let r = serde_json::to_value(a.request(RequestId::from("rq_3"))).unwrap();
    assert_eq!(r["kind"], "trust");
    assert!(r.get("subject").is_none());
    assert_eq!(
        r["options"],
        serde_json::json!([
            {"id": "o1", "label": "Review hooks", "kind": "open"},
            {"id": "o2", "label": "Trust all and continue", "kind": "allow_always"},
            {"id": "o3", "label": "Continue without trusting (hooks won't run)", "kind": "skip"}
        ])
    );
}

/// "Review hooks" opens Codex's hooks list before the session is bound;
/// the list and one event's hooks are asks too, answered by their keys.
/// Before: unknown (`no_input_box`; an event's hooks
/// `dialog_without_options`).
#[test]
fn codex_hooks_panel_before_binding_is_an_ask() {
    let list = ask(seen("codex", &ansi("codex", "v177-hooks-list")));
    assert_eq!((&list.kind, list.title.as_str()), (&RequestKind::Trust, "Hooks"));
    assert_eq!(list.message.as_deref(), Some("Lifecycle hooks from config and enabled plugins.\n\n3 hooks need review before they can run."));
    assert_eq!(
        offered(&list),
        [
            ("o6", "SessionStart", OptionKind::Open),
            ("o8", "UserPromptSubmit", OptionKind::Open),
            ("more", "Show more", OptionKind::Open),
            ("t", "Trust all", OptionKind::AllowAlways),
            ("esc", "Close", OptionKind::Skip),
        ]
    );
    // The cursor on SessionStart.
    assert_eq!(list.keys("o6").unwrap(), ["enter"]);
    assert_eq!(list.keys("o8").unwrap(), ["down", "down", "enter"]);
    assert_eq!(list.keys("t").unwrap(), ["t"]);
    assert_eq!(list.keys("esc").unwrap(), ["esc"]);
    // Show more is a walk ([`ScrollWalk`]), not a fixed list of keys.
    assert_eq!((list.keys("more"), list.form("more")), (None, Some(OptionAct::Scroll { down: true })));
    let r = serde_json::to_value(list.request(RequestId::from("rq_4"))).unwrap();
    assert_eq!(r["options"][0], serde_json::json!({"id": "o6", "label": "SessionStart", "kind": "open", "description": "When a new session starts"}));

    let view = ask(seen("codex", &ansi("codex", "v177-hook-view")));
    assert_eq!((&view.kind, view.title.as_str()), (&RequestKind::Trust, "PreToolUse hooks"));
    assert_eq!(view.subject.command.as_deref(), Some("./scripts/check-shell.sh"));
    assert_eq!(view.subject.paths, ["/Users/example/work/app/.codex/hooks.json"]);
    assert_eq!(
        view.message.as_deref(),
        Some("2 hooks need review before they can run.\n\nEvent PreToolUse\nMatcher Bash\nSource Project config\nMode Sync\nTimeout 5s\nTrust New hook - review required")
    );
    assert_eq!(offered(&view), [("o2", "2 Shell guard", OptionKind::Open), ("t", "Trust", OptionKind::AllowAlways), ("esc", "Back", OptionKind::Cancel)]);
    // The other hook is selected by the arrow alone (its details show).
    assert_eq!((view.keys("o2").unwrap(), view.form("o2")), (vec!["down"], Some(OptionAct::Select)));
    assert_eq!(view.keys("t").unwrap(), ["t"]);
    assert_eq!(view.keys("esc").unwrap(), ["esc"]);
    let r = serde_json::to_value(view.request(RequestId::from("rq_5"))).unwrap();
    assert_eq!(r["options"][0]["description"], "new");

    let trusted = ask(seen("codex", &ansi("codex", "v177-hook-view-trusted")));
    assert_eq!(offered(&trusted), [("esc", "Back", OptionKind::Cancel)]);
    assert_eq!(trusted.keys("esc").unwrap(), ["esc"]);
}

/// Codex's startup composer (0.172.0, about 0.4 s after the command, for up
/// to about a second before its trust prompt or its ready screen): the box
/// and its placeholder with only "? for shortcuts" under it, no status row,
/// the header saying "loading" and then the folder. Not ready yet.
#[test]
fn codex_startup_composer_is_starting() {
    let early = ansi("codex", "launch-starting");
    assert_eq!(seen("codex", &early), LaunchScreen::Starting);
    let with_folder = Screen::from_ansi(&raw("codex", "launch-starting", "ansi").replace("loading", "/Users/example/project"));
    assert_eq!(seen("codex", &with_folder), LaunchScreen::Starting);
    assert_eq!(seen("codex", &Screen::from_text(&early.plain())), LaunchScreen::Starting);
    let d = def("codex");
    let command = d.command_line(true);
    let before = Screen::from_text("\nexample@machine-a app % ");
    assert_eq!(d.read(&early, &Shell { command: &command, before: Some(&before), returned: false }), LaunchScreen::Starting);
    // The ready screen has its status row (and the agents hint) under the box.
    assert_eq!(seen("codex", &ansi("codex", "idle-empty")), READY);
    // A bound session's reader is unchanged: past the start, a box without
    // a status row (one turned off with `/statusline`) is the box.
    assert_eq!(yahui_agents::screen::codex::read(&early), yahui_agents::screen::ScreenState::Input { input: InputBox::Empty });
}

#[test]
fn codex_sign_in_needs_the_terminal() {
    assert_eq!(seen("codex", &text("codex", "launch-signed-out")), needs(LaunchReason::SignedOut, "Choose how you want to use Codex"));
    assert_eq!(seen("codex", &ansi("codex", "idle-empty")), READY);
}

// ---------------------------------------------------------------------------
// agy

#[test]
fn agy_folder_trust_offers_its_own_exit() {
    let a = ask(seen("agy", &ansi("agy", "folder-trust")));
    assert_eq!(a.kind, RequestKind::Trust);
    assert_eq!(a.title, "Accessing workspace");
    assert_eq!(a.subject.paths, ["/Users/me/work/agy"]);
    assert_eq!(
        a.message.as_deref(),
        Some("Do you trust the contents of this project?\n\nAntigravity CLI requires permission to read, edit, and execute files here.")
    );
    assert_eq!(offered(&a), [("o1", "Yes, I trust this folder", OptionKind::AllowAlways), ("o2", "No, exit", OptionKind::Decline)]);
    assert_eq!(a.keys("o1").unwrap(), ["enter"]);
    assert_eq!(a.keys("o2").unwrap(), ["down", "enter"]);
    let other = ask(seen("agy", &text("agy", "folder-trust-no-selected")));
    assert_eq!(other.keys("o2").unwrap(), ["enter"]);
    assert_eq!(other.keys("o1").unwrap(), ["up", "enter"]);
}

#[test]
fn agy_sign_in_and_first_run_need_the_terminal() {
    assert_eq!(
        seen("agy", &text("agy", "launch-signed-out")),
        needs(LaunchReason::SignedOut, "Welcome to Antigravity CLI · You are currently not signed in")
    );
    for name in ["launch-theme", "launch-data"] {
        assert_eq!(seen("agy", &text("agy", name)), LaunchScreen::NeedsTerminal { reason: LaunchReason::FirstRunSetup, detail: None }, "{name}");
    }
    assert_eq!(seen("agy", &ansi("agy", "idle-empty")), READY);
}

// ---------------------------------------------------------------------------
// pi and omp

#[test]
fn pi_folder_trust_offers_its_options_and_an_exit() {
    let a = ask(seen("pi", &text("pi", "launch-trust")));
    assert_eq!(a.kind, RequestKind::Trust);
    assert_eq!(a.title, "Trust project folder?");
    assert_eq!(a.subject.paths, ["/Users/example/project"]);
    assert!(a.message.as_deref().unwrap().starts_with("This lets pi read the folder's .pi settings"));
    assert_eq!(
        offered(&a),
        [
            ("o1", "Trust", OptionKind::AllowAlways),
            ("o2", "Trust parent folder (/Users/example/project-parent)", OptionKind::AllowAlways),
            ("o3", "Trust (this session only)", OptionKind::AllowOnce),
            ("o4", "Do not trust", OptionKind::RejectAlways),
            ("o5", "Do not trust (this session only)", OptionKind::RejectOnce),
            ("exit", "No, exit", OptionKind::Decline),
        ]
    );
    assert_eq!(a.keys("o1").unwrap(), ["enter"]);
    assert_eq!(a.keys("o4").unwrap(), ["down", "down", "down", "enter"]);
    // Out without saving a choice: "Do not trust (this session only)", then
    // Ctrl+D once its input box is up.
    assert_eq!(a.keys("exit").unwrap(), ["down", "down", "down", "down", "enter", "ctrl+d"]);
    assert_eq!(a.option("exit").unwrap().act.then, Some(Then { after: After::InputBox, key: "ctrl+d" }));
}

#[test]
fn pi_trust_words_above_its_input_box_are_no_ask() {
    // The prompt's words scrolled above pi's box (the box at the bottom).
    let trust = raw("pi", "launch-trust", "txt");
    let ready = raw("pi", "launch-no-models", "txt");
    let s = Screen::from_text(&format!("{trust}\n{ready}"));
    assert_eq!(seen("pi", &s), READY);
}

#[test]
fn pi_without_credentials_is_ready() {
    assert_eq!(seen("pi", &text("pi", "launch-no-models")), READY);
    assert_eq!(seen("pi", &ansi("pi", "idle-empty")), READY);
}

#[test]
fn omp_setup_wizard_needs_the_terminal() {
    assert_eq!(seen("omp", &text("omp", "launch-signin")), needs(LaunchReason::SignedOut, "Sign in to your providers"));
    assert_eq!(seen("omp", &text("omp", "launch-theme")), needs(LaunchReason::FirstRunSetup, "Pick a theme"));
    assert_eq!(seen("omp", &ansi("omp", "idle-empty")), READY);
}

#[test]
fn omp_update_banner_and_key_hint_are_ready() {
    // The banner between rules above the status row, the key hint at the
    // box's right edge: the box is empty.
    assert_eq!(seen("omp", &ansi("omp", "launch-update")), READY);
}

// ---------------------------------------------------------------------------
// opencode

#[test]
fn opencode_home_is_ready() {
    // No session until the first message: its home's box takes it.
    assert_eq!(seen("opencode", &ansi("opencode", "home")), READY);
    assert_eq!(seen("opencode", &ansi("opencode", "home-draft")), LaunchScreen::Ready { input: Some(InputBox::Draft) });
    // A text-only read cannot tell the placeholder from typed text.
    assert_eq!(seen("opencode", &text("opencode", "home")), LaunchScreen::Ready { input: Some(InputBox::Unreadable) });
    assert_eq!(seen("opencode", &ansi("opencode", "idle-empty")), READY);
}

/// opencode's home in a pane of another height: the box stays in the
/// middle, the version row at the bottom (the rows between are blank).
fn opencode_home_in(rows: usize, name: &str) -> Screen {
    let raw = raw("opencode", name, "ansi");
    let lines: Vec<&str> = raw.split('\n').collect();
    let bottom = lines.iter().rposition(|l| l.contains("2.4.2")).unwrap();
    let extra = rows.saturating_sub(lines.len());
    let (top, rest) = (extra / 2, extra - extra / 2);
    let mut out: Vec<&str> = vec![""; top];
    out.extend_from_slice(&lines[..bottom]);
    out.extend(std::iter::repeat_n("", rest));
    out.extend_from_slice(&lines[bottom..]);
    Screen::from_ansi(&out.join("\n"))
}

#[test]
fn opencode_home_is_ready_in_a_pane_of_any_height() {
    // Read as the source reads a launch: with the shell's screen from
    // before and the command line.
    let d = def("opencode");
    let command = d.command_line(true);
    let before = Screen::from_text("\nexample@machine-a app % ");
    let shell = Shell { command: &command, before: Some(&before), returned: false };
    for rows in [41, 50, 60, 80] {
        assert_eq!(d.read(&opencode_home_in(rows, "home"), &shell), READY, "{rows} rows");
        assert_eq!(d.read(&opencode_home_in(rows, "home-draft"), &shell), LaunchScreen::Ready { input: Some(InputBox::Draft) }, "{rows} rows");
        // A bound session's reader (after `/new`) sees the same home.
        assert_eq!(yahui_agents::screen::opencode::read(&opencode_home_in(rows, "home")), yahui_agents::screen::ScreenState::NoSession { view: "home" }, "{rows} rows");
    }
}

/// The first screen each agent takes a message on, before its session is
/// bound (pi and opencode write theirs at the first message), read as the
/// source reads a launch: its input box, empty, so `launch.send` types.
#[test]
fn every_agents_first_ready_screen_reports_its_input_box() {
    let screens = [
        ("claude", ansi("claude", "idle-empty")),
        ("codex", ansi("codex", "idle-empty")),
        ("agy", ansi("agy", "idle-empty")),
        ("pi", text("pi", "launch-no-models")),
        ("pi", ansi("pi", "idle-empty")),
        ("omp", ansi("omp", "launch-update")),
        ("opencode", ansi("opencode", "home")),
        ("opencode", opencode_home_in(60, "home")),
    ];
    let before = Screen::from_text("\nexample@machine-a app % ");
    for (kind, s) in screens {
        let d = def(kind);
        let command = d.command_line(false);
        let l = d.read(&s, &Shell { command: &command, before: Some(&before), returned: false });
        assert_eq!(l, READY, "{kind}");
    }
}

/// Every ask offers an option that grants nothing; at most one option ends
/// the agent, and that one is the decline (a hook prompt has none: it
/// skips). Each option's keys match its form: a row ends with Enter (then
/// an added exit's key), a selection is arrows only, a key is itself, a
/// scroll is a walk.
#[test]
fn every_ask_grants_nothing_on_one_option_and_ends_the_agent_on_at_most_one() {
    let asks = [
        ("claude", text("claude", "folder-trust")),
        ("claude", text("claude", "launch-bypass")),
        ("codex", ansi("codex", "v177-folder-trust")),
        ("codex", ansi("codex", "v177-hooks-prompt")),
        ("codex", text("codex", "v177-hooks-prompt-w28")),
        ("codex", ansi("codex", "v177-hooks-list")),
        ("codex", text("codex", "v177-hooks-list-scrolled")),
        ("codex", text("codex", "v177-hooks-list-w40")),
        ("codex", ansi("codex", "v177-hooks-list-trusted")),
        ("codex", ansi("codex", "v177-hook-view")),
        ("codex", text("codex", "v177-hook-view-user")),
        ("codex", ansi("codex", "v177-hook-view-trusted")),
        ("agy", ansi("agy", "folder-trust")),
        ("pi", text("pi", "launch-trust")),
    ];
    let grants_nothing = |k: &OptionKind| matches!(k, OptionKind::Decline | OptionKind::RejectOnce | OptionKind::RejectAlways | OptionKind::Skip | OptionKind::Cancel);
    for (kind, s) in asks {
        let a = ask(seen(kind, &s));
        let title = a.title.as_str();
        assert!(a.options.iter().any(|o| grants_nothing(&o.kind)), "{kind} {title}");
        let ends = |o: &LaunchOption| a.dialog.options[o.act.choose].ends_agent || o.act.then.is_some();
        assert!(a.options.iter().filter(|o| ends(o)).count() <= 1, "{kind} {title}");
        for o in &a.options {
            assert_eq!(ends(o), o.kind == OptionKind::Decline, "{kind} {title} {}: only the decline leaves", o.id);
            let keys = a.keys(&o.id);
            match a.form(&o.id).unwrap() {
                OptionAct::Row => {
                    let k = keys.unwrap();
                    let confirm = k.len() - usize::from(o.act.then.is_some());
                    assert_eq!(k[..confirm].last(), Some(&"enter"), "{kind} {title} {}", o.id);
                }
                OptionAct::Select => assert!(keys.is_some_and(|k| !k.is_empty() && k.iter().all(|k| ["up", "down"].contains(k))), "{kind} {title} {}", o.id),
                OptionAct::Key(k) => assert_eq!(keys, Some(vec![k]), "{kind} {title}"),
                OptionAct::Scroll { .. } => assert_eq!(keys, None, "{kind} {title}"),
            }
        }
    }
}

/// Codex's hooks list as it draws itself (0.177.4): eight event rows from
/// `top`, `↑`/`↓` marking rows out of view, the cursor on `cursor`;
/// `events`: each event's hooks to review.
fn hooks_list(events: &[(&str, usize)], top: usize, cursor: usize) -> Screen {
    let review: usize = events.iter().map(|e| e.1).sum();
    let mut lines = vec![String::new(); 25];
    lines[1] = "  >_ OpenAI Codex (v0.177.4)".into();
    lines[2] = "     /Users/example/work/app".into();
    lines.push("  Hooks".into());
    lines.push("  Lifecycle hooks from config and enabled plugins.".into());
    lines.push(String::new());
    lines.push(format!("  ⚠ {review} hooks need review before they can run."));
    lines.push(String::new());
    lines.push("  Event                 Installed   Active      Review      Description".into());
    lines.push(if top > 0 { "↑" } else { "" }.into());
    for (i, (name, n)) in events.iter().enumerate().skip(top).take(8) {
        let mark = if i == cursor { "› " } else { "  " };
        lines.push(format!("{mark}{name:<22}{n:<12}{:<12}{n:<12}When it happens", 0));
    }
    lines.push(if top + 8 < events.len() { "↓" } else { "" }.into());
    lines.push(String::new());
    lines.push("  t trust all · enter review · esc close".into());
    Screen::from_text(&lines.join("\n"))
}

/// Runs a scroll walk against [`hooks_list`]: each ↓/↑ moves the cursor,
/// and the list scrolls one row as the cursor passes its edge. The arrows
/// pressed, the last move, and the rows in view at the end.
fn scroll(events: &[(&str, usize)], mut top: usize, mut cursor: usize, down: bool) -> (usize, Move, usize) {
    let first = match codex::read(&hooks_list(events, top, cursor)) {
        ScreenState::Dialog { dialog } => dialog,
        other => panic!("not a dialog: {other:?}"),
    };
    let id = if down { "more" } else { "earlier" };
    assert!(first.options.iter().enumerate().any(|(i, o)| o.id(i) == id && !o.hidden), "{id} not offered");
    let mut walk = ScrollWalk::new(&first, down);
    let mut pressed = 0;
    loop {
        match walk.next(&codex::read(&hooks_list(events, top, cursor))) {
            Move::Keys(k) => {
                assert_eq!(k, [if down { "down" } else { "up" }]);
                pressed += 1;
                if down {
                    cursor = (cursor + 1).min(events.len() - 1);
                    top = top.max((cursor + 1).saturating_sub(8));
                } else {
                    cursor = cursor.saturating_sub(1);
                    top = top.min(cursor);
                }
            }
            m => return (pressed, m, top),
        }
    }
}

#[test]
fn scroll_walk_stops_at_the_next_row_to_review_or_the_end() {
    let names = [
        "PreToolUse",
        "PermissionRequest",
        "PostToolUse",
        "PreCompact",
        "PostCompact",
        "SessionStart",
        "SessionEnd",
        "UserPromptSubmit",
        "SubagentStart",
        "SubagentStop",
        "Stop",
        "Interrupt",
    ];
    let with = |review: &[usize]| names.iter().enumerate().map(|(i, n)| (*n, usize::from(review.contains(&i)))).collect::<Vec<_>>();
    // Stop (row 11) below the fold: ↓ until it is in view.
    let below = with(&[5, 7, 10]);
    assert_eq!(scroll(&below, 0, 5, true), (5, Move::Done, 3));
    // The hook not in view is above: ↓ to the list's end (↓ gone), or ↑
    // until PreToolUse is in view.
    let above = with(&[0, 5]);
    assert_eq!(scroll(&above, 2, 5, true), (6, Move::Done, 4));
    assert_eq!(scroll(&above, 2, 5, false), (5, Move::Done, 0));

    let start = match codex::read(&hooks_list(&below, 0, 5)) {
        ScreenState::Dialog { dialog } => dialog,
        other => panic!("not a dialog: {other:?}"),
    };
    // The screen as it was before the press: again, then the walk's reason.
    let mut w = ScrollWalk::new(&start, true);
    assert_eq!(w.next(&codex::read(&hooks_list(&below, 0, 5))), Move::Keys(vec!["down"]));
    assert_eq!(w.next(&codex::read(&hooks_list(&below, 0, 5))), Move::Again);
    assert_eq!(w.stalled().0, NotSentReason::SelectionNotConfirmed);
    // Another view, or none: stop.
    assert!(matches!(w.next(&codex::read(&ansi("codex", "v177-hook-view"))), Move::Stop(NotSentReason::RequestChanged, _)));
    assert!(matches!(w.next(&codex::read(&ansi("codex", "idle-empty"))), Move::Stop(NotSentReason::RequestGone, _)));
    // A list that moves without ever showing more: at most MAX presses.
    let mut w = ScrollWalk::new(&start, true);
    let mut pressed = 0;
    let last = loop {
        match w.next(&codex::read(&hooks_list(&below, 0, 5 + pressed % 2))) {
            Move::Keys(_) => pressed += 1,
            m => break m,
        }
    };
    assert_eq!((pressed, last), (ScrollWalk::MAX, Move::Done));
}

// ---------------------------------------------------------------------------
// The shell

const PROMPT: &str = "example@machine-a app %";

fn shell_screen(rows: &[&str]) -> Screen {
    Screen::from_text(&rows.join("\n"))
}

fn launch_read(kind: &str, before: &Screen, now: &Screen, returned: bool) -> LaunchScreen {
    let d = def(kind);
    let command = d.command_line(false);
    d.read(now, &Shell { command: &command, before: Some(before), returned })
}

#[test]
fn not_found_in_zsh_bash_and_fish() {
    let cases = [
        ("example@machine-a app %", "zsh: command not found: claude"),
        ("bash-3.2$", "bash: claude: command not found"),
        ("example@machine-a ~/s/app>", "fish: Unknown command: claude"),
        ("example@machine-a:~/app$", "-bash: claude: command not found"),
    ];
    let command = def("claude").command_line(false);
    for (prompt, line) in cases {
        let before = shell_screen(&["Last login: Mon Dec  7 09:00:00 on ttys001", &format!("{prompt} ")]);
        let now = shell_screen(&["Last login: Mon Dec  7 09:00:00 on ttys001", &format!("{prompt} {command}"), line, &format!("{prompt} ")]);
        assert_eq!(launch_read("claude", &before, &now, false), needs(LaunchReason::CommandNotFound, line), "{prompt}");
    }
}

#[test]
fn a_command_line_with_nothing_after_it_is_starting() {
    let before = shell_screen(&["", &format!("{PROMPT} ")]);
    assert_eq!(launch_read("claude", &before, &before, false), LaunchScreen::Starting, "not typed yet");
    let d = def("claude");
    let command = d.command_line(true);
    let typed = shell_screen(&["", &format!("{PROMPT} {command}")]);
    assert_eq!(d.read(&typed, &Shell { command: &command, before: Some(&before), returned: false }), LaunchScreen::Starting);
    assert_eq!(launch_read("claude", &before, &Screen::from_text(""), false), LaunchScreen::Starting, "blank");
    // Without the screen from before, the command line as the last row.
    assert_eq!(d.read(&typed, &Shell { command: &command, before: None, returned: false }), LaunchScreen::Starting);
    // Something else nobody knows is not starting.
    let other = shell_screen(&["", &format!("{PROMPT} {command}"), "Fetching the latest release…"]);
    assert!(matches!(d.read(&other, &Shell { command: &command, before: Some(&before), returned: false }), LaunchScreen::Unknown { .. }));
}

#[test]
fn older_lines_on_the_screen_never_end_a_launch() {
    // A failed launch earlier in the same shell, then its prompt: the screen
    // before this launch.
    let command = def("claude").command_line(false);
    let old = [&format!("{PROMPT} {command}") as &str, "zsh: command not found: claude"];
    let before = shell_screen(&[old[0], old[1], &format!("{PROMPT} ")]);
    // Read before the command line shows (Herdr typed it, the shell has
    // not echoed it yet): nothing changed.
    assert_eq!(launch_read("claude", &before, &before, false), LaunchScreen::Starting);
    // Echoed: still starting, the old line is above the command line.
    let typed = shell_screen(&[old[0], old[1], &format!("{PROMPT} {command}")]);
    assert_eq!(launch_read("claude", &before, &typed, false), LaunchScreen::Starting);
    // Half echoed.
    let half = shell_screen(&[old[0], old[1], &format!("{PROMPT} cla")]);
    assert!(!matches!(launch_read("claude", &before, &half, false), LaunchScreen::NeedsTerminal { .. }));
    // The same launch failed twice before: the rows repeat with the scroll's
    // period.
    let p = format!("{PROMPT} ");
    let twice = shell_screen(&[old[0], old[1], old[0], old[1], &p]);
    assert_eq!(launch_read("claude", &twice, &twice, false), LaunchScreen::Starting);
    // An earlier exit and its prompt likewise.
    let before2 = shell_screen(&[&format!("{PROMPT} {command}"), "Goodbye!", &format!("{PROMPT} ")]);
    assert_eq!(launch_read("claude", &before2, &before2, false), LaunchScreen::Starting);
    // A real failure after them is still seen.
    let now = shell_screen(&[old[0], old[1], old[0], old[1], &format!("{PROMPT} {command}"), old[1], &p]);
    assert_eq!(launch_read("claude", &twice, &now, false), needs(LaunchReason::CommandNotFound, old[1]));
}

#[test]
fn the_prompt_back_after_the_command_line_is_an_exit() {
    let before = shell_screen(&["", &format!("{PROMPT} ")]);
    let d = def("codex");
    let command = d.command_line(false);
    let now = shell_screen(&[
        "",
        &format!("{PROMPT} {command}"),
        "To continue this session, run codex resume 0199aaaa-bbbb-cccc-dddd-eeeeffff0000",
        &format!("{PROMPT} "),
    ]);
    assert_eq!(
        d.read(&now, &Shell { command: &command, before: Some(&before), returned: false }),
        needs(LaunchReason::AgentExited, "To continue this session, run codex resume 0199aaaa-bbbb-cccc-dddd-eeeeffff0000")
    );
    // The TUI gave the screen back as it was: the prompt right under the
    // command line, nothing to quote.
    let bare = shell_screen(&["", &format!("{PROMPT} {command}"), &format!("{PROMPT} ")]);
    assert_eq!(d.read(&bare, &Shell { command: &command, before: Some(&before), returned: false }), LaunchScreen::NeedsTerminal { reason: LaunchReason::AgentExited, detail: None });
}

#[test]
fn a_right_prompt_and_a_scrolled_screen_still_line_up() {
    // zsh's right prompt (a clock) changes; the screen scrolled by two rows
    // while the agent ran inline.
    let command = def("claude").command_line(false);
    let before = shell_screen(&["row a", "row b", "row c", &format!("{PROMPT}                                   09:00")]);
    let now = shell_screen(&[
        "row c",
        &format!("{PROMPT} {command}                            09:00"),
        "Session ended.",
        "",
        &format!("{PROMPT}                                   09:05"),
    ]);
    assert_eq!(launch_read("claude", &before, &now, false), needs(LaunchReason::AgentExited, "Session ended."));
}

#[test]
fn a_command_line_wrapped_onto_the_next_row_counts() {
    let long = "example@machine-a ~/work/clients/northwind/quarterly-reports/summary-builder %";
    let d = def("codex");
    let command = d.command_line(true);
    let line = format!("{long} {command}");
    let (a, b) = line.split_at(100);
    let before = shell_screen(&["", &format!("{long} ")]);
    let now = shell_screen(&["", a, b, "zsh: command not found: codex", &format!("{long} ")]);
    assert_eq!(d.read(&now, &Shell { command: &command, before: Some(&before), returned: false }), needs(LaunchReason::CommandNotFound, "zsh: command not found: codex"));
}

#[test]
fn a_command_line_wrapped_over_several_rows_counts() {
    // A narrow pane: the terminal breaks the line every 30 cells, inside a
    // word or on a space (a row's last spaces are not read).
    let rows = |line: &str| -> Vec<String> { line.chars().collect::<Vec<_>>().chunks(30).map(|c| c.iter().collect::<String>().trim_end().to_owned()).collect() };
    let p = format!("{PROMPT} ");
    let before = shell_screen(&["", &p]);
    for kind in ["claude", "codex", "agy", "opencode", "pi", "omp"] {
        let d = def(kind);
        let command = d.command_line(true);
        let line = rows(&format!("{PROMPT} {command}"));
        let read = |after: &[&str]| {
            let mut v: Vec<&str> = vec![""];
            v.extend(line.iter().map(String::as_str));
            v.extend_from_slice(after);
            d.read(&shell_screen(&v), &Shell { command: &command, before: Some(&before), returned: false })
        };
        let missing = format!("zsh: command not found: {}", d.executable);
        assert_eq!(read(&[&missing, &p]), needs(LaunchReason::CommandNotFound, &missing), "{kind}: {} rows", line.len());
        assert_eq!(read(&[]), LaunchScreen::Starting, "{kind}: the command line is the last thing");
        assert_eq!(read(&["", "Session ended.", &p]), needs(LaunchReason::AgentExited, "Session ended."), "{kind}");
    }
}

#[test]
fn a_one_character_prompt_is_left_to_the_foreground_process() {
    // "❯" alone is also an agent's input row: the screen does not end the
    // launch; the backend's foreground process does.
    let before = shell_screen(&["~/src/app on main", "❯ "]);
    let now = shell_screen(&["~/src/app on main", "❯ pi", "", "~/src/app on main", "❯ "]);
    assert!(!matches!(launch_read("pi", &before, &now, false), LaunchScreen::NeedsTerminal { .. }));
    assert_eq!(launch_read("pi", &before, &now, true), LaunchScreen::NeedsTerminal { reason: LaunchReason::AgentExited, detail: None });
}

#[test]
fn the_shell_back_in_the_foreground_ends_the_launch_whatever_the_screen() {
    let before = shell_screen(&["", &format!("{PROMPT} ")]);
    // The agent's last screen is still drawn.
    let now = ansi("pi", "idle-empty");
    assert_eq!(launch_read("pi", &before, &now, false), READY);
    assert_eq!(launch_read("pi", &before, &now, true), LaunchScreen::NeedsTerminal { reason: LaunchReason::AgentExited, detail: None });
}

#[test]
fn without_the_screen_from_before_only_the_foreground_ends_a_launch() {
    let d = def("claude");
    let command = d.command_line(false);
    let now = shell_screen(&[&format!("{PROMPT} {command}"), "zsh: command not found: claude", &format!("{PROMPT} ")]);
    let l = d.read(&now, &Shell { command: &command, before: None, returned: false });
    assert!(!matches!(l, LaunchScreen::NeedsTerminal { .. }), "{l:?}");
}

#[test]
fn an_agent_screen_after_the_command_line_is_read_by_the_agent() {
    // Claude Code draws inline under the command line.
    let before = shell_screen(&["$ xxxx=/xxxxx/xxxxxx/xxxxxxxx/xxxxxxxx/xxxxx/xxxxxxx/xxxxx/xxxxx-xxx/xxxx-xxxxxx/xxxx/xxxxxx xxxx xxxx /xxxxx/xxxxxx/xx", "xxxxxx/xxxxxxxx/xxxxx/xxxxxxx/xxxxx/xxxxx-xxx/xxx/xxxxxxx/xxx/xxxx-xxxxxx/xxxxx.xx xxxxxx"]);
    let l = launch_read("claude", &before, &text("claude", "folder-trust"), false);
    assert!(matches!(l, LaunchScreen::Ask(ref a) if a.kind == RequestKind::Trust), "{l:?}");
    let l = launch_read("claude", &shell_screen(&[PROMPT]), &text("claude", "launch-signed-out"), false);
    assert_eq!(l, needs(LaunchReason::SignedOut, "Select login method:"));
}

#[test]
fn an_unknown_screen_names_its_most_prominent_line() {
    let rule = "─".repeat(100);
    let s = Screen::from_text(&format!("{PROMPT} claude\n\n{rule}\n Something new to say\n\n Some text under it\n"));
    let l = seen("claude", &s);
    assert_eq!(l, LaunchScreen::Unknown { why: "no_input_box", detail: Some("Something new to say".into()) });
}

#[test]
fn an_earlier_runs_screen_above_the_command_line_is_not_the_agents() {
    // An earlier run's sign-in choice left on the screen (Claude Code,
    // Codex and agy draw inline), then the prompt: the screen before this
    // launch. The agent's readers search the whole screen; they read only
    // the rows under the command line just typed. Before: `signed_out` from
    // the old rows while the new run draws its banner.
    let p = format!("{PROMPT} ");
    for (kind, old) in [
        ("claude", ["Select login method:", "  1. Claude account with subscription", "  2. Anthropic Console account"]),
        ("codex", ["  Sign in to continue", "  › 1. Sign in with ChatGPT", "    2. Sign in with Device Code"]),
        ("agy", ["You are currently not signed in.", "Select login method", "  Google account"]),
    ] {
        let command = def(kind).command_line(false);
        let before = shell_screen(&[old[0], old[1], old[2], "", &p]);
        let now = shell_screen(&[old[0], old[1], old[2], "", &format!("{PROMPT} {command}"), "", "  Welcome back", ""]);
        let read = launch_read(kind, &before, &now, false);
        assert!(!matches!(read, LaunchScreen::NeedsTerminal { .. }), "{kind}: {read:?}");
        // Drawn under the command line, the same screen is read.
        let fresh = shell_screen(&[&format!("{PROMPT} {command}"), old[0], old[1], old[2]]);
        let before = shell_screen(&[&p]);
        assert!(matches!(launch_read(kind, &before, &fresh, false), LaunchScreen::NeedsTerminal { reason: LaunchReason::SignedOut, .. }), "{kind}");
    }
}
