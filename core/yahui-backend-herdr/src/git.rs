//! Current branch of a checkout, read with local, read-only git and cached.
//!
//! Herdr's snapshot has no branch. For a workspace whose `worktree` field
//! names a checkout, the branch is `git symbolic-ref --short HEAD` in that
//! checkout (`null` when detached or unknown; never guessed from names).
//! The result is cached per checkout and re-read only when the checkout's
//! `HEAD` file changes (size, mtime, inode), so a refresh normally runs no
//! git process at all.
//!
//! Finding the `HEAD` file reads the checkout's `.git`, and a read there
//! may not return for as long as the system likes (macOS holds `open` in a
//! folder it protects until the user answers its prompt). So it runs on a
//! blocking thread, at most one per checkout at a time; a snapshot waits
//! for it at most [`SIG_WAIT`] and otherwise keeps the branch last read.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How long a snapshot waits for the `HEAD` files' identities (well under
/// a millisecond unless the system holds the read).
const SIG_WAIT: Duration = Duration::from_secs(1);

/// Identity of a `HEAD` file: changes whenever git rewrites it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct HeadSig {
    path: PathBuf,
    len: u64,
    mtime_ns: i128,
    ino: u64,
}

/// The `HEAD` file of a checkout: `<checkout>/.git/HEAD`, or for a linked
/// worktree (`.git` is a file `gitdir: <dir>`) `<dir>/HEAD`.
pub fn head_file(checkout: &Path) -> Option<PathBuf> {
    let dotgit = checkout.join(".git");
    let meta = std::fs::metadata(&dotgit).ok()?;
    if meta.is_dir() {
        return Some(dotgit.join("HEAD"));
    }
    let text = std::fs::read_to_string(&dotgit).ok()?;
    let dir = text.trim().strip_prefix("gitdir:")?.trim();
    let dir = PathBuf::from(dir);
    let dir = if dir.is_absolute() {
        dir
    } else {
        checkout.join(dir)
    };
    Some(dir.join("HEAD"))
}

fn head_sig(checkout: &Path) -> Option<HeadSig> {
    use std::os::unix::fs::MetadataExt;
    let path = head_file(checkout)?;
    let m = std::fs::metadata(&path).ok()?;
    Some(HeadSig {
        path,
        len: m.len(),
        mtime_ns: m.mtime() as i128 * 1_000_000_000 + m.mtime_nsec() as i128,
        ino: m.ino(),
    })
}

/// Runs `git symbolic-ref --quiet --short HEAD` in `checkout`.
async fn read_branch(checkout: &Path) -> Option<String> {
    let mut cmd = tokio::process::Command::new("git");
    cmd.arg("-C")
        .arg(checkout)
        .args(["symbolic-ref", "--quiet", "--short", "HEAD"])
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true);
    let out = tokio::time::timeout(Duration::from_secs(3), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let b = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (!b.is_empty()).then_some(b)
}

/// Branch cache keyed by checkout path.
#[derive(Debug, Default)]
pub struct BranchCache {
    entries: HashMap<String, (HeadSig, Option<String>)>,
    /// Reads of a `HEAD` identity the system still holds, by checkout: not
    /// started again until they end.
    reading: HashMap<String, tokio::task::JoinHandle<Option<HeadSig>>>,
}

impl BranchCache {
    /// Branches of `checkouts` (`None` = unknown/detached). Entries for
    /// checkouts not asked for are dropped.
    pub async fn branches(&mut self, checkouts: &[String]) -> HashMap<String, Option<String>> {
        let mut sigs = self.sigs(checkouts).await;
        let mut out = HashMap::new();
        let mut keep = HashMap::new();
        for c in checkouts {
            if out.contains_key(c) {
                continue;
            }
            let path = Path::new(c);
            let Some(sig) = sigs.remove(c) else {
                // Still held: the branch last read.
                let last = self.entries.remove(c);
                out.insert(c.clone(), last.as_ref().and_then(|(_, b)| b.clone()));
                keep.extend(last.map(|e| (c.clone(), e)));
                continue;
            };
            let Some(sig) = sig else {
                out.insert(c.clone(), None);
                continue;
            };
            let branch = match self.entries.remove(c) {
                Some((old, b)) if old == sig => b,
                _ => read_branch(path).await,
            };
            out.insert(c.clone(), branch.clone());
            keep.insert(c.clone(), (sig, branch));
        }
        self.entries = keep;
        out
    }

