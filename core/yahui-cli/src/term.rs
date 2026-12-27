//! `yahui term …`: terminal views for scripts and tests.
//!
//! ```text
//! yahui --hubs F term screen <machine> (--tab ID|LABEL | --terminal ID) [--session S]
//!       [--cols N --rows N] [--theme light|dark] [--wait-text STR]
//! yahui --hubs F term run <machine> (--tab …|--terminal ID) [--into ID]
//!       [--type TEXT] [--key NAME]... [--paste TEXT] [--wait-text STR]
//! yahui --hubs F term script <machine> (--tab …|--terminal ID) [--into ID] <FILE|->
//! yahui --hubs F term watch <machine> (--tab …|--terminal ID) [--screens-ms N]
//! ```
//!
//! `term watch` keeps one view open for `--timeout` seconds (0: until
//! killed) and prints one JSON line per thing that happens to it, each with
//! `at_ms` (milliseconds since the command started):
//!
//! | line | when |
//! | --- | --- |
//! | `{"type":"opened", view_id, hub, mode, tab_id, members}` | the view is open |
//! | `{"type":"members", tab_id, members}` | membership (or a member's size) changed |
//! | `{"type":"reset", source_epoch}` | every screen was cleared (new epoch) |
//! | `{"type":"recovered", view_id, hub, reason, count}` | the library reopened the view by itself (after an overflow, a route move, a lost connection); members and screens follow |
//! | `{"type":"state", connected, code}` | the native connection went down / came back |
//! | `{"type":"screens", screens}` | screens changed (at most every `--screens-ms`, and once before the view ends) |
//! | `{"type":"output", frame}` | with `--frames`: every output event as received (base64 `data`) |
//! | `{"type":"event", event}` | any other event (effects, input mode), as debug text |
//! | `{"type":"closed", code, message}` | the view ended for a final reason (target gone, forbidden, recovery failed); exit status 1 |
//! | `{"type":"end", reason: "timeout"}` | the watch time is over; the view is closed, exit status 0 |
//!
//! A failure to open prints `{"ok": false, "error": …}` as the other commands do.
//!
//! Each command opens ONE view through the machine's selected route, does
//! its work, prints JSON on stdout and closes the view. `--timeout` (global)
//! bounds every wait. On failure the output is `{"ok": false, "error": {code,
//! message}, ...}` with the screens as they were, and the exit status is 1.
//!
//! The input terminal is `--into`, else the `--terminal` target, else the
//! view's first member. Input is mode-appropriate: semantic events in a
//! rendered view, bytes encoded by the terminal's screen in a stream view.
//!
//! # Script language
//!
//! One command per line; blank lines and lines starting with `#` are
//! ignored. TEXT arguments are the rest of the line with the escapes `\n`,
//! `\r`, `\t`, `\e` (ESC), `\\` and `\xHH`.
//!
//! | command | meaning |
//! | --- | --- |
//! | `type TEXT` | types TEXT (a newline is Enter) |
//! | `key NAME...` | presses keys: `enter esc tab backspace up down left right home end pageup pagedown insert delete ctrl-X` or one character |
//! | `paste TEXT` | pastes TEXT (bracketed when the program asked for it) |
//! | `resize COLS ROWS` | resizes the view |
//! | `terminal ID\|#N` | sends further input to that member (by id or 0-based index) |
//! | `wait-text TEXT` | waits until the input terminal's screen shows TEXT |
//! | `wait-absent TEXT` | waits until the input terminal's screen no longer shows TEXT |
//! | `wait-size COLS ROWS` | waits until the input terminal's screen has that size |
//! | `expect-absent TEXT` | fails if the input terminal's screen shows TEXT now |
//! | `sleep-ms N` | sleeps; only meant to precede `expect-absent` |
//! | `screen` | prints the screens (and the current members with their sizes) as one JSON line: `{"screen": {...}, "members": [...]}` |
//!
//! At the end `{"ok": true, "steps": N, ...screens}` is printed.

