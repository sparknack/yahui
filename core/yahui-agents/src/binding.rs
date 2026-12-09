//! Which session the agent process in a terminal runs (v1 rule: the
//! session the process started with; a new process is a new
//! binding; switches inside the TUI are not followed — the caller keeps the
//! first session it resolved for a process).
//!
//! Inputs come from the backend ([`ProcessFacts`]): the terminal's root
//! process (Herdr: the pane's shell; herdr-core: the terminal's program),
//! the foreground processes when the backend lists them, the TTY, and a
//! session the agent reported through the backend (Herdr's `agent_session`,
//! fed by the agents' own hooks). The proofs per agent (03.01.03) live
//! in [`crate::agents`]; this module holds the
//! process inspection they share (Linux `/proc`; macOS libproc and
//! `sysctl`, in this process: no child process per probe).

use std::path::{Path, PathBuf};

/// What a backend knows about the processes of one terminal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProcessFacts {
    /// The agent kind the backend detected (`claude`, `codex`, `pi`, ...).
    pub agent: Option<String>,
    /// The terminal's root process: the shell (Herdr) or the program
    /// (herdr-core).
    pub root_pid: Option<u32>,
    /// Foreground processes the backend lists (may be empty: the
    /// descendants of the root are then inspected).
    pub candidates: Vec<u32>,
    pub tty: Option<String>,
    /// A session the agent reported through the backend.
    pub reported: Option<ReportedSession>,
    /// What the backend says about each foreground process (Herdr's
    /// `pane.process_info`: name, argv0, working directory); may be empty
    /// (the process table is read instead).
    pub procs: Vec<FgProc>,
}

/// One foreground process as the backend describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FgProc {
    pub pid: u32,
    pub name: Option<String>,
    pub argv0: Option<String>,
    pub cwd: Option<String>,
}

impl ProcessFacts {
    /// The basename of a process's argv[0]: the backend's, else the
    /// process table's.
    pub fn argv0(&self, pid: u32) -> Option<String> {
        self.procs
            .iter()
            .find(|p| p.pid == pid)
            .and_then(|p| p.argv0.clone())
            .or_else(|| argv0_of(pid))
            .map(|a| basename(&a))
    }

    /// A process's working directory: the backend's, else the system's.
    pub fn cwd(&self, pid: u32) -> Option<PathBuf> {
        self.procs
            .iter()
            .find(|p| p.pid == pid)
            .and_then(|p| p.cwd.clone())
            .map(PathBuf::from)
            .or_else(|| cwd_of(pid))
    }
}

pub fn basename(s: &str) -> String {
    s.rsplit('/').next().unwrap_or(s).to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportedSession {
    pub agent: String,
    /// `id` or `path`.
    pub kind: String,
    pub value: String,
}

/// One process birth: pid plus its start time (pid reuse cannot fake it).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProcessKey {
    pub pid: u32,
    pub start: String,
}

/// A native session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRef {
    /// The agent kind of the reader that reads it.
    pub agent: &'static str,
    pub session_id: String,
    /// The session file, when it exists already.
    pub path: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// The process and the session it runs.
    Bound {
        process: ProcessKey,
        session: SessionRef,
        /// How it was proved (`process_record`, `open_rollout`,
        /// `writer_lock`, `reported`).
        proof: &'static str,
        /// Other main (non-sub-agent) threads the same process holds, for
        /// agents that keep several open (Codex after `/new`): id and
        /// whether its record says it is a top-level interactive thread
        /// (`false`: not classifiable yet, e.g. a writer lock without a
        /// rollout). `session` is the newest of them all.
        others: Vec<OtherThread>,
    },
    /// The agent process runs but has no session yet (before its first
    /// prompt, for agents whose session id appears only then).
    NotStarted { process: ProcessKey },
    /// No proof: the reason (`identity_unproven`, `identity_ambiguous`,
    /// `no_process`).
    Unavailable(&'static str),
}

/// Another thread an agent process holds besides `Resolution::Bound::session`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherThread {
    pub session_id: String,
    /// Its record says it is a top-level interactive thread.
    pub top_level: bool,
}

