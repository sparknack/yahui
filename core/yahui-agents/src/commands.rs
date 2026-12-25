//! The agents' slash commands and their model / effort choices, for the
//! composer (`agent.commands`, docs/03-agents/03.03-message-representation.md
//! §9).
//!
//! - A built-in table per agent, pinned to the agent version it was taken
//!   from: the agent's own open-source command table at that release tag
//!   (names, descriptions, argument hints), each row classed by what it
//!   does in the TUI (from the same source: a handler that opens a picker or
//!   view, one that moves to another session, one that ends the process) and
//!   marked when the row was seen in the real agent's slash menu of that
//!   version.
//! - The user's and the project's own command, prompt and skill files,
//!   scanned on the source machine in the folders the agent documents:
//!   names, the frontmatter's `description` and `argument-hint` only (never
//!   a file's body), bounded in count, bytes read and depth.
//! - Model and effort choices the source can read without the screen, and
//!   how Yahui switches each: the agent's own session-scoped command form,
//!   never the one that writes the agent's default configuration.
//!
//! Commands that end the agent process are kept in the tables (so a typed
//! one is refused, [`exits_agent`]) but never listed: nothing in Yahui ends
//! the agent process (00 "其他已定").

use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use yahui_protocol::agent::{
    AgentCommand, CommandBehavior, CommandOrigin, SettingCategory, SettingChoices, SettingOption, SettingScope, SwitchMethod,
};

/// What a built-in command does in the TUI.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Class {
    Plain,
    Picker,
    /// Answers only in the agent's terminal, never in the record (`/btw`).
    TerminalAnswer,
    Session,
    /// Ends the agent process: refused when typed, never listed.
    Exits,
}