use clap::{Args, Subcommand};
use serde_json::{json, Value};
use std::process::ExitCode;
use std::time::Duration;
use yahui_client::terminal::screens_json;
use yahui_client::{
    Client, Key, NotReady, Target, View, ViewError, ViewEvent, ViewOptions, ViewSize,
};
use yahui_protocol::catalog::CatalogState;
use yahui_protocol::terminal::Theme;
use yahui_protocol::{MachineId, TabId, TerminalId};

#[derive(Args, Clone)]
pub struct ViewArgs {
    /// Machine id, name, Herdr name or label.
    machine: String,
    /// Tab to view: id, or label (with --session when labels repeat).
    #[arg(long, conflicts_with = "terminal")]
    tab: Option<String>,
    /// Terminal to view (id).
    #[arg(long)]
    terminal: Option<String>,
    /// Runtime that scopes a tab label: id, `<backend>/<session>`, or a
    /// unique session name or backend kind.
    #[arg(long)]
    session: Option<String>,
    #[arg(long, default_value_t = 80)]
    cols: u16,
    #[arg(long, default_value_t = 24)]
    rows: u16,
    /// The view's theme, given with the open like the size.
    #[arg(long, default_value = "light", value_parser = ["light", "dark"])]
    theme: String,
    /// Terminal that receives input (default: --terminal, else the first member).
    #[arg(long)]
    into: Option<String>,
    /// Bytes of untaken appended output this client keeps for the view
    /// before it drops them and reopens the view (default: the library's).
    #[arg(long)]
    max_queued_bytes: Option<usize>,
}

#[derive(Subcommand)]
pub enum TermCmd {
    /// Opens a view, waits, prints its screens.
    Screen {
        #[command(flatten)]
        view: ViewArgs,
        /// Wait until some screen shows this text.
        #[arg(long)]
        wait_text: Option<String>,
    },
    /// Types into one terminal and waits for text.
    Run {
        #[command(flatten)]
        view: ViewArgs,
        /// Text to type (a newline is Enter).
        #[arg(long = "type")]
        text: Option<String>,
        /// Keys to press after the text, in order.
        #[arg(long = "key")]
        keys: Vec<String>,
        /// Text to paste after the keys.
        #[arg(long)]
        paste: Option<String>,
        /// Wait until the input terminal shows this text.
        #[arg(long)]
        wait_text: Option<String>,
    },
    /// Keeps a view open and prints its events as JSON lines (see the module docs).
    Watch {
        #[command(flatten)]
        view: ViewArgs,
        /// Minimum time between two `screens` lines.
        #[arg(long, default_value_t = 200)]
        screens_ms: u64,
        /// Also print every output event as it arrived (`{"type":"output",
        /// "frame": {...}}`, the wire's `output` event with base64 data).
        #[arg(long)]
        frames: bool,
    },
    /// Runs a script over one view (see the module docs).
    Script {
        #[command(flatten)]
        view: ViewArgs,
        /// Script file, or `-` for stdin.
        file: String,
    },
}

/// A failure with a code, printed as JSON.
struct Fail {
    code: String,
    message: String,
}

impl Fail {
    fn new(code: &str, message: impl Into<String>) -> Fail {
        Fail {
            code: code.to_owned(),
            message: message.into(),
        }
    }
}

impl From<ViewError> for Fail {
    fn from(e: ViewError) -> Fail {
        let code = match &e {
            ViewError::Timeout(_) => "timeout".to_owned(),
            ViewError::NoRoute(_) => "no_route".to_owned(),
            ViewError::Invalid(_) => "invalid_input".to_owned(),
            ViewError::NotReady { reason, .. } => match reason {
                NotReady::Reconnecting | NotReady::NoFrame => "native_not_ready".to_owned(),
                other => other.as_str().to_owned(),
            },
            ViewError::OutcomeUnknown(_) => "outcome_unknown".to_owned(),
            other => other.code().unwrap_or_else(|| "error".to_owned()),
        };
        Fail {
            code,
            message: e.to_string(),
        }
    }
}

fn print(v: &Value) {
    println!("{}", serde_json::to_string(v).expect("serializes"));
}

