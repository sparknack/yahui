//! How Yahui types into an agent's terminal: the per-agent input facts
//! (which key submits, which key stops a turn, whether the TUI takes a paste
//! whole, which leading characters run the agent's own commands), the rules
//! a prompt's text must pass, and the bytes a delivery writes.
//!
//! A prompt is delivered the way a person pastes text and presses Enter:
//! one paste (bracketed when the TUI turned bracketed paste on, so its line
//! breaks stay in the input box), a pause, then the submit key. For an agent
//! whose TUI turns a paste of one image path into a real image attachment
//! ([`AttachmentDef::image_pastes`], Codex), each attached image is first
//! pasted on its own, then the text, then the submit key once
//! ([`encode_prompt_with_images`]). A stop is the agent's documented stop
//! key, pressed once. Nothing else is ever typed: no clearing of the input
//! box, no retries, no keys the user did not ask for.
//!
//! Backends deliver through their own terminal input APIs (Herdr
//! `agent.prompt` / `agent.send_keys`, herdr-core `terminal.send` /
//! `terminal.keys`), which encode the same way as [`encode_prompt`] and
//! [`encode_key`]; those two functions are the reference the fake backend
//! and the tests use.

use std::time::Duration;
use yahui_protocol::agent::{TextRefusal, PROMPT_MAX_BYTES};

/// The input facts of one agent's TUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputDef {
    /// The key that submits the input box (a logical key name as Herdr and
    /// herdr-core spell them).
    pub submit_key: &'static str,
    /// The key that stops the running turn. Never one that ends the
    /// process.
    pub stop_key: &'static str,
    /// How often the stop key is pressed (opencode arms its interrupt with
    /// the first Esc and stops with a second one), [`STOP_REPEAT_GAP`]
    /// apart.
    pub stop_presses: u8,
    /// The TUI turns bracketed paste on, so a pasted line break stays in
    /// the box instead of submitting it.
    pub bracketed_paste: bool,
    /// A first non-blank character that makes the TUI run one of its own
    /// commands instead of sending a message, when followed by a command
    /// name (`/clear`) or anything (`!ls`, see [`CommandPrefix`]). Such
    /// text is typed as written (what the user types is sent as typed, as
    /// in the terminal); only a command that ends the agent is refused.
    pub command_prefixes: &'static [CommandPrefix],
    /// The agent's built-in commands; a typed one that ends the agent
    /// process is refused (`exits_agent`).
    pub commands: Option<&'static crate::commands::Table>,
    /// Enter while the slash menu is open runs the menu's highlighted row,
    /// a fuzzy match that need not be what was typed (agy 1.5.18: `/usage`
    /// highlighted a user skill). A command typed without arguments then
    /// gets one trailing space, which closes the menu, so Enter runs the
    /// command as written (observed: `/help ` and `/quota ` ran those).
    /// Not after a command that opens a picker for `setting.set`
    /// ([`prepare_picker_command`]).
    pub space_after_bare_command: bool,
    /// How a prompt names attached files; `None`: nothing can be attached.
    pub attachments: Option<&'static AttachmentDef>,
    /// The agent's own gesture that sends a message it holds (queued until
    /// the turn ends) before the turn ends instead (agy: at its next
    /// opening; Claude Code: at once; `agent.steer`). `None`: no such gesture, or none Yahui uses.
    pub steer_key: Option<&'static str>,
    /// The agent's own gesture that takes held messages back into its input
    /// box (`agent.edit_queued`). `None`: no such gesture, or
    /// none Yahui uses.
    pub take_back_key: Option<&'static str>,
    /// Keys that empty the input box after a take-back without touching the
    /// turn, pressed as a round until the screen shows the box empty (each
    /// round clears one line).
    pub clear_keys: &'static [&'static str],
}

/// How an agent takes files attached to a prompt
/// (docs/01-overview/01.07-attachments.md, the per-agent table).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentDef {
    pub syntax: AttachmentSyntax,
    /// Accepted MIME types (`*/*`: any file; the agent reads a path with
    /// its own tools).
    pub mime_types: &'static [&'static str],
    /// Where the syntax comes from: `observed` (seen on the real agent),
    /// `docs` (the agent's public documentation or source), `default`
    /// (nothing special confirmed: plain paths).
    pub evidence: &'static str,
    /// The image types the TUI attaches as a real image when a paste is
    /// exactly one such file's path (by extension, and the content must be
    /// that format: see [`pastes_as_image`]). Each such attachment is
    /// pasted on its own before the text; every other attachment stays a
    /// path in the text. Empty: every attachment is a path in the text.
    pub image_pastes: &'static [&'static str],
}

/// How attached files are written into the prompt's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachmentSyntax {
    /// The absolute paths after the user's text: a blank line, then one
    /// path per line, written as they are (a path per line is unambiguous
    /// to a model, spaces and quotes included; nothing is shell-quoted
    /// because no TUI here parses the paths of a multi-line paste). For an
    /// agent whose input takes one line only, the paths follow the text on
    /// the same line, separated by a space; a path with white space or a
    /// quote is then written in double quotes (a `"` inside as `\"`).
    PathLines,
}