/// One built-in row: name (without `/`), argument hint, description, class,
/// seen in the real menu of the table's version.
pub type Row = (&'static str, &'static str, &'static str, Class, bool);

/// A version-pinned built-in table.
#[derive(Debug, PartialEq, Eq)]
pub struct Table {
    pub version: &'static str,
    /// Where the rows were taken from, in words.
    pub source: &'static str,
    pub rows: &'static [Row],
}

use Class::{Exits as X, Picker as K, Plain as P, Session as S, TerminalAnswer as T};

/// Codex 0.170.0: `codex-rs/tui/src/slash_command.rs` at tag `rust-v0.170.0`
/// (presentation order; debug-only and hidden rows left out), classes from
/// `chatwidget/slash_dispatch.rs`; `/fast` is a service-tier command the
/// menu adds after `/model` from the model catalog.
pub static CODEX: Table = Table {
    version: "0.170.0",
    source: "Codex 0.170.0 command table (open source, tag rust-v0.170.0)",
    rows: &[
        ("model", "[model] [--reasoning=<level>]", "choose what model and reasoning effort to use", K, true),
        ("fast", "", "1.5x speed", P, true),
        ("presets", "", "run or save reusable prompts and slash commands", K, true),
        ("daybreak", "", "Learn about broader access for cybersecurity work", P, true),
        ("ide", "", "include current selection, open files, and other context from your IDE", P, true),
        ("permissions", "[profile]", "choose what Codex is allowed to do", K, true),
        ("keymap", "", "remap TUI shortcuts", K, true),
        ("vim", "", "toggle Vim mode for the composer", P, true),
        ("experimental", "", "toggle experimental features", K, true),
        ("approve", "", "approve one retry of a recent auto-review denial", K, true),
        ("memories", "", "configure memory use and generation", K, true),
        ("skills", "", "use skills to improve how Codex performs specific tasks", K, true),
        ("import", "", "import setup, this project, and recent chats from Claude Code", K, true),
        ("hooks", "", "view and manage lifecycle hooks", P, true),
        ("review", "[instructions]", "review my current changes and find issues", K, true),
        ("rename", "[title]", "rename the current thread", K, true),
        ("new", "", "start a new chat during a conversation", S, true),
        ("archive", "", "archive this session", S, true),
        ("delete", "", "permanently delete this session", S, true),
        ("resume", "[session]", "resume a saved chat", S, true),
        ("fork", "", "fork the current chat", S, true),
        ("worktree", "", "start or continue a conversation in a new worktree", S, true),
        ("app", "", "continue this session in the Desktop app", P, true),
        ("init", "", "create an AGENTS.md file with instructions for Codex", P, true),
        ("compact", "", "summarize conversation to prevent hitting the context limit", P, true),
        ("recap", "", "summarize the current conversation now", P, true),
        ("plan", "[prompt]", "switch to Plan mode", P, true),
        ("voice", "", "start or stop voice; use /voice settings to choose a voice", P, true),
        ("goal", "[objective]", "set or view the goal for a long-running task", K, true),
        ("agents", "", "open the agent command center", K, true),
        ("side", "[prompt]", "start a side conversation", K, true),
        ("btw", "[prompt]", "start a side conversation", T, true),
        ("copy", "", "copy the last response or part of it", K, true),
        ("export", "[path]", "export the conversation as markdown", K, true),
        ("raw", "", "toggle raw scrollback mode for copy-friendly terminal selection", P, true),
        ("tui", "", "choose the TUI mode for the next launch", K, true),
        ("diff", "", "show git diff (including untracked files)", P, true),
        ("mention", "", "mention a file", K, true),
        ("status", "", "show current session configuration and token usage", P, true),
        ("daemon", "", "Manage the local background server", K, true),
        ("warnings", "", "view retained warnings and diagnostic details", K, true),
        ("cd", "<path>", "change the current working directory", P, true),
        ("pwd", "", "show the current working directory", P, true),
        ("usage", "", "view account usage or use a usage limit reset", K, true),
        ("debug-config", "", "show config layers and requirement sources for debugging", P, false),
        ("title", "", "configure which items appear in the terminal title", K, true),
        ("statusline", "", "configure which items appear in the status line", K, true),
        ("theme", "", "choose a syntax highlighting theme", K, true),
        ("pets", "", "choose or hide the terminal pet", K, true),
        ("mcp", "[verbose | login <name>]", "list MCP tools; use /mcp verbose or /mcp login <name>", P, true),
        ("apps", "", "manage apps", P, false),
        ("plugins", "", "browse plugins", P, true),
        ("logout", "", "log out of Codex", P, true),
        ("quit", "", "exit Codex", X, true),
        ("exit", "", "exit Codex", X, true),
        ("feedback", "", "send logs to maintainers or save a ZIP", K, true),
        ("ps", "", "list background terminals", P, true),
        ("stop", "", "stop all background terminals", P, true),
        ("clear", "", "clear the terminal and start a new chat", S, true),
        ("config", "", "configure Codex preferences", K, true),
        ("subagents", "", "switch between this session's subagents", K, true),
    ],
};

/// pi 1.6.1: `packages/coding-agent/src/core/slash-commands.ts`
/// (`BUILTIN_SLASH_COMMANDS`) at tag `v1.6.1`, classes from
/// `modes/interactive/interactive-mode.ts`.
pub static PI: Table = Table {
    version: "1.6.1",
    source: "pi 1.6.1 command table (open source, tag v1.6.1)",
    rows: &[
        ("settings", "", "Open settings menu", K, true),
        ("model", "<provider/model>", "Select model (opens selector UI)", K, true),
        ("tree", "", "Navigate session tree (switch branches)", K, true),
        ("thinking", "<level>", "Set thinking level", K, true),
        ("scoped-models", "", "Enable/disable models for Ctrl+P cycling", K, true),
        ("export", "[path]", "Export session (HTML default, or specify path: .html/.jsonl)", P, true),
        ("import", "<path>", "Import a JSONL session, preserving its ID and working directory", S, true),
        ("share", "", "Share session via a Radius artifact or a GitHub gist", P, true),
        ("bug", "<description>", "Report a bug to the Pi developers", P, true),
        ("copy", "", "Copy last agent message to clipboard", P, true),
        ("name", "[name]", "Set session display name", P, true),
        ("session", "", "Show session info and stats", P, true),
        ("changelog", "", "Show changelog entries", P, true),
        ("hotkeys", "", "Show all keyboard shortcuts", P, true),
        ("fork", "", "Create a new fork from a previous user message", S, true),
        ("clone", "", "Duplicate the current session at the current position", S, true),
        ("trust", "", "Save project trust decision for future sessions", K, true),
        ("login", "<provider>", "Configure provider authentication", K, true),
        ("logout", "", "Remove provider authentication", K, true),
        ("new", "", "Start a new session", S, true),
        ("compact", "[instructions]", "Manually compact the session context", P, true),
        ("resume", "", "Resume another session", S, true),
        ("reload", "", "Reload keybindings, extensions, skills, prompts, themes, and context files", P, true),
        ("quit", "", "Quit pi", X, true),
    ],
};

/// omp 18.22.2: `packages/coding-agent/src/slash-commands/builtin-*.ts` at
/// tag `v18.22.2` (registry order; aliases left out), classes from the
/// handlers (`show…Selector`, "Open …": picker; new / resume / fork /
/// branch / move / worktree / delete: another session; exit, quit and
/// restart end the process).
pub static OMP: Table = Table {
    version: "18.22.2",
    source: "omp 18.22.2 command table (open source, tag v18.22.2)",
    rows: &[
        ("security", "", "Plan, run, inspect, import, and compare OMP-native security scans", K, true),
        ("settings", "", "Open settings menu", K, true),
        ("setup", "", "Open provider setup", K, true),
        ("plan", "[prompt]", "Toggle plan mode (agent plans before executing)", P, true),
        ("plan-review", "", "Re-open the plan review for the latest plan (plan mode only)", K, true),
        ("vibe", "[prompt]", "Toggle vibe mode (direct persistent fast/good worker sessions; read-only toolset)", P, true),
        ("goal", "[objective]", "Toggle goal mode (persistent autonomous objective for this session)", P, true),
        ("guided-goal", "[rough objective]", "Have the agent interview you in chat, then set up goal mode", P, true),
        ("loop", "[count|duration] [prompt]", "Repeat a prompt", P, true),
        ("queue", "<message>", "Queue a message for after the agent yields", P, true),
        ("model", "", "Switch model for this session", K, true),
        ("switch", "[model]", "Switch model for this session; accepts fuzzy ids, provider/id, @role, :level", K, true),
        ("fast", "[on|ultra|off|status]", "Toggle fast service", P, true),
        ("slow", "", "Toggle slow mode", P, true),
        ("skillful", "", "Toggle listing available skills in the system prompt (session only)", P, true),
        ("extended-context", "", "Toggle extended context windows", P, true),
        ("computer", "", "Toggle the native computer-use eval prelude for this session", P, true),
        ("ratchet", "[flow and goal]", "Build (or reuse) an eval for an LLM flow, then hillclimb it unattended", P, true),
        ("prewalk", "", "Arm, restart, or cancel a one-shot model handoff", P, true),
        ("modelpreset", "[save|switch|delete|list] [name]", "Save and switch model presets (role models + thinking level)", P, true),
        ("effort", "[level]", "Set reasoning effort (thinking level) for this session", K, true),
        ("advisor", "", "Toggle the advisor (a second model that reviews each turn and injects notes)", P, true),
        ("export", "[--themes] [path]", "Export session to HTML file", P, true),
        ("trace", "", "Open this session's trace in the stats dashboard", P, true),
        ("dump", "", "Copy session transcript to clipboard (and write LLM request JSON to tmp)", P, true),
        ("share", "", "Share session via an encrypted link (share server or secret gist)", P, true),
        ("collab", "[start|view|list|stop|status] [relayUrl]", "Share this session live via a relay", P, true),
        ("join", "<link>", "Join a shared collab session", S, true),
        ("leave", "", "Leave the collab session", P, true),
        ("browser", "", "Toggle browser eval-prelude headless vs visible mode", P, true),
        ("copy", "", "Pick text or code from the conversation to copy", K, true),
        ("open", "", "Open the last link from the conversation in your browser (or pick one with /copy)", P, true),
        ("todo", "", "View or modify the agent's todo list", K, true),
        ("session", "", "Session management commands", P, true),
        ("jobs", "", "Show async background jobs status", P, true),
        ("usage", "", "Show provider usage and limits", P, true),
        ("stats", "[--port <port>] [--host <host>]", "Launch the local stats dashboard", P, true),
        ("changelog", "", "Show changelog entries", P, true),
        ("hotkeys", "", "Show all keyboard shortcuts", P, true),
        ("tools", "", "Show tools currently visible to the agent", P, true),
        ("context", "", "Browse context usage and detailed content", K, true),
        ("extensions", "", "Open Extension Control Center dashboard", K, true),
        ("agents", "", "Open the agents hub (per-agent model, prewalk, and advisor)", K, true),
        ("git", "[revision]", "Open the git UI (split diff viewer, staging, commit composer)", K, true),
        ("local", "[name]", "Open a session local:// file in $EDITOR (picker when no name given)", K, true),
        ("hub", "", "Open the live Agent Hub (subagents, including finished ones)", K, true),
        ("branch", "", "Rewind to a previous message, keeping the old path as a branch", S, true),
        ("fork", "", "Fork this session, or open it in a multiplexer pane or window", S, true),
        ("tree", "", "Navigate session tree (switch branches)", K, true),
        ("login", "[provider|redirect URL]", "Login with OAuth provider", K, true),
        ("logout", "[provider]", "Logout from OAuth provider", K, true),
        ("mcp", "<subcommand>", "Manage MCP servers (add, list, remove, test)", P, true),
        ("commit", "[instructions]", "Commit only the changes this agent and its subagents made", P, true),
        ("ssh", "<subcommand>", "Manage SSH hosts (add, list, remove)", P, true),
        ("new", "", "Start a new session", S, true),
        ("fresh", "", "Reset provider stream state without changing the local transcript", P, true),
        ("clear", "", "Clear the conversation context in place, keeping the session", P, true),
        ("delete", "", "Delete the current session and start a new one", S, true),
        ("compact", "", "Manually compact the session context", P, true),
        ("shake", "", "Drop heavy content from context (tool results, large blocks)", P, true),
        ("handoff", "[focus instructions]", "Summarize the session into a handoff document and compact in place", P, true),
        ("resume", "[session id|@claude|@codex]", "Resume a different session", S, true),
        ("pin", "[session id]", "Pin or unpin a session at the top of the resume list", P, true),
        ("unpin", "[session id]", "Unpin a session from the top of the resume list", P, true),
        // The answer is kept: a side question in the record (`side_question`), not only in the terminal.
        ("btw", "[question]", "Ask a side question, or browse this session's BTW history", P, true),
        ("tan", "<work>", "Run a full background agent on tangential work", P, true),
        ("omfg", "<complaint>", "Forge a TTSR rule from a complaint to stop a recurring behavior", P, true),
        ("cleanse", "[request] [--all]", "Detect and fix project diagnostics with weighted parallel subagents", P, true),
        ("retry", "", "Retry the last failed agent turn", P, true),
        ("debug", "", "Open debug tools selector", K, true),
        ("memory", "", "Inspect and operate memory maintenance", P, true),
        ("rename", "[title]", "Rename the current session (omit title to generate)", P, true),
        ("move", "[<path>]", "Move the current session to a different directory", S, true),
        ("wt", "[<branch>]", "Move this session into a new worktree, changes included", S, true),
        ("add-dir", "<path>", "Add a workspace directory to this session (multi-root)", P, true),
        ("remove-dir", "<path>", "Remove a workspace directory from this session", P, true),
        ("dirs", "", "List this session's workspace directories", P, true),
        ("exit", "", "Exit the application", X, true),
        ("restart", "", "Restart omp with the same launch flags, resuming this session", X, true),
        ("marketplace", "", "Manage marketplace plugin sources and installed plugins", P, true),
        ("plugins", "", "View and manage installed plugins", K, true),
        ("reload-plugins", "", "Reload all plugins (skills, commands, hooks, tools, agents, MCP)", P, true),
        ("skills", "", "Search, install, and update skills from the skills.omp.sh registry", P, true),
        ("force", "<tool-name> [prompt]", "Force next turn to use a specific tool", P, true),
        ("live", "", "Start Codex-backed realtime voice mode", P, true),
        ("record", "", "Start or stop recording this screen to a replayable file (omp play)", P, true),
        ("pause", "", "Freeze all agents (main, subagents, advisor) until resumed", P, true),
        ("forget-approvals", "", "Forget every file and folder approval Ask and remember has recorded", P, true),
        ("quit", "", "Quit the application", X, true),
        ("q", "", "Quit the application", X, false),
    ],
};

/// Claude Code 2.1.332 (closed source: no command table to take). Rows:
/// the built-in commands of its real slash menu
/// (79 rows, the two user skills there left out: they come from
/// the folder scan), in menu order, with the menu's descriptions, then the
/// rows of the official command reference (code.claude.com/docs/en/commands)
/// that menu did not show (account, platform or feature
/// dependent; marked not seen), with the reference's first sentence.
/// Removed commands (`/pr-comments`, `/ultraplan`, `/vim`) are left out.
/// Argument hints are the reference's. Classes from the reference's words:
/// it ends or replaces the process (`/exit` and its alias `/quit`,
/// `/restart` / `/update`, `/tui`, `/background` / `/bg`, `/desktop`) →
/// exit; it starts, resumes, branches, rewinds or moves the conversation
/// (`/clear`, `/resume`, `/branch`, `/rewind`, `/teleport`, `/cd`) →
/// session change; it opens a picker, dialog, panel or settings view →
/// picker; `/btw`, whose answer shows only in an overlay in the terminal
/// and is never recorded, → terminal answer; else plain. `/model
/// <name>` and `/effort <level>` save the
/// user's default (reference, model-config): Yahui never types them for a
/// setting (see [`CLAUDE_COMMANDS`]).
pub static CLAUDE: Table = Table {
    version: "2.1.332",
    source: "Claude Code 2.1.332 slash menu and the official command reference",
    rows: &[
        ("add-dir", "<path>", "Add a working directory", K, true),
        ("auto-mode-setup", "", "Teach auto mode about your environment", P, true),
        ("autocompact", "[auto|<tokens>]", "Set how full the context gets before auto-summarizing", P, true),
        ("background", "[prompt]", "Send this session to the background and free the terminal", X, true),
        ("branch", "[name]", "Create a branch of the current conversation at this point", S, true),
        ("btw", "[question]", "Ask a side question without interrupting Claude", T, true),
        ("bug", "[report]", "Report a bug or share your session", K, true),
        ("cd", "<path>", "Move this session to a new working directory", S, true),
        ("clear", "[name]", "Start a new session with empty context; loops carry over, and the old one stays in", S, true),
        ("resume", "[session]", "Resume a conversation by ID or name, or open the session picker", S, true),
        ("color", "[color|default]", "Set the prompt bar color for this session", P, true),
        ("compact", "[instructions]", "Free up context by summarizing the conversation so far", P, true),
        ("config", "[key=value ...]", "Open settings", K, true),
        ("context", "[all]", "Show what fills the context", P, true),
        ("copy", "[N]", "Copy the last response to clipboard (/copy 2 for the one before)", P, true),
        ("diff", "", "Toggle the diff panel showing uncommitted changes", K, true),
        ("effort", "[level|auto|status|ultracode [on|off]]", "Set the model's effort level", K, true),
        ("exit", "", "Exit the CLI", X, true),
        ("export", "[filename]", "Export this session to a file or clipboard", K, true),
        ("fast", "[on|off]", "Toggle fast mode (Opus)", P, true),
        ("feedback", "[report]", "Send feedback to Anthropic or report a bug", K, true),
        ("focus", "", "Toggle focus view: just your prompt, summary, and response", P, true),
        ("fork", "[prompt]", "Copy this conversation into a new background session and keep working here", P, true),
        ("goal", "[condition|clear]", "Set a goal Claude checks before stopping", P, true),
        ("help", "", "Show help and available commands", K, true),
        ("hooks", "", "View hook configurations for tool events", K, true),
        ("ide", "", "Manage IDE integrations and show status", K, true),
        ("keybindings", "", "Open your keyboard shortcuts file", K, true),
        ("list-agents", "", "List subagents, teammates, and other Claude sessions you can message", P, true),
        ("logout", "", "Sign out from your Anthropic account", P, true),
        ("mcp", "[reconnect (<server>|all)|enable|disable [<server>|all]]", "Manage MCP servers", K, true),
        ("memory", "", "Edit CLAUDE.md files and memory settings", K, true),
        ("mobile", "", "Show QR code to download the Claude mobile app", K, true),
        ("model", "[model]", "Switch the AI model and save it as your default for new sessions", K, true),
        ("output-style", "[style]", "List output styles or switch to one", K, true),
        ("permissions", "", "Manage allow and deny tool permission rules", K, true),
        ("plan", "[description]", "Turn on plan mode or view the plan", P, true),
        ("plugin", "[subcommand]", "Manage Claude Code plugins", K, true),
        ("powerup", "", "Learn Claude Code features in short lessons", K, true),
        ("radio", "", "Listen to Claude FM lo-fi radio", P, true),
        ("recap", "", "Generate a one-line session recap now", P, true),
        ("release-notes", "", "View release notes", K, true),
        ("reload-plugins", "[--force]", "Activate pending plugin changes in the current session", P, true),
        ("reload-skills", "", "Pick up skills added or changed on disk during this session", P, true),
        ("rename", "[name]", "Rename the current conversation", P, true),
        ("rewind", "", "Restore earlier code, conversation, or both", S, true),
        ("sandbox", "", "Toggle sandbox mode", P, true),
        ("scroll-speed", "", "Adjust mouse wheel scroll speed", K, true),
        ("skills", "", "List available skills", K, true),
        ("status", "", "Show version, account, model, MCP servers, and setup warnings", K, true),
        ("stickers", "", "Check Claude Code sticker availability", P, true),
        ("subtask", "<task>", "Send a subagent off with your full context; its result comes back here", P, true),
        ("tasks", "", "View and manage this session's background work", K, true),
        ("terminal-setup", "", "Set up Shift+Enter for newlines", P, true),
        ("theme", "", "Change the theme", K, true),
        ("tui", "[classic|fullscreen]", "Set the terminal UI renderer (classic | fullscreen)", X, true),
        ("usage", "", "Show session cost, plan usage, and activity stats", K, true),
        ("workflows", "", "Browse running and completed workflows", K, true),
        ("batch", "<instruction>", "Plan a large change; background agents each open a PR", P, true),
        ("claude-api", "[migrate|upgrade|api-version|managed-agents-onboard|managed-agents-secure|prompt-audit|cost-optimize|latency-optimize|build-eval|hillclimb|preserved-thinking-migration]", "Build and debug apps that use the Claude API", P, true),
        ("code-review", "[low|medium|high|xhigh|max|ultra] [--fix] [--comment] [--max-findings n|all|default] [pr#|branch|path]", "Review the current diff or a PR for bugs", P, true),
        ("dataviz", "[request]", "Chart and dashboard design guidance", P, true),
        ("debug", "[description]", "Turn on debug logging and investigate problems", P, true),
        ("deep-research", "<question>", "[dynamic workflow] Deep research harness — fan-out web searches, fetch sources,", P, true),
        ("doctor", "[prompt-audit [path]]", "Health-check your setup and fix issues: installation, unused extensions, duplicated", P, true),
        ("fewer-permission-prompts", "", "Pre-approve safe read-only commands based on your usage", P, true),
        ("init", "", "Initialize a new CLAUDE.md file with codebase documentation", P, true),
        ("insights", "", "Generate a report analyzing your Claude Code sessions", P, true),
        ("loop", "[interval] [prompt]", "Repeat a prompt or command on an interval (e.g. /loop 5m /foo)", P, true),
        ("plugin-authoring", "", "Write a mod: a live pane, view or behaviour change in Claude Code", P, true),
        ("run", "", "Launch this project’s app to see your change working", P, true),
        ("run-skill-generator", "", "Create a skill that knows how to run this project’s app", P, true),
        ("security-review", "", "Complete a security review of the pending changes on the current branch", P, true),
        ("simplify", "[target]", "Clean up the changed code without changing behavior", P, true),
        ("statusline", "", "Set up the status line", P, true),
        ("team-onboarding", "", "Help teammates ramp on Claude Code with a guide from your usage", P, true),
        ("update-config", "[request]", "Change settings: hooks, permissions, environment variables", P, true),
        ("verify", "", "Try your change and report if it works", P, true),
        ("workflow-authoring", "", "Load the reference for writing Workflow tool scripts", P, true),
        ("advisor", "[model|off]", "Enable or disable the advisor tool, which consults a second model for guidance at key moments during a task", P, false),
        ("agents", "", "Print a reminder to ask Claude to create or manage subagents, or to edit .claude/agents/ or ~/.claude/agents/ ", K, false),
        ("artifact-capabilities", "", "Skill", P, false),
        ("artifact-diagramming", "", "Skill", P, false),
        ("artifacts", "", "List the artifacts you own or that are shared with you, then attach one to the session, open it in your browse", P, false),
        ("autofix-pr", "[prompt]", "Spawn a cloud session that watches the current branch's PR and pushes fixes when CI fails or reviewers leave c", P, false),
        ("chrome", "", "Configure Claude in Chrome settings", K, false),
        ("claude-approvals", "[what to change or explain]", "Skill", P, false),
        ("claude-in-chrome", "[task]", "Skill", P, false),
        ("cost", "", "Alias for /usage", P, false),
        ("design", "[brief]", "Skill", P, false),
        ("design-login", "", "Authorize design-system access for /design-sync with your claude.ai account", P, false),
        ("design-sync", "[hint]", "Skill", P, false),
        ("desktop", "", "Continue the current session in the Claude Code Desktop app", X, false),
        ("heapdump", "", "Write a JavaScript heap snapshot and a memory breakdown to ~/Desktop, or your home directory on Linux without ", P, false),
        ("import", "[codex|gemini|cursor] [--dry-run] [--yes]", "Bring configuration from OpenAI Codex, Google Gemini CLI, or Cursor on your machine into Claude Code, includin", P, false),
        ("install-github-app", "", "Install the Claude GitHub App for a repository, with an optional step to set up GitHub Actions workflows and s", P, false),
        ("install-slack-app", "", "Install the Claude Slack app", P, false),
        ("login", "", "Sign in to your Anthropic account", K, false),
        ("motion", "[brief]", "Skill", P, false),
        ("passes", "", "Share a free week of Claude Code with friends", P, false),
        ("privacy-settings", "", "View and update your privacy settings or get a link to them on claude.ai", K, false),
        ("rate-limit-options", "", "Show ways to keep working when a claude.ai usage limit blocks a request: wait and continue automatically when ", K, false),
        ("remote-control", "", "Make this session available for Remote Control from claude.ai", P, false),
        ("remote-env", "", "Choose the default cloud environment for cloud sessions you start from the CLI", K, false),
        ("restart", "", "Restart Claude Code and resume this session, which applies an installed update", X, false),
        ("review", "[low|medium|high|xhigh|max|ultra] [--fix] [--comment] [--max-findings n|all|default] [pr#|branch|path]", "Alias of /code-review: reviews the current diff, or a PR number, branch, or path you pass, such as /review 123", P, false),
        ("schedule", "[description]", "Create, update, list, or run cloud scheduled tasks, formerly routines", P, false),
        ("setup-bedrock", "", "Configure Amazon Bedrock authentication, region, and model pins through an interactive wizard", K, false),
        ("setup-vertex", "", "Configure Google Cloud's Agent Platform authentication, project, region, and model pins through an interactive", K, false),
        ("ship", "[level] [pr] [+bot]", "Skill", P, false),
        ("ship:review", "", "Alias for /code-review", P, false),
        ("skill-doctor", "", "Show what each of your skills costs in context and how often it gets used, so you can find skills to turn off", P, false),
        ("slides", "[brief]", "Skill", P, false),
        ("stats", "", "Alias for /usage", P, false),
        ("steward", "[pr] [+bot]", "Skill", P, false),
        ("stop", "", "Stop the background session you're attached to, or the one you send it to as a peek reply; the transcript and ", P, false),
        ("teleport", "", "Pull a cloud session into this terminal", S, false),
        ("ultrareview", "[PR or branch]", "Run a deep, multi-agent code review in a cloud sandbox with ultrareview", P, false),
        ("upgrade", "", "Open the upgrade page in your browser to switch to a higher plan tier", K, false),
        ("usage-credits", "", "Configure usage credits, or request them from your admin, when you hit a limit", K, false),
        ("voice", "[hold|tap|off]", "Toggle voice dictation, or enable it in a specific mode", P, false),
        ("web-setup", "", "Connect your GitHub account for cloud sessions using your local gh CLI credentials", P, false),
        ("whiteboard", "[brief]", "Skill", P, false),
        ("quit", "", "Alias of /exit", X, false),
        ("update", "", "Alias of /restart", X, false),
        ("bg", "", "Alias of /background", X, false),
    ],
};

/// opencode 2.4.2: the real slash menu (51 rows, menu order, descriptions
/// as shown) plus
/// `/redo`, which the menu lists only while an `/undo` is staged. Classes
/// from what each row opened there and the TUI docs (opencode.ai/docs/tui,
/// /keybinds): a row that opens a dialog, picker or viewer is `picker`; one
/// that starts, switches, forks or moves the session (`/new`, `/clear`, the
/// session list rows, `/fork`, `/cd`) is `session_change`; `/exit`, `/q`,
/// `/quit` end the app and `/update` replaces it.
pub static OPENCODE: Table = Table {
    version: "2.4.2",
    source: "opencode 2.4.2 slash menu (observed) and TUI docs",
    rows: &[
        ("agents", "", "Switch agent", K, true),
        ("auth", "", "Connect an integration", K, true),
        ("automation", "", "create an automation, or list, pause, resume and delete this project's automations", P, true),
        ("btw", "<question>", "One-shot answer from the session's context without adding to the conversation", K, true),
        ("cd", "", "Change working directory", S, true),
        ("clear", "", "Clear session", S, true),
        ("compact", "", "Compact session", P, true),
        ("connect", "", "Connect an integration", K, true),
        ("continue", "", "Switch session", S, true),
        ("copy", "", "Copy last assistant message", P, true),
        ("debug", "", "View debug info", K, true),
        ("diff", "", "Open diff viewer", K, true),
        ("editor", "", "Open editor", K, true),
        ("effort", "", "Switch model variant", K, true),
        ("exit", "", "Exit the app", X, true),
        ("export", "", "Export session transcript", K, true),
        ("fork", "", "Fork session", S, true),
        ("goal", "", "keep working until an objective is met [pause|resume|clear]", P, true),
        ("help", "", "Help", K, true),
        ("highlights", "", "Show release highlights", K, true),
        ("init", "", "guided AGENTS.md setup", P, true),
        ("login", "", "Connect an integration", K, true),
        ("mcps", "", "MCP servers", K, true),
        ("models", "", "Switch model", K, true),
        ("new", "", "New session", S, true),
        ("open", "", "Open session or project", S, true),
        ("pair", "", "Pair device", K, true),
        ("plugins", "", "Plugins", K, true),
        ("project", "", "Open session or project", S, true),
        ("projects", "", "Open session or project", S, true),
        ("q", "", "Exit the app", X, true),
        ("quit", "", "Exit the app", X, true),
        ("redo", "", "Redo", P, true),
        ("reload", "", "Reload configuration", P, true),
        ("rename", "", "Rename session", K, true),
        ("resume", "", "Switch session", S, true),
        ("review", "", "review changes [commit|branch|pr], defaults to uncommitted", P, true),
        ("sessions", "", "Switch session", S, true),
        ("settings", "", "Open settings", K, true),
        ("skills", "", "Skills", K, true),
        ("stats", "", "Usage statistics", K, true),
        ("status", "", "View status", K, true),
        ("terminal", "", "New terminal", K, true),
        ("themes", "", "Switch theme", K, true),
        ("thinking", "", "Switch model variant", K, true),
        ("timeline", "", "Jump to message", K, true),
        ("undo", "", "Undo previous message", P, true),
        ("update", "", "Update OpenCode", X, true),
        ("usage", "", "View usage", K, true),
        ("variants", "", "Switch model variant", K, true),
        ("web", "", "Pair device", K, true),
        ("worktrees", "", "Manage workspaces", K, true),
    ],
};

/// Antigravity CLI 1.5.18 (closed source, so no source table): the real
/// slash menu (menu order
/// and descriptions as shown: 26 built-in rows, then the bundled skills
/// `/goal` … `/antigravity-guide`, then the user's skills), the rows the
/// bare menu hides but a typed prefix shows (`/clear`, `/fork`, `/resume`,
/// `/rewind`, `/config`, `/codesearch`, `/exit`; aliases such as `/new`
/// appear in parentheses), `/swarm` (a bundled plugin), and the official
/// command reference's other rows (not seen: account or feature dependent;
/// `/usage` answered "Not available with a Gemini API key"). Classes from
/// the reference and what each row opened there: a panel, picker or
/// overlay is `picker`; `/clear`, `/fork`, `/resume`, `/rewind` move or
/// rewrite the conversation (`session_change`); `/exit` and `/quit` end
/// the process. `/model` and `/effort` save the choice for later sessions
/// (reference): pickers, never typed by Yahui as a switch.
pub static AGY: Table = Table {
    version: "1.5.18",
    source: "Antigravity CLI 1.5.18 slash menu and the official command reference",
    rows: &[
        ("add-dir", "<path>", "Add a directory to the workspace", P, true),
        ("agents", "", "List available custom agents", K, true),
        ("artifact", "", "View and review artifacts", K, true),
        ("btw", "<query>", "Ask a side question without interrupting the current task", P, true),
        ("changelog", "", "Show release notes and changes", K, true),
        ("context", "", "Visualize current context usage", K, true),
        ("copy", "[n|btw]", "Copy the last planner response to the clipboard, the n-th with '/copy n', or the latest /btw answer", P, true),
        ("diff", "", "View uncommitted changes and per-turn diffs", K, true),
        ("effort", "[level]", "Set the reasoning effort", K, true),
        ("feedback", "", "Submit qualitative feedback to improve the agent", K, true),
        ("help", "", "Show available commands and keybindings", K, true),
        ("hooks", "", "Manage hook configurations for tool events", K, true),
        ("keybindings", "", "Set custom keybindings", K, true),
        ("logout", "", "Log out", P, true),
        ("mcp", "", "Manage MCP servers", K, true),
        ("model", "", "Set a model, or run a single prompt on another model", K, true),
        ("open", "<path>", "Open a file or view opened/edited files", K, true),
        ("permissions", "", "Manage tool permissions", K, true),
        ("plugin", "", "Manage, discover, install, uninstall, enable, and disable plugins", K, true),
        ("projects", "", "Create and edit projects", K, true),
        ("rename", "<name>", "Rename the current conversation", P, true),
        ("skills", "", "List available skills", K, true),
        ("statusline", "", "Toggle the statusline", K, true),
        ("tasks", "", "View background tasks", K, true),
        ("thinking", "", "Toggle streaming the model's full thinking in the transcript", P, true),
        ("title", "[on|off]", "Toggle custom terminal window title", P, true),
        ("goal", "<objective>", "Run until the specified goal is completely finished.", P, true),
        ("compact", "[message]", "Compact the conversation now (summarize history to free up the context window).", P, true),
        ("schedule", "<when> <task>", "Run an instruction on a recurring schedule or as a one-time timer.", P, true),
        ("browser", "<task>", "Invoke a browser agent for web tasks.", P, true),
        ("plan", "[task]", "Plan carefully before executing a task.", P, true),
        ("grill-me", "[task]", "Interview me to align on a plan.", P, true),
        ("learn", "[instruction]", "Reflect on recent successes or corrections to capture reusable skills or rules.", P, true),
        ("agy-customizations", "[request]", "Comprehensive guide and reference for the Antigravity Customization System", P, true),
        ("antigravity-guide", "[question]", "Provides a comprehensive guide, quick reference, and sitemap for Google Antigravity", P, true),
        ("clear", "", "Clear conversation and start a new one", S, true),
        ("fork", "", "Create a branch of the current conversation at this point, optionally specifying a project ID to fork into", S, true),
        ("resume", "", "Browse and resume past conversations", S, true),
        ("rewind", "", "Rewind conversation to a previous message", S, true),
        ("config", "", "Open settings panel", K, true),
        ("codesearch", "<query>", "Search code in the workspace (usage: /codesearch <query>)", K, true),
        ("swarm", "<task>", "(Preview & Quota Heavy) Run a swarm: several agents working in parallel on one task", P, true),
        ("exit", "", "Exit the CLI", X, true),
        ("quit", "", "Alias of /exit", X, false),
        ("boost", "<task>", "Run on-demand multi-agent deep reasoning loops.", P, false),
        ("credits", "", "View remaining AI credits and purchase links.", K, false),
        ("remote-control", "[on|off]", "Toggle Remote Control for the active terminal session.", P, false),
        ("teamwork", "<task>", "Launch collaborative multi-agent teams for long-horizon projects (paid plans).", P, false),
        ("usage", "", "Display model quota usage.", P, false),
        ("voice", "", "Talk with the agent by voice (/voice live) or dictate a prompt (/voice dictate).", K, false),
    ],
};

/// Where an agent keeps its own command, prompt and skill files, and how a
/// file becomes a command.
#[derive(Debug, Clone, Copy)]
pub struct Folders {
    /// User command or prompt folders, relative to the home (`*.md`, direct
    /// children); the file name is the command (`/name`).
    pub user_commands: &'static [&'static str],
    /// Project command folders, relative to the working directory.
    pub project_commands: &'static [&'static str],
    /// User skill folders, relative to the home (`<dir>/SKILL.md`).
    pub user_skills: &'static [&'static str],
    /// Project skill folders, looked up from the working directory up to
    /// the repository root.
    pub project_skills: &'static [&'static str],
    /// How a skill is invoked: the prefix before its name (`/skill:`, `$`).
    pub skill_prefix: &'static str,
}

