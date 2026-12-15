//! Tests of the Git changes service against real repositories made in a
//! temporary directory (skipped with a message when `git` is missing).

use super::*;
use crate::agent::AgentService;
use crate::engine::{Engine, EngineConfig};
use crate::fake::FakeBackend;
use crate::ids::IdDeriver;
use base64::Engine as _;
use serde_json::Value;
use yahui_protocol::command::ManagementCommand;
use yahui_protocol::MachineId;

#[test]
fn parses_status_and_diff_listings() {
    let st =
        b"# branch.oid abc\0# branch.head main\0# branch.upstream origin/main\0# branch.ab +2 -1\0\
1 .M N... 100644 100644 100644 aa bb a b\0\
2 R. N... 100644 100644 100644 aa aa R100 new name\0old name\0\
u UU N... 100644 100644 100644 100644 aa bb cc con\0? un tracked\0";
    let s = parse_status(st, false);
    assert_eq!(s.head.as_deref(), Some("abc"));
    assert_eq!(s.branch.as_deref(), Some("main"));
    assert_eq!((s.ahead, s.behind), (Some(2), Some(1)));
    let paths: Vec<&[u8]> = s.entries.iter().map(|e| e.path()).collect();
    assert_eq!(paths, vec![&b"a b"[..], b"new name", b"con", b"un tracked"]);
    // A cut output drops the incomplete record.
    let s = parse_status(&st[..st.len() - 4], true);
    assert_eq!(s.entries.len(), 3);
    let d = b":100644 100644 aaa bbb M\0a\0:100644 100644 aaa aaa R090\0o\0n\0:000000 100644 000 ccc A\0bin\0\
3\t1\ta\0\x31\t0\t\0o\0n\0-\t-\tbin\0";
    let e = parse_raw_numstat(d, false);
    assert_eq!(e.len(), 3);
    assert_eq!((e[0].add, e[0].del), (Some(3), Some(1)));
    assert_eq!(e[1].old_path.as_deref(), Some(&b"o"[..]));
    assert_eq!((e[1].path.as_slice(), e[1].add), (&b"n"[..], Some(1)));
    assert!(e[2].binary);
    assert_eq!(count_lines(b"a\nb"), 2);
    assert_eq!(count_lines(b"a\n"), 1);
    assert_eq!(parse_version("git version 2.43.0\n"), Some((2, 43, 0)));
    assert_eq!(
        parse_version("git version 2.39.5 (Apple Git-154)"),
        Some((2, 39, 5))
    );
    assert!(!valid_rev("--output=x"));
    assert!(valid_rev("origin/main"));
}

fn have_git() -> bool {
    let ok = Command::new("git")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    if !ok {
        eprintln!("SKIPPED: git is not installed on this machine");
    }
    ok
}

/// Runs git for a test's setup (never the code under test).
fn g(dir: &Path, a: &[&str]) -> String {
    let o = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(a)
        .env("GIT_AUTHOR_NAME", "t")
        .env("GIT_AUTHOR_EMAIL", "t@example.com")
        .env("GIT_COMMITTER_NAME", "t")
        .env("GIT_COMMITTER_EMAIL", "t@example.com")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .unwrap();
    assert!(
        o.status.success() || a[0] == "merge",
        "git {a:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8_lossy(&o.stdout).trim().to_owned()
}

fn w(dir: &Path, p: &str, body: impl AsRef<[u8]>) {
    let f = dir.join(p);
    std::fs::create_dir_all(f.parent().unwrap()).unwrap();
    std::fs::write(f, body).unwrap();
}

struct T {
    _dir: tempfile::TempDir,
    base: PathBuf,
    _agent: Arc<AgentService>,
    files: Arc<FileService>,
    ws: HashMap<String, yahui_protocol::WorkspaceId>,
    engine: Arc<Engine>,
}

fn m() -> MachineId {
    MachineId::from("m_t")
}

/// Workspaces on the given folders of a temp dir (`prepare` fills them).
async fn setup(folders: &[&str], prepare: impl FnOnce(&Path)) -> T {
    let dir = tempfile::tempdir().unwrap();
    let base = std::fs::canonicalize(dir.path()).unwrap();
    for f in folders {
        std::fs::create_dir_all(base.join(f)).unwrap();
    }
    prepare(&base);
    let fb = Arc::new(FakeBackend::open(None).unwrap());
    let d = Arc::new(IdDeriver::new(&[3; 32], m()));
    let engine = Engine::new(
        d,
        fb.clone(),
        "c_test".into(),
        EngineConfig {
            min_refresh_interval: Duration::ZERO,
            watch_queue_bytes: 1 << 20,
            home: Some(base.to_string_lossy().into_owned()),
        },
    );
    for f in folders {
        let cmd = ManagementCommand::parse(
            "workspace.create",
            &json!({"folder": base.join(f).to_str().unwrap()}),
        )
        .unwrap()
        .unwrap();
        fb.external("main", &cmd).unwrap();
    }
    engine.refresh_all().await;
    let snap = engine.snapshot();
    let ws = folders
        .iter()
        .map(|f| {
            let dir = base.join(f);
            let id = snap
                .workspaces
                .iter()
                .find(|w| {
                    crate::files::workspace_root(&snap, w.id.as_str()).as_deref() == dir.to_str()
                })
                .unwrap_or_else(|| panic!("no workspace for {f}"))
                .id
                .clone();
            (f.to_string(), id)
        })
        .collect();
    let agent = AgentService::new(engine.clone(), Default::default());
    let files = FileService::new(engine.clone(), &agent);
    let engine = engine.clone();
    T {
        _dir: dir,
        base,
        _agent: agent,
        files,
        ws,
        engine,
    }
}

impl T {
    fn scope(&self, f: &str) -> FileScope {
        FileScope::Workspace {
            workspace_id: self.ws[f].clone(),
        }
    }
    async fn status(
        &self,
        f: &str,
        c: Comparison,
        base: Option<&str>,
    ) -> Result<GitStatusResult, ApiError> {
        self.files
            .git_status(
                GitStatusParams {
                    machine_id: m(),
                    scope: self.scope(f),
                    comparison: Some(c),
                    base: base.map(str::to_owned),
                },
                true,
            )
            .await
    }
    async fn read(
        &self,
        f: &str,
        path: &str,
        v: FileVersion,
        offset: u64,
        rev: Option<String>,
    ) -> Result<FilesReadResult, ApiError> {
        self.files
            .read(
                FilesReadParams {
                    machine_id: m(),
                    scope: self.scope(f),
                    path: path.into(),
                    offset,
                    max_bytes: None,
                    revision: rev,
                    version: Some(v),
                },
                true,
            )
            .await
    }
    async fn whole(&self, f: &str, path: &str, v: FileVersion) -> Result<String, ApiError> {
        let (mut text, mut off, mut rev) = (String::new(), 0, None);
        loop {
            let r = self.read(f, path, v.clone(), off, rev.clone()).await?;
            text.push_str(r.text.as_deref().unwrap_or(""));
            rev = Some(r.revision.clone());
            off = r.next_offset;
            if r.eof {
                return Ok(text);
            }
        }
    }
    async fn diff(
        &self,
        f: &str,
        path: &str,
        old: Option<&str>,
        section: Section,
    ) -> Result<GitDiffResult, ApiError> {
        self.files
            .git_diff(
                GitDiffParams {
                    machine_id: m(),
                    scope: self.scope(f),
                    path: path.into(),
                    old_path: old.map(str::to_owned),
                    section,
                    merge_base: None,
                },
                true,
            )
            .await
    }
}

fn find<'a>(r: &'a GitStatusResult, s: Section, p: &str) -> &'a ChangedFile {
    r.files
        .iter()
        .find(|f| f.section == s && f.path == p)
        .unwrap_or_else(|| panic!("{s:?} {p} not in {:#?}", r.files))
}

