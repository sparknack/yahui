//! Account usage in the client (protocol/account-usage.md "What the client
//! shows"): the agents' subscription quota, read by tokscale on one machine
//! per agent.
//!
//! - **Machines.** Every machine whose selected route speaks
//!   `account_usage` is watched ([`crate::Client::watch_account_usage`]; the
//!   watch lives next to the groups watches in [`crate::client`]). The book
//!   keeps each machine's last [`AccountUsageState`] and whether the machine
//!   is reachable now; a machine without a route keeps its last state,
//!   offline.
//! - **The newest copy.** The settings in force are the newest of every copy
//!   the client knows: each machine's, and the client's own (the last one it
//!   wrote, or the cache file's). An agent's assignment always comes from it.
//! - **Projection** ([`AccountUsageBook::agents`]): per agent kind some
//!   source can read, its name, its assignment, and the reading of the
//!   assigned machine only: that machine's [`AgentUsageReading`]; `offline`
//!   with the last reading seen from it when no route reaches it; `waiting`
//!   while the machine has not taken the assignment yet (a machine switch
//!   the new machine has not answered for). Never another machine's reading.
//! - **Bringing copies up to date.** A reachable machine whose copy is older
//!   than the newest gets the newest written there
//!   ([`AccountUsageBook::stale`]), once per revision while its watch lasts,
//!   and only through a control device's route (the client does that).
//! - **Cache file** ([`crate::ClientOptions::account_usage_cache`]): the
//!   newest copy and the agent names, read at start and rewritten when they
//!   change, so a cold start shows the assignments before any machine
//!   answers.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use yahui_protocol::account_usage::{
    newest, AccountUsageState, AgentUsageReading, ReadingStatus, UsageAgent, UsageAssignment,
    UsageSettings, UsageTool, DEFAULT_INTERVAL_S,
};
use yahui_protocol::{MachineId, Revision};

/// One agent kind as the client shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct AgentUsageView {
    /// The agent kind (`claude`, `codex`, `agy`, `grok`).
    pub kind: String,
    /// Its name as the sources give it (the kind when no source named it).
    pub name: String,
    /// Its assignment in the newest copy; `None`: not read anywhere.
    pub assignment: Option<UsageAssignment>,
    /// With an assignment: the assigned machine's reading, `offline` (with
    /// the last reading seen from that machine) when no route reaches it, or
    /// `waiting` while the machine has not read it yet.
    pub reading: Option<AgentUsageReading>,
}

/// One machine that speaks `account_usage`, as last heard.
#[derive(Debug, Clone, PartialEq)]
pub struct MachineUsageView {
    pub machine_id: MachineId,
    /// A route reaches it now (else its last state, kept).
    pub reachable: bool,
    /// The revision of its copy of the settings.
    pub revision: Revision,
    /// Its tokscale.
    pub tool: UsageTool,
}

/// Account usage as the client shows it ([`crate::Client::account_usage`]).
#[derive(Debug, Clone, PartialEq)]
pub struct AccountUsageSnapshot {
    /// The settings in force (the newest copy).
    pub settings: UsageSettings,
    /// Per agent kind: its assignment and reading.
    pub agents: Vec<AgentUsageView>,
    /// Every machine heard from: its tokscale.
    pub machines: Vec<MachineUsageView>,
    /// The newest tokscale version any machine's registry check gave.
    pub latest_tool_version: Option<String>,
    /// A connected hub takes this device's writes (a control device).
    pub writable: bool,
}

/// Assigns `agent` to `machine` in `s` (`None`: removes its assignment) at
/// `interval_s` (`None`: the assignment's own, or
/// [`DEFAULT_INTERVAL_S`] for a new one). The assignment keeps its place.
pub fn assign(
    s: &mut UsageSettings,
    agent: &str,
    machine: Option<&MachineId>,
    interval_s: Option<u32>,
) {
    let Some(machine) = machine else {
        s.agents.retain(|a| a.agent != agent);
        return;
    };
    match s.agents.iter_mut().find(|a| a.agent == agent) {
        Some(a) => {
            a.machine_id = machine.clone();
            if let Some(i) = interval_s {
                a.interval_s = i;
            }
        }
        None => s.agents.push(UsageAssignment {
            agent: agent.to_owned(),
            machine_id: machine.clone(),
            interval_s: interval_s.unwrap_or(DEFAULT_INTERVAL_S),
        }),
    }
}

struct Kept {
    state: AccountUsageState,
    reachable: bool,
}

/// What the client knows of account usage. Bounded by the machines (a few).
#[derive(Default)]
pub struct AccountUsageBook {
    by: BTreeMap<MachineId, Kept>,
    /// The client's own copy: the last one it wrote, or the cache file's.
    own: Option<UsageSettings>,
    /// Agent names from the cache file, until a machine answers.
    cached_agents: Vec<UsageAgent>,
    /// Machines with no route that the client knows of (never heard, or
    /// heard and lost).
    offline: std::collections::BTreeSet<MachineId>,
    /// The revision written to a stale machine, until its watch answers
    /// anew.
    sent: BTreeMap<MachineId, Revision>,
}

/// The cache file.
#[derive(Serialize, Deserialize)]
struct CacheFile {
    version: u32,
    settings: UsageSettings,
    #[serde(default)]
    agents: Vec<UsageAgent>,
}

const CACHE_VERSION: u32 = 1;