/// Codex 0.170 lists no command files in its slash menu (custom prompts
/// are gone from the menu; `/presets` is its own store). Skills are `$name`
/// mentions (developers.openai.com/codex/skills: `~/.agents/skills`, the
/// repository's `.agents/skills`; `~/.codex/skills` still read).
pub static CODEX_FOLDERS: Folders = Folders {
    user_commands: &[],
    project_commands: &[],
    user_skills: &[".agents/skills", ".codex/skills"],
    project_skills: &[".agents/skills"],
    skill_prefix: "$",
};

/// pi 1.6.1 docs (`prompt-templates.md`, `skills.md`): prompt templates in
/// `~/.pi/agent/prompts` and the project's `.pi/prompts` (after project
/// trust); skills in `~/.pi/agent/skills`, `~/.agents/skills`, the
/// project's `.pi/skills` and `.agents/skills`, invoked as `/skill:name`.
pub static PI_FOLDERS: Folders = Folders {
    user_commands: &[".pi/agent/prompts"],
    project_commands: &[".pi/prompts"],
    user_skills: &[".pi/agent/skills", ".agents/skills"],
    project_skills: &[".pi/skills", ".agents/skills"],
    skill_prefix: "/skill:",
};

/// omp 18.22.2 (`docs/slash-command-internals.md`): native commands in
/// `~/.omp/agent/commands` and the project's `.omp/commands`; project
/// Claude, Codex and OpenCode command folders are read by default; skills
/// as `/skill:name`.
pub static OMP_FOLDERS: Folders = Folders {
    user_commands: &[".omp/agent/commands"],
    project_commands: &[".omp/commands", ".claude/commands", ".codex/commands", ".opencode/commands"],
    user_skills: &[".omp/agent/skills", ".agents/skills"],
    project_skills: &[".omp/skills", ".agents/skills"],
    skill_prefix: "/skill:",
};