/// A repository with a first commit on main.
fn repo(dir: &Path) {
    g(dir, &["init", "-q", "-b", "main"]);
    w(dir, "keep.txt", "keep\n");
    w(dir, "mod.txt", "one\ntwo\nthree\n");
    w(dir, "both.txt", "a\n");
    w(dir, "gone.txt", "bye\n");
    w(dir, "old name.txt", "renamed content\nline 2\nline 3\n");
    w(dir, "src/lib.rs", "fn main() {}\n");
    g(dir, &["add", "-A"]);
    g(dir, &["commit", "-q", "-m", "first"]);
}

#[tokio::test]
async fn uncommitted_sections_and_sides() {
    if !have_git() {
        return;
    }
    let t = setup(&["r"], |b| repo(&b.join("r"))).await;
    let d = t.base.join("r");
    w(&d, "mod.txt", "one\nTWO\nthree\nfour\n");
    g(&d, &["add", "mod.txt"]);
    w(&d, "both.txt", "a\nb\n");
    g(&d, &["add", "both.txt"]);
    w(&d, "both.txt", "a\nb\nc\n");
    g(&d, &["mv", "old name.txt", "new name.txt"]);
    std::fs::remove_file(d.join("gone.txt")).unwrap();
    w(&d, "bin.dat", b"\0\x01\x02bin");
    g(&d, &["add", "bin.dat"]);
    w(&d, "new dir/untracked\nodd \"name\".txt", "u1\nu2\n");
    w(&d, "img.png", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");

    let r = t.status("r", Comparison::Uncommitted, None).await.unwrap();
    assert_eq!(r.comparison, Comparison::Uncommitted);
    assert_eq!(r.repo.branch.as_deref(), Some("main"));
    assert!(r.repo.head.is_some() && !r.repo.unborn && !r.repo.detached);
    assert_eq!(r.root.dir.as_deref(), d.to_str());
    let m = find(&r, Section::Staged, "mod.txt");
    assert_eq!(
        (m.status.clone(), m.additions, m.deletions),
        (ChangeStatus::Modified, Some(2), Some(1))
    );
    assert_eq!(m.old.as_ref().unwrap().version, FileVersion::Head);
    assert_eq!(m.new.as_ref().unwrap().version, FileVersion::Index);
    let rn = find(&r, Section::Staged, "new name.txt");
    assert_eq!(rn.status, ChangeStatus::Renamed);
    assert_eq!(rn.old_path.as_deref(), Some("old name.txt"));
    assert_eq!(rn.old.as_ref().unwrap().path, "old name.txt");
    let b = find(&r, Section::Staged, "bin.dat");
    assert!(b.binary && b.additions.is_none() && b.old.is_none());
    assert_eq!(b.status, ChangeStatus::Added);
    assert_eq!(find(&r, Section::Staged, "both.txt").additions, Some(1));
    let u = find(&r, Section::Unstaged, "both.txt");
    assert_eq!((u.additions, u.deletions), (Some(1), Some(0)));
    assert_eq!(u.old.as_ref().unwrap().version, FileVersion::Index);
    assert_eq!(u.new.as_ref().unwrap().version, FileVersion::Worktree);
    let gone = find(&r, Section::Unstaged, "gone.txt");
    assert_eq!(gone.status, ChangeStatus::Deleted);
    assert!(gone.new.is_none() && gone.size.is_none());
    let odd = find(
        &r,
        Section::Untracked,
        "new dir/untracked\nodd \"name\".txt",
    );
    assert_eq!((odd.additions, odd.size), (Some(2), Some(6)));
    assert!(find(&r, Section::Untracked, "img.png").binary);
    // Grouped by section, sorted by path inside.
    let order: Vec<(Section, &str)> = r
        .files
        .iter()
        .map(|f| (f.section.clone(), f.path.as_str()))
        .collect();
    let mut sorted = order.clone();
    sorted.sort();
    assert_eq!(order, sorted);
    assert_eq!(
        (r.counts.staged, r.counts.unstaged, r.counts.untracked),
        (4, 2, 2)
    );
    assert_eq!(r.counts.uncommitted, 7);
    // On main the detected base is main itself: the branch changed what
    // is uncommitted.
    assert_eq!(r.base.ref_name.as_deref(), Some("refs/heads/main"));
    assert_eq!(r.counts.branch, Some(7));

    // Both sides of each kind of change, through files.read.
    assert_eq!(
        t.whole("r", "mod.txt", FileVersion::Head).await.unwrap(),
        "one\ntwo\nthree\n"
    );
    let idx = t
        .read("r", "mod.txt", FileVersion::Index, 0, None)
        .await
        .unwrap();
    assert_eq!(idx.text.as_deref(), Some("one\nTWO\nthree\nfour\n"));
    assert!(idx.revision.starts_with("git:"));
    assert_eq!(idx.version, Some(FileVersion::Index));
    assert!(idx.commit.is_none());
    let h = t
        .read("r", "old name.txt", FileVersion::Head, 0, None)
        .await
        .unwrap();
    assert_eq!(h.commit, r.repo.head);
    assert_eq!(
        t.whole("r", "both.txt", FileVersion::Index).await.unwrap(),
        "a\nb\n"
    );
    // An added file has no HEAD side…
    let e = t
        .read("r", "bin.dat", FileVersion::Head, 0, None)
        .await
        .unwrap_err();
    assert_eq!(e.code, ApiErrorCode::NotFound);
    let e = t
        .read("r", "bin.dat", FileVersion::Index, 0, None)
        .await
        .unwrap_err();
    assert_eq!(e.code, ApiErrorCode::Binary);
    // …and a later chunk of a side that moved is a conflict.
    let e = t
        .read(
            "r",
            "mod.txt",
            FileVersion::Index,
            0,
            Some("git:0000".into()),
        )
        .await
        .unwrap_err();
    assert_eq!(e.code, ApiErrorCode::RevisionConflict);
    let e = t
        .read("r", "../x", FileVersion::Head, 0, None)
        .await
        .unwrap_err();
    assert_eq!(e.code, ApiErrorCode::OutsideRoot);

    // Patches.
    let p = t.diff("r", "mod.txt", None, Section::Staged).await.unwrap();
    assert!(p.patch.contains("-two\n+TWO\n"), "{}", p.patch);
    assert!(!p.truncated && !p.binary);
    assert_eq!(p.head, r.repo.head);
    let p = t
        .diff("r", "new name.txt", Some("old name.txt"), Section::Staged)
        .await
        .unwrap();
    assert!(p.patch.contains("rename from old name.txt"), "{}", p.patch);
    let p = t
        .diff("r", "both.txt", None, Section::Unstaged)
        .await
        .unwrap();
    assert!(p.patch.contains("+c\n"));
    let p = t.diff("r", "bin.dat", None, Section::Staged).await.unwrap();
    assert!(p.binary, "{}", p.patch);
    let p = t
        .diff(
            "r",
            "new dir/untracked\nodd \"name\".txt",
            None,
            Section::Untracked,
        )
        .await
        .unwrap();
    assert!(p.patch.contains("+u1\n+u2\n"), "{}", p.patch);

    // A second status is the cached answer (same stamp).
    let again = t.status("r", Comparison::Uncommitted, None).await.unwrap();
    assert_eq!(again.stamp, r.stamp);
}

/// A version is never streamed: audio or video read from Git is binary,
/// while the work tree's copy is media.
#[tokio::test]
async fn a_media_blob_stays_binary() {
    if !have_git() {
        return;
    }
    let t = setup(&["r"], |b| repo(&b.join("r"))).await;
    let d = t.base.join("r");
    w(&d, "clip.mp4", b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom\0\0\0\x08free");
    g(&d, &["add", "clip.mp4"]);
    g(&d, &["commit", "-q", "-m", "clip"]);
    for v in [FileVersion::Head, FileVersion::Index] {
        let e = t.read("r", "clip.mp4", v.clone(), 0, None).await.unwrap_err();
        assert_eq!(e.code, ApiErrorCode::Binary, "{v:?}");
    }
    let r = t
        .read("r", "clip.mp4", FileVersion::Worktree, 0, None)
        .await
        .unwrap();
    assert_eq!(
        (r.kind, r.mime.as_deref()),
        (ReadKind::Media, Some("video/mp4"))
    );
}

/// A version read of an image states the version's size on its first
/// chunk, as a work-tree read does; a later chunk states none.
#[tokio::test]
async fn a_version_read_of_an_image_states_its_size_on_the_first_chunk() {
    if !have_git() {
        return;
    }
    let png = |w: u32, h: u32| {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.resize(yahui_protocol::files::CHUNK_MAX_BYTES as usize + 100, 0);
        b
    };
    let t = setup(&["r"], |b| repo(&b.join("r"))).await;
    let d = t.base.join("r");
    w(&d, "pic.png", png(300, 120));
    g(&d, &["add", "pic.png"]);
    g(&d, &["commit", "-q", "-m", "pic"]);
    // The work tree's copy is another size; HEAD keeps 300×120.
    w(&d, "pic.png", png(40, 50));
    let r = t
        .read("r", "pic.png", FileVersion::Head, 0, None)
        .await
        .unwrap();
    assert_eq!((r.kind.clone(), r.eof), (ReadKind::Image, false));
    assert_eq!((r.width, r.height), (Some(300), Some(120)));
    let r = t
        .read(
            "r",
            "pic.png",
            FileVersion::Head,
            r.next_offset,
            Some(r.revision),
        )
        .await
        .unwrap();
    assert_eq!((r.eof, r.width, r.height), (true, None, None));
    let r = t
        .read("r", "pic.png", FileVersion::Worktree, 0, None)
        .await
        .unwrap();
    assert_eq!((r.width, r.height), (Some(40), Some(50)));
}

#[tokio::test]
async fn large_sides_chunk_and_caps_hold() {
    if !have_git() {
        return;
    }
    let body: String = (0..60_000).map(|i| format!("line {i} é\n")).collect();
    let b2 = body.clone();
    let t = setup(&["r"], move |b| {
        let d = b.join("r");
        repo(&d);
        w(&d, "big.txt", &b2);
        w(&d, "huge.log", vec![b'a'; (VIEW_MAX_BYTES + 10) as usize]);
        g(&d, &["add", "-A"]);
        g(&d, &["commit", "-q", "-m", "big"]);
    })
    .await;
    let d = t.base.join("r");
    let changed: String = (0..60_000).map(|i| format!("LINE {i} é\n")).collect();
    w(&d, "big.txt", &changed);
    // Both sides chunked: the old from HEAD, the new from the work tree.
    let mut n = 0;
    let (mut text, mut off, mut rev) = (String::new(), 0, None);
    loop {
        let r = t
            .read("r", "big.txt", FileVersion::Head, off, rev.clone())
            .await
            .unwrap();
        assert!(r.next_offset - r.offset <= yahui_protocol::files::CHUNK_MAX_BYTES);
        text.push_str(r.text.as_deref().unwrap());
        rev = Some(r.revision.clone());
        off = r.next_offset;
        n += 1;
        if r.eof {
            break;
        }
    }
    assert!(n > 1);
    assert_eq!(text, body);
    assert_eq!(
        t.whole("r", "big.txt", FileVersion::Worktree)
            .await
            .unwrap(),
        changed
    );
    let e = t
        .read("r", "huge.log", FileVersion::Head, 0, None)
        .await
        .unwrap_err();
    assert_eq!(e.code, ApiErrorCode::TooLarge);
    assert_eq!(e.details.unwrap()["size"], VIEW_MAX_BYTES + 10);
    // The patch of a big change is capped at 1 MiB on a line end.
    let p = t
        .diff("r", "big.txt", None, Section::Unstaged)
        .await
        .unwrap();
    assert!(p.truncated);
    assert!(p.patch.len() as u64 <= PATCH_MAX_BYTES);
    assert!(p.patch.ends_with('\n'));
    assert!(p.size > PATCH_MAX_BYTES);
    // Images: both sides as bytes.
    let png1 = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDRone".to_vec();
    w(&d, "pic.png", &png1);
    g(&d, &["add", "pic.png"]);
    g(&d, &["commit", "-q", "-m", "pic"]);
    w(&d, "pic.png", b"\x89PNG\r\n\x1a\n\0\0\0\rIHDRtwo!");
    let r = t
        .read("r", "pic.png", FileVersion::Head, 0, None)
        .await
        .unwrap();
    assert_eq!(
        (r.kind, r.mime.as_deref()),
        (ReadKind::Image, Some("image/png"))
    );
    assert_eq!(
        base64::engine::general_purpose::STANDARD
            .decode(r.data_base64.unwrap())
            .unwrap(),
        png1
    );
    let s = t.status("r", Comparison::Uncommitted, None).await.unwrap();
    assert!(find(&s, Section::Unstaged, "pic.png").binary);
}

#[tokio::test]
async fn conflict_unborn_detached_and_not_a_repo() {
    if !have_git() {
        return;
    }
    let t = setup(&["c", "u", "plain", "bare.git"], |b| {
        let d = b.join("c");
        repo(&d);
        g(&d, &["checkout", "-q", "-b", "other"]);
        w(&d, "mod.txt", "other side\n");
        g(&d, &["commit", "-q", "-am", "other"]);
        g(&d, &["checkout", "-q", "main"]);
        w(&d, "mod.txt", "main side\n");
        g(&d, &["commit", "-q", "-am", "main"]);
        g(&d, &["merge", "-q", "other"]);
        let u = b.join("u");
        g(&u, &["init", "-q", "-b", "main"]);
        w(&u, "first.txt", "1\n");
        g(&u, &["add", "first.txt"]);
        g(&b.join("bare.git"), &["init", "-q", "--bare"]);
    })
    .await;
    // A merge with a conflict.
    let r = t.status("c", Comparison::Uncommitted, None).await.unwrap();
    assert_eq!(r.repo.operation, Some(Operation::Merge));
    let c = find(&r, Section::Conflicted, "mod.txt");
    assert_eq!(c.status, ChangeStatus::Unmerged);
    assert_eq!(c.old.as_ref().unwrap().version, FileVersion::Head);
    assert_eq!(r.counts.conflicted, 1);
    assert!(!r
        .files
        .iter()
        .any(|f| f.section == Section::Staged && f.path == "mod.txt"));
    let e = t
        .read("c", "mod.txt", FileVersion::Index, 0, None)
        .await
        .unwrap_err();
    assert_eq!(e.code, ApiErrorCode::NotFound);
    assert_eq!(e.details.unwrap()["reason"], "unmerged");
    let p = t
        .diff("c", "mod.txt", None, Section::Conflicted)
        .await
        .unwrap();
    assert!(p.patch.contains("<<<<<<<"), "{}", p.patch);

    // No commit yet.
    let r = t.status("u", Comparison::Uncommitted, None).await.unwrap();
    assert!(r.repo.unborn && r.repo.head.is_none());
    assert_eq!(r.repo.branch.as_deref(), Some("main"));
    assert_eq!(r.base.unavailable.as_deref(), Some("unborn"));
    assert_eq!(r.counts.branch, None);
    let f = find(&r, Section::Staged, "first.txt");
    assert_eq!(
        (f.status.clone(), f.additions),
        (ChangeStatus::Added, Some(1))
    );
    let e = t
        .read("u", "first.txt", FileVersion::Head, 0, None)
        .await
        .unwrap_err();
    assert_eq!(e.details.unwrap()["reason"], "unborn");
    assert_eq!(
        t.whole("u", "first.txt", FileVersion::Index).await.unwrap(),
        "1\n"
    );
    let b = t.status("u", Comparison::Branch, None).await.unwrap();
    assert!(b.files.is_empty());

    // Detached HEAD.
    let d = t.base.join("c");
    g(&d, &["merge", "--abort"]);
    g(&d, &["checkout", "-q", "--detach", "HEAD~1"]);
    let r = t.status("c", Comparison::Uncommitted, None).await.unwrap();
    assert!(r.repo.detached && r.repo.branch.is_none());
    assert_eq!(r.repo.operation, None);
    assert_eq!(
        r.repo.head.as_deref(),
        Some(g(&d, &["rev-parse", "HEAD"]).as_str())
    );

    // Not a repository, a bare one.
    let e = t
        .status("plain", Comparison::Uncommitted, None)
        .await
        .unwrap_err();
    assert_eq!(e.code, ApiErrorCode::NotARepository);
    assert_eq!(e.details.unwrap()["reason"], "no_repository");
    let e = t
        .status("bare.git", Comparison::Uncommitted, None)
        .await
        .unwrap_err();
    assert_eq!(e.code, ApiErrorCode::NotARepository);
    assert_eq!(e.details.unwrap()["reason"], "bare");

    // No git on the machine.
    t.files.set_git_program("/nonexistent/git");
    let e = t
        .status("c", Comparison::Uncommitted, None)
        .await
        .unwrap_err();
    assert_eq!(e.code, ApiErrorCode::GitUnavailable);
    assert_eq!(e.details.unwrap()["reason"], "missing");
}

#[tokio::test]
async fn branch_comparison_with_detected_and_explicit_bases() {
    if !have_git() {
        return;
    }
    let t = setup(&["b", "trunk"], |b| {
        let d = b.join("b");
        repo(&d);
        g(&d, &["checkout", "-q", "-b", "feature"]);
        w(&d, "feat.rs", "pub fn feat() {}\n");
        w(&d, "mod.txt", "one\ntwo\nthree\nmore\n");
        g(&d, &["add", "-A"]);
        g(&d, &["commit", "-q", "-m", "feature work"]);
        g(&d, &["mv", "keep.txt", "kept.txt"]);
        g(&d, &["commit", "-q", "-m", "rename"]);
        let tr = b.join("trunk");
        g(&tr, &["init", "-q", "-b", "trunk"]);
        w(&tr, "a", "a\n");
        g(&tr, &["add", "a"]);
        g(&tr, &["commit", "-q", "-m", "a"]);
    })
    .await;
    let d = t.base.join("b");
    w(&d, "src/lib.rs", "fn main() { changed() }\n");
    w(&d, "scratch.md", "notes\n");
    let main = g(&d, &["rev-parse", "main"]);

    let r = t.status("b", Comparison::Branch, None).await.unwrap();
    assert_eq!(r.comparison, Comparison::Branch);
    assert_eq!(r.base.ref_name.as_deref(), Some("refs/heads/main"));
    assert_eq!(r.base.merge_base.as_deref(), Some(main.as_str()));
    let paths: Vec<&str> = r.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(
        paths,
        vec!["feat.rs", "kept.txt", "mod.txt", "scratch.md", "src/lib.rs"]
    );
    assert!(r.files.iter().all(|f| f.section == Section::Branch));
    let k = find(&r, Section::Branch, "kept.txt");
    assert_eq!(k.status, ChangeStatus::Renamed);
    assert_eq!(
        k.old.as_ref().unwrap().version,
        FileVersion::Commit {
            commit: main.clone()
        }
    );
    assert_eq!(
        find(&r, Section::Branch, "scratch.md").status,
        ChangeStatus::Untracked
    );
    assert_eq!(r.counts.branch, Some(5));
    assert_eq!(r.counts.uncommitted, 2);
    // The uncommitted answer carries the branch count too.
    let u = t.status("b", Comparison::Uncommitted, None).await.unwrap();
    assert_eq!(u.counts.branch, Some(5));
    assert_eq!(u.files.len(), 2);
    // Sides and patches against the merge base.
    assert_eq!(
        t.whole("b", "mod.txt", FileVersion::MergeBase { base: None })
            .await
            .unwrap(),
        "one\ntwo\nthree\n"
    );
    assert_eq!(
        t.whole(
            "b",
            "keep.txt",
            FileVersion::Commit {
                commit: main.clone()
            }
        )
        .await
        .unwrap(),
        "keep\n"
    );
    let p = t
        .diff("b", "src/lib.rs", None, Section::Branch)
        .await
        .unwrap();
    assert!(p.patch.contains("+fn main() { changed() }"), "{}", p.patch);
    let p = t
        .diff("b", "scratch.md", None, Section::Branch)
        .await
        .unwrap();
    assert!(p.patch.contains("+notes"), "{}", p.patch);
    // An explicit base.
    let r = t
        .status("b", Comparison::Branch, Some("feature~1"))
        .await
        .unwrap();
    assert_eq!(r.base.requested.as_deref(), Some("feature~1"));
    let paths: Vec<&str> = r.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, vec!["kept.txt", "scratch.md", "src/lib.rs"]);
    let r = t
        .status("b", Comparison::Branch, Some("nope"))
        .await
        .unwrap();
    assert_eq!(r.base.unavailable.as_deref(), Some("base_not_found"));
    assert!(r.files.is_empty() && r.counts.branch.is_none());
    let r = t
        .status("b", Comparison::Branch, Some("--output=/tmp/x"))
        .await
        .unwrap();
    assert_eq!(r.base.unavailable.as_deref(), Some("base_not_found"));
    // The upstream's default branch wins over a local main.
    let up = g(&d, &["rev-parse", "HEAD~1"]);
    g(&d, &["update-ref", "refs/remotes/origin/dev", &up]);
    g(
        &d,
        &[
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/dev",
        ],
    );
    let r = t.status("b", Comparison::Branch, None).await.unwrap();
    assert_eq!(r.base.ref_name.as_deref(), Some("refs/remotes/origin/dev"));
    assert_eq!(r.base.merge_base.as_deref(), Some(up.as_str()));
    // No base at all.
    let r = t.status("trunk", Comparison::Branch, None).await.unwrap();
    assert_eq!(r.base.unavailable.as_deref(), Some("no_base"));
    assert!(r.base.merge_base.is_none());
}

#[tokio::test]
async fn long_lists_are_complete_sorted_and_capped() {
    if !have_git() {
        return;
    }
    let t = setup(&["l"], |b| {
        let d = b.join("l");
        g(&d, &["init", "-q", "-b", "main"]);
        for i in 0..2000 {
            w(&d, &format!("d{}/f{i:04}.txt", i % 7), "x\n");
        }
        g(&d, &["add", "-A"]);
        g(&d, &["commit", "-q", "-m", "many"]);
    })
    .await;
    let d = t.base.join("l");
    for i in 0..2000 {
        w(&d, &format!("d{}/f{i:04}.txt", i % 7), "x\ny\n");
    }
    let start = Instant::now();
    let r = t.status("l", Comparison::Uncommitted, None).await.unwrap();
    eprintln!("status of 2000 modified files: {:?}", start.elapsed());
    assert_eq!((r.total, r.files.len(), r.truncated), (2000, 2000, false));
    assert!(r.files.iter().all(|f| f.additions == Some(1)));
    assert!(r.files.windows(2).all(|w| w[0].path < w[1].path));
    for i in 0..3200 {
        w(&d, &format!("new/n{i:05}"), "n\n");
    }
    let r = t.status("l", Comparison::Uncommitted, None).await.unwrap();
    assert_eq!(r.total, 5200);
    assert_eq!(r.files.len(), CHANGES_MAX);
    assert!(r.truncated);
    assert_eq!(r.counts.untracked, 3200);
}

#[tokio::test]
async fn never_blocks_on_or_takes_the_index_lock() {
    if !have_git() {
        return;
    }
    let t = setup(&["k"], |b| repo(&b.join("k"))).await;
    let d = t.base.join("k");
    // Another process holds the index lock (an agent committing).
    let lock = d.join(".git/index.lock");
    std::fs::write(&lock, "held").unwrap();
    let index = d.join(".git/index");
    let before = std::fs::metadata(&index).unwrap().modified().unwrap();
    // A stat-dirty file (same content, new mtime): a status allowed to
    // write would refresh the index.
    std::thread::sleep(Duration::from_millis(20));
    w(&d, "keep.txt", "keep\n");
    w(&d, "mod.txt", "changed\n");
    let r = tokio::time::timeout(
        Duration::from_secs(20),
        t.status("k", Comparison::Uncommitted, None),
    )
    .await
    .expect("answers while the lock is held")
    .unwrap();
    assert_eq!(r.files.len(), 1, "{:?}", r.files);
    assert_eq!(r.files[0].path, "mod.txt");
    let p = t
        .diff("k", "mod.txt", None, Section::Unstaged)
        .await
        .unwrap();
    assert!(p.patch.contains("+changed"));
    assert_eq!(std::fs::read_to_string(&lock).unwrap(), "held");
    assert_eq!(
        std::fs::metadata(&index).unwrap().modified().unwrap(),
        before
    );
    // The other process commits once it releases the lock.
    std::fs::remove_file(&lock).unwrap();
    g(&d, &["commit", "-q", "-am", "agent commit"]);
}

#[tokio::test]
async fn watches_fire_on_edit_stage_and_commit() {
    if !have_git() {
        return;
    }
    let t = setup(&["wt"], |b| repo(&b.join("wt"))).await;
    let d = t.base.join("wt");
    t.files.set_git_poll_interval(Duration::from_millis(30));
    let (r, q) = t
        .files
        .git_watch(
            GitWatchParams {
                machine_id: m(),
                scope: t.scope("wt"),
            },
            true,
            Arc::new(Notify::new()),
        )
        .await
        .unwrap();
    q.activate();
    let mut stamp = r.stamp.clone();
    let next = || async {
        for _ in 0..500 {
            if let (Some(ev), _) = q.pop() {
                let v: Value = serde_json::from_slice(&q.encode(&ev)).unwrap();
                return v["params"].clone();
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("no event")
    };
    // Edit, edit the same file again (same status line), stage, commit.
    let steps: Vec<Box<dyn Fn()>> = vec![
        Box::new(|| w(&d, "mod.txt", "edited\n")),
        Box::new(|| w(&d, "mod.txt", "edited again, longer\n")),
        Box::new(|| {
            g(&d, &["add", "mod.txt"]);
        }),
        Box::new(|| {
            g(&d, &["commit", "-q", "-m", "c"]);
        }),
    ];
    for (i, step) in steps.iter().enumerate() {
        // Let the poller see the state before the step.
        tokio::time::sleep(Duration::from_millis(150)).await;
        while let (Some(ev), _) = q.pop() {
            let v: Value = serde_json::from_slice(&q.encode(&ev)).unwrap();
            if let Some(s) = v["params"]["data"]["stamp"].as_str() {
                stamp = s.to_owned();
            }
        }
        step();
        let ev = next().await;
        assert_eq!(ev["type"], GIT_CHANGED, "step {i}");
        let s = ev["data"]["stamp"].as_str().unwrap().to_owned();
        assert_ne!(s, stamp, "step {i}");
        stamp = s;
    }
    let head = g(&d, &["rev-parse", "HEAD"]);
    let r = t.status("wt", Comparison::Uncommitted, None).await.unwrap();
    assert_eq!(r.repo.head.as_deref(), Some(head.as_str()));
    assert!(r.files.is_empty());
    // The work tree removed: the watch ends.
    std::fs::remove_dir_all(&d).unwrap();
    let ev = loop {
        let ev = next().await;
        if ev["type"] != GIT_CHANGED {
            break ev;
        }
    };
    assert_eq!(ev["type"], "watch.closed");
    assert_eq!(ev["data"]["reason"], "root_gone");
}

#[tokio::test]
async fn linked_worktrees_submodules_subdirectories_and_sparse() {
    if !have_git() {
        return;
    }
    let t = setup(&["main", "main/pkg", "linked", "sub"], |b| {
        let s = b.join("sub");
        g(&s, &["init", "-q", "-b", "main"]);
        w(&s, "s.txt", "s\n");
        g(&s, &["add", "-A"]);
        g(&s, &["commit", "-q", "-m", "s"]);
        let d = b.join("main");
        repo(&d);
        w(&d, "pkg/p.rs", "p\n");
        g(&d, &["add", "-A"]);
        g(&d, &["commit", "-q", "-m", "pkg"]);
        g(
            &d,
            &[
                "-c",
                "protocol.file.allow=always",
                "submodule",
                "add",
                "-q",
                s.to_str().unwrap(),
                "modules/sub",
            ],
        );
        g(&d, &["commit", "-q", "-m", "submodule"]);
        std::fs::remove_dir_all(b.join("linked")).unwrap();
        g(
            &d,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                "wt",
                b.join("linked").to_str().unwrap(),
            ],
        );
    })
    .await;
    let d = t.base.join("main");
    // A new commit inside the submodule.
    let sm = d.join("modules/sub");
    w(&sm, "s.txt", "s2\n");
    g(&sm, &["commit", "-q", "-am", "s2"]);
    w(&d, "pkg/p.rs", "p2\n");
    w(&d, "keep.txt", "outside pkg\n");
    let r = t
        .status("main", Comparison::Uncommitted, None)
        .await
        .unwrap();
    let s = find(&r, Section::Unstaged, "modules/sub");
    assert!(s.submodule && s.additions.is_none());
    let e = t
        .read("main", "modules/sub", FileVersion::Head, 0, None)
        .await
        .unwrap_err();
    assert_eq!(e.code, ApiErrorCode::NotRegularFile);
    assert_eq!(e.details.unwrap()["kind"], "submodule");
    let p = t
        .diff("main", "modules/sub", None, Section::Unstaged)
        .await
        .unwrap();
    assert!(p.patch.contains("Subproject commit"), "{}", p.patch);
    assert!(!r.repo.submodule && !r.repo.linked_worktree);
    // The repository of the submodule itself says so.
    let facts = t.files.facts(&sm).unwrap();
    assert!(facts.submodule);

    // A workspace on a subdirectory: only its changes, relative paths.
    let r = t
        .status("main/pkg", Comparison::Uncommitted, None)
        .await
        .unwrap();
    assert_eq!(r.repo.prefix, "pkg/");
    let paths: Vec<&str> = r.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(paths, vec!["p.rs"]);
    assert_eq!(r.counts.uncommitted, 1);
    assert_eq!(
        t.whole("main/pkg", "p.rs", FileVersion::Head)
            .await
            .unwrap(),
        "p\n"
    );
    let p = t
        .diff("main/pkg", "p.rs", None, Section::Unstaged)
        .await
        .unwrap();
    assert!(p.patch.contains("+p2"), "{}", p.patch);

    // A linked work tree.
    let r = t
        .status("linked", Comparison::Uncommitted, None)
        .await
        .unwrap();
    assert!(r.repo.linked_worktree);
    assert_eq!(r.repo.branch.as_deref(), Some("wt"));
    assert_eq!(r.base.ref_name.as_deref(), Some("refs/heads/main"));
    assert_eq!(r.counts.branch, Some(0));

    // Sparse checkout: files outside the sparse set are not "deleted".
    g(
        &d,
        &["sparse-checkout", "set", "--no-cone", "/keep.txt", "/pkg/"],
    );
    let r = t
        .status("main", Comparison::Uncommitted, None)
        .await
        .unwrap();
    assert!(r.repo.sparse);
    assert!(
        !r.files.iter().any(|f| f.status == ChangeStatus::Deleted),
        "{:?}",
        r.files
    );

    // A link scope has no repository.
    let e = t
        .files
        .git_status(
            GitStatusParams {
                machine_id: m(),
                scope: FileScope::Link {
                    terminal_id: Some("t_x".into()),
                    conversation_id: None,
                },
                comparison: None,
                base: None,
            },
            false,
        )
        .await
        .unwrap_err();
    assert!(
        matches!(e.code, ApiErrorCode::TargetStale | ApiErrorCode::Unknown(_)),
        "{e:?}"
    );
}

/// Measures the status run and the status answer on a 50,000-file work
/// tree (`cargo test -p yahui-source --lib cost_of_a_large_status --
/// --ignored --nocapture`).
#[tokio::test]
#[ignore]
async fn cost_of_a_large_status() {
    if !have_git() {
        return;
    }
    let t = setup(&["big"], |b| {
        let d = b.join("big");
        g(&d, &["init", "-q", "-b", "main"]);
        for i in 0..250 {
            for j in 0..200 {
                w(&d, &format!("d{i:03}/f{j:03}.txt"), format!("{i} {j}\n"));
            }
        }
        g(&d, &["add", "-A"]);
        g(&d, &["commit", "-q", "-m", "big"]);
    })
    .await;
    let d = t.base.join("big");
    let facts = t.files.facts(&d).unwrap();
    for label in ["clean, first", "clean, again", "clean, again"] {
        let s = Instant::now();
        let p = t.files.probe(&d, &facts).unwrap();
        eprintln!(
            "probe {label}: {:?} ({} entries)",
            s.elapsed(),
            p.status.entries.len()
        );
    }
    for i in 0..500 {
        w(
            &d,
            &format!("d{:03}/f{:03}.txt", i % 250, i / 250),
            "changed\n",
        );
    }
    for i in 0..500 {
        w(&d, &format!("new/n{i:04}.txt"), "new\n");
    }
    let s = Instant::now();
    let p = t.files.probe(&d, &facts).unwrap();
    eprintln!(
        "probe, 500 modified + 500 untracked: {:?} ({} entries)",
        s.elapsed(),
        p.status.entries.len()
    );
    let s = Instant::now();
    let r = t
        .status("big", Comparison::Uncommitted, None)
        .await
        .unwrap();
    eprintln!(
        "status answer, uncommitted (probe + diffs + counts): {:?} ({} files)",
        s.elapsed(),
        r.files.len()
    );
    let s = Instant::now();
    let r2 = t
        .status("big", Comparison::Uncommitted, None)
        .await
        .unwrap();
    eprintln!(
        "status answer again, nothing changed (probe + cached answer): {:?}",
        s.elapsed()
    );
    assert_eq!(r.stamp, r2.stamp);
    let s = Instant::now();
    let r = t.status("big", Comparison::Branch, None).await.unwrap();
    eprintln!(
        "status answer, branch: {:?} ({} files)",
        s.elapsed(),
        r.files.len()
    );
}

/// The source decides whether a workspace is in a git repository
/// (`Workspace.worktree`) when the backend reports nothing (Herdr does only
/// for its own worktree feature): with a remote or without, a linked
/// worktree under its main repository's key, a plain folder not at all.
#[tokio::test]
async fn the_source_publishes_each_workspace_repository() {
    if !have_git() {
        return;
    }
    let t = setup(&["remote", "local", "local/sub", "linked", "plain"], |b| {
        let r = b.join("remote");
        repo(&r);
        g(&r, &["remote", "add", "origin", "https://user:secret@git.example.com/o/remote.git"]);
        repo(&b.join("local"));
        std::fs::remove_dir_all(b.join("linked")).unwrap();
        g(&b.join("local"), &["worktree", "add", "-q", "-b", "wt", b.join("linked").to_str().unwrap()]);
    })
    .await;
    let snap = t.engine.snapshot();
    let ws = |f: &str| snap.workspaces.iter().find(|w| w.id == t.ws[f]).unwrap().clone();
    let key = |p: &str| std::fs::canonicalize(t.base.join(p)).unwrap().to_string_lossy().into_owned();

    let r = ws("remote");
    let wt = r.worktree.as_ref().expect("a repository with a remote");
    assert_eq!(wt.repo_key, key("remote/.git"));
    assert_eq!(wt.repo_name, "remote");
    assert!(!wt.is_linked_worktree);
    assert_eq!(r.remote_url.as_deref(), Some("https://git.example.com/o/remote.git"));

    let l = ws("local");
    let wt = l.worktree.as_ref().expect("a repository without a remote is still one");
    assert_eq!((wt.repo_key.as_str(), wt.is_linked_worktree), (key("local/.git").as_str(), false));
    assert_eq!(l.remote_url, None);
    // A workspace on a subdirectory: the same repository; its own root stays.
    let sub = ws("local/sub");
    assert_eq!(sub.worktree.as_ref().unwrap().repo_key, key("local/.git"));
    assert_eq!(sub.worktree.as_ref().unwrap().checkout_path, t.base.join("local").to_str().unwrap());

    let k = ws("linked");
    let wt = k.worktree.as_ref().expect("a linked worktree");
    assert!(wt.is_linked_worktree);
    assert_eq!(wt.repo_key, key("local/.git"), "grouped under its main repository");
    assert_eq!(wt.repo_name, "local");
    assert_eq!(k.branch.as_deref(), Some("wt"));

    assert_eq!(ws("plain").worktree, None, "not a git folder");
}