const PATH_LINES_FACTS: AttachmentDef = AttachmentDef {
    syntax: AttachmentSyntax::PathLines,
    mime_types: &[yahui_protocol::attachment::ANY_TYPE],
    evidence: "default",
    image_pastes: &[],
};

/// Plain paths, any file (pi, omp, opencode, agy): nothing special is
/// confirmed for these TUIs, and the agent reads a path in the message with
/// its own tools. `@` is never written: it opens the file pickers of
/// Claude Code, Codex, pi, omp, opencode and agy.
pub static PATH_LINES: AttachmentDef = PATH_LINES_FACTS;

/// Claude Code: plain paths, from its documentation (common workflows,
/// images: "Provide an image path to Claude. E.g., 'Analyze this image:
/// /path/to/your/image.png'"). Its TUI also takes an image path inside a
/// paste of text and paths as an image (observed): the record
/// puts `[Image #N]` before the text, drops the path and carries the image;
/// other paths stay text the model reads with its tools. No separate image
/// pastes.
pub static CLAUDE_ATTACHMENTS: AttachmentDef = AttachmentDef {
    evidence: "docs",
    ..PATH_LINES_FACTS
};

/// Codex: images as real image attachments, other files as paths. Its
/// composer (codex-rs `tui/src/bottom_pane/chat_composer/paste_input.rs`,
/// public source) attaches an image when the whole paste is one path
/// (trimmed, one shell word: `clipboard_paste::normalize_pasted_path`) of
/// a file its `image` crate decodes by the extension's format (the TUI
/// enables png, jpeg, gif, webp), 2 to 1000 characters, and puts
/// `[Image #N] ` in the box; a paste with text stays text. Observed on
/// Codex 0.170 (docs/01-overview/01.07-attachments.md, "Verification"): a
/// paste of one image path became `[Image #1]` and the model saw the image
/// without a tool call. Other files stay paths the model reads with
/// its tools.
pub static CODEX_ATTACHMENTS: AttachmentDef = AttachmentDef {
    evidence: "observed",
    image_pastes: CODEX_IMAGE_TYPES,
    ..PATH_LINES_FACTS
};

/// The formats Codex's TUI decodes from a pasted path (its `image`
/// dependency's features: jpeg, png, gif, webp).
const CODEX_IMAGE_TYPES: &[&str] = &["image/png", "image/jpeg", "image/gif", "image/webp"];

/// The longest image paste Codex checks for a path (its
/// `LARGE_PASTE_CHAR_THRESHOLD`; a longer paste becomes a placeholder).
pub const IMAGE_PASTE_MAX_CHARS: usize = 1000;