/// Claude Code (code.claude.com/docs/en/skills, /slash-commands): custom
/// commands in `~/.claude/commands` and the project's `.claude/commands`,
/// skills in `~/.claude/skills` and the project's `.claude/skills` (looked
/// up the parent folders too), invoked as `/name`. Plugin skills and
/// commands: see [`claude_plugin_commands`].
pub static CLAUDE_FOLDERS: Folders = Folders {
    user_commands: &[".claude/commands"],
    project_commands: &[".claude/commands"],
    user_skills: &[".claude/skills"],
    project_skills: &[".claude/skills"],
    skill_prefix: "/",
};

/// opencode (opencode.ai/docs/commands): commands are `*.md` files in
/// `~/.config/opencode/commands` and the project's `.opencode/commands`
/// (the legacy singular `command/` is read too; nested folders become
/// `/dir/name` and are not listed here). Skills are not slash commands in
/// opencode (its `/skills` picker lists them; the model loads them with its
/// skill tool), so no skill folder is scanned.
pub static OPENCODE_FOLDERS: Folders = Folders {
    user_commands: &[".config/opencode/commands", ".config/opencode/command"],
    project_commands: &[".opencode/commands", ".opencode/command"],
    user_skills: &[],
    project_skills: &[],
    skill_prefix: "/",
};

/// Antigravity CLI (antigravity.google/docs/skills): every skill is a slash
/// command `/<name>` in the TUI; skills live in the workspace's
/// `.agents/skills` (legacy `.agent/skills`, and the parent folders up to
/// the repository root), `~/.gemini/config/skills`, and for the CLI only
/// `~/.gemini/antigravity-cli/skills` and `~/.gemini/skills`; plugins'
/// skills: [`agy_plugin_commands`]. No custom command files are documented.
pub static AGY_FOLDERS: Folders = Folders {
    user_commands: &[],
    project_commands: &[],
    // 1.5.18's real menu also lists the skills of `~/.agents/skills` (the
    // folder several agents share; not on the skills page).
    user_skills: &[".gemini/config/skills", ".gemini/antigravity-cli/skills", ".gemini/skills", ".agents/skills"],
    project_skills: &[".agents/skills", ".agent/skills"],
    skill_prefix: "/",
};

/// The commands of one agent: its table, its folders and its settings.
pub struct CommandsDef {
    pub table: &'static Table,
    pub folders: &'static Folders,
    /// Reads the model and effort choices (home, working directory).
    pub settings: fn(&Path) -> Vec<SettingChoices>,
    /// What the list leaves out, in words.
    pub notes: &'static [&'static str],
    /// Further command files the agent loads (Claude Code's installed
    /// plugins), from the home.
    pub extra: Option<fn(&Path) -> Vec<AgentCommand>>,
    /// The agent's own model catalog query; where it answers, its choices
    /// replace [`Self::settings`]'.
    pub catalog: Option<&'static CatalogDef>,
}

pub static CODEX_COMMANDS: CommandsDef = CommandsDef {
    table: &CODEX,
    folders: &CODEX_FOLDERS,
    settings: codex_settings,
    notes: &[],
    extra: None,
    catalog: None,
};
pub static PI_COMMANDS: CommandsDef = CommandsDef {
    table: &PI,
    folders: &PI_FOLDERS,
    settings: pi_settings,
    notes: &["Commands added by pi extensions are not listed (only the running pi knows them)."],
    extra: None,
    catalog: None,
};
pub static OMP_COMMANDS: CommandsDef = CommandsDef {
    table: &OMP,
    folders: &OMP_FOLDERS,
    settings: omp_settings,
    notes: &["Commands added by omp extensions and plugins are not listed (only the running omp knows them)."],
    extra: None,
    catalog: None,
};

pub static OPENCODE_COMMANDS: CommandsDef = CommandsDef {
    table: &OPENCODE,
    folders: &OPENCODE_FOLDERS,
    settings: opencode_settings,
    notes: &[
        "Commands defined in opencode's JSON configuration, nested command folders and commands of plugins are not listed (only the running opencode knows them all).",
    ],
    extra: None,
    catalog: None,
};

/// opencode's settings: the model list and a model's variants (its
/// efforts) come from opencode's providers and plugins at run time, not
/// from a file Yahui reads; the variant picker remembers the choice per
/// model in opencode's state (`~/.local/state/opencode/model.json`, also
/// for later sessions; observed 2.4.2). Both are switched in opencode's own
/// pickers.
pub fn opencode_settings(_home: &Path) -> Vec<SettingChoices> {
    vec![
        SettingChoices {
            category: SettingCategory::Model,
            options: Vec::new(),
            source: None,
            unknown: Some("opencode lists its models only in its own picker".to_owned()),
            switch: SwitchMethod::Terminal,
            scope: None,
            terminal_command: Some("/models".into()),
        },
        SettingChoices {
            category: SettingCategory::Effort,
            options: Vec::new(),
            source: None,
            unknown: Some("a model's variants are listed in opencode's picker, which also keeps the choice for later sessions".to_owned()),
            switch: SwitchMethod::Terminal,
            scope: None,
            terminal_command: Some("/variants".into()),
        },
    ]
}

pub static AGY_COMMANDS: CommandsDef = CommandsDef {
    table: &AGY,
    folders: &AGY_FOLDERS,
    settings: agy_settings,
    notes: &["Commands of MCP servers and skills agy loads from elsewhere are not listed (only the running agy knows them all)."],
    extra: Some(agy_plugin_commands),
    catalog: Some(&AGY_CATALOG),
};

/// agy's plugin skills (antigravity.google/docs/skills: `~/.gemini/config/
/// plugins/<plugin>/skills/`), `/<name>` like any skill; at most 32
/// plugins.
pub fn agy_plugin_commands(home: &Path) -> Vec<AgentCommand> {
    let Ok(rd) = fs::read_dir(home.join(".gemini/config/plugins")) else { return Vec::new() };
    let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).take(32).collect();
    dirs.sort();
    let mut out = Vec::new();
    for d in dirs {
        let name = d.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        out.extend(skill_files(&d.join("skills"), "/", &format!("plugin {name}")));
    }
    out
}

/// agy's settings without its catalog ([`AGY_CATALOG`] did not answer):
/// the models are not on disk, so the chips open agy's own pickers. Both
/// `/model` and `/effort` keep the choice for later sessions (reference:
/// "persists across sessions"); `--model` / `--effort` are start flags.
pub fn agy_settings(_home: &Path) -> Vec<SettingChoices> {
    vec![
        SettingChoices {
            category: SettingCategory::Model,
            options: Vec::new(),
            source: None,
            unknown: Some("agy lists its models only in its own picker, which keeps the choice for later sessions".to_owned()),
            switch: SwitchMethod::Terminal,
            scope: None,
            terminal_command: Some("/model".into()),
        },
        SettingChoices {
            category: SettingCategory::Effort,
            options: Vec::new(),
            source: None,
            unknown: Some("a model's effort levels are shown by agy's /effort (not every model has them)".to_owned()),
            switch: SwitchMethod::Terminal,
            scope: None,
            terminal_command: Some("/effort".into()),
        },
    ]
}

pub static CLAUDE_COMMANDS: CommandsDef = CommandsDef {
    table: &CLAUDE,
    folders: &CLAUDE_FOLDERS,
    settings: claude_settings,
    notes: &["Commands of MCP servers and of plugins Claude Code syncs from an account are not listed (only the running Claude Code knows them)."],
    extra: Some(claude_plugin_commands),
    catalog: Some(&CLAUDE_CATALOG),
};

/// Claude Code's installed plugins (code.claude.com/docs/en/plugins/loading:
/// `~/.claude/plugins/installed_plugins.json` records each install with its
/// `installPath`): each plugin's `skills/<name>/SKILL.md` and
/// `commands/*.md`, named `/<plugin>:<name>` (the plugin's name from its
/// `.claude-plugin/plugin.json`, else the install key before `@`). Whether a
/// plugin is enabled is not read (it lives in settings files that hold
/// secrets too); at most 32 plugins.
pub fn claude_plugin_commands(home: &Path) -> Vec<AgentCommand> {
    let Some(v) = json_file(&home.join(".claude/plugins/installed_plugins.json")) else { return Vec::new() };
    let mut installs: Vec<(String, PathBuf)> = Vec::new();
    fn walk(key: &str, v: &serde_json::Value, out: &mut Vec<(String, PathBuf)>, depth: usize) {
        if depth > 4 || out.len() >= 32 {
            return;
        }
        match v {
            serde_json::Value::Object(m) => {
                if let Some(p) = m.get("installPath").and_then(|x| x.as_str()) {
                    out.push((key.split('@').next().unwrap_or(key).to_owned(), PathBuf::from(p)));
                    return;
                }
                for (k, x) in m {
                    walk(if k.contains('@') { k } else { key }, x, out, depth + 1);
                }
            }
            serde_json::Value::Array(a) => a.iter().for_each(|x| walk(key, x, out, depth + 1)),
            _ => {}
        }
    }
    walk("", &v, &mut installs, 0);
    let mut out = Vec::new();
    for (key, root) in installs {
        let name = json_file(&root.join(".claude-plugin/plugin.json"))
            .and_then(|m| m.get("name").and_then(|n| n.as_str()).map(str::to_owned))
            .unwrap_or(key);
        if !valid_name(&name) {
            continue;
        }
        let shown = format!("plugin {name}");
        for mut c in skill_files(&root.join("skills"), "/", &shown).into_iter().chain(command_files(&root.join("commands"), CommandOrigin::User, &shown)) {
            c.text = format!("/{name}:{}", c.text.trim_start_matches('/'));
            c.origin = CommandOrigin::Skill;
            out.push(c);
        }
    }
    out
}

