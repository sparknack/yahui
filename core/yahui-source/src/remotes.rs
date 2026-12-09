//! The origin remote of a workspace's repository (`Workspace.remote_url`), for the clients' project
//! icons (a GitHub owner's avatar, fetched by each client itself; docs/02-gateway/02.05).
//!
//! Read-only and local: the checkout's git config (for a linked worktree, the main repository's) is read
//! as a file, `[remote "origin"] url`, without running git. The URL is stripped of any user and password
//! (`https://user:token@host/…` and `ssh://user@host/…`, `user@host:path`), so nothing secret leaves the
//! machine. Cached per checkout and read again only when the config file changes (size, mtime, inode).
//!
//! It also decides, once per refresh and for every backend, whether a workspace is in a git
//! repository at all ([`Repos::annotate`], `Workspace.worktree`): Herdr reports `worktree` only
//! for the workspaces of its own worktree feature, not for a workspace opened on a plain checkout,
//! so the source fills it from the workspace's directory as the backend reports it (`Workspace.root`):
//! the nearest ancestor with a `.git` below the home directory. A repository counts whether or not it
//! has a remote. Clients read only the published field.
//!
//! A read in a workspace's directory may not return for as long as the system likes: macOS holds
//! `open` in a folder it protects (Desktop, Documents, Downloads, iCloud Drive, removable and network
//! volumes) until the user answers its prompt, and a network volume may not answer at all. So the
//! reads run on blocking threads, never on the async threads nor under the engine's lock; at most one
//! read per directory runs at a time; a refresh waits for the reads it started at most [`READ_WAIT`]
//! and otherwise publishes what it knew. A read that lands later and changes the facts invalidates
//! the runtimes that asked, so the next refresh publishes them.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::backend::EventSink;
use crate::idmap::Mapped;
use yahui_protocol::catalog::{Workspace, WorktreeInfo};

/// How long a refresh waits for the directory reads it started. They take well under a
/// millisecond unless the system holds them.
pub const READ_WAIT: Duration = Duration::from_secs(1);

/// What the source knows of the repository around a directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoFacts {
    /// The main repository's git directory, canonical (Herdr's `repo_key`): shared by a repository's
    /// main checkout and all its linked worktrees on this machine, remote or not.
    pub key: String,
    /// The main repository's folder name.
    pub name: String,
    /// The top of this checkout.
    pub checkout: String,
    pub linked: bool,
    /// The checked-out branch (`None`: detached or unreadable).
    pub branch: Option<String>,
}

fn canonical(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// The repository around `dir` (see [`repository_of`]): `.git` a directory (a main checkout) or a
/// `gitdir:` file (a linked worktree, whose `commondir` names the main repository's git directory).
/// `None` without a readable `HEAD`.
pub fn repo_facts(dir: &Path) -> Option<RepoFacts> {
    let top = repository_of(dir)?;
    let dotgit = top.join(".git");
    let git_dir = if dotgit.is_dir() {
        dotgit
    } else {
        let text = std::fs::read_to_string(&dotgit).ok()?;
        let d = PathBuf::from(text.trim().strip_prefix("gitdir:")?.trim());
        if d.is_absolute() { d } else { top.join(d) }
    };
    let head = std::fs::read_to_string(git_dir.join("HEAD")).ok()?;
    let common = match std::fs::read_to_string(git_dir.join("commondir")) {
        Ok(c) => {
            let c = PathBuf::from(c.trim());
            if c.is_absolute() { c } else { git_dir.join(c) }
        }
        Err(_) => git_dir.clone(),
    };
    let (git_dir, common) = (canonical(&git_dir), canonical(&common));
    let main = if common.file_name().is_some_and(|n| n == ".git") { common.parent()? } else { &common };
    Some(RepoFacts {
        key: common.to_string_lossy().into_owned(),
        name: main.file_name()?.to_string_lossy().into_owned(),
        checkout: top.to_string_lossy().into_owned(),
        linked: git_dir != common,
        branch: head.trim().strip_prefix("ref: refs/heads/").map(str::to_owned),
    })
}

/// The config file of a checkout: `<checkout>/.git/config`; for a linked worktree (`.git` is a file
/// `gitdir: <dir>`), the common directory's (`<dir>/commondir`, else `<dir>/../..`).
pub fn config_file(checkout: &Path) -> Option<PathBuf> {
    let dotgit = checkout.join(".git");
    let meta = std::fs::metadata(&dotgit).ok()?;
    if meta.is_dir() {
        return Some(dotgit.join("config"));
    }
    let text = std::fs::read_to_string(&dotgit).ok()?;
    let dir = PathBuf::from(text.trim().strip_prefix("gitdir:")?.trim());
    let dir = if dir.is_absolute() { dir } else { checkout.join(dir) };
    let common = match std::fs::read_to_string(dir.join("commondir")) {
        Ok(c) => {
            let c = PathBuf::from(c.trim());
            if c.is_absolute() { c } else { dir.join(c) }
        }
        Err(_) => dir.parent()?.parent()?.to_path_buf(),
    };
    Some(common.join("config"))
}

/// `[remote "origin"] url` of a git config text (the first `url`; includes and `insteadOf` are not
/// followed).
pub fn origin_url(config: &str) -> Option<String> {
    let mut in_origin = false;
    for raw in config.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            let inner = line.trim_start_matches('[').trim_end_matches(']').trim();
            in_origin = inner == "remote \"origin\"";
            continue;
        }
        if !in_origin || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case("url") {
                let v = v.trim().trim_matches('"').trim();
                return (!v.is_empty()).then(|| v.to_owned());
            }
        }
    }
    None
}