fn view_json(v: &View) -> Value {
    json!({
        "machine_id": v.machine(),
        "view_id": v.view_id(),
        "hub": v.hub(),
        "mode": v.mode(),
        "tab_id": v.tab_id(),
        "members": v.members(),
        "screens": screens_json(v),
    })
}

fn with(mut base: Value, extra: Value) -> Value {
    if let (Some(b), Some(e)) = (base.as_object_mut(), extra.as_object()) {
        for (k, x) in e {
            b.insert(k.clone(), x.clone());
        }
    }
    base
}

fn find_tab(s: &CatalogState, want: &str, session: Option<&str>) -> Result<TabId, Fail> {
    if let Some(t) = s.tab(want) {
        return Ok(t.id.clone());
    }
    let rt = match session {
        Some(spec) => Some(
            yahui_client::runtime::find(s, spec)
                .map_err(|e| {
                    let code = if e.contains("ambiguous") {
                        "ambiguous"
                    } else {
                        "not_found"
                    };
                    Fail::new(code, e)
                })?
                .id,
        ),
        None => None,
    };
    let matches: Vec<TabId> = s
        .tabs()
        .filter(|t| t.label == want)
        .filter(|t| {
            rt.as_ref().is_none_or(|rt| {
                s.workspace(t.workspace_id.as_str())
                    .is_some_and(|w| &w.runtime_id == rt)
            })
        })
        .map(|t| t.id.clone())
        .collect();
    match matches.len() {
        1 => Ok(matches[0].clone()),
        0 => Err(Fail::new("not_found", format!("no tab {want}"))),
        n => Err(Fail::new(
            "ambiguous",
            format!("{n} tabs are labelled {want}; give --session or the tab id"),
        )),
    }
}

async fn open(client: &Client, a: &ViewArgs, timeout: Duration) -> Result<View, Fail> {
    let m: MachineId = client
        .wait_for(timeout, |c| c.resolve_machine(&a.machine))
        .await
        .ok_or_else(|| Fail::new("not_found", format!("no machine {}", a.machine)))?;
    client.watch_catalog(&m);
    let target = match (&a.tab, &a.terminal) {
        (Some(t), None) => {
            // A tab created just before may reach this client's catalog a
            // moment later: wait for it (an ambiguous label fails at once).
            let found = client
                .wait_for(timeout, |c| {
                    let state = c.catalog(&m).filter(|v| !v.stale)?.state;
                    match find_tab(&state, t, a.session.as_deref()) {
                        Ok(id) => Some(Ok(id)),
                        Err(f) if f.code == "not_found" => None,
                        Err(f) => Some(Err(f)),
                    }
                })
                .await
                .ok_or_else(|| Fail::new("not_found", format!("no tab {t} in time")))?;
            Target::Tab(found?)
        }
        (None, Some(t)) => Target::Terminal(TerminalId::from(t.as_str())),
        _ => return Err(Fail::new("usage", "give --tab or --terminal")),
    };
    let mut opts = ViewOptions::default();
    if let Some(n) = a.max_queued_bytes {
        opts.max_queued_bytes = n;
    }
    Ok(client
        .open_view_with(&m, target, ViewSize::new(a.cols, a.rows), theme(&a.theme), timeout, opts)
        .await?)
}

/// `--theme`: plain light or dark default colours.
fn theme(appearance: &str) -> Theme {
    let (foreground, background) = match appearance {
        "dark" => ("#c5c8c6", "#1d1f21"),
        _ => ("#24292f", "#ffffff"),
    };
    Theme {
        appearance: appearance.into(),
        foreground: foreground.into(),
        background: background.into(),
        palette: Vec::new(),
    }
}

/// The terminal that receives input. A backend may announce the members
/// only with the view's first event, so this waits for them.
async fn input_terminal(v: &mut View, a: &ViewArgs, timeout: Duration) -> Result<TerminalId, Fail> {
    if let Some(t) = a.into.as_ref().or(a.terminal.as_ref()) {
        return Ok(TerminalId::from(t.as_str()));
    }
    v.wait_until(timeout, "a terminal in the view", |v| {
        !v.members().is_empty()
    })
    .await?;
    Ok(v.members()[0].terminal_id.clone())
}