/// Claude Code's settings without its catalog ([`CLAUDE_CATALOG`] did not
/// answer): its models are not on disk in a documented form and every
/// typed switch saves the user's default (`/model <name>`, `/effort
/// <level>`: model-config docs), so the chips open its own pickers, where
/// `s` applies a choice to this session only.
pub fn claude_settings(_home: &Path) -> Vec<SettingChoices> {
    vec![
        SettingChoices {
            category: SettingCategory::Model,
            options: Vec::new(),
            source: None,
            unknown: Some("Claude Code lists its models only in its own picker; press s there for this session only".to_owned()),
            switch: SwitchMethod::Terminal,
            scope: None,
            terminal_command: Some("/model".into()),
        },
        SettingChoices {
            category: SettingCategory::Effort,
            options: ["low", "medium", "high", "xhigh", "max"].iter().map(|l| SettingOption { value: (*l).to_owned(), label: None, description: None, efforts: None, resolved_model: None }).collect(),
            source: Some("Claude Code's effort levels (2.1.332 slider)".to_owned()),
            unknown: Some("a typed /effort level is saved as the default; in the slider, s applies it to this session only".to_owned()),
            switch: SwitchMethod::Terminal,
            scope: None,
            terminal_command: Some("/effort".into()),
        },
    ]
}

// ---------------------------------------------------------------------
// Catalogs: the agent's own model list, from a query of the agent.

/// A query of the agent's own model catalog. The source runs it the way a
/// new terminal would run the agent (the user's login shell, its startup
/// files), in the session's folder, nothing on its input, with a time
/// limit, and caches the answer per agent version and folder. A query
/// writes nothing and changes no setting.
#[derive(Debug)]
pub struct CatalogDef {
    /// The agent's executable ([`crate::launch::LaunchDef::executable`]).
    pub executable: &'static str,
    pub args: &'static [&'static str],
    /// One line piped into the agent (its input then ends).
    pub input: Option<&'static str>,
    /// The choices from the agent's output (only the query's lines, between
    /// the source's markers); `None`: no catalog in it.
    pub parse: fn(&str) -> Option<Vec<SettingChoices>>,
}

/// Claude Code (2.1.332, 2.1.339): the SDK's `initialize` control request
/// in print mode answers with `models[]` (`value`, `resolvedModel`,
/// `displayName`, `description`, `supportedEffortLevels`) in the picker's
/// order. No
/// session is written (`--no-session-persistence`), no MCP server starts
/// (`--strict-mcp-config` without a config) and no hook runs
/// (`disableAllHooks`).
pub static CLAUDE_CATALOG: CatalogDef = CatalogDef {
    executable: "claude",
    args: &[
        "-p",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--verbose",
        "--no-session-persistence",
        "--strict-mcp-config",
        "--settings",
        r#"{"disableAllHooks":true}"#,
    ],
    input: Some(r#"{"type":"control_request","request_id":"yahui-catalog","request":{"subtype":"initialize"}}"#),
    parse: claude_catalog,
};

/// agy (1.5.26): `agy models` prints one `id<TAB>display name` row per
/// model it can run.
pub static AGY_CATALOG: CatalogDef = CatalogDef { executable: "agy", args: &["models"], input: None, parse: agy_catalog };

/// The effort levels in the agents' order, for sorting a union.
const EFFORT_ORDER: &[&str] = &["none", "minimal", "low", "medium", "high", "xhigh", "max"];

fn effort_rank(e: &str) -> usize {
    EFFORT_ORDER.iter().position(|x| *x == e).unwrap_or(EFFORT_ORDER.len())
}

/// The effort choices: every effort some model takes, in the agents' order.
fn effort_union(models: &[SettingOption]) -> Vec<SettingOption> {
    let mut all: Vec<String> = Vec::new();
    for e in models.iter().flat_map(|m| m.efforts.iter().flatten()) {
        if !all.contains(e) {
            all.push(e.clone());
        }
    }
    all.sort_by_key(|e| effort_rank(e));
    all.into_iter().map(|value| SettingOption { value, label: None, description: None, efforts: None, resolved_model: None }).collect()
}

/// The `models` array anywhere in a JSON value (the control response
/// nests its payload).
fn models_in(v: &serde_json::Value, depth: usize) -> Option<&Vec<serde_json::Value>> {
    if depth > 6 {
        return None;
    }
    match v {
        serde_json::Value::Object(m) => {
            if let Some(a) = m.get("models").and_then(|x| x.as_array()).filter(|a| a.iter().any(|x| x.get("value").is_some())) {
                return Some(a);
            }
            m.values().find_map(|x| models_in(x, depth + 1))
        }
        _ => None,
    }
}

/// Claude Code's catalog from its `initialize` answer: one model option per
/// row, in the picker's order (the walk finds a model by its place), and
/// the effort choices every model takes between them. Applied in Claude
/// Code's own pickers with `s`, this session only.
pub fn claude_catalog(out: &str) -> Option<Vec<SettingChoices>> {
    let v = out
        .lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l.trim()).ok())
        .find(|v| v.get("type").and_then(|t| t.as_str()) == Some("control_response"))?;
    let rows = models_in(&v, 0)?;
    let mut models = Vec::new();
    for m in rows {
        let Some(value) = m.get("value").and_then(|x| x.as_str()).filter(|x| !x.is_empty()) else { return None };
        models.push(SettingOption {
            value: value.to_owned(),
            label: m.get("displayName").and_then(|x| x.as_str()).map(str::to_owned),
            description: m.get("description").and_then(|x| x.as_str()).filter(|x| !x.is_empty()).map(str::to_owned),
            efforts: m
                .get("supportedEffortLevels")
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|e| e.as_str().map(str::to_owned)).collect()),
            // What the session's record then names (`requestedModel`): the
            // alias resolved, `[1m]` kept (2.1.332, test sessions).
            resolved_model: m.get("resolvedModel").and_then(|x| x.as_str()).filter(|r| !r.is_empty() && *r != value).map(str::to_owned),
        });
    }
    if models.is_empty() {
        return None;
    }
    let efforts = effort_union(&models);
    Some(vec![
        SettingChoices {
            category: SettingCategory::Model,
            options: models,
            source: Some("Claude Code's model catalog (its initialize answer)".to_owned()),
            unknown: None,
            switch: SwitchMethod::Command,
            scope: Some(SettingScope::Session),
            terminal_command: Some("/model".into()),
        },
        SettingChoices {
            category: SettingCategory::Effort,
            options: efforts,
            source: Some("Claude Code's model catalog (the efforts its models take)".to_owned()),
            unknown: None,
            switch: SwitchMethod::Command,
            scope: Some(SettingScope::Session),
            terminal_command: Some("/effort".into()),
        },
    ])
}

/// A built-in agy model's name and effort from its listed display name
/// (`Gemini 4 Neon (High)` → `Gemini 4 Neon`, `high`).
fn agy_native(display: &str) -> Option<(&str, String)> {
    let (name, rest) = display.rsplit_once(" (")?;
    let e = rest.strip_suffix(')')?.to_lowercase();
    (EFFORT_ORDER.contains(&e.as_str()) && !name.trim().is_empty()).then(|| (name.trim(), e))
}

/// agy's catalog from `agy models`: a built-in model is listed once per
/// effort (`<id>-high`, `Gemini 4 Neon (High)`) and shown once in agy's
/// picker under its name, so its rows become one option (`value`: the
/// name) with those efforts; every other row (gateway ids, whose effort is
/// part of the id) is one option whose effort cannot be changed
/// (`efforts: []`, agy: "Effort isn't adjustable"). Applied in agy's own
/// pickers, which also save the choice as agy's default.
pub fn agy_catalog(out: &str) -> Option<Vec<SettingChoices>> {
    let mut models: Vec<SettingOption> = Vec::new();
    for l in out.lines() {
        let Some((id, display)) = l.trim_end_matches('\r').split_once('\t') else { continue };
        let (id, display) = (id.trim(), display.trim());
        if id.is_empty() || id.contains(char::is_whitespace) || id.eq_ignore_ascii_case("id") || id.chars().any(char::is_control) {
            continue;
        }
        if let Some((name, effort)) = agy_native(display) {
            match models.iter_mut().find(|m| m.value == name) {
                Some(m) => {
                    let e = m.efforts.get_or_insert_with(Vec::new);
                    if !e.contains(&effort) {
                        e.push(effort);
                        e.sort_by_key(|x| effort_rank(x));
                    }
                }
                None => models.push(SettingOption { value: name.to_owned(), label: None, description: None, efforts: Some(vec![effort]), resolved_model: None }),
            }
        } else if !models.iter().any(|m| m.value == id) {
            models.push(SettingOption {
                value: id.to_owned(),
                label: (display != id && !display.is_empty()).then(|| display.to_owned()),
                description: None,
                efforts: Some(Vec::new()),
                resolved_model: None,
            });
        }
    }
    if models.is_empty() {
        return None;
    }
    let efforts = effort_union(&models);
    Some(vec![
        SettingChoices {
            category: SettingCategory::Model,
            options: models,
            source: Some("agy's model list (agy models)".to_owned()),
            unknown: None,
            switch: SwitchMethod::Command,
            scope: Some(SettingScope::Default),
            terminal_command: Some("/model".into()),
        },
        SettingChoices {
            category: SettingCategory::Effort,
            options: efforts,
            source: Some("agy's model list (the efforts of its built-in models)".to_owned()),
            unknown: Some("a gateway model's effort is part of its id".to_owned()),
            switch: SwitchMethod::Command,
            scope: Some(SettingScope::Default),
            terminal_command: Some("/effort".into()),
        },
    ])
}

/// Bounds of the folder scan.
pub const MAX_FILES_PER_FOLDER: usize = 200;
pub const MAX_ENTRIES: usize = 400;
/// Bytes read from the start of a file (the frontmatter must fit).
pub const HEAD_BYTES: usize = 4096;
/// Folder depth under a skills folder (`<skills>/<group>/<name>/SKILL.md`).
pub const SKILL_DEPTH: usize = 3;
/// Characters kept of a description.
pub const DESCRIPTION_CHARS: usize = 200;

/// The command name of a typed text (`/quit now` → `quit`).
fn typed_name(text: &str) -> Option<&str> {
    let t = text.trim_start().strip_prefix('/')?;
    let w = t.split(char::is_whitespace).next().unwrap_or("");
    (!w.is_empty() && !w.contains('/')).then_some(w)
}

/// Whether a typed text runs a built-in command that ends the agent.
pub fn exits_agent(table: &Table, text: &str) -> bool {
    let Some(name) = typed_name(text) else { return false };
    table.rows.iter().any(|r| r.0 == name && r.3 == Class::Exits)
}

/// The class of a typed built-in command, if it is one.
pub fn class_of(table: &Table, text: &str) -> Option<Class> {
    let name = typed_name(text)?;
    table.rows.iter().find(|r| r.0 == name).map(|r| r.3)
}

fn behavior(c: Class) -> Option<CommandBehavior> {
    match c {
        Class::Plain => Some(CommandBehavior::Plain),
        Class::Picker => Some(CommandBehavior::Picker),
        Class::TerminalAnswer => Some(CommandBehavior::TerminalAnswer),
        Class::Session => Some(CommandBehavior::SessionChange),
        Class::Exits => None,
    }
}

