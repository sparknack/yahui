//! The source's one boundary to the adapters' launch support
//! (`yahui_agents::launch`): which agents Yahui can start and how (their
//! launch definition), and what one read of a launching terminal's screen
//! shows. The watcher and [`super::track`] use nothing else of it, so a
//! change there is a change here only.

use crate::backend::LaunchLine;
use yahui_agents::agents::{self, AgentDef};
use yahui_agents::launch::LaunchDef;
use yahui_agents::screen::Screen;
use yahui_protocol::catalog::Launcher;

pub use yahui_agents::launch::{is_shell, prominent_line, After, LaunchAsk, LaunchScreen, Shell, EXIT_OPTION};

/// An agent Yahui can start.
#[derive(Clone, Copy)]
pub struct Def {
    pub agent: &'static AgentDef,
    pub launch: &'static LaunchDef,
}

impl std::fmt::Debug for Def {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.agent.kind)
    }
}

impl Def {
    /// The agent kind (`Launcher.agent`).
    pub fn kind(&self) -> &'static str {
        self.agent.kind
    }

    /// The command the shell resolves (an alias or a function of that name
    /// counts): what the installed-agent probe looks for.
    pub fn executable(&self) -> &'static str {
        self.launch.executable
    }

    /// The agent has a mode that asks no approvals for one launch
    /// (`yolo: true` is accepted).
    pub fn has_yolo(&self) -> bool {
        !self.launch.yolo_args.is_empty()
    }

    /// What `agent.launch` types (`yolo`: with the YOLO arguments).
    pub fn line(&self, yolo: bool) -> LaunchLine {
        LaunchLine {
            agent: self.kind().to_owned(),
            args: self.launch.args(yolo).into_iter().map(str::to_owned).collect(),
            command: self.launch.command_line(yolo),
        }
    }

    /// Its `Runtime.launchers` entry.
    pub fn launcher(&self) -> Launcher {
        yahui_agents::launch::launcher(self.agent).expect("a launch definition gives a launcher")
    }

    /// One read of the launching terminal: the shell's own lines, then the
    /// agent's startup screens.
    pub fn read(&self, s: &Screen, shell: &Shell) -> LaunchScreen {
        self.launch.read(s, shell)
    }
}

/// The launch definition of agent `kind` (a launcher's `agent`, exactly).
pub fn definition(kind: &str) -> Option<Def> {
    let agent = agents::find(kind).filter(|d| d.kind == kind)?;
    Some(Def { agent, launch: agent.launch? })
}

/// Every agent Yahui can start, in the adapters' order.
pub fn all() -> Vec<Def> {
    yahui_agents::launch::launchable().map(|(agent, launch)| Def { agent, launch }).collect()
}