async fn ready_all(v: &mut View, timeout: Duration) -> Result<(), Fail> {
    v.wait_until(timeout, "a terminal in the view", |v| {
        !v.members().is_empty()
    })
    .await?;
    let ids: Vec<String> = v
        .members()
        .iter()
        .map(|m| m.terminal_id.0.clone())
        .collect();
    for t in ids {
        v.wait_ready(&t, timeout).await?;
    }
    Ok(())
}

pub async fn run(client: &Client, cmd: TermCmd, timeout: Duration) -> ExitCode {
    let start = std::time::Instant::now();
    let a = match &cmd {
        TermCmd::Screen { view, .. }
        | TermCmd::Run { view, .. }
        | TermCmd::Script { view, .. }
        | TermCmd::Watch { view, .. } => view.clone(),
    };
    // A watch may run forever (`--timeout 0`); opening is still bounded.
    let open_timeout = match (&cmd, timeout.is_zero()) {
        (TermCmd::Watch { .. }, true) => Duration::from_secs(15),
        _ => timeout,
    };
    let mut v = match open(client, &a, open_timeout).await {
        Ok(v) => v,
        Err(f) => {
            print(&json!({"ok": false, "error": {"code": f.code, "message": f.message}}));
            eprintln!("yahui: {}", f.message);
            return ExitCode::from(1);
        }
    };
    if let TermCmd::Watch {
        screens_ms, frames, ..
    } = cmd
    {
        return watch(v, timeout, Duration::from_millis(screens_ms), frames, start).await;
    }
    let outcome = match cmd {
        TermCmd::Watch { .. } => unreachable!(),
        TermCmd::Screen { wait_text, .. } => screen(&mut v, wait_text, timeout).await,
        TermCmd::Run {
            text,
            keys,
            paste,
            wait_text,
            ..
        } => run_input(&mut v, &a, text, keys, paste, wait_text, timeout).await,
        TermCmd::Script { file, .. } => script(&mut v, &a, &file, timeout).await,
    };
    v.drain();
    let code = match outcome {
        Ok(extra) => {
            print(&with(with(json!({"ok": true}), extra), view_json(&v)));
            ExitCode::SUCCESS
        }
        Err((f, extra)) => {
            eprintln!("yahui: {}", f.message);
            print(&with(
                with(
                    json!({"ok": false, "error": {"code": f.code, "message": f.message}}),
                    extra,
                ),
                view_json(&v),
            ));
            ExitCode::from(1)
        }
    };
    let _ = tokio::time::timeout(Duration::from_secs(3), v.close()).await;
    code
}

type Outcome = Result<Value, (Fail, Value)>;

/// One `term watch` line for an event; `None` for output (shown through
/// `screens` lines instead).
pub fn watch_line(e: &ViewEvent) -> Option<Value> {
    Some(match e {
        ViewEvent::Members { tab_id, terminals } => {
            json!({"type": "members", "tab_id": tab_id, "members": terminals})
        }
        ViewEvent::Reset {
            source_epoch,
            reopened: false,
        } => json!({"type": "reset", "source_epoch": source_epoch}),
        // `recovered` lines are made by the watch loop (they need the view).
        ViewEvent::Reset { reopened: true, .. } => return None,
        ViewEvent::InputFailed { item, error } => {
            json!({"type": "input_failed", "item": item, "error": error.to_string()})
        }
        ViewEvent::State { connected, code } => {
            json!({"type": "state", "connected": connected, "code": code})
        }
        ViewEvent::Closed { code, message } => {
            json!({"type": "closed", "code": code, "message": message})
        }
        ViewEvent::Output(_) => return None,
        other => json!({"type": "event", "event": format!("{other:?}")}),
    })
}