/// The image format a file's first bytes show (PNG, JPEG, GIF, WebP), as
/// a MIME type.
pub fn sniff_image(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if head.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if head.len() >= 12 && head.starts_with(b"RIFF") && &head[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// How many first bytes [`sniff_image`] needs.
pub const SNIFF_BYTES: usize = 12;

/// Whether the attachment at `path`, whose content starts with `head`, is
/// delivered as a paste of its own that the TUI makes an image attachment:
/// the agent takes image pastes of the type the path's extension names
/// (the TUI decodes by the extension), the content is that format, and the
/// paste is short enough for the TUI to check it.
pub fn pastes_as_image(def: &AttachmentDef, path: &str, head: &[u8]) -> bool {
    let Some(ext) = yahui_protocol::attachment::mime_from_name(path) else {
        return false;
    };
    def.image_pastes.contains(&ext)
        && sniff_image(head) == Some(ext)
        && image_paste_text(path).chars().count() <= IMAGE_PASTE_MAX_CHARS
}

/// The paste that names one image: the path as it is, or in single quotes
/// when it holds anything a shell would split or unquote (Codex reads the
/// paste as one shell word: `/a/Screen Shot 1.png` would be two). A `'`
/// inside is written `'\''`.
pub fn image_paste_text(path: &str) -> String {
    let plain = path
        .chars()
        .all(|c| c.is_alphanumeric() || "/._-+,@%:=~".contains(c));
    if plain && !path.is_empty() {
        path.to_owned()
    } else {
        format!("'{}'", path.replace('\'', "'\\''"))
    }
}

/// A leading character that turns the input into one of the agent's own
/// commands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandPrefix {
    /// `/name …`: a slash command. `/` followed by a path segment that
    /// continues with another `/` (`/home/me/x is broken`) is a message.
    Slash,
    /// `!…`: a shell escape, whatever follows.
    Bang,
}

/// The pause between the paste and the submit key, so the TUI sees them
/// apart (Herdr's `agent.prompt` waits the same 300 ms).
pub const SUBMIT_GAP: Duration = Duration::from_millis(300);

/// The pause between two presses of a stop key that is pressed twice.
pub const STOP_REPEAT_GAP: Duration = Duration::from_millis(150);

/// Claude Code, Codex and pi share these facts today; each agent still
/// names its own entry so a change for one does not touch the others.
pub static CLAUDE: InputDef = InputDef {
    submit_key: "enter",
    // Observed on Claude Code 2.1.332: while it
    // works its footer says "esc to interrupt"; one Esc stops the turn
    // ("Interrupted · What should Claude do instead?"), kills a running
    // Bash command and the process stays. ctrl+c is not used: on an idle
    // Claude Code a second one exits it (its documented behaviour), and a
    // stop can race the end of a turn.
    stop_key: "esc",
    stop_presses: 1,
    bracketed_paste: true,
    command_prefixes: &[CommandPrefix::Slash, CommandPrefix::Bang],
    // Claude Code 2.1.332's table: `/exit`, `/quit`, `/restart`, `/update`,
    // `/tui`, `/background`, `/bg`, `/desktop` end or replace the process.
    commands: Some(&crate::commands::CLAUDE),
    attachments: Some(&CLAUDE_ATTACHMENTS),
    space_after_bare_command: false,
    // Claude Code 2.1.332 (observed): a message typed while it
    // works is held ("⎿  Queued · ctrl+enter to send now"); ctrl+enter sends
    // every held message at once, into the running turn (a running
    // foreground command goes on in the background), recorded as
    // `queue-operation` remove plus one `queued_command` each. Herdr and
    // herdr-core encode the key for the mode the program asked for
    // ([`encode_key`] has the kitty form); Claude Code told it from Enter.
    steer_key: Some("ctrl+enter"),
    // Claude Code 2.1.332 (observed, "Press up to edit queued
    // messages"): Up puts every held message back into the box, one per
    // line, above a draft if there is one (`queue-operation` popAll); the
    // turn goes on. ctrl+u deletes to the start of the line ("ctrl+y to
    // paste deleted text"), backspace joins the line above.
    take_back_key: Some("up"),
    clear_keys: &["ctrl+u", "backspace"],
};

pub static CODEX: InputDef = InputDef {
    submit_key: "enter",
    // Codex `chat.interrupt_turn` default (codex-rs/tui keymap). Observed
    // on Codex 0.170: Esc stops the turn ("Conversation
    // interrupted"; a running command keeps running in the background);
    // on an idle Codex one Esc only shows "esc again to edit previous
    // message" and leaves a draft alone. ctrl+c quits Codex.
    stop_key: "esc",
    stop_presses: 1,
    bracketed_paste: true,
    command_prefixes: &[CommandPrefix::Slash, CommandPrefix::Bang],
    commands: Some(&crate::commands::CODEX),
    attachments: Some(&CODEX_ATTACHMENTS),
    space_after_bare_command: false,
    steer_key: None,
    take_back_key: None,
    clear_keys: &[],
};

pub static PI: InputDef = InputDef {
    submit_key: "enter",
    // pi `app.interrupt` default (coding-agent keybindings). Observed on
    // pi 1.6.1 and omp 18.22: Esc stops the turn (the command
    // is aborted); one Esc on an idle pi/omp does nothing and leaves a
    // draft alone; two Esc in a row open the session tree / rewind view.
    stop_key: "esc",
    stop_presses: 1,
    bracketed_paste: true,
    command_prefixes: &[CommandPrefix::Slash, CommandPrefix::Bang],
    commands: Some(&crate::commands::PI),
    attachments: Some(&PATH_LINES),
    space_after_bare_command: false,
    steer_key: None,
    take_back_key: None,
    clear_keys: &[],
};

pub static OPENCODE: InputDef = InputDef {
    submit_key: "enter",
    // opencode `session.interrupt` (default `escape`, keybinds docs).
    // Observed on 2.4.2: while it works the
    // footer says "esc interrupt"; one Esc only arms it ("esc again to
    // interrupt", for a few seconds); a second Esc 0.5 s later stops the
    // turn ("interrupted"), kills a running shell command (its side effect
    // not done) and the process stays. ctrl+c is never used: it clears the
    // box and exits opencode (`app.exit` ctrl+c, ctrl+d); ctrl+d also
    // deletes a session in the session list. Esc on an idle opencode
    // leaves the box alone (2.4.2).
    stop_key: "esc",
    stop_presses: 2,
    bracketed_paste: true,
    command_prefixes: &[CommandPrefix::Slash, CommandPrefix::Bang],
    // opencode 2.4.2's menu: `/exit`, `/quit`, `/q` end the app; `/update`
    // replaces it.
    commands: Some(&crate::commands::OPENCODE),
    attachments: Some(&PATH_LINES),
    space_after_bare_command: false,
    steer_key: None,
    take_back_key: None,
    clear_keys: &[],
};

/// omp: pi's input box and keys, its own command table.
pub static OMP: InputDef = InputDef {
    commands: Some(&crate::commands::OMP),
    ..PI_FACTS
};

const PI_FACTS: InputDef = InputDef {
    submit_key: "enter",
    stop_key: "esc",
    stop_presses: 1,
    bracketed_paste: true,
    command_prefixes: &[CommandPrefix::Slash, CommandPrefix::Bang],
    commands: None,
    attachments: Some(&PATH_LINES),
    space_after_bare_command: false,
    steer_key: None,
    take_back_key: None,
    clear_keys: &[],
};

/// Antigravity CLI 1.5.18 (observed): Enter
/// submits; while it works the footer says "esc to cancel" and one Esc
/// stops the turn ("Interrupted · What should Antigravity CLI do
/// instead?"), kills a running command (its side effect not done) and the
/// process stays; Esc on an idle agy leaves a draft alone. ctrl+c is never
/// used ("press it twice to exit"), nor ctrl+d (exits on an empty box).
/// Bracketed paste keeps line breaks in the box.
pub static AGY: InputDef = InputDef {
    submit_key: "enter",
    stop_key: "esc",
    stop_presses: 1,
    bracketed_paste: true,
    command_prefixes: &[CommandPrefix::Slash, CommandPrefix::Bang],
    // agy 1.5.18's table: `/exit`, `/quit` end the process.
    commands: Some(&crate::commands::AGY),
    attachments: Some(&PATH_LINES),
    space_after_bare_command: true,
    // agy 1.5.18 (observed): a message typed while it works is
    // held ("▸ … (alt+m to send immediately)"); alt+m makes it go at the
    // turn's next opening ("⎿  Sending to agent..."), not at once.
    steer_key: Some("alt+m"),
    // agy 1.5.22 (observed): Up over an empty box puts every
    // held message back into the box, one per line, and they leave the
    // queue (the turn goes on). Up with nothing held recalls the last
    // prompt instead: pressed only where the screen shows one held. ctrl+u
    // deletes to the start of the line, backspace joins the line above.
    take_back_key: Some("up"),
    clear_keys: &["ctrl+u", "backspace"],
};

/// Checks a prompt's text and returns what will be typed: line endings
/// normalised to `\n` (CR LF and a lone CR become LF), everything else
/// exactly as given. Refused, with nothing typed:
///
/// - nothing but white space (`empty_text`);
/// - more than [`PROMPT_MAX_BYTES`] after normalising (`text_too_large`);
/// - a control character other than LF and TAB, including ESC (so the
///   paste cannot be ended early or carry key sequences), DEL and the C1
///   controls U+0080–U+009F (`control_characters`);
/// - a built-in command of the agent that ends its process (`/quit`,
///   `/exit`; `exits_agent`): nothing in Yahui ends the agent. Every other
///   command (`/model`, `!ls`) is typed as written;
/// - a line break for an agent without bracketed paste
///   (`multiline_unsupported`).
pub fn prepare_prompt(def: &InputDef, text: &str) -> Result<String, TextRefusal> {
    let text = checked_text(def, text)?;
    if def.space_after_bare_command && def.command_prefixes.contains(&CommandPrefix::Slash) && runs_command(def, &text) {
        let t = text.trim();
        if t.starts_with('/') && !t.contains(char::is_whitespace) {
            return Ok(format!("{t} "));
        }
    }
    Ok(text)
}

/// The command that opens one of the agent's own pickers (`setting.set`:
/// agy's `/model`), checked as [`prepare_prompt`] checks a prompt and typed
/// exactly as written: no space after it
/// ([`InputDef::space_after_bare_command`]), which would open the command's
/// argument completions instead (agy 1.5.27: `/model ` lists models, and
/// Enter completes the highlighted one into the box; the picker never
/// opens). The picker is confirmed open on the screen before anything else
/// is typed.
pub fn prepare_picker_command(def: &InputDef, text: &str) -> Result<String, TextRefusal> {
    checked_text(def, text)
}

fn checked_text(def: &InputDef, text: &str) -> Result<String, TextRefusal> {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    if text.trim().is_empty() {
        return Err(TextRefusal::EmptyText);
    }
    if text.len() > PROMPT_MAX_BYTES {
        return Err(TextRefusal::TextTooLarge);
    }
    if text
        .chars()
        .any(|c| (c.is_control() && c != '\n' && c != '\t') || c == '\u{7f}')
    {
        return Err(TextRefusal::ControlCharacters);
    }
    if runs_command(def, &text) && def.commands.is_some_and(|t| crate::commands::exits_agent(t, &text)) {
        return Err(TextRefusal::ExitsAgent);
    }
    if !def.bracketed_paste && text.contains('\n') {
        return Err(TextRefusal::MultilineUnsupported);
    }
    Ok(text)
}

/// The text a prompt with attached files is typed as, and the part
/// appended to the user's text (to recognise the agent's echo of it): a
/// blank line, the lead-in `Attached files:` on its own line, then one
/// absolute path per line (one-line input: ` Attached files: <paths>` on the
/// same line). The user's words stay as written; trailing white space before
/// the lead-in is dropped. With no text the lead-in and the paths are the
/// message. The result still goes through [`prepare_prompt`].
pub fn compose_attachments(def: &InputDef, text: &str, paths: &[String]) -> (String, String) {
    if paths.is_empty() {
        return (text.to_owned(), String::new());
    }
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let base = text.trim_end();
    let lead = yahui_protocol::attachment::ATTACHED_FILES_LEAD;
    let (sep, list) = if def.bracketed_paste {
        ("\n\n", format!("{lead}\n{}", paths.join("\n")))
    } else {
        let quoted: Vec<String> = paths
            .iter()
            .map(|p| {
                if p.chars().any(|c| c.is_whitespace() || c == '"') {
                    format!("\"{}\"", p.replace('"', "\\\""))
                } else {
                    p.clone()
                }
            })
            .collect();
        (" ", format!("{lead} {}", quoted.join(" ")))
    };
    if base.trim().is_empty() {
        return (list.clone(), list);
    }
    let suffix = format!("{sep}{list}");
    (format!("{base}{suffix}"), suffix)
}

/// The user's own text of an echoed message that ends with `suffix` (what
/// [`compose_attachments`] appended), if it does. Outer white space is
/// ignored, as agents trim what they record.
pub fn strip_attachments<'a>(echo: &'a str, suffix: &str) -> Option<&'a str> {
    let suffix = suffix.trim();
    if suffix.is_empty() {
        return None;
    }
    let rest = echo.trim_end().strip_suffix(suffix)?;
    let user = rest.trim_end();
    // The paths follow a separator (a line break or a space) or are the
    // whole message.
    if !rest.is_empty() && rest.len() == user.len() {
        return None;
    }
    Some(user.trim_start())
}