/// The URL without its user and password: `https://host/path`, `ssh://host/path`, `host:path` for the
/// scp-like form. `None` for a local path or anything not recognised (never passed on as it is).
pub fn sanitize(url: &str) -> Option<String> {
    let url = url.trim();
    if let Some((scheme, rest)) = url.split_once("://") {
        let scheme = scheme.to_ascii_lowercase();
        if !matches!(scheme.as_str(), "https" | "http" | "ssh" | "git" | "git+ssh") {
            return None;
        }
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = authority.rsplit_once('@').map(|(_, h)| h).unwrap_or(authority);
        if host.is_empty() || host.contains(char::is_whitespace) {
            return None;
        }
        return Some(format!("{scheme}://{host}/{path}"));
    }
    // scp-like: [user@]host:path (not a Windows drive or a local path).
    let (left, path) = url.split_once(':')?;
    if left.contains('/') || path.starts_with('/') && left.is_empty() {
        return None;
    }
    let host = left.rsplit_once('@').map(|(_, h)| h).unwrap_or(left);
    if host.is_empty() || host.len() == 1 || host.contains(char::is_whitespace) {
        return None;
    }
    Some(format!("{host}:{path}"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Sig {
    path: PathBuf,
    len: u64,
    mtime_ns: i128,
    ino: u64,
}

fn sig(path: PathBuf) -> Option<Sig> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(&path).ok()?;
    Some(Sig { path, len: m.len(), mtime_ns: m.mtime() as i128 * 1_000_000_000 + m.mtime_nsec() as i128, ino: m.ino() })
}

/// Origin remote per checkout, re-read only when its config file changes. Shared by the reading
/// threads: the lock is never held during a read.
#[derive(Debug, Default)]
pub struct RemoteCache {
    entries: Mutex<HashMap<String, (Sig, Option<String>)>>,
}

impl RemoteCache {
    /// The sanitized origin URL of `checkout` (`None`: no repository, no origin, or not a remote URL).
    /// Blocking: reads files.
    pub fn remote(&self, checkout: &str) -> Option<String> {
        let s = config_file(Path::new(checkout)).and_then(sig)?;
        if let Some((old, v)) = self.entries.lock().unwrap().get(checkout) {
            if *old == s {
                return v.clone();
            }
        }
        let v = std::fs::read_to_string(&s.path).ok().as_deref().and_then(origin_url).as_deref().and_then(sanitize);
        self.entries.lock().unwrap().insert(checkout.to_owned(), (s, v.clone()));
        v
    }
}

/// What the source reads for one workspace.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Ask {
    /// The repository around the directory (the backend reported none) and its origin.
    Around(String),
    /// Only the origin of the checkout the backend reported.
    Checkout(String),
}

fn ask_of(w: &Workspace) -> Option<Ask> {
    match (&w.worktree, &w.root) {
        (Some(t), _) => Some(Ask::Checkout(t.checkout_path.clone())),
        (None, Some(root)) => Some(Ask::Around(root.clone())),
        (None, None) => None,
    }
}

/// What one read found.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Facts {
    repo: Option<RepoFacts>,
    remote: Option<String>,
}

