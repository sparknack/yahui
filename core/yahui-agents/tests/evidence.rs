//! Binding by evidence (chat wherever the session can be proved, whatever
//! the backend says the process is). Real child processes stand in for the
//! agents (named by `exec -a`, in their own working directories); the
//! session files are CONSTRUCTED with placeholder content in the observed
//! formats.
#![cfg(target_os = "linux")]

use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, SystemTime};
use yahui_agents::agents::{self, session_files, AFTER_START_SECS, OMP_FILES, PI_FILES};
use yahui_agents::binding::{self, Env, ProcessFacts, Resolution};

struct Kid(Child);
impl Drop for Kid {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A process whose argv[0] is `name`, running in `cwd`.
fn spawn(name: &str, cwd: &Path) -> Kid {
    let c = Command::new("bash").arg("-c").arg(format!("exec -a {name} sleep 60")).current_dir(cwd).spawn().unwrap();
    let pid = c.id();
    for _ in 0..100 {
        if binding::argv0_of(pid).as_deref() == Some(name) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Kid(c)
}

fn facts(pid: u32) -> ProcessFacts {
    // herdr-core's shape: the root is the program itself.
    ProcessFacts { agent: Some("pi".into()), root_pid: Some(pid), ..Default::default() }
}

fn start_of(pid: u32) -> SystemTime {
    let s = binding::start_unix(&binding::inspect(pid).unwrap()).unwrap();
    SystemTime::UNIX_EPOCH + Duration::from_secs(s as u64)
}

/// A pi-family session file: the header names the session and its cwd.
fn session(dir: &Path, id: &str, cwd: &Path, mtime: SystemTime) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join(format!("2026-01-01T00-00-00-000Z_{id}.jsonl"));
    let header = json!({"type": "session", "version": 3, "id": id, "timestamp": "2026-01-01T00:00:00.000Z", "cwd": cwd});
    // omp writes its title slot first (observed 18.22.2); pi starts with the header.
    let title = if id.starts_with("omp") { format!("{}\n", json!({"type": "title", "v": 1, "title": "t", "pad": "    "})) } else { String::new() };
    std::fs::write(&p, format!("{title}{header}\n{}\n", json!({"type": "message", "id": "e1", "parentId": null}))).unwrap();
    std::fs::File::options().write(true).open(&p).unwrap().set_modified(mtime).unwrap();
    p
}

fn pi_folder(root: &Path, cwd: &Path) -> PathBuf {
    root.join(format!("--{}--", cwd.to_string_lossy().trim_start_matches('/').replace('/', "-")))
}

#[test]
fn pi_session_is_proved_by_the_one_file_written_after_the_start() {
    let t = tempfile::tempdir().unwrap();
    let cwd = t.path().join("work");
    std::fs::create_dir_all(&cwd).unwrap();
    let cwd = cwd.canonicalize().unwrap();
    let root = t.path().join("sessions");
    let home = t.path().to_path_buf();
    let k = spawn("pi", &cwd);
    let f = facts(k.0.id());
    let start = start_of(k.0.id());
    let folder = pi_folder(&root, &cwd);

    // Nothing written yet: the first prompt writes the file.
    assert_eq!(session_files(&f, &PI_FILES, &root, &home, "pi"), Resolution::Unavailable("awaiting_first_prompt"));
    // An older session of the same folder and one of another folder do not count.
    session(&folder, "old-session", &cwd, start - Duration::from_secs(60));
    session(&folder, "other-cwd", Path::new("/elsewhere"), start + Duration::from_secs(30));
    // Written within the start's second: not provably this process's.
    session(&folder, "too-early", &cwd, start + Duration::from_secs((AFTER_START_SECS - 1) as u64));
    assert_eq!(session_files(&f, &PI_FILES, &root, &home, "pi"), Resolution::Unavailable("awaiting_first_prompt"));
    std::fs::remove_file(folder.join("2026-01-01T00-00-00-000Z_too-early.jsonl")).unwrap();

    let p = session(&folder, "s-new", &cwd, start + Duration::from_secs(30));
    match session_files(&f, &PI_FILES, &root, &home, "pi") {
        Resolution::Bound { process, session, proof, .. } => {
            assert_eq!((process.pid, session.session_id.as_str(), session.path.as_deref(), proof), (k.0.id(), "s-new", Some(p.as_path()), "session_file"));
        }
        other => panic!("{other:?}"),
    }
    // A second session written by the process (`/new`, `/resume` and a
    // prompt): which one takes typed input is not provable.
    session(&folder, "s-second", &cwd, start + Duration::from_secs(40));
    assert_eq!(session_files(&f, &PI_FILES, &root, &home, "pi"), Resolution::Unavailable("identity_ambiguous"));
}

#[test]
fn another_process_in_the_same_folder_makes_it_ambiguous() {
    let t = tempfile::tempdir().unwrap();
    let cwd = t.path().join("shared");
    std::fs::create_dir_all(&cwd).unwrap();
    let cwd = cwd.canonicalize().unwrap();
    let root = t.path().join("sessions");
    let home = t.path().to_path_buf();
    let a = spawn("omp", &cwd);
    let start = start_of(a.0.id());
    let folder = root.join(format!("--{}--", cwd.to_string_lossy().trim_start_matches('/').replace('/', "-")));
    session(&folder, "omp-s1", &cwd, start + Duration::from_secs(30));
    let f = ProcessFacts { agent: Some("omp".into()), root_pid: Some(a.0.id()), ..Default::default() };
    assert!(matches!(session_files(&f, &OMP_FILES, &root, &home, "omp"), Resolution::Bound { .. }));
    let _b = spawn("omp", &cwd);
    assert_eq!(session_files(&f, &OMP_FILES, &root, &home, "omp"), Resolution::Unavailable("identity_ambiguous"));
}

#[test]
fn a_process_without_the_agents_name_proves_nothing() {
    let t = tempfile::tempdir().unwrap();
    let k = spawn("bash-like", t.path());
    let f = facts(k.0.id());
    assert_eq!(session_files(&f, &PI_FILES, t.path(), t.path(), "pi"), Resolution::Unavailable("identity_unproven"));
    assert_eq!(session_files(&ProcessFacts::default(), &PI_FILES, t.path(), t.path(), "pi"), Resolution::Unavailable("no_process"));
}

/// `/proc/<pid>/stat` field 22, as Claude Code's record carries it here.
fn proc_start(pid: u32) -> String {
    binding::inspect(pid).unwrap().start
}

#[test]
fn claude_is_identified_by_its_record_whatever_the_process_is_called() {
    let t = tempfile::tempdir().unwrap();
    // The native installer's binary runs under its version as its name.
    let k = spawn("2.1.332", t.path());
    let pid = k.0.id();
    let env = Env { home: t.path().into(), codex_home: Some(t.path().join("codex")), claude_dir: Some(t.path().join("claude")) };
    let f = ProcessFacts { root_pid: Some(pid), ..Default::default() };
    assert!(agents::identify(&f, &env, true).is_none(), "no record: nothing identified");
    let dir = t.path().join("claude/sessions");
    std::fs::create_dir_all(&dir).unwrap();
    let sid = "11111111-2222-3333-4444-555555555555";
    let rec = |start: &str| json!({"pid": pid, "sessionId": sid, "cwd": "/w", "procStart": start, "kind": "interactive",
                                   "entrypoint": "cli", "pidDomain": binding::pid_domain(pid), "status": "idle"});
    // A record of an earlier process with the same pid proves nothing.
    std::fs::write(dir.join(format!("{pid}.json")), rec("1").to_string()).unwrap();
    assert!(agents::identify(&f, &env, false).is_none());
    std::fs::write(dir.join(format!("{pid}.json")), rec(&proc_start(pid)).to_string()).unwrap();
    let (def, res) = agents::identify(&f, &env, false).expect("identified");
    assert_eq!(def.kind, "claude");
    match res {
        Resolution::Bound { session, proof, process, .. } => assert_eq!((session.session_id.as_str(), proof, process.pid), (sid, "process_record", pid)),
        other => panic!("{other:?}"),
    }
}

#[test]
fn remedies_name_what_would_make_it_provable() {
    let pi = agents::find("pi").unwrap();
    assert_eq!(agents::remedies(pi, "awaiting_first_prompt"), vec![("first_prompt", None), ("install_integration", Some("herdr integration install pi"))]);
    assert_eq!(agents::remedies(pi, "identity_ambiguous"), vec![("install_integration", Some("herdr integration install pi"))]);
    assert!(agents::remedies(pi, "agent_unsupported").is_empty());
    assert!(agents::remedies(agents::find("omp").unwrap(), "identity_unproven").iter().any(|r| r.1 == Some("herdr integration install omp")));
}

#[test]
fn codex_is_identified_by_the_rollout_it_holds_open_whatever_its_name() {
    let t = tempfile::tempdir().unwrap();
    let codex = t.path().join("codex");
    let day = codex.join("sessions/2026/01/01");
    std::fs::create_dir_all(&day).unwrap();
    let id = "01a2190a-0000-7000-8000-000000000001";
    let rollout = day.join(format!("rollout-2026-01-01T00-00-00-{id}.jsonl"));
    std::fs::write(&rollout, format!("{}\n", json!({"type": "session_meta", "payload": {"id": id, "source": "cli", "thread_source": "user"}}))).unwrap();
    // A process named otherwise holding the rollout open for writing.
    let c = Command::new("bash")
        .arg("-c")
        .arg(format!("exec 3>>'{}'; exec -a wrapped-agent sleep 60", rollout.display()))
        .spawn()
        .unwrap();
    let k = Kid(c);
    let pid = k.0.id();
    for _ in 0..100 {
        if binding::open_files(pid).iter().any(|(p, w)| *w && p == &rollout) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let env = Env { home: t.path().into(), codex_home: Some(codex), claude_dir: Some(t.path().join("claude")) };
    let f = ProcessFacts { root_pid: Some(pid), ..Default::default() };
    assert!(agents::identify(&f, &env, false).is_none(), "the open-files listing only when deep");
    let (def, res) = agents::identify(&f, &env, true).expect("identified");
    assert_eq!(def.kind, "codex");
    match res {
        Resolution::Bound { session, proof, .. } => assert_eq!((session.session_id.as_str(), proof), (id, "open_rollout")),
        other => panic!("{other:?}"),
    }
}
