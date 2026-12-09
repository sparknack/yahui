//! Typing into an agent's terminal (agent intents) through herdr-core's own
//! agent input: `terminal.send` (paste, bracketed when the program asked
//! for it, then Enter after a pause; waits for a person's unsent draft and
//! for quiet; refuses a `blocked` program) and `terminal.keys` (named keys
//! encoded for the program's current keyboard mode). One call, never
//! retried.
//!
//! What herdr-core does not give (compared with Herdr): it detects no agent
//! and does not check that the terminal's foreground program is the agent
//! (the source's fresh binding proof is the only check), and its submit key
//! is fixed to Enter unless a template says otherwise.
//!
//! Starting an agent ([`launch`]) is the same `terminal.send` of the
//! agent's command line into the terminal's shell: herdr-core has no agent
//! start of its own.

use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use yahui_protocol::{ApiError, ApiErrorCode, Retry};
use yahui_source::backend::{AgentInput, LaunchLine};

/// `terminal.send` waits for a person's draft (at most 60 s since their
/// last key) or ~3 s of quiet before it types; past this the answer is
/// treated as lost.
const SEND_TIMEOUT: Duration = Duration::from_secs(75);

fn refusal(code: ApiErrorCode, reason: &str, core_kind: &str, message: &str) -> ApiError {
    let mut d = Map::new();
    d.insert("reason".into(), Value::String(reason.into()));
    if !core_kind.is_empty() {
        d.insert("backend_kind".into(), Value::String(core_kind.into()));
    }
    ApiError::new(code, message, Retry::UserAction).with_details(d)
}

/// What a failed `terminal.send` / `terminal.keys` means: the core's
/// validation kinds come before anything is typed (refusals); a lost or
/// cancelled call may have typed (`outcome_unknown`).
pub fn map_input_error(e: &hc_client::Error) -> ApiError {
    match e {
        hc_client::Error::Rpc(r) => match r.kind.as_str() {
            "blocked" => refusal(ApiErrorCode::AgentBlocked, "at_terminal_prompt", &r.kind, &r.message),
            "not_found" | "finished" => refusal(ApiErrorCode::BindingChanged, "binding_changed", &r.kind, &r.message),
            "unavailable" | "machine_unknown" => refusal(ApiErrorCode::RuntimeOffline, "offline", &r.kind, &r.message),
            "invalid_params" | "config" => refusal(ApiErrorCode::CommandNotSupported, "not_supported", &r.kind, &r.message),
            _ => {
                let mut d = Map::new();
                d.insert("backend_kind".into(), Value::String(r.kind.clone()));
                ApiError::new(ApiErrorCode::OutcomeUnknown, format!("herdr-core: {}", r.message), Retry::Never).with_details(d)
            }
        },
        other => ApiError::new(
            ApiErrorCode::OutcomeUnknown,
            format!("herdr-core did not confirm the input: {other}"),
            Retry::Never,
        ),
    }
}

/// The method and params of one delivery to the terminal `address` (`t7`).
pub fn request(address: &str, input: &AgentInput) -> Result<(&'static str, Value), ApiError> {
    Ok(match input {
        AgentInput::Prompt { text, submit_key } if *submit_key == "enter" => {
            ("terminal.send", json!({"terminal": address, "text": text}))
        }
        AgentInput::Prompt { .. } => {
            return Err(refusal(
                ApiErrorCode::CommandNotSupported,
                "not_supported",
                "",
                "herdr-core submits a prompt with enter only",
            ))
        }
        AgentInput::Key { key } => ("terminal.keys", json!({"terminal": address, "keys": [key]})),
        // herdr-core has no paste without Enter (`terminal.send` always
        // submits, `terminal.keys` presses named keys): the runtime does not
        // list `agent.paste`, so the source keeps image paths in the text.
        AgentInput::Paste { .. } => {
            return Err(refusal(
                ApiErrorCode::CommandNotSupported,
                "not_supported",
                "",
                "herdr-core cannot paste without submitting",
            ))
        }
        // Nor write literal text without submitting (`terminal.keys` names
        // keys, not text): a picker's search is not typed there.
        AgentInput::Text { .. } => {
            return Err(refusal(
                ApiErrorCode::CommandNotSupported,
                "not_supported",
                "",
                "herdr-core cannot type text without submitting",
            ))
        }
    })
}

/// Types `input` into the terminal `address` of the core behind `backend`.
pub async fn deliver(backend: Option<hc_backend::Backend>, address: &str, input: AgentInput) -> Result<(), ApiError> {
    let offline = || refusal(ApiErrorCode::RuntimeOffline, "offline", "", "herdr-core is not reachable");
    let client = backend.ok_or_else(offline)?.client().map_err(|_| offline())?;
    let (method, params) = request(address, &input)?;
    match tokio::time::timeout(SEND_TIMEOUT, client.call_raw(method, params)).await {
        Ok(Ok(_)) => Ok(()),
        Ok(Err(e)) => Err(map_input_error(&e)),
        Err(_) => Err(ApiError::new(
            ApiErrorCode::OutcomeUnknown,
            format!("herdr-core did not answer {method} in time"),
            Retry::Never,
        )),
    }
}

/// How often a terminal whose shell is not in front yet is looked at again.
const LAUNCH_RETRY: Duration = Duration::from_millis(200);