/// Blocking: reads files in the workspace's directory.
fn read(ask: &Ask, remotes: &RemoteCache) -> Facts {
    match ask {
        Ask::Around(dir) => {
            let repo = repo_facts(Path::new(dir));
            let remote = repo.as_ref().and_then(|r| remotes.remote(&r.checkout));
            Facts { repo, remote }
        }
        Ask::Checkout(c) => Facts { repo: None, remote: remotes.remote(c) },
    }
}

fn apply(w: &mut Workspace, ask: &Ask, facts: Option<&Facts>) {
    if let (Ask::Around(_), Some(f)) = (ask, facts.and_then(|f| f.repo.as_ref())) {
        if w.branch.is_none() {
            w.branch = f.branch.clone();
        }
        w.worktree = Some(WorktreeInfo {
            repo_key: f.key.clone(),
            repo_name: f.name.clone(),
            checkout_path: f.checkout.clone(),
            is_linked_worktree: f.linked,
            extra: Default::default(),
        });
    }
    w.remote_url = facts.and_then(|f| f.remote.clone());
}

#[derive(Debug, Default)]
struct Shared {
    remotes: RemoteCache,
    /// The last facts read, per runtime (its session key) and what it asked.
    known: Mutex<HashMap<String, HashMap<Ask, Facts>>>,
    /// The reads running, with the runtimes that asked meanwhile.
    reading: Mutex<HashMap<Ask, BTreeSet<String>>>,
}

/// The repositories and remotes of the workspaces the catalog shows, read off the async threads
/// (see the module documentation).
#[derive(Debug, Default)]
pub struct Repos {
    shared: Arc<Shared>,
}

impl Repos {
    /// For one runtime's snapshot (`session`: its key in `sink`): fills `worktree` (and `branch`) of
    /// every workspace in a git repository the backend did not report, from its directory (`root`),
    /// and sets `remote_url` from its checkout. Waits for the reads it starts at most [`READ_WAIT`];
    /// a workspace whose read is still running keeps the facts last read for it (none at first).
    pub async fn annotate(&self, session: &str, sink: &EventSink, m: &mut Mapped) {
        let asks: Vec<Option<Ask>> = m.workspaces.iter().map(ask_of).collect();
        let mut landed = Vec::new();
        {
            let mut reading = self.shared.reading.lock().unwrap();
            for ask in asks.iter().flatten() {
                if let Some(sessions) = reading.get_mut(ask) {
                    sessions.insert(session.to_owned());
                    continue;
                }
                reading.insert(ask.clone(), BTreeSet::from([session.to_owned()]));
                let (tx, rx) = tokio::sync::oneshot::channel::<()>();
                landed.push(rx);
                let (shared, ask, sink, starter) = (self.shared.clone(), ask.clone(), sink.clone(), session.to_owned());
                tokio::spawn(async move {
                    let (s, a) = (shared.clone(), ask.clone());
                    let facts = tokio::task::spawn_blocking(move || read(&a, &s.remotes)).await.unwrap_or_default();
                    let sessions = shared.reading.lock().unwrap().remove(&ask).unwrap_or_default();
                    let mut changed = Vec::new();
                    {
                        let mut known = shared.known.lock().unwrap();
                        for s in sessions {
                            let k = known.entry(s.clone()).or_default();
                            if k.get(&ask) != Some(&facts) {
                                k.insert(ask.clone(), facts.clone());
                                changed.push(s);
                            }
                        }
                    }
                    // The refresh that started the read takes the facts if it still waits; every
                    // other runtime that asked, and that one once it stopped waiting, has
                    // published without them.
                    let waited = tx.send(()).is_ok();
                    for s in changed {
                        if !(waited && s == starter) {
                            sink.invalidate(&s);
                        }
                    }
                });
            }
        }
        let _ = tokio::time::timeout(READ_WAIT, async {
            for rx in &mut landed {
                let _ = rx.await;
            }
        })
        .await;
        drop(landed);
        let mut known = self.shared.known.lock().unwrap();
        let k = known.entry(session.to_owned()).or_default();
        k.retain(|a, _| asks.iter().flatten().any(|x| x == a));
        for (w, ask) in m.workspaces.iter_mut().zip(&asks) {
            match ask {
                Some(ask) => apply(w, ask, k.get(ask)),
                None => w.remote_url = None,
            }
        }
    }
}

