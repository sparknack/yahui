//! Reads saved terminal screens with an agent's screen reader and its
//! startup reader, and prints one JSON line per screen: the state the
//! reader gives (`input_empty`, `draft`, `menu`, `dialog`, …), what it
//! names beyond that, the menu or dialog kind, the startup reader's word,
//! and the screen's shape (`screen::shape`: its bottom rows as structure).
//! No screen text is printed.
//!
//!   cargo run -q -p yahui-agents --example read_screen -- KIND [--text] [FILE...]
//!
//! KIND is an agent kind (`claude`, `codex`, `pi`, `omp`, `opencode`,
//! `agy`). A screen is an ANSI read (Herdr's `pane read --format ansi`)
//! unless `--text` is given or the file ends in `.txt`. With no FILE, one
//! screen is read from stdin.

use std::io::Read;
use yahui_agents::agents::AGENTS;
use yahui_agents::launch::LaunchScreen;
use yahui_agents::screen::{shape, InputBox, Screen, ScreenState};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(kind) = args.first() else {
        eprintln!("usage: read_screen KIND [--text] [FILE...]");
        std::process::exit(2);
    };
    let Some(def) = AGENTS.iter().find(|d| d.kind == kind) else {
        eprintln!("unknown agent kind {kind:?}");
        std::process::exit(2);
    };
    let text = args.iter().any(|a| a == "--text");
    let files: Vec<&String> = args[1..].iter().filter(|a| *a != "--text").collect();
    if files.is_empty() {
        let mut s = String::new();
        std::io::stdin().read_to_string(&mut s).expect("stdin");
        println!("{}", read(def, &s, !text, "-"));
    }
    for f in files {
        let s = std::fs::read_to_string(f).unwrap_or_else(|e| panic!("{f}: {e}"));
        println!("{}", read(def, &s, !text && !f.ends_with(".txt"), f));
    }
}

fn read(def: &yahui_agents::agents::AgentDef, raw: &str, ansi: bool, file: &str) -> serde_json::Value {
    let screen = if ansi { Screen::from_ansi(raw) } else { Screen::from_text(raw) };
    let state = def.screen.map(|r| r(&screen));
    let launch = def.launch.map(|l| (l.screen)(&screen));
    serde_json::json!({
        "file": file,
        "kind": def.kind,
        "state": state.as_ref().map_or("no_reader", ScreenState::word),
        "why": state.as_ref().map_or("", ScreenState::why),
        "detail": state.as_ref().map(detail),
        "launch": launch.as_ref().map(launch_word),
        "launch_why": launch.as_ref().and_then(launch_why),
        "shape": shape::describe(&screen),
    })
}

/// The menu or dialog kind, as the protocol words them.
fn detail(s: &ScreenState) -> serde_json::Value {
    match s {
        ScreenState::Menu { menu, .. } => serde_json::to_value(menu).unwrap_or_default(),
        ScreenState::Dialog { dialog } => serde_json::to_value(dialog.kind).unwrap_or_default(),
        _ => serde_json::Value::Null,
    }
}

fn launch_word(l: &LaunchScreen) -> &'static str {
    match l {
        LaunchScreen::Starting => "starting",
        LaunchScreen::Ready { input: Some(InputBox::Empty) } => "ready",
        LaunchScreen::Ready { input: Some(InputBox::Draft) } => "ready_draft",
        LaunchScreen::Ready { input: Some(InputBox::Unreadable) } => "ready_unreadable",
        LaunchScreen::Ready { input: None } => "menu_open",
        LaunchScreen::Ask(_) => "asking",
        LaunchScreen::Pass { .. } => "pass",
        LaunchScreen::NeedsTerminal { .. } => "needs_terminal",
        LaunchScreen::Unknown { .. } => "unknown",
    }
}

fn launch_why(l: &LaunchScreen) -> Option<&'static str> {
    match l {
        LaunchScreen::Pass { why, .. } | LaunchScreen::Unknown { why, .. } => Some(why),
        _ => None,
    }
}