/// How the process's threads relate to the session bound at launch
/// (00 "会话跟随", first version: the chat stays on that session).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Moved {
    /// The process holds only the bound session.
    No,
    /// It moved: the bound session is no longer held, or a top-level
    /// thread newer than it is held (Codex `/new`, `/clear`, `/fork`).
    To(String),
    /// It holds the bound session and another main thread Yahui cannot
    /// place (an older one resumed, or a writer lock whose record does not
    /// exist yet): which one takes typed input is not provable.
    Unclear(String),
}

impl Resolution {
    /// Whether the process left `bound` (its session at launch), by what it
    /// holds now. Thread ids that sort as times (UUIDv7, Codex) are
    /// compared as text: a newer thread sorts after the bound one.
    pub fn moved_from(&self, bound: &str) -> Moved {
        let Resolution::Bound { session, others, .. } = self else { return Moved::No };
        let held_bound = session.session_id == bound || others.iter().any(|o| o.session_id == bound);
        if !held_bound {
            return Moved::To(session.session_id.clone());
        }
        let mut all: Vec<OtherThread> = others.clone();
        all.push(OtherThread { session_id: session.session_id.clone(), top_level: true });
        let rest: Vec<&OtherThread> = all.iter().filter(|o| o.session_id != bound).collect();
        if rest.is_empty() {
            return Moved::No;
        }
        if let Some(n) = rest.iter().filter(|o| o.top_level && o.session_id.as_str() > bound).max_by(|a, b| a.session_id.cmp(&b.session_id)) {
            return Moved::To(n.session_id.clone());
        }
        Moved::Unclear(rest[0].session_id.clone())
    }
}

/// Where the agents keep their files (the user's home by default).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Env {
    pub home: PathBuf,
    /// `$CODEX_HOME` when set, else `~/.codex`.
    pub codex_home: Option<PathBuf>,
    /// `CLAUDE_CONFIG_DIR` when set, else `~/.claude`.
    pub claude_dir: Option<PathBuf>,
}

impl Env {
    pub fn from_home(home: impl Into<PathBuf>) -> Env {
        Env {
            home: home.into(),
            codex_home: None,
            claude_dir: None,
        }
    }

    /// The source's own environment.
    pub fn current() -> Option<Env> {
        let home = std::env::var_os("HOME")?;
        Some(Env {
            home: PathBuf::from(home),
            codex_home: std::env::var_os("CODEX_HOME").map(PathBuf::from),
            claude_dir: std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from),
        })
    }

    pub fn claude(&self) -> PathBuf {
        self.claude_dir.clone().unwrap_or_else(|| self.home.join(".claude"))
    }

    pub fn codex(&self) -> PathBuf {
        self.codex_home.clone().unwrap_or_else(|| self.home.join(".codex"))
    }
}

/// One inspected process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub start: String,
}

impl Proc {
    pub fn key(&self) -> ProcessKey {
        ProcessKey {
            pid: self.pid,
            start: self.start.clone(),
        }
    }
}

#[cfg(target_os = "linux")]
pub fn inspect(pid: u32) -> Option<Proc> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let end = stat.rfind(')')?;
    let fields: Vec<&str> = stat[end + 1..].split_whitespace().collect();
    // fields[0] = state, [1] = ppid, [19] = starttime (field 22).
    Some(Proc {
        pid,
        ppid: fields.get(1)?.parse().ok()?,
        start: fields.get(19)?.to_string(),
    })
}