/// The listed commands of an agent: the built-in table (exits left out),
/// then the user's and the project's files. `running_version`: the
/// running agent's version when known.
pub fn list(def: &CommandsDef, home: &Path, cwd: Option<&Path>, running_version: Option<&str>) -> (Vec<AgentCommand>, Vec<String>) {
    let mut out = Vec::new();
    let mut notes: Vec<String> = def.notes.iter().map(|s| (*s).to_owned()).collect();
    let same = running_version == Some(def.table.version);
    for r in def.table.rows {
        let Some(b) = behavior(r.3) else { continue };
        out.push(AgentCommand {
            text: format!("/{}", r.0),
            description: Some(r.2.to_owned()).filter(|s| !s.is_empty()),
            argument_hint: Some(r.1.to_owned()).filter(|s| !s.is_empty()),
            behavior: b,
            origin: CommandOrigin::Builtin,
            provenance: def.table.source.to_owned(),
            verified: r.4 && same,
        });
    }
    let builtin: std::collections::BTreeSet<String> = out.iter().map(|c| c.text.clone()).collect();
    let mut seen = builtin.clone();
    let mut cut = false;
    let mut push = |c: AgentCommand, out: &mut Vec<AgentCommand>, cut: &mut bool| {
        if out.len() >= MAX_ENTRIES + builtin.len() {
            *cut = true;
            return;
        }
        if seen.insert(c.text.clone()) {
            out.push(c);
        }
    };
    let f = def.folders;
    // Project first where the agent lets project files win (pi and omp
    // keep the first found; the project's own commands are the more
    // specific ones).
    if let Some(cwd) = cwd {
        for rel in f.project_commands {
            for c in command_files(&cwd.join(rel), CommandOrigin::Project, &format!("project {rel}")) {
                push(c, &mut out, &mut cut);
            }
        }
    }
    for rel in f.user_commands {
        for c in command_files(&home.join(rel), CommandOrigin::User, &format!("~/{rel}")) {
            push(c, &mut out, &mut cut);
        }
    }
    if let Some(cwd) = cwd {
        for dir in project_dirs(cwd) {
            for rel in f.project_skills {
                let shown = format!("project {rel}");
                for c in skill_files(&dir.join(rel), f.skill_prefix, &shown) {
                    push(c, &mut out, &mut cut);
                }
            }
        }
    }
    for rel in f.user_skills {
        for c in skill_files(&home.join(rel), f.skill_prefix, &format!("~/{rel}")) {
            push(c, &mut out, &mut cut);
        }
    }
    if let Some(extra) = def.extra {
        for c in extra(home) {
            push(c, &mut out, &mut cut);
        }
    }
    if cut {
        notes.push(format!("Only the first {MAX_ENTRIES} command and skill files are listed."));
    }
    (out, notes)
}

/// The working directory and its parents up to the repository root (the
/// first directory holding `.git`), at most 8.
fn project_dirs(cwd: &Path) -> Vec<PathBuf> {
    let mut v = Vec::new();
    let mut d = Some(cwd);
    while let Some(x) = d {
        v.push(x.to_path_buf());
        if x.join(".git").exists() || v.len() >= 8 {
            break;
        }
        d = x.parent();
    }
    v
}

/// The first [`HEAD_BYTES`] of a file.
fn head(p: &Path) -> Option<String> {
    let mut f = fs::File::open(p).ok()?;
    let mut buf = vec![0u8; HEAD_BYTES];
    let mut n = 0;
    while n < buf.len() {
        match f.read(&mut buf[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(_) => return None,
        }
    }
    buf.truncate(n);
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// The YAML frontmatter's simple `key: value` fields (one line each;
/// quotes removed). Nothing after the closing `---` is read.
pub fn frontmatter(text: &str) -> Vec<(String, String)> {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for l in lines {
        if l.trim() == "---" {
            break;
        }
        if l.starts_with(char::is_whitespace) {
            continue;
        }
        if let Some((k, v)) = l.split_once(':') {
            let v = v.trim().trim_matches('"').trim_matches('\'').trim();
            if !v.is_empty() && v != "|" && v != ">" {
                out.push((k.trim().to_owned(), v.to_owned()));
            }
        }
    }
    out
}

fn field(fm: &[(String, String)], k: &str) -> Option<String> {
    fm.iter().find(|(a, _)| a == k).map(|(_, v)| v.chars().take(DESCRIPTION_CHARS).collect())
}

fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 64 && n.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':' | '.'))
}

/// `<dir>/*.md` (direct children, sorted): one command per file.
fn command_files(dir: &Path, origin: CommandOrigin, shown: &str) -> Vec<AgentCommand> {
    let Ok(rd) = fs::read_dir(dir) else { return Vec::new() };
    let mut files: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "md") && p.is_file())
        .take(MAX_FILES_PER_FOLDER)
        .collect();
    files.sort();
    files
        .iter()
        .filter_map(|p| {
            let stem = p.file_stem()?.to_string_lossy().into_owned();
            let fm = head(p).map(|t| frontmatter(&t)).unwrap_or_default();
            let name = field(&fm, "name").filter(|n| valid_name(n)).unwrap_or(stem);
            valid_name(&name).then(|| AgentCommand {
                text: format!("/{name}"),
                description: field(&fm, "description"),
                argument_hint: field(&fm, "argument-hint"),
                behavior: CommandBehavior::Plain,
                origin,
                provenance: shown.to_owned(),
                verified: false,
            })
        })
        .collect()
}

/// Skills under `<dir>`: every `SKILL.md` at most [`SKILL_DEPTH`] folders
/// down (sorted), named by its frontmatter `name` or its folder.
fn skill_files(dir: &Path, prefix: &str, shown: &str) -> Vec<AgentCommand> {
    let mut found = Vec::new();
    walk_skills(dir, 0, &mut found);
    found.sort();
    found
        .iter()
        .filter_map(|p| {
            let folder = p.parent()?.file_name()?.to_string_lossy().into_owned();
            let fm = head(p).map(|t| frontmatter(&t)).unwrap_or_default();
            let name = field(&fm, "name").filter(|n| valid_name(n)).unwrap_or(folder);
            valid_name(&name).then(|| AgentCommand {
                text: format!("{prefix}{name}"),
                description: field(&fm, "description"),
                argument_hint: field(&fm, "argument-hint"),
                behavior: CommandBehavior::Plain,
                origin: CommandOrigin::Skill,
                provenance: shown.to_owned(),
                verified: false,
            })
        })
        .collect()
}