async fn watch(
    mut v: View,
    timeout: Duration,
    every: Duration,
    frames: bool,
    start: std::time::Instant,
) -> ExitCode {
    let at = || start.elapsed().as_millis() as u64;
    let stamp = |mut l: Value| {
        l["at_ms"] = json!(at());
        l
    };
    let mut opened = with(json!({"type": "opened"}), view_json(&v));
    if let Some(o) = opened.as_object_mut() {
        o.remove("screens");
    }
    print(&stamp(opened));
    let deadline = (!timeout.is_zero()).then(|| tokio::time::Instant::now() + timeout);
    let mut dirty = false;
    let mut last_screens: Option<tokio::time::Instant> = None;
    loop {
        let now = tokio::time::Instant::now();
        if deadline.is_some_and(|d| now >= d) {
            break;
        }
        // Wake up for the deadline, or to flush screens that are due.
        let mut wait = deadline.map_or(Duration::from_secs(3600), |d| d - now);
        if dirty {
            let due = last_screens.map_or(now, |t| t + every);
            wait = wait.min(due.saturating_duration_since(now));
        }
        let ev = if wait.is_zero() {
            None
        } else {
            v.next_event(wait).await
        };
        let mut closed = false;
        if let Some(e) = ev {
            if let ViewEvent::Output(o) = &e {
                dirty = true;
                if frames {
                    print(&stamp(json!({"type": "output", "frame": o})));
                }
            }
            if matches!(e, ViewEvent::Closed { .. }) {
                closed = true;
                if dirty {
                    print(&stamp(
                        json!({"type": "screens", "screens": screens_json(&v)}),
                    ));
                    dirty = false;
                }
            }
            if let ViewEvent::Reset { reopened: true, .. } = &e {
                let r = v.recoveries();
                print(&stamp(json!({"type": "recovered", "view_id": v.view_id(),
                    "hub": v.hub(), "reason": r.last_reason, "count": r.count})));
            }
            if let Some(l) = watch_line(&e) {
                print(&stamp(l));
            }
        }
        if closed {
            return ExitCode::from(1);
        }
        let now = tokio::time::Instant::now();
        if dirty && last_screens.is_none_or(|t| now >= t + every) {
            print(&stamp(
                json!({"type": "screens", "screens": screens_json(&v)}),
            ));
            dirty = false;
            last_screens = Some(now);
        }
        if v.closed().is_some() && !closed {
            // Ended without a Closed event left to take.
            let (code, message) = v.closed().unwrap();
            print(&stamp(
                json!({"type": "closed", "code": code, "message": message}),
            ));
            return ExitCode::from(1);
        }
    }
    v.drain();
    if dirty {
        print(&stamp(
            json!({"type": "screens", "screens": screens_json(&v)}),
        ));
    }
    print(&stamp(json!({"type": "end", "reason": "timeout"})));
    let _ = tokio::time::timeout(Duration::from_secs(3), v.close()).await;
    ExitCode::SUCCESS
}

async fn screen(v: &mut View, wait_text: Option<String>, timeout: Duration) -> Outcome {
    let r = match wait_text {
        Some(t) => v.wait_text(None, &t, timeout).await.map_err(Fail::from),
        None => ready_all(v, timeout).await,
    };
    r.map(|_| json!({})).map_err(|f| (f, json!({})))
}

async fn run_input(
    v: &mut View,
    a: &ViewArgs,
    text: Option<String>,
    keys: Vec<String>,
    paste: Option<String>,
    wait_text: Option<String>,
    timeout: Duration,
) -> Outcome {
    let r: Result<(), Fail> = async {
        let t = input_terminal(v, a, timeout).await?;
        v.wait_ready(t.as_str(), timeout).await?;
        if let Some(text) = text {
            v.type_text(&t, &text).await?;
        }
        for k in keys {
            let key =
                Key::parse(&k).ok_or_else(|| Fail::new("usage", format!("unknown key {k}")))?;
            v.key(&t, &key).await?;
        }
        if let Some(p) = paste {
            v.paste(&t, &p).await?;
        }
        if let Some(w) = wait_text {
            v.wait_text(Some(t.as_str()), &w, timeout).await?;
        }
        Ok(())
    }
    .await;
    r.map(|_| json!({})).map_err(|f| (f, json!({})))
}

/// Unescapes `\n \r \t \e \\ \xHH`.
pub fn unescape(s: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some('e') => out.push('\x1b'),
            Some('\\') => out.push('\\'),
            Some('x') => {
                let h: String = it.by_ref().take(2).collect();
                let b = u8::from_str_radix(&h, 16).map_err(|_| format!("bad escape \\x{h}"))?;
                out.push(b as char);
            }
            Some(o) => return Err(format!("unknown escape \\{o}")),
            None => return Err("trailing backslash".into()),
        }
    }
    Ok(out)
}