/// The checkout around `dir`: the nearest ancestor (or `dir`) with a `.git`; `None` at or above the
/// home directory, or at the root.
pub fn repository_of(dir: &Path) -> Option<PathBuf> {
    // Not the home directory itself (a dotfiles repository is no project of the folders below it).
    let stop = std::env::var_os("HOME").map(PathBuf::from);
    for d in dir.ancestors() {
        if d.parent().is_none() || stop.as_deref() == Some(d) {
            return None;
        }
        if d.join(".git").exists() {
            return Some(d.to_path_buf());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credentials_never_survive() {
        assert_eq!(sanitize("https://user:tok3n@github.com/o/r.git").as_deref(), Some("https://github.com/o/r.git"));
        assert_eq!(sanitize("https://x-access-token:ghp_abc@github.com/o/r").as_deref(), Some("https://github.com/o/r"));
        assert_eq!(sanitize("ssh://git@github.com/o/r").as_deref(), Some("ssh://github.com/o/r"));
        assert_eq!(sanitize("git@github.com:o/r.git").as_deref(), Some("github.com:o/r.git"));
        assert_eq!(sanitize("tok@gitlab.example.com:g/p.git").as_deref(), Some("gitlab.example.com:g/p.git"));
        assert_eq!(sanitize("/srv/git/r.git"), None);
        assert_eq!(sanitize("../r"), None);
        assert_eq!(sanitize("file:///srv/r.git"), None);
        assert_eq!(sanitize("C:repo"), None);
    }

    #[test]
    fn origin_of_a_config() {
        let c = "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = https://github.com/u/r\n[remote \"origin\"]\n\turl = git@github.com:o/r.git\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n";
        assert_eq!(origin_url(c).as_deref(), Some("git@github.com:o/r.git"));
        assert_eq!(origin_url("[remote \"upstream\"]\n url = x\n"), None);
    }

    #[test]
    fn a_checkout_and_its_linked_worktree() {
        let d = std::env::temp_dir().join(format!("yahui-remotes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let repo = d.join("repo");
        std::fs::create_dir_all(repo.join(".git/worktrees/wt")).unwrap();
        std::fs::write(repo.join(".git/config"), "[remote \"origin\"]\n\turl = https://u:p@github.com/rust-lang/rust.git\n").unwrap();
        std::fs::write(repo.join(".git/worktrees/wt/commondir"), "../..\n").unwrap();
        let wt = d.join("wt");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::write(wt.join(".git"), format!("gitdir: {}\n", repo.join(".git/worktrees/wt").display())).unwrap();
        let c = RemoteCache::default();
        assert_eq!(c.remote(repo.to_str().unwrap()).as_deref(), Some("https://github.com/rust-lang/rust.git"));
        assert_eq!(c.remote(wt.to_str().unwrap()).as_deref(), Some("https://github.com/rust-lang/rust.git"));
        assert_eq!(c.remote(d.join("none").to_str().unwrap()), None);
        // A terminal's directory inside the checkout (no worktree reported): the checkout around it.
        std::fs::create_dir_all(repo.join("src/deep")).unwrap();
        assert_eq!(repository_of(&repo.join("src/deep")).as_deref(), Some(repo.as_path()));
        assert_eq!(repository_of(&d.join("none")), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