/// The text of an echoed message without the image placeholders its TUI
/// put before the user's text (`[Image #1] [Image #2] …`, any numbers,
/// with the white space after them), and how many there were.
pub fn strip_image_placeholders(echo: &str) -> (&str, usize) {
    let mut rest = echo.trim_start();
    let mut n = 0;
    while let Some(after) = rest.strip_prefix("[Image #") {
        let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        let Some(tail) = after[digits..].strip_prefix(']').filter(|_| digits > 0) else {
            break;
        };
        rest = tail.trim_start();
        n += 1;
    }
    (rest, n)
}

/// Whether the text would run one of the agent's own commands.
pub fn runs_command(def: &InputDef, text: &str) -> bool {
    let t = text.trim_start();
    def.command_prefixes.iter().any(|p| match p {
        CommandPrefix::Bang => t.starts_with('!'),
        CommandPrefix::Slash => {
            let Some(rest) = t.strip_prefix('/') else {
                return false;
            };
            let word: &str = rest.split(char::is_whitespace).next().unwrap_or("");
            // `/` alone, or `/name` (no further `/`): a command.
            !word.contains('/')
        }
    })
}

/// One step of a delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Step {
    Write(Vec<u8>),
    Pause(Duration),
}

/// A paste the way a terminal sends one: bracketed when the program asked
/// for it. The text has passed [`prepare_prompt`], so it holds no ESC and
/// cannot end the bracket early.
pub fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    if bracketed {
        let mut v = Vec::with_capacity(text.len() + 12);
        v.extend_from_slice(b"\x1b[200~");
        v.extend_from_slice(text.as_bytes());
        v.extend_from_slice(b"\x1b[201~");
        v
    } else {
        text.as_bytes().to_vec()
    }
}