/// One parsed script line.
#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    Type(String),
    Key(Vec<Key>),
    Paste(String),
    Resize(u16, u16),
    Terminal(String),
    WaitText(String),
    WaitAbsent(String),
    WaitSize(u16, u16),
    ExpectAbsent(String),
    SleepMs(u64),
    Screen,
}

/// Parses a script; errors name the line (1-based).
pub fn parse_script(src: &str) -> Result<Vec<(usize, Step)>, String> {
    let mut steps = Vec::new();
    for (i, raw) in src.lines().enumerate() {
        let n = i + 1;
        let line = raw.trim_start();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (cmd, rest) = match line.split_once(char::is_whitespace) {
            Some((c, r)) => (c, r),
            None => (line, ""),
        };
        let err = |m: &str| format!("line {n}: {m}: {raw}");
        let text = || unescape(rest).map_err(|e| err(&e));
        let nums = |k: usize| -> Result<Vec<u64>, String> {
            let v: Vec<u64> = rest
                .split_whitespace()
                .map(|x| x.parse::<u64>())
                .collect::<Result<_, _>>()
                .map_err(|_| err("expected numbers"))?;
            if v.len() != k {
                return Err(err(&format!("expected {k} numbers")));
            }
            Ok(v)
        };
        let size = || -> Result<(u16, u16), String> {
            let v = nums(2)?;
            let c = u16::try_from(v[0]).map_err(|_| err("cols out of range"))?;
            let r = u16::try_from(v[1]).map_err(|_| err("rows out of range"))?;
            Ok((c, r))
        };
        let step = match cmd {
            "type" => Step::Type(text()?),
            "paste" => Step::Paste(text()?),
            "key" => {
                let keys: Option<Vec<Key>> = rest.split_whitespace().map(Key::parse).collect();
                match keys {
                    Some(k) if !k.is_empty() => Step::Key(k),
                    _ => return Err(err("unknown or missing key")),
                }
            }
            "resize" => {
                let (c, r) = size()?;
                Step::Resize(c, r)
            }
            "wait-size" => {
                let (c, r) = size()?;
                Step::WaitSize(c, r)
            }
            "terminal" => {
                let t = rest.trim();
                if t.is_empty() {
                    return Err(err("missing terminal"));
                }
                Step::Terminal(t.to_owned())
            }
            "wait-text" => {
                let t = text()?;
                if t.is_empty() {
                    return Err(err("missing text"));
                }
                Step::WaitText(t)
            }
            "wait-absent" => {
                let t = text()?;
                if t.is_empty() {
                    return Err(err("missing text"));
                }
                Step::WaitAbsent(t)
            }
            "expect-absent" => {
                let t = text()?;
                if t.is_empty() {
                    return Err(err("missing text"));
                }
                Step::ExpectAbsent(t)
            }
            "sleep-ms" => Step::SleepMs(nums(1)?[0]),
            "screen" => Step::Screen,
            _ => return Err(err("unknown command")),
        };
        steps.push((n, step));
    }
    Ok(steps)
}

async fn script(v: &mut View, a: &ViewArgs, file: &str, timeout: Duration) -> Outcome {
    let src = if file == "-" {
        let mut s = String::new();
        std::io::Read::read_to_string(&mut std::io::stdin(), &mut s)
            .map_err(|e| (Fail::new("usage", format!("stdin: {e}")), json!({})))?;
        s
    } else {
        std::fs::read_to_string(file)
            .map_err(|e| (Fail::new("usage", format!("{file}: {e}")), json!({})))?
    };
    let steps = parse_script(&src).map_err(|e| (Fail::new("usage", e), json!({})))?;
    let mut t = input_terminal(v, a, timeout)
        .await
        .map_err(|f| (f, json!({"line": 0})))?;
    if let Err(e) = v.wait_ready(t.as_str(), timeout).await {
        return Err((Fail::from(e), json!({"line": 0})));
    }
    for (n, step) in &steps {
        let r = run_step(v, &mut t, step, timeout).await;
        if let Err(f) = r {
            return Err((f, json!({"line": n, "step": format!("{step:?}")})));
        }
    }
    Ok(json!({"steps": steps.len()}))
}