impl AccountUsageBook {
    /// A machine's state (a watch answer or an `account_usage.changed`): it
    /// is reachable. A new watch answer (`fresh`) also forgets what was
    /// written to the machine, so a copy still older is written again.
    /// Returns whether anything changed.
    pub fn install(&mut self, machine: &MachineId, state: AccountUsageState, fresh: bool) -> bool {
        if fresh {
            self.sent.remove(machine);
        }
        self.offline.remove(machine);
        match self.by.get_mut(machine) {
            Some(k) if k.reachable && k.state == state => false,
            Some(k) => {
                k.state = state;
                k.reachable = true;
                true
            }
            None => {
                self.by.insert(
                    machine.clone(),
                    Kept {
                        state,
                        reachable: true,
                    },
                );
                true
            }
        }
    }

    /// No route reaches `machine` (or it does not speak `account_usage`):
    /// its last state is kept, offline. Returns whether anything changed.
    pub fn mark_offline(&mut self, machine: &MachineId) -> bool {
        self.sent.remove(machine);
        let mut changed = self.offline.insert(machine.clone());
        if let Some(k) = self.by.get_mut(machine) {
            changed |= std::mem::replace(&mut k.reachable, false);
        }
        changed
    }

    /// The machine left every hub's list. Its assignment (if any) stays and
    /// shows it offline. Returns whether a state was kept for it.
    pub fn remove(&mut self, machine: &MachineId) -> bool {
        self.sent.remove(machine);
        self.offline.insert(machine.clone());
        self.by.remove(machine).is_some()
    }

    /// The settings in force: the newest copy known (the default when none).
    pub fn newest(&self) -> UsageSettings {
        newest(self.copies()).cloned().unwrap_or_default()
    }

    fn copies(&self) -> impl Iterator<Item = &UsageSettings> {
        self.own
            .iter()
            .chain(self.by.values().map(|k| &k.state.settings))
    }

    /// Takes `settings` as the client's own copy when it is newer than every
    /// copy known. Returns whether it was taken.
    pub fn adopt(&mut self, settings: UsageSettings) -> bool {
        if !settings.newer_than(&self.newest()) {
            return false;
        }
        self.own = Some(settings);
        true
    }

    /// The document a write sends: the newest copy changed by `edit`, with
    /// a revision of `now_ms`, at least one more than the newest's.
    pub fn next_settings(&self, now_ms: u64, edit: impl FnOnce(&mut UsageSettings)) -> UsageSettings {
        let mut s = self.newest();
        edit(&mut s);
        let floor = s.revision.to_u64().unwrap_or(0).saturating_add(1);
        s.revision = Revision::from(now_ms.max(floor));
        s
    }

    /// Reachable machines whose copy is older than the newest and that were
    /// not written this revision yet: (machine, the newest).
    pub fn stale(&self) -> Vec<(MachineId, UsageSettings)> {
        let n = self.newest();
        self.by
            .iter()
            .filter(|(m, k)| {
                k.reachable
                    && n.newer_than(&k.state.settings)
                    && self.sent.get(*m) != Some(&n.revision)
            })
            .map(|(m, _)| (m.clone(), n.clone()))
            .collect()
    }

    /// `settings` was written to `machine` (whatever the answer): not again
    /// until its watch answers anew or a newer copy appears.
    pub fn mark_sent(&mut self, machine: &MachineId, settings: &UsageSettings) {
        self.sent.insert(machine.clone(), settings.revision.clone());
    }

    /// The reachable machines, by id.
    pub fn reachable(&self) -> Vec<MachineId> {
        self.by
            .iter()
            .filter(|(_, k)| k.reachable)
            .map(|(m, _)| m.clone())
            .collect()
    }

    /// Every machine heard from, by id.
    pub fn machines(&self) -> Vec<MachineUsageView> {
        self.by
            .iter()
            .map(|(m, k)| MachineUsageView {
                machine_id: m.clone(),
                reachable: k.reachable,
                revision: k.state.settings.revision.clone(),
                tool: k.state.tool.clone(),
            })
            .collect()
    }

    /// The newest tokscale version any machine's registry check gave.
    pub fn latest_tool_version(&self) -> Option<String> {
        self.by
            .values()
            .filter_map(|k| k.state.tool.latest.clone())
            .max_by(|a, b| version_cmp(a, b))
    }

    /// The agent kinds the sources can read, with their names: in the order
    /// the machines (by id) list them, then assigned kinds no source lists.
    fn agent_list(&self, settings: &UsageSettings) -> Vec<UsageAgent> {
        let mut out: Vec<UsageAgent> = Vec::new();
        let listed = self.by.values().flat_map(|k| k.state.agents.iter());
        for a in listed.chain(self.cached_agents.iter()) {
            if !out.iter().any(|o| o.kind == a.kind) {
                out.push(a.clone());
            }
        }
        for a in &settings.agents {
            if !out.iter().any(|o| o.kind == a.agent) {
                out.push(UsageAgent {
                    kind: a.agent.clone(),
                    name: a.agent.clone(),
                });
            }
        }
        out
    }

    /// The projection: one entry per agent kind (see the module docs).
    pub fn agents(&self) -> Vec<AgentUsageView> {
        let settings = self.newest();
        self.agent_list(&settings)
            .into_iter()
            .map(|a| {
                let assignment = settings.assignment(&a.kind).cloned();
                let reading = assignment.as_ref().map(|asg| self.reading(asg));
                AgentUsageView {
                    kind: a.kind,
                    name: a.name,
                    assignment,
                    reading,
                }
            })
            .collect()
    }