/// Whether the terminal's own program is in its foreground and is a shell:
/// the shell a terminal starts with, at its prompt (or still reading its
/// startup files), not running a program. `None`: not a live terminal.
pub fn shell_in_front(t: &hc_backend::terminals::Record) -> Option<bool> {
    if !hc_backend::terminals::is_live(t) {
        return None;
    }
    Some(match (&t.foreground, t.pid) {
        (Some(f), Some(pid)) => i64::from(f.pid) == i64::from(pid) && yahui_agents::launch::is_shell(&f.name),
        _ => false,
    })
}

/// Starts an agent in the shell of the terminal `address`: once the shell
/// is in front ([`shell_in_front`], asked again every [`LAUNCH_RETRY`]
/// until `deadline`, then refused `terminal_busy`), the command line is
/// typed with `terminal.send` (pasted, then Enter), once.
pub async fn launch(b: &hc_backend::Backend, address: &str, line: &LaunchLine, deadline: Instant) -> Result<(), ApiError> {
    use yahui_protocol::agent::LaunchRefusal;
    loop {
        let front = b.snapshot().terminals.get(address).and_then(shell_in_front);
        match front {
            Some(true) => break,
            None => {
                return Err(ApiError::new(
                    ApiErrorCode::TargetStale,
                    format!("herdr-core has no live terminal {address}"),
                    Retry::AfterResync,
                ))
            }
            Some(false) if Instant::now() + LAUNCH_RETRY < deadline => tokio::time::sleep(LAUNCH_RETRY).await,
            Some(false) => {
                let busy = LaunchRefusal::TerminalBusy;
                return Err(refusal(busy.code(), &busy.word(), "", "a program other than the shell is in the terminal's foreground"));
            }
        }
    }
    deliver(Some(b.clone()), address, AgentInput::Prompt { text: line.command.clone(), submit_key: "enter" }).await
}

/// The visible screen of the terminal `address` (`terminal.read` with no
/// history lines: the screen rows as text; herdr-core gives no styles).
pub async fn read_screen(backend: Option<hc_backend::Backend>, address: &str) -> Result<yahui_source::backend::ScreenText, ApiError> {
    let offline = || refusal(ApiErrorCode::RuntimeOffline, "offline", "", "herdr-core is not reachable");
    let client = backend.ok_or_else(offline)?.client().map_err(|_| offline())?;
    let r = tokio::time::timeout(Duration::from_secs(5), client.call_raw("terminal.read", json!({"terminal": address, "lines": 0})))
        .await
        .map_err(|_| ApiError::new(ApiErrorCode::ReaderUnavailable, "herdr-core did not answer terminal.read in time", Retry::Safe))?
        .map_err(|e| ApiError::new(ApiErrorCode::ReaderUnavailable, format!("herdr-core: {e}"), Retry::Safe))?;
    let text = r.get("text").and_then(Value::as_str).unwrap_or_default().to_owned();
    Ok(yahui_source::backend::ScreenText { text, ansi: false })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rpc(kind: &str) -> hc_client::Error {
        hc_client::Error::Rpc(hc_client::RpcError::new(kind, "m", "h"))
    }

    #[test]
    fn requests_and_error_meanings() {
        let (m, p) = request("t7", &AgentInput::Prompt { text: "a\nb".into(), submit_key: "enter" }).unwrap();
        assert_eq!((m, p), ("terminal.send", json!({"terminal": "t7", "text": "a\nb"})));
        let (m, p) = request("t7", &AgentInput::Key { key: "esc" }).unwrap();
        assert_eq!((m, p), ("terminal.keys", json!({"terminal": "t7", "keys": ["esc"]})));
        assert!(request("t7", &AgentInput::Prompt { text: "x".into(), submit_key: "tab" }).is_err());
        assert!(request("t7", &AgentInput::Paste { text: "/a.png".into() }).is_err());
        assert!(request("t7", &AgentInput::Text { text: "luna".into() }).is_err());
        let reason = |e: ApiError| e.details.unwrap()["reason"].as_str().unwrap().to_owned();
        assert_eq!(reason(map_input_error(&rpc("blocked"))), "at_terminal_prompt");
        assert_eq!(reason(map_input_error(&rpc("finished"))), "binding_changed");
        assert_eq!(map_input_error(&rpc("cancelled")).code.as_str(), "outcome_unknown");
        assert_eq!(map_input_error(&hc_client::Error::Closed).code.as_str(), "outcome_unknown");
    }

    fn record(pid: Option<u32>, foreground: Option<(i32, &str)>, state: &str) -> hc_backend::terminals::Record {
        let mut v = json!({
            "address": "t7", "argv": ["zsh"], "cols": 80, "rows": 24, "created_ms": 1,
            "cwd": "/home/u", "labels": {}, "pid": pid, "screen": "exact", "state": state
        });
        if let Some((pid, name)) = foreground {
            v["foreground"] = json!({"pid": pid, "name": name, "argv": [name], "cwd": "/home/u"});
        }
        serde_json::from_value(v).unwrap()
    }

    /// A launch types only into the terminal's own shell at the front.
    #[test]
    fn the_shell_must_be_in_front() {
        assert_eq!(shell_in_front(&record(Some(10), Some((10, "zsh")), "live")), Some(true));
        assert_eq!(shell_in_front(&record(Some(10), Some((10, "-bash")), "live")), Some(true));
        // Another program in front (a job of the shell, or the terminal's own program is not a shell).
        assert_eq!(shell_in_front(&record(Some(10), Some((42, "vim")), "live")), Some(false));
        assert_eq!(shell_in_front(&record(Some(10), Some((10, "python3")), "live")), Some(false));
        assert_eq!(shell_in_front(&record(Some(10), None, "live")), Some(false));
        assert_eq!(shell_in_front(&record(Some(10), Some((10, "zsh")), "finished")), None);
    }
}