/// The bytes of the keys this module uses, for a program in the default
/// (legacy) keyboard mode; ctrl+enter, which has none there, in kitty form.
/// Backends encode keys for the program's current keyboard mode
/// themselves; this is the reference for a program in the default mode.
pub fn encode_key(name: &str) -> Option<Vec<u8>> {
    Some(match name {
        "enter" => b"\r".to_vec(),
        "esc" | "escape" => b"\x1b".to_vec(),
        "tab" => b"\t".to_vec(),
        "ctrl+c" => vec![0x03],
        // Ends pi at its empty input box (the exit a launch's ask adds).
        "ctrl+d" => vec![0x04],
        "ctrl+u" => vec![0x15],
        "backspace" => vec![0x7f],
        // No byte of its own without a keyboard protocol (legacy: `\r`, the
        // same as Enter). Herdr and herdr-core encode it for the mode the
        // program asked for: kitty `CSI 13;5u` (this), modifyOtherKeys 2
        // `CSI 27;5;13~`. Pressed only as Claude Code's steer key.
        "ctrl+enter" => b"\x1b[13;5u".to_vec(),
        // Meta sends ESC first (agy's steer key).
        "alt+m" => b"\x1bm".to_vec(),
        // Arrow keys move a dialog's selection (answers).
        "up" => b"\x1b[A".to_vec(),
        "down" => b"\x1b[B".to_vec(),
        // Left and right move an effort slider; `s` applies Claude Code's
        // model and effort pickers for this session only.
        "left" => b"\x1b[D".to_vec(),
        "right" => b"\x1b[C".to_vec(),
        "s" => b"s".to_vec(),
        _ => return None,
    })
}