    /// The assigned machine's reading of one assignment.
    fn reading(&self, asg: &UsageAssignment) -> AgentUsageReading {
        let kept = self.by.get(&asg.machine_id);
        // Only a copy that assigns the agent to this machine says anything
        // about it: a reading of an older assignment is not this one's.
        let own = kept.and_then(|k| {
            k.state
                .settings
                .assignment(&asg.agent)
                .filter(|a| a.machine_id == asg.machine_id)?;
            k.state.readings.iter().find(|r| r.agent == asg.agent)
        });
        let reachable = kept.is_some_and(|k| k.reachable);
        let offline = !reachable && (kept.is_some() || self.offline.contains(&asg.machine_id));
        match own {
            Some(r) if reachable => r.clone(),
            Some(r) if offline => AgentUsageReading {
                status: ReadingStatus::Offline,
                ..r.clone()
            },
            _ => AgentUsageReading {
                agent: asg.agent.clone(),
                status: if offline {
                    ReadingStatus::Offline
                } else {
                    ReadingStatus::Waiting
                },
                attempted_at: None,
                read_at: None,
                message: None,
                accounts: Vec::new(),
            },
        }
    }

    /// The agent kinds with an assignment in the newest copy (their meters
    /// come from here, not from the session readings).
    pub fn assigned_kinds(&self) -> Vec<String> {
        self.newest().agents.into_iter().map(|a| a.agent).collect()
    }

    /// The cache file's bytes: the newest copy and the agent names.
    pub fn to_cache(&self) -> Vec<u8> {
        let settings = self.newest();
        let f = CacheFile {
            version: CACHE_VERSION,
            agents: self.agent_list(&UsageSettings::default()),
            settings,
        };
        serde_json::to_vec(&f).expect("plain values serialize")
    }

    /// A book from a cache file's bytes (no machine heard yet). Bytes that
    /// do not decode, another version, or settings that fail validation
    /// give an empty book.
    pub fn from_cache(bytes: &[u8]) -> AccountUsageBook {
        let Ok(f) = serde_json::from_slice::<CacheFile>(bytes) else {
            return AccountUsageBook::default();
        };
        if f.version != CACHE_VERSION || f.settings.validate().is_err() {
            return AccountUsageBook::default();
        }
        AccountUsageBook {
            own: Some(f.settings),
            cached_agents: f.agents,
            ..AccountUsageBook::default()
        }
    }
}

/// Compares two versions `1.2.3[-pre][+build]`: the numbers as numbers, a
/// release above its pre-releases; anything unreadable below what reads.
pub fn version_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fn parts(v: &str) -> Option<([u64; 3], bool)> {
        let v = v.split('+').next()?;
        let (core, pre) = match v.split_once('-') {
            Some((c, _)) => (c, true),
            None => (v, false),
        };
        let mut n = core.split('.').map(|p| p.parse::<u64>().ok());
        let out = [n.next()??, n.next()??, n.next()??];
        n.next().is_none().then_some((out, pre))
    }
    match (parts(a), parts(b)) {
        (Some((x, xp)), Some((y, yp))) => x.cmp(&y).then(yp.cmp(&xp)),
        (Some(_), None) => std::cmp::Ordering::Greater,
        (None, Some(_)) => std::cmp::Ordering::Less,
        (None, None) => a.cmp(b),
    }
}

/// The book kept in `path` (empty when the file is missing or unreadable).
pub fn load_cache(path: &Path) -> AccountUsageBook {
    match std::fs::read(path) {
        Ok(b) => AccountUsageBook::from_cache(&b),
        Err(_) => AccountUsageBook::default(),
    }
}

/// Writes the book's cache to `path` ([`write_cache`]).
pub fn save_cache(path: &Path, book: &AccountUsageBook) -> std::io::Result<()> {
    write_cache(path, &book.to_cache())
}