fn walk_skills(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > SKILL_DEPTH || out.len() >= MAX_FILES_PER_FOLDER {
        return;
    }
    let skill = dir.join("SKILL.md");
    if depth > 0 && skill.is_file() {
        out.push(skill);
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut dirs: Vec<PathBuf> = rd
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().map(|t| t.is_dir() || t.is_symlink()).unwrap_or(false))
        .map(|e| e.path())
        .filter(|p| !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')))
        .collect();
    dirs.sort();
    for d in dirs.into_iter().take(MAX_FILES_PER_FOLDER) {
        walk_skills(&d, depth + 1, out);
        if out.len() >= MAX_FILES_PER_FOLDER {
            return;
        }
    }
}

// ---------------------------------------------------------------------
// Settings: model and effort choices and how they are switched.

/// How Yahui applies a model or effort: the agent's own command, or its
/// own picker.
#[derive(Debug, Clone, Copy)]
pub struct SwitchDef {
    pub model: Option<Apply>,
    pub effort: Option<Apply>,
    /// Where the new value is confirmed: the record (pi and omp write it at
    /// once, Claude Code writes its picker's answer at once) or the
    /// screen's status line (Codex records it only at the next turn; agy
    /// not at all).
    pub confirm_on_screen: bool,
}

/// One setting's way of being applied.
#[derive(Debug, Clone, Copy)]
pub enum Apply {
    /// A typed session-scoped command; `{}` is the value.
    Typed(&'static str),
    /// The agent's own picker: `command` opens it, `walk` drives it
    /// ([`crate::screen::setting`]).
    Picker {
        command: &'static str,
        walk: fn(&crate::screen::setting::Target) -> Box<dyn crate::screen::setting::SettingWalk>,
    },
}

/// Codex 0.170: `/model [model] --reasoning=<level>` selects the model for
/// this session only (`chatwidget/model_command.rs`, `SelectSessionModel`;
/// the picker's "enter default" that writes `config.toml` is never used).
/// The effort form keeps the current model.
pub static CODEX_SWITCH: SwitchDef = SwitchDef {
    model: Some(Apply::Typed("/model {}")),
    effort: Some(Apply::Typed("/model --reasoning={}")),
    confirm_on_screen: true,
};
/// pi 1.6.1: `/model <provider/model>` (an exact match switches the
/// session, `persist: false`) and `/thinking <level>` (`persist: false`;
/// Ctrl+S in the pickers would save the default).
pub static PI_SWITCH: SwitchDef = SwitchDef {
    model: Some(Apply::Typed("/model {}")),
    effort: Some(Apply::Typed("/thinking {}")),
    confirm_on_screen: false,
};
/// omp 18.22.2: `/switch <model>` (session-only model) and `/effort <level>`
/// (this session's thinking level).
pub static OMP_SWITCH: SwitchDef = SwitchDef {
    model: Some(Apply::Typed("/switch {}")),
    effort: Some(Apply::Typed("/effort {}")),
    confirm_on_screen: false,
};
/// Claude Code 2.1.332: every typed form (`/model <name>`, `/effort
/// <level>`) saves the user's default, so both are applied in its pickers
/// with `s` (this session only). The picker's answer is written to the
/// record at once (`Set model to … for this session only with … effort`).
pub static CLAUDE_SWITCH: SwitchDef = SwitchDef {
    model: Some(Apply::Picker { command: "/model", walk: crate::screen::setting::claude_model_walk }),
    effort: Some(Apply::Picker { command: "/effort", walk: crate::screen::setting::claude_effort_walk }),
    confirm_on_screen: false,
};
/// agy 1.5.26: `/model` (search, Enter) and `/effort` (←/→, Enter), which
/// also save the choice as agy's default (`scope: default`); agy records
/// neither, its footer shows both.
pub static AGY_SWITCH: SwitchDef = SwitchDef {
    model: Some(Apply::Picker { command: "/model", walk: crate::screen::setting::agy_model_walk }),
    effort: Some(Apply::Picker { command: "/effort", walk: crate::screen::setting::agy_effort_walk }),
    confirm_on_screen: true,
};

fn apply_of(def: &SwitchDef, category: &SettingCategory) -> Option<Apply> {
    match category {
        SettingCategory::Model => def.model,
        SettingCategory::Effort => def.effort,
        _ => None,
    }
}

/// The text typed to switch a setting: the agent's command with the value,
/// or the command that opens its picker. The value must be one of the
/// listed choices (checked by the caller) and printable: a typed one a
/// plain word (no white space), a picker's search text one line.
pub fn switch_text(def: &SwitchDef, category: &SettingCategory, value: &str) -> Option<String> {
    if value.is_empty() || value.len() > 128 || value.chars().any(|c| c.is_control()) {
        return None;
    }
    match apply_of(def, category)? {
        Apply::Typed(form) => value.chars().all(|c| c.is_ascii_graphic()).then(|| form.replace("{}", value)),
        Apply::Picker { command, .. } => (value.trim() == value).then(|| command.to_owned()),
    }
}

/// The walk that drives the agent's picker for a setting, if it is applied
/// in one.
pub fn picker_walk(def: &SwitchDef, category: &SettingCategory) -> Option<fn(&crate::screen::setting::Target) -> Box<dyn crate::screen::setting::SettingWalk>> {
    match apply_of(def, category)? {
        Apply::Picker { walk, .. } => Some(walk),
        Apply::Typed(_) => None,
    }
}

/// The setting a command of the agent changes (its picker's command, or
/// the command word of a typed form; the first setting that uses it), so
/// the agent's answer to that command is read as that setting's.
pub fn setting_of(def: &SwitchDef, command: &str) -> Option<SettingCategory> {
    let command = command.trim().trim_start_matches('/');
    [(SettingCategory::Model, def.model), (SettingCategory::Effort, def.effort)].into_iter().find_map(|(c, apply)| {
        let word = match apply? {
            Apply::Picker { command, .. } => command,
            Apply::Typed(form) => form.split_whitespace().next()?,
        };
        (word.trim_start_matches('/') == command).then_some(c)
    })
}

fn json_file(p: &Path) -> Option<serde_json::Value> {
    let meta = fs::metadata(p).ok()?;
    if meta.len() > 4 * 1024 * 1024 {
        return None;
    }
    serde_json::from_slice(&fs::read(p).ok()?).ok()
}

/// Codex: the model catalog Codex caches in `$CODEX_HOME/models_cache.json`
/// (written by Codex when it fetches its model list; `slug`,
/// `display_name`, `supported_reasoning_levels`, `visibility`). Without it
/// the models are known only to Codex's own picker.
pub fn codex_settings(home: &Path) -> Vec<SettingChoices> {
    let codex_home = std::env::var_os("CODEX_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".codex"));
    codex_settings_from(&codex_home.join("models_cache.json"))
}

pub fn codex_settings_from(cache: &Path) -> Vec<SettingChoices> {
    let mut models = Vec::new();
    let mut efforts: Vec<SettingOption> = Vec::new();
    if let Some(v) = json_file(cache) {
        for m in v.get("models").and_then(|m| m.as_array()).into_iter().flatten() {
            let Some(slug) = m.get("slug").and_then(|s| s.as_str()) else { continue };
            if m.get("visibility").and_then(|s| s.as_str()).is_some_and(|v| v != "list") {
                continue;
            }
            // The model's own efforts, where the cache lists them.
            let own = m.get("supported_reasoning_levels").and_then(|x| x.as_array()).map(|a| {
                a.iter().filter_map(|e| e.get("effort").and_then(|s| s.as_str()).map(str::to_owned)).collect::<Vec<_>>()
            });
            models.push(SettingOption {
                value: slug.to_owned(),
                label: m.get("display_name").and_then(|s| s.as_str()).map(str::to_owned),
                description: None,
                efforts: own,
                resolved_model: None,
            });
            for e in m.get("supported_reasoning_levels").and_then(|x| x.as_array()).into_iter().flatten() {
                let Some(w) = e.get("effort").and_then(|s| s.as_str()) else { continue };
                if !efforts.iter().any(|o| o.value == w) {
                    efforts.push(SettingOption {
                        value: w.to_owned(),
                        label: None,
                        description: e.get("description").and_then(|s| s.as_str()).map(str::to_owned),
                        efforts: None,
                        resolved_model: None,
                    });
                }
            }
        }
    }
    let found = !models.is_empty();
    vec![
        SettingChoices {
            category: SettingCategory::Model,
            options: models,
            source: found.then(|| "Codex's model cache (models_cache.json)".to_owned()),
            unknown: (!found).then(|| "Codex lists its models only in its own picker".to_owned()),
            switch: if found { SwitchMethod::Command } else { SwitchMethod::Terminal },
            scope: found.then_some(SettingScope::Session),
            terminal_command: Some("/model".into()),
        },
        SettingChoices {
            category: SettingCategory::Effort,
            options: efforts.clone(),
            source: found.then(|| "Codex's model cache (the efforts its models support)".to_owned()),
            unknown: if found {
                Some("Some models support fewer levels; Codex refuses a level the current model does not support".to_owned())
            } else {
                Some("Codex lists the efforts only in its own picker".to_owned())
            },
            switch: if found { SwitchMethod::Command } else { SwitchMethod::Terminal },
            scope: found.then_some(SettingScope::Session),
            terminal_command: Some("/model".into()),
        },
    ]
}

/// pi's thinking levels (pi docs `models.md`: off, minimal, low, medium,
/// high, xhigh, max), limited by the models' `thinkingLevelMap` where
/// `models.json` gives one.
const PI_LEVELS: &[&str] = &["off", "minimal", "low", "medium", "high", "xhigh", "max"];

/// pi: custom models from `~/.pi/agent/models.json` (`providers.<p>.models[]`
/// with `id`, `name`, `reasoning`, `thinkingLevelMap`); pi's built-in
/// catalog is not on disk in a documented form, so built-in models are
/// not listed.
pub fn pi_settings(home: &Path) -> Vec<SettingChoices> {
    pi_like_settings(&home.join(".pi/agent/models.json"), "pi")
}

/// omp: the same `models.json` shape is not used; omp keeps custom models
/// in `~/.omp/agent/models.yml`, which the source does not parse (YAML):
/// the model list is left to omp's picker, efforts are pi's levels.
pub fn omp_settings(_home: &Path) -> Vec<SettingChoices> {
    vec![
        SettingChoices {
            category: SettingCategory::Model,
            options: Vec::new(),
            source: None,
            unknown: Some("omp lists its models only in its own picker".to_owned()),
            switch: SwitchMethod::Terminal,
            scope: None,
            terminal_command: Some("/model".into()),
        },
        SettingChoices {
            category: SettingCategory::Effort,
            options: PI_LEVELS.iter().map(|l| SettingOption { value: (*l).to_owned(), label: None, description: None, efforts: None, resolved_model: None }).collect(),
            source: Some("omp's thinking levels".to_owned()),
            unknown: Some("omp refuses a level the current model does not support".to_owned()),
            switch: SwitchMethod::Command,
            scope: Some(SettingScope::Session),
            terminal_command: Some("/effort".into()),
        },
    ]
}

fn pi_like_settings(models_json: &Path, agent: &str) -> Vec<SettingChoices> {
    let mut models = Vec::new();
    let mut levels: Vec<&str> = Vec::new();
    if let Some(v) = json_file(models_json) {
        for (provider, p) in v.get("providers").and_then(|x| x.as_object()).into_iter().flatten() {
            for m in p.get("models").and_then(|x| x.as_array()).into_iter().flatten() {
                let Some(id) = m.get("id").and_then(|s| s.as_str()) else { continue };
                models.push(SettingOption {
                    value: format!("{provider}/{id}"),
                    label: m.get("name").and_then(|s| s.as_str()).map(str::to_owned),
                    description: None,
                    efforts: None,
                    resolved_model: None,
                });
                if let Some(map) = m.get("thinkingLevelMap").and_then(|x| x.as_object()) {
                    for l in PI_LEVELS {
                        if map.get(*l).is_some_and(|x| !x.is_null()) && !levels.contains(l) {
                            levels.push(l);
                        }
                    }
                }
            }
        }
    }
    if levels.is_empty() {
        levels = PI_LEVELS.to_vec();
    } else {
        levels.sort_by_key(|l| PI_LEVELS.iter().position(|x| x == l));
    }
    let found = !models.is_empty();
    vec![
        SettingChoices {
            category: SettingCategory::Model,
            options: models,
            source: found.then(|| format!("{agent}'s models.json (custom models)")),
            unknown: Some(format!("{agent}'s built-in models are listed only in its own picker")),
            switch: if found { SwitchMethod::Command } else { SwitchMethod::Terminal },
            scope: found.then_some(SettingScope::Session),
            terminal_command: Some("/model".into()),
        },
        SettingChoices {
            category: SettingCategory::Effort,
            options: levels.iter().map(|l| SettingOption { value: (*l).to_owned(), label: None, description: None, efforts: None, resolved_model: None }).collect(),
            source: Some(if found { format!("{agent}'s thinking levels, limited by models.json") } else { format!("{agent}'s thinking levels") }),
            unknown: Some(format!("{agent} offers only the levels the current model supports")),
            switch: SwitchMethod::Command,
            scope: Some(SettingScope::Session),
            terminal_command: Some("/thinking".into()),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn claude_table_folders_skills_and_plugins() {
        let t = tempfile::tempdir().unwrap();
        let home = t.path().join("home");
        let proj = t.path().join("repo/sub");
        std::fs::create_dir_all(proj.join(".claude/commands")).unwrap();
        std::fs::create_dir_all(t.path().join("repo/.git")).unwrap();
        std::fs::create_dir_all(t.path().join("repo/.claude/skills/tidy")).unwrap();
        std::fs::create_dir_all(home.join(".claude/skills/notes")).unwrap();
        std::fs::create_dir_all(home.join(".claude/commands")).unwrap();
        // Constructed files (placeholder content).
        std::fs::write(proj.join(".claude/commands/deploy.md"), "---\ndescription: Deploy the thing\nargument-hint: [env]\n---\nbody\n").unwrap();
        std::fs::write(t.path().join("repo/.claude/skills/tidy/SKILL.md"), "---\nname: tidy\ndescription: Tidy up\n---\n").unwrap();
        std::fs::write(home.join(".claude/skills/notes/SKILL.md"), "---\ndescription: Take notes\n---\n").unwrap();
        std::fs::write(home.join(".claude/commands/hello.md"), "Say hello").unwrap();
        let plug = t.path().join("cache/mkt/tools/1.0.0");
        std::fs::create_dir_all(plug.join("skills/lint")).unwrap();
        std::fs::create_dir_all(plug.join(".claude-plugin")).unwrap();
        std::fs::write(plug.join(".claude-plugin/plugin.json"), r#"{"name":"dev-tools"}"#).unwrap();
        std::fs::write(plug.join("skills/lint/SKILL.md"), "---\ndescription: Lint it\n---\n").unwrap();
        std::fs::create_dir_all(home.join(".claude/plugins")).unwrap();
        std::fs::write(
            home.join(".claude/plugins/installed_plugins.json"),
            serde_json::json!({"version": 2, "plugins": {"tools@mkt": [{"scope": "user", "installPath": plug, "version": "1.0.0"}]}}).to_string(),
        )
        .unwrap();
        let (cmds, notes) = list(&CLAUDE_COMMANDS, &home, Some(&proj), None);
        let names: Vec<&str> = cmds.iter().map(|c| c.text.as_str()).collect();
        for want in ["/model", "/effort", "/clear", "/resume", "/compact", "/deploy", "/hello", "/tidy", "/notes", "/dev-tools:lint"] {
            assert!(names.contains(&want), "{want} in {names:?}");
        }
        for exit in ["/exit", "/quit", "/restart", "/tui", "/background", "/bg", "/desktop"] {
            assert!(!names.contains(&exit), "{exit} is never listed");
        }
        let get = |n: &str| cmds.iter().find(|c| c.text == n).unwrap();
        assert_eq!(get("/clear").behavior, CommandBehavior::SessionChange);
        assert_eq!(get("/model").behavior, CommandBehavior::Picker);
        assert_eq!(get("/compact").behavior, CommandBehavior::Plain);
        // Its answer shows only in the terminal (no record), with or without arguments.
        assert_eq!(get("/btw").behavior, CommandBehavior::TerminalAnswer);
        assert_eq!(class_of(&CLAUDE, "/btw why is this slow?"), Some(Class::TerminalAnswer));
        assert_eq!((get("/deploy").origin, get("/deploy").argument_hint.as_deref()), (CommandOrigin::Project, Some("[env]")));
        assert_eq!(get("/dev-tools:lint").description.as_deref(), Some("Lint it"));
        assert!(!get("/model").verified, "running version unknown");
        let (v, _) = list(&CLAUDE_COMMANDS, &home, Some(&proj), Some("2.1.332"));
        assert!(v.iter().find(|c| c.text == "/model").unwrap().verified);
        assert!(!v.iter().find(|c| c.text == "/login").unwrap().verified, "not in 2.1.332's menu here");
        assert!(!notes.is_empty());
        // Every Claude setting is switched in its picker (a typed one saves the default).
        assert!(claude_settings(&home).iter().all(|c| c.switch == SwitchMethod::Terminal));
        assert_eq!(class_of(&CLAUDE, "/exit"), Some(Class::Exits));
    }

    #[test]
    fn exits_are_refused_and_never_listed() {
        assert!(exits_agent(&CODEX, "/quit"));
        assert!(exits_agent(&CODEX, "  /exit now"));
        assert!(!exits_agent(&CODEX, "/model"));
        assert!(!exits_agent(&CODEX, "/home/me/quit"));
        assert!(exits_agent(&PI, "/quit"));
        assert!(exits_agent(&OMP, "/restart"));
        let home = tempfile::tempdir().unwrap();
        for d in [&CODEX_COMMANDS, &PI_COMMANDS, &OMP_COMMANDS] {
            let (cmds, _) = list(d, home.path(), None, None);
            assert!(!cmds.is_empty());
            assert!(cmds.iter().all(|c| !exits_agent(d.table, &c.text)), "{}", d.table.source);
            // Unknown running version: nothing claims verification.
            assert!(cmds.iter().all(|c| !c.verified));
            let (cmds, _) = list(d, home.path(), None, Some(d.table.version));
            assert!(cmds.iter().any(|c| c.verified));
        }
        assert_eq!(class_of(&CODEX, "/new"), Some(Class::Session));
        assert_eq!(class_of(&PI, "/model x"), Some(Class::Picker));
        // Side questions answered only in the terminal: Codex's `/btw`. omp keeps its answer in the record.
        assert_eq!(class_of(&CODEX, "/btw why?"), Some(Class::TerminalAnswer));
        assert_eq!(class_of(&OMP, "/btw why?"), Some(Class::Plain));
    }

    #[test]
    fn folders_are_scanned_bounded_and_without_bodies() {
        let home = tempfile::tempdir().unwrap();
        let h = home.path();
        fs::create_dir_all(h.join(".pi/agent/prompts")).unwrap();
        fs::write(h.join(".pi/agent/prompts/review.md"), "---\ndescription: Review staged changes\nargument-hint: \"[focus]\"\n---\nSECRET BODY\n").unwrap();
        fs::write(h.join(".pi/agent/prompts/plain.md"), "First line is the body\n").unwrap();
        fs::write(h.join(".pi/agent/prompts/notes.txt"), "x").unwrap();
        fs::create_dir_all(h.join(".agents/skills/pdf-tools")).unwrap();
        fs::write(h.join(".agents/skills/pdf-tools/SKILL.md"), "---\nname: pdf-tools\ndescription: Extract text from PDFs\n---\nbody").unwrap();
        fs::create_dir_all(h.join(".agents/skills/group/deep")).unwrap();
        fs::write(h.join(".agents/skills/group/deep/SKILL.md"), "---\ndescription: nested\n---\n").unwrap();
        let proj = tempfile::tempdir().unwrap();
        fs::create_dir_all(proj.path().join(".git")).unwrap();
        fs::create_dir_all(proj.path().join(".pi/prompts")).unwrap();
        fs::write(proj.path().join(".pi/prompts/ship.md"), "---\ndescription: Ship it\n---\n").unwrap();
        let (cmds, notes) = list(&PI_COMMANDS, h, Some(proj.path()), Some("1.6.1"));
        let get = |t: &str| cmds.iter().find(|c| c.text == t).unwrap_or_else(|| panic!("{t} missing"));
        let r = get("/review");
        assert_eq!((r.description.as_deref(), r.argument_hint.as_deref(), r.origin), (Some("Review staged changes"), Some("[focus]"), CommandOrigin::User));
        assert_eq!(get("/plain").description, None, "a body line is never used");
        assert_eq!(get("/ship").origin, CommandOrigin::Project);
        assert_eq!(get("/skill:pdf-tools").description.as_deref(), Some("Extract text from PDFs"));
        assert_eq!(get("/skill:deep").origin, CommandOrigin::Skill);
        assert!(cmds.iter().all(|c| !c.text.contains("notes")));
        assert!(serde_json::to_string(&cmds).unwrap().find("BODY").is_none());
        assert!(!notes.is_empty());
        // Codex skills are `$name` mentions.
        let (cmds, _) = list(&CODEX_COMMANDS, h, None, Some("0.170.0"));
        assert!(cmds.iter().any(|c| c.text == "$pdf-tools"));
    }

    #[test]
    fn switch_texts_are_session_scoped_forms() {
        let e = SettingCategory::Effort;
        assert_eq!(switch_text(&CODEX_SWITCH, &e, "medium").as_deref(), Some("/model --reasoning=medium"));
        assert_eq!(switch_text(&PI_SWITCH, &e, "low").as_deref(), Some("/thinking low"));
        assert_eq!(switch_text(&OMP_SWITCH, &e, "high").as_deref(), Some("/effort high"));
        assert_eq!(switch_text(&PI_SWITCH, &SettingCategory::Model, "router/codex/gpt-6-luna").as_deref(), Some("/model router/codex/gpt-6-luna"));
        assert_eq!(switch_text(&PI_SWITCH, &e, "low\n/quit"), None);
        assert_eq!(switch_text(&PI_SWITCH, &e, "two words"), None);
        // A picker: the command that opens it; the value is its search text.
        assert_eq!(switch_text(&CLAUDE_SWITCH, &SettingCategory::Model, "sonnet").as_deref(), Some("/model"));
        assert_eq!(switch_text(&CLAUDE_SWITCH, &e, "high").as_deref(), Some("/effort"));
        assert_eq!(switch_text(&AGY_SWITCH, &SettingCategory::Model, "Gemini 4 Neon").as_deref(), Some("/model"));
        assert_eq!(switch_text(&AGY_SWITCH, &SettingCategory::Model, "x\n/quit"), None);
        assert!(picker_walk(&CLAUDE_SWITCH, &e).is_some() && picker_walk(&CODEX_SWITCH, &e).is_none());
        assert_eq!(switch_text(&PI_SWITCH, &SettingCategory::Mode, "plan"), None);
    }

    /// The setting whose command an answer is to: the picker's command or
    /// a typed form's command word, with or without its slash.
    #[test]
    fn the_setting_a_command_changes() {
        assert_eq!(setting_of(&CLAUDE_SWITCH, "/effort"), Some(SettingCategory::Effort));
        assert_eq!(setting_of(&CLAUDE_SWITCH, "model"), Some(SettingCategory::Model));
        assert_eq!(setting_of(&PI_SWITCH, "/thinking"), Some(SettingCategory::Effort));
        assert_eq!(setting_of(&CLAUDE_SWITCH, "/config"), None);
        assert_eq!(setting_of(&CLAUDE_SWITCH, "/effortless"), None);
    }

    /// Claude Code's `initialize` answer (the shape 2.1.332 printed, with
    /// a gateway's aliases): one option per row in its order, repeated
    /// display names kept apart by value and description, each model's
    /// efforts and the model each alias resolves to (the default with
    /// `[1m]`, a gateway's row to itself: then none); applied for this
    /// session only.
    #[test]
    fn claude_catalog_from_its_initialize_answer() {
        let all = json!(["low", "medium", "high", "xhigh", "max"]);
        let m = |v: &str, r: &str, l: &str, d: &str, e: serde_json::Value| json!({"value": v, "resolvedModel": r, "displayName": l, "description": d, "supportedEffortLevels": e});
        let answer = json!({"type": "control_response", "response": {"subtype": "success", "request_id": "yahui-catalog", "response": {
            "commands": [], "models": [
                m("default", "router/gpt-6-luna[1m]", "Default (recommended)", "Use the default model (currently router/gpt-6-luna[1m])", all.clone()),
                m("opus", "router/gpt-6-luna", "router/gpt-6-luna", "Custom Opus model", all.clone()),
                m("sonnet", "router/gpt-6-luna", "router/gpt-6-luna", "Custom Sonnet model", json!(["low", "medium", "high"])),
                m("haiku", "router/gpt-6-luna", "router/gpt-6-luna", "Custom Haiku model", json!([])),
                m("fable", "claude-fable-5-2", "Fable", "Fable 5.2 · Most capable", all.clone()),
                m("router/gpt-6-terra", "router/gpt-6-terra", "GPT-6 Terra", "via provider", all.clone()),
            ]}}});
        let out = format!("{}\n{answer}\n", json!({"type": "system", "subtype": "init"}));
        let c = claude_catalog(&out).expect("a catalog");
        assert_eq!(c[0].options.iter().map(|o| o.value.as_str()).collect::<Vec<_>>(), ["default", "opus", "sonnet", "haiku", "fable", "router/gpt-6-terra"]);
        assert_eq!(
            c[0].options.iter().map(|o| o.resolved_model.as_deref()).collect::<Vec<_>>(),
            [Some("router/gpt-6-luna[1m]"), Some("router/gpt-6-luna"), Some("router/gpt-6-luna"), Some("router/gpt-6-luna"), Some("claude-fable-5-2"), None]
        );
        assert_eq!(c[0].options[2].label.as_deref(), Some("router/gpt-6-luna"));
        assert_eq!(c[0].options[2].description.as_deref(), Some("Custom Sonnet model"));
        assert_eq!(c[0].options[2].efforts.as_deref(), Some(&["low", "medium", "high"].map(String::from)[..]));
        assert_eq!(c[0].options[3].efforts, Some(vec![]));
        assert_eq!(c[1].options.iter().map(|o| o.value.as_str()).collect::<Vec<_>>(), ["low", "medium", "high", "xhigh", "max"]);
        for x in &c {
            assert_eq!((x.switch, x.scope), (SwitchMethod::Command, Some(SettingScope::Session)));
        }
        assert!(claude_catalog("not json\n").is_none());
        assert!(claude_catalog(&json!({"type": "control_response", "response": {"response": {"models": []}}}).to_string()).is_none());
    }

    /// `agy models` (1.5.26's rows): a built-in model listed once per effort
    /// is one option under its name with those efforts; a gateway id is one
    /// option whose effort cannot be changed; both saved as agy's default.
    #[test]
    fn agy_catalog_groups_a_built_in_models_efforts() {
        let out = "gemini-4-neon-high\tGemini 4 Neon (High)\ngemini-4-neon-xhigh\tGemini 4 Neon (XHigh)\ngemini-4-neon-medium\tGemini 4 Neon (Medium)\n\
gemini-4-neon-low\tGemini 4 Neon (Low)\ngemini-3.1-pro-high\tGemini 3.1 Pro (High)\ngemini-3.1-pro-low\tGemini 3.1 Pro (Low)\n\
router/codex/gpt-6-luna\trouter/codex/gpt-6-luna\nrouter/codex/gpt-6-luna:medium\trouter/codex/gpt-6-luna:medium\nnot a row\n";
        let c = agy_catalog(out).expect("a catalog");
        let m = &c[0].options;
        assert_eq!(m.iter().map(|o| o.value.as_str()).collect::<Vec<_>>(), ["Gemini 4 Neon", "Gemini 3.1 Pro", "router/codex/gpt-6-luna", "router/codex/gpt-6-luna:medium"]);
        assert_eq!(m[0].efforts.as_deref(), Some(&["low", "medium", "high", "xhigh"].map(String::from)[..]));
        assert_eq!(m[1].efforts.as_deref(), Some(&["low", "high"].map(String::from)[..]));
        assert_eq!((m[2].efforts.as_deref(), m[2].label.as_deref()), (Some(&[][..]), None));
        assert_eq!(c[1].options.iter().map(|o| o.value.as_str()).collect::<Vec<_>>(), ["low", "medium", "high", "xhigh"]);
        for x in &c {
            assert_eq!((x.switch, x.scope), (SwitchMethod::Command, Some(SettingScope::Default)));
        }
        assert!(agy_catalog("").is_none());
    }

    #[test]
    fn model_lists_from_the_agents_files() {
        let d = tempfile::tempdir().unwrap();
        let cache = d.path().join("models_cache.json");
        fs::write(&cache, r#"{"models":[
            {"slug":"gpt-a","display_name":"GPT-A","visibility":"list","supported_reasoning_levels":[{"effort":"low","description":"Fast"},{"effort":"medium"}]},
            {"slug":"hidden","display_name":"H","visibility":"hide","supported_reasoning_levels":[{"effort":"xhigh"}]}]}"#).unwrap();
        let s = codex_settings_from(&cache);
        assert_eq!(s[0].options.len(), 1);
        assert_eq!(s[0].options[0].label.as_deref(), Some("GPT-A"));
        // Each model's own efforts; a session-only switch.
        assert_eq!(s[0].options[0].efforts.as_deref(), Some(&["low", "medium"].map(String::from)[..]));
        assert_eq!((s[0].scope, s[1].scope), (Some(SettingScope::Session), Some(SettingScope::Session)));
        assert_eq!(s[1].options.iter().map(|o| o.value.as_str()).collect::<Vec<_>>(), ["low", "medium"]);
        assert_eq!(s[1].switch, SwitchMethod::Command);
        let none = codex_settings_from(&d.path().join("missing.json"));
        assert_eq!(none[0].switch, SwitchMethod::Terminal);
        assert!(none[0].unknown.is_some());

        let mj = d.path().join("models.json");
        fs::write(&mj, r#"{"providers":{"router":{"apiKey":"k","models":[
            {"id":"codex/gpt-a","name":"GPT A","reasoning":true,"thinkingLevelMap":{"low":"low","medium":null,"high":"high"}}]}}}"#).unwrap();
        let s = pi_like_settings(&mj, "pi");
        assert_eq!(s[0].options[0].value, "router/codex/gpt-a");
        assert_eq!(s[1].options.iter().map(|o| o.value.as_str()).collect::<Vec<_>>(), ["low", "high"]);
        assert!(!serde_json::to_string(&s).unwrap().contains("apiKey"));
    }
}