#[cfg(target_os = "macos")]
pub fn inspect(pid: u32) -> Option<Proc> {
    darwin::inspect(pid)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn inspect(_pid: u32) -> Option<Proc> {
    None
}

/// A process's start as Unix seconds (Linux: boot time + start ticks;
/// macOS: the start in `ps lstart`'s form, whole seconds).
#[cfg(target_os = "linux")]
pub fn start_unix(p: &Proc) -> Option<i64> {
    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let btime: i64 = stat.lines().find_map(|l| l.strip_prefix("btime "))?.trim().parse().ok()?;
    let ticks: i64 = p.start.parse().ok()?;
    // SAFETY: sysconf has no preconditions.
    let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
    (hz > 0).then(|| btime + ticks / hz as i64)
}

#[cfg(not(target_os = "linux"))]
pub fn start_unix(p: &Proc) -> Option<i64> {
    lstart_unix(&p.start)
}

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// `ps -o lstart` in UTC ("Fri Nov 27 09:15:03 2026") as Unix seconds.
pub fn lstart_unix(s: &str) -> Option<i64> {
    let f: Vec<&str> = s.split_whitespace().collect();
    let [_, mon, day, hms, year] = f.as_slice() else { return None };
    let m = MONTHS.iter().position(|x| x == mon)? as i64 + 1;
    let d: i64 = day.parse().ok()?;
    let y: i64 = year.parse().ok()?;
    let t: Vec<i64> = hms.split(':').map(|x| x.parse().ok()).collect::<Option<_>>()?;
    let [hh, mm, ss] = t.as_slice() else { return None };
    Some(days_from_civil(y, m, d) * 86_400 + hh * 3600 + mm * 60 + ss)
}

/// Unix seconds as `ps -o lstart` prints them in UTC, white space
/// collapsed ("Fri Nov 27 02:43:24 2026"): the macOS process start time,
/// in the form Claude Code writes as `procStart`.
pub fn lstart(secs: i64) -> String {
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    // 1970-01-01 was a Thursday.
    let wd = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"][days.rem_euclid(7) as usize];
    format!("{wd} {} {d} {:02}:{:02}:{:02} {y}", MONTHS[(m - 1) as usize], rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Days since 1970-01-01 (Howard Hinnant's algorithm).
pub fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// A process's working directory.
#[cfg(target_os = "linux")]
pub fn cwd_of(pid: u32) -> Option<PathBuf> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok()
}

#[cfg(target_os = "macos")]
pub fn cwd_of(pid: u32) -> Option<PathBuf> {
    darwin::cwd(pid)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn cwd_of(_pid: u32) -> Option<PathBuf> {
    None
}

/// A process's argv[0].
#[cfg(target_os = "linux")]
pub fn argv0_of(pid: u32) -> Option<String> {
    let b = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let a = b.split(|c| *c == 0).next()?;
    (!a.is_empty()).then(|| String::from_utf8_lossy(a).into_owned())
}

#[cfg(target_os = "macos")]
pub fn argv0_of(pid: u32) -> Option<String> {
    darwin::argv0(pid, &mut Vec::new())
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn argv0_of(_pid: u32) -> Option<String> {
    None
}

/// argv[0] in a `KERN_PROCARGS2` buffer: argc (a native `int`), the
/// executable's path, NUL padding, then the arguments.
pub fn procargs_argv0(b: &[u8]) -> Option<String> {
    let argc = i32::from_ne_bytes(b.get(..4)?.try_into().ok()?);
    if argc < 1 {
        return None;
    }
    let rest = &b[4..];
    let rest = &rest[rest.iter().position(|c| *c == 0)?..];
    let rest = &rest[rest.iter().position(|c| *c != 0)?..];
    let end = rest.iter().position(|c| *c == 0).unwrap_or(rest.len());
    Some(String::from_utf8_lossy(&rest[..end]).into_owned())
}

/// Every process whose argv[0] basename is one of `names` (one scan of the
/// process table; at most 64).
#[cfg(target_os = "linux")]
pub fn pids_named(names: &[&str]) -> Vec<u32> {
    let Ok(rd) = std::fs::read_dir("/proc") else { return vec![] };
    rd.flatten()
        .take(65_536)
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| argv0_of(*pid).is_some_and(|a| names.contains(&basename(&a).as_str())))
        .take(64)
        .collect()
}

#[cfg(target_os = "macos")]
pub fn pids_named(names: &[&str]) -> Vec<u32> {
    let mut buf = Vec::new();
    // Only this user's: another user's working directory is not readable.
    darwin::user_pids()
        .into_iter()
        .filter(|pid| darwin::argv0(*pid, &mut buf).is_some_and(|a| names.contains(&basename(&a).as_str())))
        .take(64)
        .collect()
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn pids_named(_names: &[&str]) -> Vec<u32> {
    Vec::new()
}

/// Depth of `p` below `root` (0: `p` is the root), walking parents at most
/// 64 times.
pub fn depth_below(p: &Proc, root: u32) -> Option<u32> {
    if p.pid == root {
        return Some(0);
    }
    let mut ppid = p.ppid;
    for n in 1..=64 {
        if ppid == root {
            return Some(n);
        }
        if ppid <= 1 {
            return None;
        }
        ppid = parent_of(ppid)?;
    }
    None
}

/// A process's parent.
#[cfg(target_os = "macos")]
fn parent_of(pid: u32) -> Option<u32> {
    darwin::parent(pid)
}

#[cfg(not(target_os = "macos"))]
fn parent_of(pid: u32) -> Option<u32> {
    inspect(pid).map(|p| p.ppid)
}

/// Descendants of `root` (Linux: one scan of `/proc`; bounded).
#[cfg(target_os = "linux")]
pub fn descendants(root: u32) -> Vec<u32> {
    let mut parents = std::collections::HashMap::new();
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return vec![];
    };
    for e in rd.flatten().take(65_536) {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if let Some(p) = inspect(pid) {
            parents.insert(pid, p.ppid);
        }
    }
    let mut out = Vec::new();
    let mut frontier = vec![root];
    while let Some(p) = frontier.pop() {
        for (c, pp) in &parents {
            if *pp == p && out.len() < 256 {
                out.push(*c);
                frontier.push(*c);
            }
        }
    }
    out
}

/// macOS: the children of each process, one `proc_listpids` call each.
#[cfg(target_os = "macos")]
pub fn descendants(root: u32) -> Vec<u32> {
    let mut out = Vec::new();
    let mut frontier = vec![root];
    while let Some(p) = frontier.pop() {
        for c in darwin::children(p) {
            if out.len() == 256 {
                return out;
            }
            out.push(c);
            frontier.push(c);
        }
    }
    out
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn descendants(_root: u32) -> Vec<u32> {
    Vec::new()
}

/// Candidate agent processes of a terminal with their depth below the root,
/// nearest first. Only processes that descend from the root count.
pub fn candidates(facts: &ProcessFacts) -> Vec<(Proc, u32)> {
    let Some(root) = facts.root_pid else {
        return vec![];
    };
    let mut pids: Vec<u32> = facts.candidates.clone();
    if pids.is_empty() {
        pids = descendants(root);
    }
    pids.push(root);
    pids.sort_unstable();
    pids.dedup();
    let mut out: Vec<(Proc, u32)> = pids
        .into_iter()
        .take(64)
        .filter_map(|pid| {
            let p = inspect(pid)?;
            let d = depth_below(&p, root)?;
            Some((p, d))
        })
        .collect();
    out.sort_by_key(|(p, d)| (*d, p.pid));
    out
}

/// Files a process holds open, with whether it may write them.
#[cfg(target_os = "linux")]
pub fn open_files(pid: u32) -> Vec<(PathBuf, bool)> {
    let Ok(rd) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
        return vec![];
    };
    let mut out = Vec::new();
    for e in rd.flatten().take(1024) {
        let Ok(target) = std::fs::read_link(e.path()) else { continue };
        if !target.is_absolute() {
            continue;
        }
        let flags = std::fs::read_to_string(format!("/proc/{pid}/fdinfo/{}", e.file_name().to_string_lossy()))
            .ok()
            .and_then(|s| {
                s.lines()
                    .find_map(|l| l.strip_prefix("flags:"))
                    .and_then(|f| u32::from_str_radix(f.trim(), 8).ok())
            })
            .unwrap_or(0);
        let writable = flags & (libc::O_WRONLY as u32 | libc::O_RDWR as u32) != 0;
        out.push((target, writable));
    }
    out
}

#[cfg(target_os = "macos")]
pub fn open_files(pid: u32) -> Vec<(PathBuf, bool)> {
    darwin::open_files(pid)
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
pub fn open_files(_pid: u32) -> Vec<(PathBuf, bool)> {
    Vec::new()
}

/// Reads a small JSON file (bounded), once more if it does not parse (an
/// in-place rewrite may be under way).
pub fn read_small_json(path: &Path, max: usize) -> Option<serde_json::Value> {
    for attempt in 0..2 {
        if let Ok(b) = std::fs::read(path) {
            if b.len() > max {
                return None;
            }
            if let Ok(v) = serde_json::from_slice(&b) {
                return Some(v);
            }
        }
        if attempt == 0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }
    None
}

/// `linux:<machine-id>:<pid namespace>` of a process (Claude's `pidDomain`).
#[cfg(target_os = "linux")]
pub fn pid_domain(pid: u32) -> Option<String> {
    let machine = std::fs::read_to_string("/etc/machine-id").ok()?;
    let ns = std::fs::read_link(format!("/proc/{pid}/ns/pid")).ok()?;
    Some(format!("linux:{}:{}", machine.trim(), ns.to_string_lossy()))
}

#[cfg(not(target_os = "linux"))]
pub fn pid_domain(_pid: u32) -> Option<String> {
    Some("darwin".into())
}

/// Files below `dir` (two levels) whose name satisfies `f`; bounded.
pub fn find_file(dir: &Path, depth: usize, f: &dyn Fn(&str) -> bool) -> Option<PathBuf> {
    fn walk(dir: &Path, depth: usize, f: &dyn Fn(&str) -> bool, budget: &mut usize) -> Option<PathBuf> {
        let rd = std::fs::read_dir(dir).ok()?;
        let mut dirs = Vec::new();
        for e in rd.flatten() {
            if *budget == 0 {
                return None;
            }
            *budget -= 1;
            let name = e.file_name();
            let name = name.to_string_lossy();
            let ft = e.file_type().ok()?;
            if ft.is_file() && f(&name) {
                return Some(e.path());
            }
            if ft.is_dir() && depth > 0 {
                dirs.push(e.path());
            }
        }
        dirs.sort();
        dirs.reverse(); // newest date folders first
        for d in dirs {
            if let Some(p) = walk(&d, depth - 1, f, budget) {
                return Some(p);
            }
        }
        None
    }
    let mut budget = 50_000usize;
    walk(dir, depth, f, &mut budget)
}

/// macOS process inspection through libproc and `sysctl`, in this process
/// (the binder runs it every few seconds; a `ps` or `lsof` child per call
/// cost a process spawn each time).
#[cfg(target_os = "macos")]
mod darwin {
    use std::ffi::{c_int, CStr, OsStr};
    use std::mem::{size_of, MaybeUninit};
    use std::os::unix::ffi::OsStrExt;
    use std::path::PathBuf;

    // `sys/proc_info.h` and `sys/fcntl.h` items libc does not declare (or,
    // for `proc_bsdshortinfo`, declares with another size).
    const PROC_UID_ONLY: u32 = 4;
    const PROC_PPID_ONLY: u32 = 6;
    const PROC_PIDFDVNODEPATHINFO: c_int = 2;
    /// `fi_openflags` of a descriptor open for writing.
    const FWRITE: u32 = 0x2;
    /// Descriptors listed per process at most (as Linux's `/proc/<pid>/fd`).
    const MAX_FDS: usize = 1024;

    #[repr(C)]
    struct ShortInfo {
        pid: u32,
        ppid: u32,
        _pgid: u32,
        _status: u32,
        _comm: [u8; 16],
        _flags: u32,
        _ids: [u32; 6],
        _rfu: u32,
    }

    #[repr(C)]
    struct FileInfo {
        openflags: u32,
        _status: u32,
        _offset: libc::off_t,
        _kind: i32,
        _guardflags: u32,
    }

    #[repr(C)]
    struct VnodeFdInfoWithPath {
        pfi: FileInfo,
        pvip: libc::vnode_info_path,
    }

    /// One `proc_pidinfo` flavor into a `T`; `None` unless it filled all of
    /// it (another user's process, or one that ended).
    fn pidinfo<T>(pid: u32, flavor: c_int) -> Option<T> {
        let mut v = MaybeUninit::<T>::zeroed();
        let size = size_of::<T>() as c_int;
        // SAFETY: the buffer is `size` writable bytes.
        let n = unsafe { libc::proc_pidinfo(pid as c_int, flavor, 0, v.as_mut_ptr().cast(), size) };
        // SAFETY: zeroed, then filled; the types are plain integers.
        (n == size).then(|| unsafe { v.assume_init() })
    }

    /// A NUL-terminated absolute path in a `MAXPATHLEN` buffer.
    fn path(buf: &[[libc::c_char; 32]; 32]) -> Option<PathBuf> {
        // SAFETY: 32 × 32 contiguous bytes.
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), 32 * 32) };
        let p = PathBuf::from(OsStr::from_bytes(CStr::from_bytes_until_nul(bytes).ok()?.to_bytes()));
        p.is_absolute().then_some(p)
    }

    pub fn inspect(pid: u32) -> Option<super::Proc> {
        let i: libc::proc_bsdinfo = pidinfo(pid, libc::PROC_PIDTBSDINFO)?;
        (i.pbi_pid == pid).then(|| super::Proc { pid, ppid: i.pbi_ppid, start: super::lstart(i.pbi_start_tvsec as i64) })
    }

    /// The parent of any user's process.
    pub fn parent(pid: u32) -> Option<u32> {
        let i: ShortInfo = pidinfo(pid, libc::PROC_PIDT_SHORTBSDINFO)?;
        (i.pid == pid).then_some(i.ppid)
    }

    pub fn cwd(pid: u32) -> Option<PathBuf> {
        let i: libc::proc_vnodepathinfo = pidinfo(pid, libc::PROC_PIDVNODEPATHINFO)?;
        path(&i.pvi_cdir.vip_path)
    }

    /// `proc_listpids` into `buf`; the pids it wrote.
    fn list(kind: u32, info: u32, buf: &mut [c_int]) -> &[c_int] {
        // SAFETY: the buffer is `buf.len()` ints.
        let n = unsafe { libc::proc_listpids(kind, info, buf.as_mut_ptr().cast(), std::mem::size_of_val(buf) as c_int) };
        &buf[..(n.max(0) as usize / size_of::<c_int>()).min(buf.len())]
    }

    pub fn children(pid: u32) -> Vec<u32> {
        let mut buf = [0 as c_int; 256];
        list(PROC_PPID_ONLY, pid, &mut buf).iter().filter(|p| **p > 0).map(|p| *p as u32).collect()
    }

    /// The processes of this (effective) user.
    pub fn user_pids() -> Vec<u32> {
        // SAFETY: no preconditions.
        let uid = unsafe { libc::geteuid() };
        // SAFETY: a null buffer asks for the size (with room to spare).
        let need = unsafe { libc::proc_listpids(PROC_UID_ONLY, uid, std::ptr::null_mut(), 0) };
        let mut buf = vec![0 as c_int; need.max(0) as usize / size_of::<c_int>() + 64];
        list(PROC_UID_ONLY, uid, &mut buf).iter().filter(|p| **p > 0).map(|p| *p as u32).collect()
    }

    fn argmax() -> usize {
        static MAX: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
        *MAX.get_or_init(|| {
            let mut v: c_int = 0;
            let mut len = size_of::<c_int>();
            let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
            // SAFETY: v/len describe a writable int.
            let r = unsafe { libc::sysctl(mib.as_mut_ptr(), 2, (&mut v as *mut c_int).cast(), &mut len, std::ptr::null_mut(), 0) };
            if r == 0 && v > 0 { v as usize } else { 1 << 20 }
        })
    }

    /// argv[0] (`KERN_PROCARGS2`), read into `buf` (reused across calls).
    pub fn argv0(pid: u32, buf: &mut Vec<u8>) -> Option<String> {
        buf.clear();
        buf.reserve(argmax());
        let mut len = buf.capacity();
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as c_int];
        // SAFETY: buf has `len` writable bytes.
        let r = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) };
        if r != 0 {
            return None;
        }
        // SAFETY: sysctl wrote `len` bytes.
        unsafe { buf.set_len(len.min(buf.capacity())) };
        super::procargs_argv0(buf)
    }

    /// The vnode descriptors of a process (`PROC_PIDLISTFDS`, then
    /// `PROC_PIDFDVNODEPATHINFO` each) with whether each is open for writing.
    pub fn open_files(pid: u32) -> Vec<(PathBuf, bool)> {
        let one = size_of::<libc::proc_fdinfo>();
        // SAFETY: a null buffer asks for the size.
        let need = unsafe { libc::proc_pidinfo(pid as c_int, libc::PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
        if need <= 0 {
            return Vec::new();
        }
        let mut fds: Vec<libc::proc_fdinfo> = Vec::with_capacity((need as usize / one).min(MAX_FDS));
        // SAFETY: the buffer is `capacity` proc_fdinfo.
        let n = unsafe { libc::proc_pidinfo(pid as c_int, libc::PROC_PIDLISTFDS, 0, fds.as_mut_ptr().cast(), (fds.capacity() * one) as c_int) };
        // SAFETY: the kernel wrote `n` bytes of whole entries.
        unsafe { fds.set_len((n.max(0) as usize / one).min(fds.capacity())) };
        fds.iter()
            .filter(|f| f.proc_fdtype == libc::PROX_FDTYPE_VNODE as u32)
            .filter_map(|f| {
                let mut v = MaybeUninit::<VnodeFdInfoWithPath>::zeroed();
                let size = size_of::<VnodeFdInfoWithPath>() as c_int;
                // SAFETY: the buffer is `size` writable bytes.
                let n = unsafe { libc::proc_pidfdinfo(pid as c_int, f.proc_fd, PROC_PIDFDVNODEPATHINFO, v.as_mut_ptr().cast(), size) };
                if n != size {
                    return None;
                }
                // SAFETY: zeroed, then filled; plain integers.
                let v = unsafe { v.assume_init() };
                Some((path(&v.pvip.vip_path)?, v.pfi.openflags & FWRITE != 0))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(session: &str, others: &[(&str, bool)]) -> Resolution {
        Resolution::Bound {
            process: ProcessKey { pid: 1, start: "s".into() },
            session: SessionRef { agent: "codex", session_id: session.into(), path: None },
            proof: "open_rollout",
            others: others.iter().map(|(s, t)| OtherThread { session_id: (*s).into(), top_level: *t }).collect(),
        }
    }

    #[test]
    fn moved_from_the_launch_session() {
        let (a, b, old) = ("01a21a6a-523d", "01a21a6a-e7ad", "01a2190a-0000");
        assert_eq!(held(a, &[]).moved_from(a), Moved::No);
        // Only another thread held: moved.
        assert_eq!(held(b, &[]).moved_from(a), Moved::To(b.into()));
        // `/new` after the new thread's first prompt: a newer top-level thread.
        assert_eq!(held(b, &[(a, true)]).moved_from(a), Moved::To(b.into()));
        // `/new` before it: a lock Yahui cannot place yet.
        assert_eq!(held(b, &[(a, true)]).moved_from(a), Moved::To(b.into()));
        assert_eq!(held(a, &[(b, false)]).moved_from(a), Moved::Unclear(b.into()));
        // An older session resumed beside the launch one: unclear.
        assert_eq!(held(a, &[(old, true)]).moved_from(a), Moved::Unclear(old.into()));
        assert_eq!(Resolution::Unavailable("x").moved_from(a), Moved::No);
    }

    #[test]
    fn lstart_reads_as_utc_seconds() {
        assert_eq!(lstart_unix("Thu Jan  1 00:00:00 1970"), Some(0));
        assert_eq!(lstart_unix("Tue Nov 14 22:13:20 2023"), Some(1_700_000_000));
        assert_eq!(lstart_unix("Tue Nov 14 22:13 2023"), None);
    }

    #[test]
    fn lstart_is_ps_lstart_in_utc() {
        assert_eq!(lstart(0), "Thu Jan 1 00:00:00 1970");
        assert_eq!(lstart(1_700_000_000), "Tue Nov 14 22:13:20 2023");
        // What Claude Code 2.1.332 wrote in a real session.
        assert_eq!(lstart(lstart_unix("Fri Nov 27 02:43:24 2026").unwrap()), "Fri Nov 27 02:43:24 2026");
        // Leap days, month and year ends, a day of every weekday.
        for s in [951_782_399, 951_782_400, 951_868_800, 1_709_164_800, 1_735_689_599, 4_107_542_400] {
            for k in 0..7 {
                let t = s + k * 86_400 + 3_723;
                assert_eq!(lstart_unix(&lstart(t)), Some(t), "{t}: {}", lstart(t));
            }
        }
    }

    #[test]
    fn argv0_from_procargs() {
        let buf = |argc: i32, rest: &[u8]| [&argc.to_ne_bytes()[..], rest].concat();
        assert_eq!(procargs_argv0(&buf(2, b"/opt/bin/node\0\0\0\0pi\0--flag\0PATH=/bin\0")).as_deref(), Some("pi"));
        assert_eq!(procargs_argv0(&buf(1, b"/bin/sleep\0sleep\0")).as_deref(), Some("sleep"));
        assert_eq!(procargs_argv0(&buf(0, b"/bin/sleep\0\0")), None);
        assert_eq!(procargs_argv0(&buf(1, b"/bin/sleep")), None);
        assert_eq!(procargs_argv0(b"ab"), None);
    }

    /// A child of this process with `name` as argv[0], once it shows it.
    #[cfg(unix)]
    fn child(name: &str) -> std::process::Child {
        use std::os::unix::process::CommandExt;
        let c = std::process::Command::new("sleep").arg0(name).arg("30").spawn().unwrap();
        for _ in 0..200 {
            if argv0_of(c.id()).as_deref() == Some(name) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        c
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn this_process_its_cwd_argv0_and_children() {
        let me = std::process::id();
        assert_eq!(cwd_of(me), std::env::current_dir().ok().and_then(|d| d.canonicalize().ok()));
        let exe = std::env::current_exe().unwrap();
        assert_eq!(argv0_of(me).map(|a| basename(&a)), exe.file_name().map(|n| n.to_string_lossy().into_owned()));
        let name = format!("yahui-test-{me}");
        let mut c = child(&name);
        let pid = c.id();
        assert_eq!(argv0_of(pid).as_deref(), Some(name.as_str()));
        assert!(descendants(me).contains(&pid), "{:?}", descendants(me));
        assert_eq!(depth_below(&inspect(pid).unwrap(), me), Some(1));
        assert_eq!(pids_named(&[name.as_str()]), vec![pid]);
        c.kill().unwrap();
        c.wait().unwrap();
        assert_eq!(inspect(pid), None, "an ended (reaped) process");
        assert!(pids_named(&[name.as_str()]).is_empty());
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn files_this_process_holds_open() {
        let t = tempfile::tempdir().unwrap();
        let (w, r) = (t.path().join("written.jsonl"), t.path().join("read.lock"));
        std::fs::write(&r, "").unwrap();
        let wf = std::fs::OpenOptions::new().create(true).append(true).open(&w).unwrap();
        let _rf = std::fs::File::open(&r).unwrap();
        let files = open_files(std::process::id());
        let (w, r) = (w.canonicalize().unwrap(), r.canonicalize().unwrap());
        assert!(files.contains(&(w.clone(), true)), "{w:?} writable in {files:?}");
        assert!(files.contains(&(r.clone(), false)), "{r:?} read-only in {files:?}");
        drop(wf);
        assert!(!open_files(std::process::id()).iter().any(|(p, _)| *p == w), "closed");
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn start_time_of_this_process_is_recent() {
        let p = inspect(std::process::id()).unwrap();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let s = start_unix(&p).unwrap();
        assert!(s <= now + 1 && s > now - 3600, "{s} vs {now}");
        assert_eq!(cwd_of(std::process::id()), std::env::current_dir().ok());
        assert!(argv0_of(std::process::id()).is_some());
        // macOS: the same text `ps -o lstart` prints in UTC, which Claude
        // Code's record carries.
        #[cfg(target_os = "macos")]
        {
            let out = std::process::Command::new("/bin/ps").args(["-p", &std::process::id().to_string(), "-o", "lstart="]).env("LC_ALL", "C").env("TZ", "UTC").output().unwrap();
            assert_eq!(String::from_utf8_lossy(&out.stdout).split_whitespace().collect::<Vec<_>>().join(" "), p.start);
        }
    }

    #[test]
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    fn inspects_this_process_and_its_parent_chain() {
        let me = std::process::id();
        let p = inspect(me).unwrap();
        assert!(!p.start.is_empty());
        assert_eq!(depth_below(&p, p.ppid), Some(1));
        assert_eq!(depth_below(&p, me), Some(0));
    }
}