/// Writes cache bytes ([`AccountUsageBook::to_cache`]) to `path` atomically
/// (a file beside it, then a rename; readable by the user only).
pub fn write_cache(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = std::path::PathBuf::from(tmp);
    {
        use std::io::Write;
        let mut o = std::fs::OpenOptions::new();
        o.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            o.mode(0o600);
        }
        let mut f = o.open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use yahui_protocol::account_usage::{ToolState, UsageAccount};

    /// Where these tests write (files are overwritten or made with new
    /// names; nothing here deletes them).
    const TEST_DIR: &str = "/private/tmp/yahui-test/account-usage";

    fn fixture() -> Value {
        serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../yahui-protocol/tests/fixtures/account_usage.json"
        )))
        .unwrap()
    }

    /// Machine B's state in the protocol fixture: claude, codex and agy
    /// assigned to B, grok to C; B read claude and agy, codex failed.
    fn state_b() -> AccountUsageState {
        serde_json::from_value(fixture()["watch_result"]["state"].clone()).unwrap()
    }

    fn m(id: &str) -> MachineId {
        MachineId::from(id)
    }

    fn settings(rev: u64, agents: &[(&str, &str)]) -> UsageSettings {
        UsageSettings {
            revision: Revision::from(rev),
            tool_version: None,
            agents: agents
                .iter()
                .map(|(a, mach)| UsageAssignment {
                    agent: (*a).into(),
                    machine_id: (*mach).into(),
                    interval_s: 600,
                })
                .collect(),
        }
    }

    /// A machine's state with these settings, its agents, and a reading.
    fn state(s: UsageSettings, readings: Vec<AgentUsageReading>) -> AccountUsageState {
        AccountUsageState {
            settings: s,
            agents: vec![
                UsageAgent {
                    kind: "claude".into(),
                    name: "Claude Code".into(),
                },
                UsageAgent {
                    kind: "codex".into(),
                    name: "Codex".into(),
                },
            ],
            tool: UsageTool {
                state: ToolState::Ready,
                version: Some("4.25.0".into()),
                latest: None,
                checked_at: None,
                error: None,
            },
            readings,
        }
    }

    fn ok(agent: &str, used: f64) -> AgentUsageReading {
        AgentUsageReading {
            agent: agent.into(),
            status: ReadingStatus::Ok,
            attempted_at: Some("2026-12-09T08:10:00Z".into()),
            read_at: Some("2026-12-09T08:10:00Z".into()),
            message: None,
            accounts: vec![UsageAccount {
                label: Some("user@example.com".into()),
                plan: Some("Pro".into()),
                windows: vec![yahui_protocol::agent::RateLimitWindow {
                    window: "five_hour".into(),
                    used_percent: Some(used),
                    resets_at: None,
                    observed_at: Some("2026-12-09T08:10:00Z".into()),
                    ..Default::default()
                }],
            }],
        }
    }

    fn view<'a>(v: &'a [AgentUsageView], kind: &str) -> &'a AgentUsageView {
        v.iter().find(|a| a.kind == kind).unwrap()
    }

    /// The assigned machine's own readings, the names the source gives, and
    /// an agent assigned to a machine never heard from: `waiting` until it
    /// is known to be unreachable, then `offline`.
    #[test]
    fn the_projection_shows_the_assigned_machines_readings() {
        let mut b = AccountUsageBook::default();
        assert!(b.install(&m("mach_b"), state_b(), true));
        let v = b.agents();
        assert_eq!(
            v.iter().map(|a| (a.kind.as_str(), a.name.as_str())).collect::<Vec<_>>(),
            [
                ("claude", "Claude Code"),
                ("codex", "Codex"),
                ("agy", "Antigravity CLI"),
                ("grok", "Grok Build")
            ]
        );
        let claude = view(&v, "claude").reading.as_ref().unwrap();
        assert_eq!(claude.status, ReadingStatus::Ok);
        assert_eq!(claude.accounts[0].plan.as_deref(), Some("Max 5x"));
        // agy: one account; its quota groups and periods ride along.
        let agy = view(&v, "agy").reading.as_ref().unwrap();
        assert_eq!(agy.accounts.len(), 1);
        let w = &agy.accounts[0].windows;
        assert_eq!(w.len(), 4);
        assert_eq!(
            (w[2].group.as_deref(), w[2].group_name.as_deref(), w[2].period_s),
            (Some("claude-and-gpt-models"), Some("Claude and GPT models"), Some(604_800))
        );
        let codex = view(&v, "codex").reading.as_ref().unwrap();
        assert_eq!(codex.status, ReadingStatus::ProviderError);
        assert_eq!(codex.accounts.len(), 2, "the last accounts read are kept, both of them");
        // Grok is assigned to C, which no route reaches yet.
        let grok = view(&v, "grok");
        assert_eq!(grok.assignment.as_ref().unwrap().machine_id.as_str(), "mach_c");
        assert_eq!(grok.reading.as_ref().unwrap().status, ReadingStatus::Waiting);
        assert!(b.mark_offline(&m("mach_c")));
        assert!(!b.mark_offline(&m("mach_c")), "already offline");
        let grok = b.agents();
        let grok = view(&grok, "grok").reading.clone().unwrap();
        assert_eq!(grok.status, ReadingStatus::Offline);
        assert!(grok.accounts.is_empty());
    }

    /// An unreachable assigned machine shows offline with the last reading
    /// it gave, never another machine's reading, even one that has the
    /// same agent read.
    #[test]
    fn an_offline_machine_keeps_its_last_reading_and_no_other_machine_stands_in() {
        let mut b = AccountUsageBook::default();
        let s = settings(10, &[("claude", "mach_b")]);
        b.install(&m("mach_b"), state(s.clone(), vec![ok("claude", 30.0)]), true);
        // Machine A once read claude (an older assignment) and still says so.
        b.install(
            &m("mach_a"),
            state(settings(5, &[("claude", "mach_a")]), vec![ok("claude", 99.0)]),
            true,
        );
        assert!(b.mark_offline(&m("mach_b")));
        let r = view(&b.agents(), "claude").reading.clone().unwrap();
        assert_eq!(r.status, ReadingStatus::Offline);
        assert_eq!(r.accounts[0].windows[0].used_percent, Some(30.0), "B's last reading");
        assert_eq!(r.read_at.as_deref(), Some("2026-12-09T08:10:00Z"));
        // B is back.
        assert!(b.install(&m("mach_b"), state(s, vec![ok("claude", 31.0)]), true));
        let r = view(&b.agents(), "claude").reading.clone().unwrap();
        assert_eq!(r.status, ReadingStatus::Ok);
        assert_eq!(r.accounts[0].windows[0].used_percent, Some(31.0));
    }

    /// After a switch to another machine the projection shows `waiting`
    /// until the new machine's copy assigns the agent and reads it; the old
    /// machine's reading is never shown for the new assignment.
    #[test]
    fn after_a_machine_switch_the_new_machine_is_waited_for() {
        let mut b = AccountUsageBook::default();
        let old = settings(10, &[("claude", "mach_b")]);
        b.install(&m("mach_b"), state(old.clone(), vec![ok("claude", 30.0)]), true);
        b.install(&m("mach_c"), state(old.clone(), vec![]), true);
        let new = b.next_settings(20, |s| s.agents[0].machine_id = m("mach_c"));
        assert!(b.adopt(new.clone()));
        let r = view(&b.agents(), "claude").reading.clone().unwrap();
        assert_eq!(r.status, ReadingStatus::Waiting);
        assert!(r.accounts.is_empty());
        // C takes the new copy: its reading of the new assignment counts.
        b.install(&m("mach_c"), state(new.clone(), vec![AgentUsageReading {
            status: ReadingStatus::Waiting,
            accounts: vec![],
            ..ok("claude", 0.0)
        }]), false);
        assert_eq!(
            view(&b.agents(), "claude").reading.as_ref().unwrap().status,
            ReadingStatus::Waiting
        );
        b.install(&m("mach_c"), state(new, vec![ok("claude", 5.0)]), false);
        let r = view(&b.agents(), "claude").reading.clone().unwrap();
        assert_eq!(r.status, ReadingStatus::Ok);
        assert_eq!(r.accounts[0].windows[0].used_percent, Some(5.0));
    }

    /// The newest copy is in force; older reachable copies are written the
    /// newest once per revision (again after a new watch answer, or when a
    /// newer copy appears); offline machines are not written.
    #[test]
    fn older_copies_are_brought_up_to_date_once_per_revision() {
        let mut b = AccountUsageBook::default();
        let s10 = settings(10, &[("claude", "mach_b")]);
        let s12 = settings(12, &[("claude", "mach_c")]);
        b.install(&m("mach_a"), state(UsageSettings::default(), vec![]), true);
        b.install(&m("mach_b"), state(s10.clone(), vec![]), true);
        b.install(&m("mach_c"), state(s12.clone(), vec![]), true);
        assert_eq!(b.newest(), s12);
        let stale = b.stale();
        assert_eq!(
            stale.iter().map(|(m, s)| (m.as_str(), s.revision.as_str())).collect::<Vec<_>>(),
            [("mach_a", "12"), ("mach_b", "12")]
        );
        for (mach, s) in &stale {
            b.mark_sent(mach, s);
        }
        assert!(b.stale().is_empty(), "written once");
        // A's watch answers anew, still with the old copy: written again.
        b.install(&m("mach_a"), state(UsageSettings::default(), vec![]), true);
        assert_eq!(b.stale().len(), 1);
        b.mark_sent(&m("mach_a"), &s12);
        // B goes offline: not written; a newer copy is written to A again.
        b.mark_offline(&m("mach_b"));
        assert!(b.adopt(settings(13, &[])));
        assert_eq!(
            b.stale().iter().map(|(m, _)| m.as_str()).collect::<Vec<_>>(),
            ["mach_a", "mach_c"]
        );
        // An older copy is not adopted.
        assert!(!b.adopt(s10));
        assert_eq!(b.newest().revision.as_str(), "13");
    }

    /// A write's revision is the writer's clock, at least one above the
    /// newest seen; the edit applies to the newest copy.
    #[test]
    fn a_write_carries_a_revision_above_every_copy() {
        let mut b = AccountUsageBook::default();
        b.install(&m("mach_b"), state(settings(1_796_811_000_000, &[("claude", "mach_b")]), vec![]), true);
        let s = b.next_settings(1_000, |s| s.tool_version = Some("4.26.1".into()));
        assert_eq!(s.revision.as_str(), "1796811000001", "a clock behind the newest");
        assert_eq!(s.agents.len(), 1, "the newest's assignments kept");
        assert_eq!(s.tool_version.as_deref(), Some("4.26.1"));
        let s = b.next_settings(1_900_000_000_000, |_| {});
        assert_eq!(s.revision.as_str(), "1900000000000");
        s.validate().unwrap();
        // Nothing known yet: the default copy, revision 0.
        let fresh = AccountUsageBook::default().next_settings(7, |_| {});
        assert_eq!(fresh.revision.as_str(), "7");
    }

    /// The cache keeps the newest copy and the names; a cold start shows the
    /// assignments (waiting) before any machine answers; a damaged file is
    /// nothing.
    #[test]
    fn the_cache_keeps_the_newest_copy_and_the_names() {
        let mut b = AccountUsageBook::default();
        b.install(&m("mach_b"), state_b(), true);
        b.adopt(b.next_settings(1_900_000_000_000, |_| {}));
        let back = AccountUsageBook::from_cache(&b.to_cache());
        assert_eq!(back.newest(), b.newest());
        let v = back.agents();
        assert_eq!(view(&v, "grok").name, "Grok Build");
        assert_eq!(
            view(&v, "claude").reading.as_ref().unwrap().status,
            ReadingStatus::Waiting
        );
        assert!(back.machines().is_empty());
        for bad in [
            &b"not json"[..],
            br#"{"version":2,"settings":{"revision":"5"}}"#,
            br#"{"version":1,"settings":{"revision":"0"}}"#,
        ] {
            assert_eq!(AccountUsageBook::from_cache(bad).newest(), UsageSettings::default());
        }
        // Fixed test output (overwritten, never deleted here).
        let dir = std::path::PathBuf::from(TEST_DIR);
        let path = dir.join(format!("cache-{}.json", std::process::id()));
        save_cache(&path, &b).unwrap();
        assert_eq!(load_cache(&path).newest(), b.newest());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        assert_eq!(load_cache(&dir.join("missing.json")).newest(), UsageSettings::default());
    }

    /// Per machine: its tool and the revision of its copy; the latest
    /// version across machines compares as versions.
    #[test]
    fn machines_and_the_latest_tool_version() {
        let mut b = AccountUsageBook::default();
        b.install(&m("mach_b"), state_b(), true);
        let mut c = state(settings(3, &[]), vec![]);
        c.tool.latest = Some("4.9.0".into());
        b.install(&m("mach_c"), c, true);
        b.mark_offline(&m("mach_c"));
        let ms = b.machines();
        assert_eq!(
            ms.iter().map(|x| (x.machine_id.as_str(), x.reachable)).collect::<Vec<_>>(),
            [("mach_b", true), ("mach_c", false)]
        );
        assert_eq!(ms[0].tool.latest.as_deref(), Some("4.26.1"));
        assert_eq!(b.latest_tool_version().as_deref(), Some("4.26.1"), "4.26.1 > 4.9.0");
        assert_eq!(b.reachable(), [m("mach_b")]);
        assert!(b.remove(&m("mach_c")));
        assert_eq!(b.machines().len(), 1);
        use std::cmp::Ordering::*;
        assert_eq!(version_cmp("4.10.0", "4.9.9"), Greater);
        assert_eq!(version_cmp("4.26.0", "4.26.0-beta.1"), Greater);
        assert_eq!(version_cmp("4.26.0+b", "4.26.0"), Equal);
        assert_eq!(version_cmp("x", "1.0.0"), Less);
    }

    /// Assigning keeps an assignment's place and interval unless given;
    /// a new one gets the default interval; `None` removes it.
    #[test]
    fn assigning_and_removing() {
        let mut s = settings(1, &[("claude", "mach_b"), ("codex", "mach_b")]);
        s.agents[0].interval_s = 300;
        assign(&mut s, "claude", Some(&m("mach_c")), None);
        assert_eq!(
            (s.agents[0].agent.as_str(), s.agents[0].machine_id.as_str(), s.agents[0].interval_s),
            ("claude", "mach_c", 300)
        );
        assign(&mut s, "claude", Some(&m("mach_c")), Some(1800));
        assert_eq!(s.agents[0].interval_s, 1800);
        assign(&mut s, "grok", Some(&m("mach_a")), None);
        assert_eq!(s.agents[2].interval_s, DEFAULT_INTERVAL_S);
        assign(&mut s, "codex", None, None);
        assert_eq!(
            s.agents.iter().map(|a| a.agent.as_str()).collect::<Vec<_>>(),
            ["claude", "grok"]
        );
    }

    /// The assigned kinds come from the newest copy.
    #[test]
    fn assigned_kinds_follow_the_newest_copy() {
        let mut b = AccountUsageBook::default();
        assert!(b.assigned_kinds().is_empty());
        b.install(&m("mach_b"), state_b(), true);
        assert_eq!(b.assigned_kinds(), ["claude", "codex", "agy", "grok"]);
        b.adopt(b.next_settings(1_900_000_000_000, |s| s.agents.retain(|a| a.agent == "codex")));
        assert_eq!(b.assigned_kinds(), ["codex"]);
        // An unchanged state installed again changes nothing.
        assert!(!b.install(&m("mach_b"), state_b(), false));
    }

    // -- Through a client, against a hub played here --------------------------

    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn read_frame(s: &mut tokio::net::unix::OwnedReadHalf) -> Option<Value> {
        let mut h = [0u8; 4];
        s.read_exact(&mut h).await.ok()?;
        let mut b = vec![0u8; u32::from_be_bytes(h) as usize];
        s.read_exact(&mut b).await.ok()?;
        serde_json::from_slice(&b).ok()
    }

    struct PlayedHub {
        /// Notifications to every connection.
        push: tokio::sync::broadcast::Sender<Value>,
        /// Each machine's state, the `account_usage.watch` answer (watch id
        /// `aw-<machine>`).
        states: Arc<Mutex<BTreeMap<String, Value>>>,
        task: tokio::task::JoinHandle<()>,
    }

    /// A hub on a local socket: lists `machines`, lists `caps` in its hello,
    /// answers `account_usage.watch` from `states`, `account_usage.configure`
    /// with the settings written, everything else `{}`. Every request goes
    /// to `seen`. Aborting it ends its connections.
    fn played_hub(
        path: &Path,
        machines: Value,
        caps: Value,
        seen: tokio::sync::mpsc::UnboundedSender<Value>,
    ) -> PlayedHub {
        let l = tokio::net::UnixListener::bind(path).unwrap();
        let (push, _) = tokio::sync::broadcast::channel(64);
        let states = Arc::new(Mutex::new(BTreeMap::new()));
        let (push2, states2) = (push.clone(), states.clone());
        let task = tokio::spawn(async move {
            let mut conns = tokio::task::JoinSet::new();
            while let Ok((sock, _)) = l.accept().await {
                let (seen, machines, caps, states) =
                    (seen.clone(), machines.clone(), caps.clone(), states2.clone());
                let mut notes = push2.subscribe();
                conns.spawn(async move {
                    let (mut rd, mut wr) = sock.into_split();
                    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
                    let mut reader = tokio::task::JoinSet::new();
                    reader.spawn(async move {
                        while let Some(v) = read_frame(&mut rd).await {
                            if tx.send(v).is_err() {
                                return;
                            }
                        }
                    });
                    loop {
                        let out = tokio::select! {
                            v = rx.recv() => {
                                let Some(v) = v else { return };
                                let _ = seen.send(v.clone());
                                let mach = v["params"]["machine_id"].as_str().unwrap_or("").to_owned();
                                let result = match v["method"].as_str().unwrap_or("") {
                                    "session.hello" => json!({"gateway_id": "gw0", "capabilities": caps}),
                                    "machines.watch" => json!({"watch_id": "mw", "cache_epoch": "e", "seq": "0",
                                                               "snapshot": {"machines": machines}}),
                                    "account_usage.watch" => json!({
                                        "watch_id": format!("aw-{mach}"), "cache_epoch": "c1", "seq": "0",
                                        "state": states.lock().unwrap().get(&mach).cloned().unwrap_or(json!(null))}),
                                    "account_usage.configure" => json!({"settings": v["params"]["settings"]}),
                                    _ => json!({}),
                                };
                                json!({"jsonrpc": "2.0", "id": v["id"], "result": result})
                            }
                            n = notes.recv() => match n {
                                Ok(n) => n,
                                Err(_) => return,
                            },
                        };
                        let b = serde_json::to_vec(&out).unwrap();
                        if wr.write_all(&(b.len() as u32).to_be_bytes()).await.is_err() || wr.write_all(&b).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        PlayedHub { push, states, task }
    }

    fn machine(id: &str, protocols: Value) -> Value {
        json!({"id": id, "label": id, "transport": "ssh", "enabled": true, "order": 0,
               "connection": "online", "last_error": null, "protocols": protocols})
    }

    fn changed(machine: &str, seq: u64, state: &AccountUsageState) -> Value {
        json!({"jsonrpc": "2.0", "method": "watch.event",
               "params": {"watch_id": format!("aw-{machine}"), "cache_epoch": "c1", "seq": seq.to_string(),
                          "type": "account_usage.changed", "data": state}})
    }

    fn socket(name: &str) -> std::path::PathBuf {
        std::fs::create_dir_all(TEST_DIR).unwrap();
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::path::PathBuf::from(TEST_DIR).join(format!("{name}-{}-{n}.sock", std::process::id()))
    }

    fn reading_of(c: &crate::Client, kind: &str) -> Option<AgentUsageReading> {
        c.account_usage()
            .agents
            .into_iter()
            .find(|a| a.kind == kind)?
            .reading
    }

    /// The cache file's assignment shows at start; every machine that
    /// speaks `account_usage` is watched; an older copy is brought up to
    /// date once; assigning writes the newest to every machine; the
    /// projection waits for the new machine, then shows its reading; Check
    /// Now asks the assigned machine; an assigned kind leaves the session
    /// readings; no route shows the machine offline with its last reading.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_client_watches_brings_up_to_date_and_writes_account_usage() {
        let (sock, cache) = (socket("h0"), socket("cache").with_extension("json"));
        let mut before = AccountUsageBook::default();
        before.adopt(settings(5, &[("claude", "mach_b")]));
        save_cache(&cache, &before).unwrap();

        let (seen_tx, mut seen) = tokio::sync::mpsc::unbounded_channel();
        let machines = json!([
            machine("mach_b", json!({"catalog": 1, "account_usage": 1})),
            machine("mach_c", json!({"catalog": 1, "account_usage": 1})),
            machine("mach_p", json!({"catalog": 1}))
        ]);
        let caps = json!(["account_usage.watch", "account_usage.configure", "account_usage.check"]);
        let h = played_hub(&sock, machines, caps, seen_tx);
        let s10 = settings(10, &[("claude", "mach_b")]);
        let b10 = state(s10.clone(), vec![ok("claude", 30.0)]);
        let c0 = state(UsageSettings::default(), vec![]);
        h.states.lock().unwrap().insert("mach_b".into(), json!(b10));
        h.states.lock().unwrap().insert("mach_c".into(), json!(c0));

        let c = crate::Client::start(
            vec![crate::Invite::local("gw0", &sock)],
            crate::ClientOptions {
                reconnect_base: Duration::from_millis(20),
                reconnect_max: Duration::from_millis(100),
                account_usage_cache: Some(cache.clone()),
                ..Default::default()
            },
        );
        // At start: the cached assignment, waiting.
        let at_start = c.account_usage();
        assert_eq!(at_start.settings.revision.as_str(), "5");
        assert_eq!(reading_of(&c, "claude").unwrap().status, ReadingStatus::Waiting);
        // Session readings of claude and codex.
        let w = |used| {
            vec![yahui_protocol::agent::RateLimitWindow {
                window: "300m".into(),
                used_percent: Some(used),
                resets_at: None,
                observed_at: Some("2030-01-01T10:00:00Z".into()),
                ..Default::default()
            }]
        };
        c.offer_usage(&m("mach_p"), "claude", None, &w(1.0));
        c.offer_usage(&m("mach_p"), "codex", None, &w(2.0));
        assert_eq!(
            c.usage().iter().map(|p| p.agent.as_str()).collect::<Vec<_>>(),
            ["codex"],
            "claude is assigned: its meter comes from account usage"
        );

        c.watch_account_usage();
        let wait = Duration::from_secs(5);
        let r = c
            .wait_for(wait, |c| reading_of(c, "claude").filter(|r| r.status == ReadingStatus::Ok))
            .await
            .expect("machine B's reading");
        assert_eq!(r.accounts[0].windows[0].used_percent, Some(30.0));
        assert!(c.account_usage().writable);
        // C's copy (never written) is brought up to date with B's, once.
        let mut configures = Vec::new();
        let deadline = tokio::time::Instant::now() + wait;
        while configures.is_empty() && tokio::time::Instant::now() < deadline {
            while let Ok(v) = seen.try_recv() {
                if v["method"] == "account_usage.configure" {
                    configures.push(v["params"].clone());
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(configures, [json!({"machine_id": "mach_c", "settings": s10})]);

        // Claude moves to C: the newest is written to B and C; the
        // projection waits for C.
        let new = c.account_usage_assign("claude", Some(&m("mach_c")), Some(300)).unwrap();
        assert_eq!(new.agents[0].machine_id.as_str(), "mach_c");
        assert_eq!(new.agents[0].interval_s, 300);
        assert!(new.revision.to_u64().unwrap() > 10);
        assert_eq!(reading_of(&c, "claude").unwrap().status, ReadingStatus::Waiting);
        let mut written: Vec<String> = Vec::new();
        let deadline = tokio::time::Instant::now() + wait;
        while written.len() < 2 && tokio::time::Instant::now() < deadline {
            while let Ok(v) = seen.try_recv() {
                if v["method"] == "account_usage.configure" {
                    assert_eq!(v["params"]["settings"], json!(new));
                    written.push(v["params"]["machine_id"].as_str().unwrap().to_owned());
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        written.sort();
        assert_eq!(written, ["mach_b", "mach_c"]);
        // B takes it (stops reading claude), C reads it.
        let b_new = state(new.clone(), vec![]);
        h.push.send(changed("mach_b", 1, &b_new)).unwrap();
        let c_new = state(new.clone(), vec![ok("claude", 5.0)]);
        h.push.send(changed("mach_c", 1, &c_new)).unwrap();
        let r = c
            .wait_for(wait, |c| reading_of(c, "claude").filter(|r| r.status == ReadingStatus::Ok))
            .await
            .expect("machine C's reading");
        assert_eq!(r.accounts[0].windows[0].used_percent, Some(5.0));
        // The cache file has the newest copy.
        assert_eq!(load_cache(&cache).newest(), new);

        // Check Now asks the one assigned machine.
        assert_eq!(c.account_usage_check().await.unwrap(), 1);
        let mut checks = Vec::new();
        while let Ok(v) = seen.try_recv() {
            if v["method"] == "account_usage.check" {
                checks.push(v["params"].clone());
            }
        }
        assert_eq!(checks, [json!({"machine_id": "mach_c"})]);

        // The hub goes: C is offline with its last reading.
        h.task.abort();
        let _ = h.task.await;
        let r = c
            .wait_for(wait, |c| {
                reading_of(c, "claude").filter(|r| r.status == ReadingStatus::Offline)
            })
            .await
            .expect("offline");
        assert_eq!(r.accounts[0].windows[0].used_percent, Some(5.0));
        assert!(!c.account_usage().writable);
        let e = c.account_usage_assign("codex", Some(&m("mach_b")), None).unwrap_err();
        assert_eq!(e.code, yahui_protocol::error::ApiErrorCode::Forbidden);
        c.shutdown();
    }

    /// A read device's hub does not list `account_usage.configure`: the
    /// client neither brings copies up to date nor writes.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_read_device_writes_nothing() {
        let sock = socket("h-read");
        let (seen_tx, mut seen) = tokio::sync::mpsc::unbounded_channel();
        let h = played_hub(
            &sock,
            json!([machine("mach_b", json!({"account_usage": 1})),
                   machine("mach_c", json!({"account_usage": 1}))]),
            json!(["account_usage.watch"]),
            seen_tx,
        );
        h.states
            .lock()
            .unwrap()
            .insert("mach_b".into(), json!(state(settings(10, &[("claude", "mach_b")]), vec![])));
        h.states
            .lock()
            .unwrap()
            .insert("mach_c".into(), json!(state(UsageSettings::default(), vec![])));
        let c = crate::Client::start(vec![crate::Invite::local("gw0", &sock)], Default::default());
        c.watch_account_usage();
        c.wait_for(Duration::from_secs(5), |c| (c.account_usage().machines.len() == 2).then_some(()))
            .await
            .expect("both watched");
        assert!(!c.account_usage().writable);
        let e = c.account_usage_assign("claude", None, None).unwrap_err();
        assert_eq!(e.code, yahui_protocol::error::ApiErrorCode::Forbidden);
        tokio::time::sleep(Duration::from_millis(200)).await;
        while let Ok(v) = seen.try_recv() {
            assert_ne!(v["method"], "account_usage.configure");
        }
        c.shutdown();
        h.task.abort();
    }
}