/// The steps of a prompt delivery: the paste, [`SUBMIT_GAP`], the submit
/// key. `bracketed_now`: whether the program has bracketed paste on.
pub fn encode_prompt(def: &InputDef, text: &str, bracketed_now: bool) -> Vec<Step> {
    vec![
        Step::Write(encode_paste(text, bracketed_now)),
        Step::Pause(SUBMIT_GAP),
        Step::Write(encode_key(def.submit_key).unwrap_or_else(|| b"\r".to_vec())),
    ]
}

/// The pause after each image paste, so the TUI takes each paste on its
/// own and has attached the image before the next one (the same pause as
/// before the submit key).
pub const PASTE_GAP: Duration = SUBMIT_GAP;

/// The steps of a prompt with image pastes: each image path pasted on its
/// own ([`image_paste_text`]) followed by [`PASTE_GAP`], then the text as
/// one paste when there is any, [`SUBMIT_GAP`] and the submit key, once.
/// With no text the submit key follows the last image's pause.
pub fn encode_prompt_with_images(
    def: &InputDef,
    images: &[String],
    text: Option<&str>,
    bracketed_now: bool,
) -> Vec<Step> {
    let mut steps = Vec::new();
    for p in images {
        steps.push(Step::Write(encode_paste(
            &image_paste_text(p),
            bracketed_now,
        )));
        steps.push(Step::Pause(PASTE_GAP));
    }
    match text {
        Some(t) => steps.extend(encode_prompt(def, t, bracketed_now)),
        None => steps.push(Step::Write(
            encode_key(def.submit_key).unwrap_or_else(|| b"\r".to_vec()),
        )),
    }
    steps
}