async fn run_step(
    v: &mut View,
    t: &mut TerminalId,
    step: &Step,
    timeout: Duration,
) -> Result<(), Fail> {
    let screen_text =
        |v: &View, t: &TerminalId| v.screen(t.as_str()).map(|s| s.text()).unwrap_or_default();
    match step {
        Step::Type(s) => v.type_text(t, s).await?,
        Step::Paste(s) => v.paste(t, s).await?,
        Step::Key(keys) => {
            for k in keys {
                v.key(t, k).await?;
            }
        }
        Step::Resize(c, r) => v.resize(*c, *r, Vec::new()).await?,
        Step::Terminal(id) => {
            let next = match id.strip_prefix('#') {
                Some(i) => {
                    let i: usize = i
                        .parse()
                        .map_err(|_| Fail::new("usage", format!("bad index {id}")))?;
                    v.members()
                        .get(i)
                        .map(|m| m.terminal_id.clone())
                        .ok_or_else(|| Fail::new("not_found", format!("no member {id}")))?
                }
                None => TerminalId::from(id.as_str()),
            };
            *t = next;
            v.wait_ready(t.as_str(), timeout).await?;
        }
        Step::WaitText(s) => v.wait_text(Some(t.as_str()), s, timeout).await?,
        Step::WaitAbsent(s) => {
            let what = format!("{s:?} to disappear");
            let tt = t.clone();
            v.wait_until(timeout, &what, |v| {
                v.screen(tt.as_str())
                    .is_some_and(|x| !x.text().contains(s.as_str()))
            })
            .await?
        }
        Step::WaitSize(c, r) => {
            let what = format!("size {c}x{r}");
            let tt = t.clone();
            v.wait_until(timeout, &what, |v| {
                v.screen(tt.as_str()).is_some_and(|s| s.size() == (*c, *r))
            })
            .await?
        }
        Step::ExpectAbsent(s) => {
            v.drain();
            if screen_text(v, t).contains(s.as_str()) {
                return Err(Fail::new(
                    "unexpected_text",
                    format!("{s:?} is on the screen"),
                ));
            }
        }
        Step::SleepMs(ms) => tokio::time::sleep(Duration::from_millis(*ms)).await,
        Step::Screen => {
            v.drain();
            print(&json!({"screen": screens_json(v), "members": v.members()}));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scripts_parse() {
        let s = "# a comment\n\ntype echo hi\\n\nkey esc ctrl-w enter\npaste a\\tb\nresize 100 30\n\
                 wait-text hi\nwait-size 100 30\nexpect-absent nope\nsleep-ms 50\nscreen\nterminal #1\n\
                 wait-absent gone\n";
        let steps: Vec<Step> = parse_script(s).unwrap().into_iter().map(|x| x.1).collect();
        assert_eq!(
            steps,
            vec![
                Step::Type("echo hi\n".into()),
                Step::Key(vec![Key::Esc, Key::Ctrl('w'), Key::Enter]),
                Step::Paste("a\tb".into()),
                Step::Resize(100, 30),
                Step::WaitText("hi".into()),
                Step::WaitSize(100, 30),
                Step::ExpectAbsent("nope".into()),
                Step::SleepMs(50),
                Step::Screen,
                Step::Terminal("#1".into()),
                Step::WaitAbsent("gone".into()),
            ]
        );
        assert!(parse_script("frobnicate\n").unwrap_err().contains("line 1"));
        assert!(parse_script("type ok\nkey nope\n")
            .unwrap_err()
            .contains("line 2"));
        assert!(parse_script("resize 1\n").is_err());
        assert!(parse_script("wait-text\n").is_err());
        assert_eq!(unescape("\\e[A\\x41\\\\").unwrap(), "\x1b[AA\\");
        assert!(unescape("\\q").is_err());
    }
}