    /// The `HEAD` identities of `checkouts`, read on blocking threads
    /// within [`SIG_WAIT`]; a checkout whose read is still held is missing.
    async fn sigs(&mut self, checkouts: &[String]) -> HashMap<String, Option<HeadSig>> {
        self.reading.retain(|_, h| !h.is_finished());
        let mut started = Vec::new();
        for c in checkouts {
            if self.reading.contains_key(c) || started.iter().any(|(s, _)| s == c) {
                continue;
            }
            let path = PathBuf::from(c);
            started.push((c.clone(), tokio::task::spawn_blocking(move || head_sig(&path))));
        }
        let deadline = tokio::time::Instant::now() + SIG_WAIT;
        let mut out = HashMap::new();
        for (c, mut h) in started {
            match tokio::time::timeout_at(deadline, &mut h).await {
                Ok(r) => {
                    out.insert(c, r.ok().flatten());
                }
                Err(_) => {
                    self.reading.insert(c, h);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let st = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(st.status.success(), "git {args:?}: {st:?}");
    }

    #[tokio::test]
    async fn branch_of_main_linked_and_detached_checkouts() {
        let d = tempfile::tempdir().unwrap();
        let repo = d.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "c"]);
        let wt = d.path().join("wt");
        git(
            &repo,
            &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()],
        );
        let mut cache = BranchCache::default();
        let keys = vec![
            repo.display().to_string(),
            wt.display().to_string(),
            d.path().join("nope").display().to_string(),
        ];
        let b = cache.branches(&keys).await;
        assert_eq!(b[&keys[0]].as_deref(), Some("main"));
        assert_eq!(b[&keys[1]].as_deref(), Some("feat"));
        assert_eq!(b[&keys[2]], None);
        // Detach the linked worktree: HEAD changes, the cache notices.
        git(&wt, &["checkout", "-q", "--detach"]);
        let b = cache.branches(&keys).await;
        assert_eq!(b[&keys[1]], None);
        git(&wt, &["checkout", "-q", "feat"]);
        let b = cache.branches(&keys).await;
        assert_eq!(b[&keys[1]].as_deref(), Some("feat"));
    }

    /// A checkout whose `.git` read does not return (macOS holds `open` in a
    /// folder it protects until the user answers its prompt; here `.git` is
    /// a FIFO nobody writes) does not hold up the snapshot: the others get
    /// their branch within the bound, and the held one is not read again
    /// while its read runs.
    #[test]
    fn a_held_read_does_not_hold_up_the_branches() {
        use std::os::unix::fs::OpenOptionsExt;
        let d = tempfile::tempdir().unwrap();
        let repo = d.path().join("repo");
        std::fs::create_dir(&repo).unwrap();
        git(&repo, &["init", "-q"]);
        git(&repo, &["commit", "-q", "--allow-empty", "-m", "c"]);
        let held = d.path().join("held");
        std::fs::create_dir(&held).unwrap();
        let fifo = held.join(".git");
        let c = std::ffi::CString::new(fifo.to_str().unwrap()).unwrap();
        // SAFETY: a valid C string.
        assert_eq!(unsafe { libc::mkfifo(c.as_ptr(), 0o600) }, 0);
        let keys = vec![held.display().to_string(), repo.display().to_string()];

        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let k = keys.clone();
        rt.spawn(async move {
            let mut cache = BranchCache::default();
            let first = cache.branches(&k).await;
            let again = tokio::time::timeout(Duration::from_millis(500), cache.branches(&k)).await;
            let _ = tx.send((first, again.is_ok()));
        });
        let got = rx.recv_timeout(Duration::from_secs(5));
        // Let the held read go, so the test ends.
        let _ = std::fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo);
        let Ok((b, again_quick)) = got else {
            // A worker may be held again: not waited for at the end.
            std::mem::forget(rt);
            panic!("the branches waited for a read that does not return");
        };
        assert_eq!(b[&keys[0]], None);
        assert_eq!(b[&keys[1]].as_deref(), Some("main"));
        assert!(again_quick, "a held read is not started again, nor waited for");
    }
}
