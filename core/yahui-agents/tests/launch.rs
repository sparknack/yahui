//! Starting an agent in a shell (docs/03-agents/03.03 §2.2): each agent's
//! startup screens → what the launch shows, the answer to each ask → the
//! keys pressed, and the shell's own lines (not found, prompt back) in
//! zsh, bash and fish. The `launch-*` screens are written down by hand in
//! the shapes observed in test sessions (Claude Code 2.1.332, Codex 0.170,
//! agy 1.5.25, pi 1.6.1, omp 18.22.2, opencode 2.4.2): titles, option
//! labels, button rows and key hints as observed, the rest in our words.
//! `omp/launch-update.ansi` is the omp capture `idle-empty` with its banner
//! written out and the key hint added at the box's right edge in the
//! observed colours. The other screens are the captures `tests/screens.rs`
//! reads.

use std::path::Path;
use yahui_agents::agents;
use yahui_agents::launch::*;
use yahui_agents::screen::{InputBox, Screen};
use yahui_protocol::agent::{LaunchReason, OptionKind, RequestId, RequestKind};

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
    assert_eq!(a.kind, RequestKind::FolderTrust);
    assert_eq!(a.title, "Accessing workspace");
    assert_eq!(a.paths, ["/Users/user/work/demo"]);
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
    assert_eq!(r["kind"], "folder_trust");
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
    assert!(a.paths.is_empty());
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

#[test]
fn codex_folder_trust_gets_an_exit_back_then_ctrl_c() {
    let a = ask(seen("codex", &text("codex", "folder-trust")));
    assert_eq!(a.kind, RequestKind::FolderTrust);
    assert_eq!(a.title, "Folder access");
    assert_eq!(a.paths, ["/Users/example/Projects/clients/northwind/quarterly-reports/summary-builder/untrusted"]);
    assert!(a.message.as_deref().unwrap().starts_with("Trust this folder? Codex can read, edit, and run files here"));
    // "Back to Agent Command Center" leaves for Codex's session list: not
    // offered. The exit Yahui adds is last.
    assert_eq!(offered(&a), [("o1", "Trust and continue", OptionKind::AllowAlways), ("exit", "No, exit", OptionKind::Decline)]);
    assert!(a.option("o2").is_none());
    assert_eq!(a.keys("o1").unwrap(), ["enter"]);
    assert_eq!(a.keys("exit").unwrap(), ["down", "enter", "ctrl+c"]);
    let exit = a.option("exit").unwrap();
    assert_eq!(exit.act, Act { choose: 1, then: Some(Then { after: After::DialogGone, key: "ctrl+c" }) });
    let r = serde_json::to_value(a.request(RequestId::from("rq_2"))).unwrap();
    assert_eq!(r["options"][1], serde_json::json!({"id": "exit", "label": "No, exit", "kind": "decline"}));
}

#[test]
fn codex_trust_without_a_way_back_is_no_ask() {
    // Without the option that leads out, nothing would end Codex: Yahui
    // does not offer the ask (the user acts in the terminal).
    let raw = raw("codex", "folder-trust", "txt").replace("2. Back to Agent Command Center", "2. Quit");
    let l = seen("codex", &Screen::from_text(&raw));
    assert!(matches!(l, LaunchScreen::Unknown { why: "no_way_out", .. }), "{l:?}");
}

#[test]
fn codex_update_menu_is_passed_with_esc() {
    assert_eq!(seen("codex", &text("codex", "launch-update")), LaunchScreen::Pass { keys: &["esc"], why: "update_prompt" });
    // The trust prompt's last row also starts with "enter continue".
    assert!(matches!(seen("codex", &text("codex", "folder-trust")), LaunchScreen::Ask(_)));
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
    assert_eq!(a.kind, RequestKind::FolderTrust);
    assert_eq!(a.title, "Accessing workspace");
    assert_eq!(a.paths, ["/Users/me/work/agy"]);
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
    assert_eq!(a.kind, RequestKind::FolderTrust);
    assert_eq!(a.title, "Trust project folder?");
    assert_eq!(a.paths, ["/Users/example/project"]);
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

#[test]
fn every_ask_has_exactly_one_decline() {
    let asks = [
        ("claude", text("claude", "folder-trust")),
        ("claude", text("claude", "launch-bypass")),
        ("codex", text("codex", "folder-trust")),
        ("codex", text("codex", "folder-trust-80")),
        ("agy", ansi("agy", "folder-trust")),
        ("pi", text("pi", "launch-trust")),
    ];
    for (kind, s) in asks {
        let a = ask(seen(kind, &s));
        assert_eq!(a.options.iter().filter(|o| o.kind == OptionKind::Decline).count(), 1, "{kind}");
        for o in &a.options {
            assert!(a.keys(&o.id).is_some_and(|k| k.last() != Some(&"down")), "{kind} {}", o.id);
            assert!(!a.dialog.options[o.act.choose].ends_agent || o.kind == OptionKind::Decline, "{kind}: only the way out leaves");
        }
    }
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
    assert!(matches!(l, LaunchScreen::Ask(ref a) if a.kind == RequestKind::FolderTrust), "{l:?}");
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