/// The steps of a stop: the stop key, once.
pub fn encode_stop(def: &InputDef) -> Vec<Step> {
    vec![Step::Write(encode_key(def.stop_key).unwrap_or_default())]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_text_rules() {
        let d = &CLAUDE;
        assert_eq!(prepare_prompt(d, "hello").unwrap(), "hello");
        assert_eq!(prepare_prompt(d, "a\r\nb\rc\n").unwrap(), "a\nb\nc\n");
        assert_eq!(prepare_prompt(d, "tab\there · 中文 ✓").unwrap(), "tab\there · 中文 ✓");
        assert_eq!(prepare_prompt(d, " \n\t "), Err(TextRefusal::EmptyText));
        assert_eq!(prepare_prompt(d, "x\x1b[201~y"), Err(TextRefusal::ControlCharacters));
        assert_eq!(prepare_prompt(d, "x\x03"), Err(TextRefusal::ControlCharacters));
        assert_eq!(prepare_prompt(d, "x\u{7f}"), Err(TextRefusal::ControlCharacters));
        assert_eq!(prepare_prompt(d, "x\u{9b}31m"), Err(TextRefusal::ControlCharacters));
        // Commands are typed as written; only one that ends the agent is refused.
        assert_eq!(prepare_prompt(d, "/clear").unwrap(), "/clear");
        assert!(prepare_prompt(d, "  /model opus").is_ok());
        assert!(prepare_prompt(d, "/").is_ok());
        assert!(prepare_prompt(d, "!rm -rf x").is_ok());
        for t in ["/exit", "/quit now", "/restart", "/update", "/tui fullscreen", "/background", "/bg", "/desktop"] {
            assert_eq!(prepare_prompt(d, t), Err(TextRefusal::ExitsAgent), "{t}");
        }
        assert!(prepare_prompt(d, "/resume").is_ok() && prepare_prompt(d, "/exited").is_ok());
        assert_eq!(prepare_prompt(&CODEX, "/quit"), Err(TextRefusal::ExitsAgent));
        assert_eq!(prepare_prompt(&CODEX, " /exit"), Err(TextRefusal::ExitsAgent));
        assert_eq!(prepare_prompt(&PI, "/quit"), Err(TextRefusal::ExitsAgent));
        assert_eq!(prepare_prompt(&OMP, "/restart"), Err(TextRefusal::ExitsAgent));
        assert!(prepare_prompt(&CODEX, "/new").is_ok());
        assert!(prepare_prompt(&CODEX, "/quitting is a word").is_ok());
        // A path is a message; so is a slash later in the text.
        assert!(prepare_prompt(d, "/home/me/x.rs is broken").is_ok());
        assert!(prepare_prompt(d, "please run /clear later").is_ok());
        assert!(prepare_prompt(d, "1 != 2").is_ok());
        let big = "x".repeat(PROMPT_MAX_BYTES);
        assert!(prepare_prompt(d, &big).is_ok());
        assert_eq!(prepare_prompt(d, &(big + "y")), Err(TextRefusal::TextTooLarge));
        let flat = InputDef { bracketed_paste: false, ..CLAUDE.clone() };
        assert_eq!(prepare_prompt(&flat, "a\nb"), Err(TextRefusal::MultilineUnsupported));
        assert!(prepare_prompt(&flat, "a b").is_ok());
    }

    #[test]
    fn attachment_text_per_agent() {
        let paths = vec!["/home/me/.yahui/attachments/a1/shot 1.png".to_owned(), "/tmp/x.rs".to_owned()];
        for d in [&CLAUDE, &CODEX, &PI, &OMP, &OPENCODE, &AGY] {
            let (full, suffix) = compose_attachments(d, "look at these  \r\n", &paths);
            assert_eq!(full, "look at these\n\nAttached files:\n/home/me/.yahui/attachments/a1/shot 1.png\n/tmp/x.rs");
            assert_eq!(suffix, "\n\nAttached files:\n/home/me/.yahui/attachments/a1/shot 1.png\n/tmp/x.rs");
            assert_eq!(prepare_prompt(d, &full).unwrap(), full);
            let a = d.attachments.expect("attachments");
            assert_eq!(a.mime_types, &["*/*"]);
        }
        // No text: the lead-in and the paths are the message (never a command).
        let (full, suffix) = compose_attachments(&CODEX, "  ", &paths[1..]);
        assert_eq!((full.as_str(), suffix.as_str()), ("Attached files:\n/tmp/x.rs", "Attached files:\n/tmp/x.rs"));
        assert_eq!(prepare_prompt(&CODEX, &full).unwrap(), "Attached files:\n/tmp/x.rs");
        assert_eq!(strip_attachments(&full, &suffix), Some(""));
        assert!(!runs_command(&CODEX, &full));
        // One line only: the paths follow on the line, quoted when needed.
        let flat = InputDef { bracketed_paste: false, ..CODEX.clone() };
        let (full, suffix) = compose_attachments(&flat, "see", &[paths[0].clone(), "/tmp/a\"b".into(), "/tmp/x.rs".into()]);
        assert_eq!(full, r#"see Attached files: "/home/me/.yahui/attachments/a1/shot 1.png" "/tmp/a\"b" /tmp/x.rs"#);
        assert!(suffix.starts_with(" Attached files: \"/home"));
        let (alone, _) = compose_attachments(&flat, "", &paths[1..]);
        assert_eq!(alone, "Attached files: /tmp/x.rs");
        assert!(prepare_prompt(&flat, &full).is_ok());
        assert_eq!(strip_attachments(&full, &suffix), Some("see"));
        // The echo with the paths gives back the user's own text.
        let sfx = "\n\nAttached files:\n/tmp/x.rs";
        assert_eq!(strip_attachments("look at these\n\nAttached files:\n/tmp/x.rs\n", sfx), Some("look at these"));
        assert_eq!(strip_attachments("Attached files:\n/tmp/x.rs", "Attached files:\n/tmp/x.rs"), Some(""));
        assert_eq!(strip_attachments("seeAttached files:\n/tmp/x.rs", "Attached files:\n/tmp/x.rs"), None);
        assert_eq!(strip_attachments("look at these\n\n/tmp/x.rs", sfx), None, "the old form without the lead-in");
        assert_eq!(strip_attachments("other text", sfx), None);
    }

    #[test]
    fn image_pastes_codex_only() {
        let png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR";
        let jpeg = [
            0xff, 0xd8, 0xff, 0xe0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1,
        ];
        let webp = b"RIFF\x10\0\0\0WEBPVP8 ";
        let gif = b"GIF89a\x01\0\x01\0\0\0";
        let a = CODEX.attachments.unwrap();
        assert!(pastes_as_image(a, "/s/att_1/one.png", png));
        assert!(pastes_as_image(a, "/s/att_1/ONE.JPG", &jpeg));
        assert!(pastes_as_image(a, "/s/att_1/x.jpeg", &jpeg));
        assert!(pastes_as_image(a, "/s/x.webp", webp));
        assert!(pastes_as_image(a, "/s/x.gif", gif));
        // The content must be the extension's format (Codex decodes by the
        // extension); other types stay paths.
        assert!(!pastes_as_image(a, "/s/x.png", &jpeg));
        assert!(!pastes_as_image(a, "/s/x.png", b"not an image"));
        assert!(!pastes_as_image(a, "/s/x.heic", png));
        assert!(!pastes_as_image(a, "/s/notes.txt", png));
        assert!(!pastes_as_image(a, "/s/noext", png));
        let long = format!("/{}.png", "d".repeat(IMAGE_PASTE_MAX_CHARS));
        assert!(!pastes_as_image(a, &long, png));
        // Every other agent: no image pastes.
        for d in [&CLAUDE, &PI, &OMP, &OPENCODE, &AGY] {
            assert!(d.attachments.unwrap().image_pastes.is_empty());
            assert!(!pastes_as_image(d.attachments.unwrap(), "/s/one.png", png));
        }
        // One shell word: quoted when it would split or unquote.
        assert_eq!(image_paste_text("/s/att_1/one.png"), "/s/att_1/one.png");
        assert_eq!(image_paste_text("/s/截图.png"), "/s/截图.png");
        assert_eq!(
            image_paste_text("/s/Screen Shot 1.png"),
            "'/s/Screen Shot 1.png'"
        );
        assert_eq!(image_paste_text("/s/it's.png"), r"'/s/it'\''s.png'");
        // The echo: placeholders before the user's text.
        assert_eq!(
            strip_image_placeholders("[Image #1] [Image #2] look\n\nAttached files:\n/tmp/x.rs"),
            ("look\n\nAttached files:\n/tmp/x.rs", 2)
        );
        assert_eq!(strip_image_placeholders("[Image #3]"), ("", 1));
        assert_eq!(
            strip_image_placeholders("look [Image #1]"),
            ("look [Image #1]", 0)
        );
        assert_eq!(strip_image_placeholders("[Image #] x"), ("[Image #] x", 0));
    }

    #[test]
    fn image_delivery_steps() {
        let imgs = vec!["/s/a.png".to_owned(), "/s/b c.png".to_owned()];
        let steps = encode_prompt_with_images(&CODEX, &imgs, Some("look\n\nAttached files:\n/s/n.txt"), true);
        assert_eq!(
            steps,
            vec![
                Step::Write(b"\x1b[200~/s/a.png\x1b[201~".to_vec()),
                Step::Pause(PASTE_GAP),
                Step::Write(b"\x1b[200~'/s/b c.png'\x1b[201~".to_vec()),
                Step::Pause(PASTE_GAP),
                Step::Write(b"\x1b[200~look\n\nAttached files:\n/s/n.txt\x1b[201~".to_vec()),
                Step::Pause(SUBMIT_GAP),
                Step::Write(b"\r".to_vec()),
            ]
        );
        // Images only: the submit key once, after the last image's pause.
        let steps = encode_prompt_with_images(&CODEX, &imgs[..1], None, true);
        assert_eq!(
            steps,
            vec![
                Step::Write(b"\x1b[200~/s/a.png\x1b[201~".to_vec()),
                Step::Pause(PASTE_GAP),
                Step::Write(b"\r".to_vec())
            ]
        );
    }

    #[test]
    fn delivery_bytes_per_agent() {
        let text = prepare_prompt(&CODEX, "line one\nline two · ü").unwrap();
        let steps = encode_prompt(&CODEX, &text, true);
        assert_eq!(
            steps,
            vec![
                Step::Write("\x1b[200~line one\nline two · ü\x1b[201~".as_bytes().to_vec()),
                Step::Pause(SUBMIT_GAP),
                Step::Write(b"\r".to_vec()),
            ]
        );
        // Without bracketed paste on (yet) the text goes as typed.
        assert_eq!(encode_prompt(&PI, "hi", false)[0], Step::Write(b"hi".to_vec()));
        assert_eq!(encode_stop(&CLAUDE), vec![Step::Write(b"\x1b".to_vec())]);
        assert_eq!(encode_stop(&CODEX), vec![Step::Write(b"\x1b".to_vec())]);
        assert_eq!(encode_stop(&PI), vec![Step::Write(b"\x1b".to_vec())]);
        for d in [&CLAUDE, &CODEX, &PI] {
            assert!(encode_key(d.submit_key).is_some() && encode_key(d.stop_key).is_some());
        }
    }

    #[test]
    fn steer_keys_are_told_apart_from_enter() {
        assert_eq!(CLAUDE.steer_key, Some("ctrl+enter"));
        assert_eq!(AGY.steer_key, Some("alt+m"));
        // Kitty form: ctrl (modifier 1 + 4 = 5) on Enter (13); never the bare
        // `\r` a legacy ctrl+enter is, which would submit like Enter.
        assert_eq!(encode_key("ctrl+enter").unwrap(), b"\x1b[13;5u");
        assert_eq!(encode_key("alt+m").unwrap(), b"\x1bm");
        for d in [&CLAUDE, &AGY] {
            let k = encode_key(d.steer_key.unwrap()).unwrap();
            assert_ne!(k, encode_key("enter").unwrap());
            assert_ne!(Some(k), encode_key(d.submit_key));
        }
        // agy's take-back (Up) and the keys that empty its box line by line.
        for d in [&AGY, &CLAUDE] {
            assert_eq!((d.take_back_key, d.clear_keys), (Some("up"), &["ctrl+u", "backspace"][..]));
        }
        for k in AGY.clear_keys {
            assert!(encode_key(k).is_some(), "{k}");
        }
        // The others have none: Enter already goes into the running turn.
        for d in [&CODEX, &PI] {
            assert_eq!(d.steer_key, None);
        }
    }
}
