//! `yahui-gateway relay users …`: the self-hosted relay's users file (the
//! credentials file `relay serve` reads; format: `yahui_relay::serve::
//! UsersFile`), edited by the operator on the server (or on a copy), and by
//! the Mac for its own entry. Only hashes: these commands never need, take
//! or print a credential. Every edit rewrites the file atomically (a new
//! file renamed over it, same mode and owner); the relay applies it within
//! its reload interval and closes the sockets of credentials it no longer
//! accepts.

use clap::{Args, Subcommand};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use yahui_relay::serve::{self, User, UsersFile};

#[derive(Args, Debug)]
pub struct UsersArgs {
    /// The users file (the relay's `--credentials-file`).
    #[arg(long, global = true, env = "YAHUI_RELAY_CREDENTIALS_FILE")]
    file: Option<PathBuf>,
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    cmd: UsersCmd,
}

#[derive(Subcommand, Debug)]
enum UsersCmd {
    /// The users: label, short hashes, on/off, date added; with --server,
    /// the live listeners and sessions of each.
    List {
        /// The running relay on this host (its `--listen`, e.g.
        /// 127.0.0.1:8787): adds live counts (loopback only).
        #[arg(long)]
        server: Option<String>,
    },
    /// Add a user (its hash: `relay join` on that Mac prints it).
    Add {
        #[arg(long)]
        label: String,
        /// SHA-256 (hex) of the user's credential; twice while it rotates.
        #[arg(long = "hash", required = true)]
        hashes: Vec<String>,
    },
    /// Add or update the user that holds one of these hashes (a Mac's own
    /// entry: setup, rotation, finish). Its label is set only when added.
    Put {
        #[arg(long)]
        label: String,
        #[arg(long = "hash", required = true)]
        hashes: Vec<String>,
    },
    /// Replace a user's hashes (rotation: new and old, later new only).
    SetHashes {
        /// The user: its label, or the first 8 or more hex digits of a hash.
        user: String,
        #[arg(long = "hash", required = true)]
        hashes: Vec<String>,
    },
    /// Stop accepting a user (its connections are closed at once).
    Disable { user: String },
    /// Accept a disabled user again.
    Enable { user: String },
    /// Remove a user (its connections are closed at once).
    Remove { user: String },
}

fn fail(json_out: bool, msg: impl Into<String>) -> ExitCode {
    let msg = msg.into();
    if json_out {
        println!(
            "{}",
            json!({"event": "error", "code": "users", "message": msg})
        );
    } else {
        eprintln!("yahui-gateway relay users: {msg}");
    }
    ExitCode::FAILURE
}

/// Today (UTC) as `YYYY-MM-DD`.
pub fn today() -> String {
    let days = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() / 86_400)
        .unwrap_or(0) as i64;
    // Howard Hinnant's civil_from_days.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// Hashes given on the command line: 64 hex digits each, one to two
/// (four at most). A credential given by mistake is refused without
/// echoing it.
pub fn parse_hashes(hs: &[String]) -> Result<Vec<[u8; 32]>, String> {
    let mut out = Vec::new();
    for h in hs {
        let Some(x) = serve::parse_hex_hash(h) else {
            return Err(
                "--hash takes the SHA-256 of a credential (64 hex digits), never the credential"
                    .into(),
            );
        };
        if !out.contains(&x) {
            out.push(x);
        }
    }
    if out.is_empty() || out.len() > serve::MAX_USER_HASHES {
        return Err("give one or two --hash".into());
    }
    Ok(out)
}

pub fn check_label(l: &str) -> Result<String, String> {
    let l = l.trim();
    if l.is_empty() {
        return Err("the label is empty".into());
    }
    if l.chars().count() > serve::MAX_LABEL || l.chars().any(char::is_control) {
        return Err(format!(
            "the label is one line of at most {} characters",
            serve::MAX_LABEL
        ));
    }
    Ok(l.to_owned())
}

/// The user `sel` names: an exact label, else a hash prefix (8 or more hex
/// digits) of exactly one user.
pub fn find(f: &UsersFile, sel: &str) -> Result<usize, String> {
    let by_label: Vec<usize> = (0..f.users.len())
        .filter(|&i| f.users[i].label == sel)
        .collect();
    match by_label.len() {
        1 => return Ok(by_label[0]),
        n if n > 1 => {
            return Err(format!(
                "{n} users are labelled {sel:?}: name one by a hash prefix"
            ))
        }
        _ => {}
    }
    let p = sel.to_ascii_lowercase();
    if p.len() >= 8 && p.bytes().all(|b| b.is_ascii_hexdigit()) {
        let hits: Vec<usize> = (0..f.users.len())
            .filter(|&i| {
                f.users[i]
                    .hashes
                    .iter()
                    .any(|h| serve::hex(h).starts_with(&p))
            })
            .collect();
        match hits.len() {
            1 => return Ok(hits[0]),
            n if n > 1 => return Err(format!("{n} users match {sel:?}: give more digits")),
            _ => {}
        }
    }
    Err(format!(
        "no user {sel:?} (a label, or 8+ hex digits of a hash)"
    ))
}

/// Adds or updates the user holding any of `hashes` (its hashes become
/// `hashes`; an empty label is filled in). Returns whether it was added.
pub fn put(f: &mut UsersFile, label: &str, hashes: Vec<[u8; 32]>, today: &str) -> bool {
    let at = f
        .users
        .iter()
        .position(|u| u.hashes.iter().any(|h| hashes.contains(h)));
    // Another user must not keep a hash this one now holds.
    for (i, u) in f.users.iter_mut().enumerate() {
        if Some(i) != at {
            u.hashes.retain(|h| !hashes.contains(h));
        }
    }
    f.users.retain(|u| !u.hashes.is_empty());
    let at = f
        .users
        .iter()
        .position(|u| u.hashes.iter().any(|h| hashes.contains(h)));
    match at {
        Some(i) => {
            let u = &mut f.users[i];
            u.hashes = hashes;
            if u.label.is_empty() {
                u.label = label.to_owned();
            }
            if u.added.is_empty() {
                u.added = today.to_owned();
            }
            false
        }
        None => {
            f.users.push(User {
                label: label.to_owned(),
                enabled: true,
                added: today.to_owned(),
                hashes,
            });
            true
        }
    }
}

/// Reads the users file; a missing file is an empty one (`add`/`put`
/// create it).
pub fn read(path: &Path) -> Result<UsersFile, String> {
    match std::fs::read_to_string(path) {
        Ok(t) => UsersFile::parse(&t).map_err(|e| format!("{}: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(UsersFile::default()),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Writes the users file atomically: a new file in the same folder with the
/// old one's mode (else 0600) and owner, renamed over it.
pub fn write(path: &Path, f: &UsersFile) -> Result<(), String> {
    use std::io::Write;
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let old = std::fs::metadata(path).ok();
    let mode = old.as_ref().map(|m| m.mode() & 0o777).unwrap_or(0o600);
    let tmp = dir.join(format!(
        ".{}.{}.tmp",
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default(),
        std::process::id()
    ));
    let r = (|| -> std::io::Result<()> {
        let mut o = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)?;
        o.write_all(f.render().as_bytes())?;
        o.sync_all()?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))?;
        if let Some(m) = &old {
            // Root editing the file of the relay's account keeps it theirs.
            let _ = std::os::unix::fs::chown(&tmp, Some(m.uid()), Some(m.gid()));
        }
        std::fs::rename(&tmp, path)
    })();
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r.map_err(|e| format!("{}: {e}", path.display()))
}

fn short(h: &[u8; 32]) -> String {
    serve::hex(h)[..8].to_owned()
}

fn user_json(u: &User, live: Option<(u64, u64)>) -> serde_json::Value {
    json!({
        "label": u.label,
        "enabled": u.enabled,
        "added": u.added,
        "hashes": u.hashes.iter().map(serve::hex).collect::<Vec<_>>(),
        "short": u.hashes.iter().map(short).collect::<Vec<_>>(),
        "listeners": live.map(|l| l.0),
        "sessions": live.map(|l| l.1),
    })
}

pub fn run(a: UsersArgs) -> ExitCode {
    let j = a.json;
    let Some(path) = a.file.clone() else {
        return fail(
            j,
            "give --file (the relay's credentials file, e.g. yahui-relay/config/credentials)",
        );
    };
    let mut f = match read(&path) {
        Ok(f) => f,
        Err(e) => return fail(j, e),
    };
    let done = |f: &UsersFile, what: String| -> ExitCode {
        if let Err(e) = write(&path, f) {
            return fail(j, e);
        }
        if j {
            println!(
                "{}",
                json!({"event": "users", "done": what, "users": f.users.len()})
            );
        } else {
            println!("{what}. The relay applies it within a few seconds.");
        }
        ExitCode::SUCCESS
    };
    match a.cmd {
        UsersCmd::List { server } => {
            let live = match server {
                None => None,
                Some(addr) => {
                    let rt = match tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                    {
                        Ok(r) => r,
                        Err(e) => return fail(j, e.to_string()),
                    };
                    match rt.block_on(serve::live_usage(&addr)) {
                        Ok(m) => Some(m),
                        Err(e) => return fail(j, e),
                    }
                }
            };
            let counts = |u: &User| {
                live.as_ref().map(|m| {
                    u.hashes.iter().fold((0, 0), |acc, h| {
                        let c = m.get(&serve::hex(h)).copied().unwrap_or((0, 0));
                        (acc.0 + c.0, acc.1 + c.1)
                    })
                })
            };
            if j {
                let us: Vec<_> = f.users.iter().map(|u| user_json(u, counts(u))).collect();
                println!(
                    "{}",
                    json!({"event": "users", "file": path, "legacy": f.legacy, "users": us})
                );
                return ExitCode::SUCCESS;
            }
            if f.legacy {
                println!("(a plain list of hashes: one user; the first edit rewrites it as a users file)");
            }
            if f.users.is_empty() {
                println!("no users");
            }
            for u in &f.users {
                let hs: Vec<String> = u.hashes.iter().map(short).collect();
                let mut line = format!(
                    "{:<3} {:<10}  {:<17}  {}",
                    if u.enabled { "on" } else { "off" },
                    if u.added.is_empty() { "-" } else { &u.added },
                    hs.join(","),
                    if u.label.is_empty() {
                        "(no label)"
                    } else {
                        &u.label
                    }
                );
                if let Some((l, s)) = counts(u) {
                    line.push_str(&format!("  [{l} listening, {s} sessions]"));
                }
                println!("{line}");
            }
            ExitCode::SUCCESS
        }
        UsersCmd::Add { label, hashes } => {
            let (label, hashes) = match (check_label(&label), parse_hashes(&hashes)) {
                (Ok(l), Ok(h)) => (l, h),
                (Err(e), _) | (_, Err(e)) => return fail(j, e),
            };
            if f.users
                .iter()
                .any(|u| u.hashes.iter().any(|h| hashes.contains(h)))
            {
                return fail(j, "a user already holds this hash (relay users list)");
            }
            f.users.push(User {
                label: label.clone(),
                enabled: true,
                added: today(),
                hashes,
            });
            done(&f, format!("Added {label:?}"))
        }
        UsersCmd::Put { label, hashes } => {
            let (label, hashes) = match (check_label(&label), parse_hashes(&hashes)) {
                (Ok(l), Ok(h)) => (l, h),
                (Err(e), _) | (_, Err(e)) => return fail(j, e),
            };
            let added = put(&mut f, &label, hashes, &today());
            done(
                &f,
                if added {
                    format!("Added {label:?}")
                } else {
                    format!("Updated {label:?}")
                },
            )
        }
        UsersCmd::SetHashes { user, hashes } => {
            let hashes = match parse_hashes(&hashes) {
                Ok(h) => h,
                Err(e) => return fail(j, e),
            };
            let i = match find(&f, &user) {
                Ok(i) => i,
                Err(e) => return fail(j, e),
            };
            if f.users
                .iter()
                .enumerate()
                .any(|(k, u)| k != i && u.hashes.iter().any(|h| hashes.contains(h)))
            {
                return fail(j, "another user holds this hash");
            }
            f.users[i].hashes = hashes;
            let l = f.users[i].label.clone();
            done(&f, format!("New hashes for {l:?}"))
        }
        UsersCmd::Disable { user } | UsersCmd::Enable { user } | UsersCmd::Remove { user }
            if find(&f, &user).is_err() =>
        {
            fail(j, find(&f, &user).unwrap_err())
        }
        UsersCmd::Disable { user } => {
            let i = find(&f, &user).expect("above");
            f.users[i].enabled = false;
            let l = f.users[i].label.clone();
            done(&f, format!("Disabled {l:?} (its connections are closed)"))
        }
        UsersCmd::Enable { user } => {
            let i = find(&f, &user).expect("above");
            f.users[i].enabled = true;
            let l = f.users[i].label.clone();
            done(&f, format!("Enabled {l:?}"))
        }
        UsersCmd::Remove { user } => {
            let i = find(&f, &user).expect("above");
            let u = f.users.remove(i);
            done(
                &f,
                format!("Removed {:?} (its connections are closed)", u.label),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn h(n: u8) -> [u8; 32] {
        [n; 32]
    }

    #[test]
    fn put_find_and_dates() {
        let d = today();
        assert_eq!(d.len(), 10, "{d}");
        assert!(d.starts_with("20"), "{d}");
        let mut f = UsersFile::default();
        assert!(put(&mut f, "Mac A", vec![h(1)], "2026-12-02"));
        assert!(put(&mut f, "Mac B", vec![h(2)], "2026-12-02"));
        // Rotation of A: new and old, then new only; label and date kept.
        assert!(!put(&mut f, "renamed", vec![h(3), h(1)], "2027-01-01"));
        assert_eq!(f.users[0].hashes, vec![h(3), h(1)]);
        assert_eq!(f.users[0].label, "Mac A");
        assert_eq!(f.users[0].added, "2026-12-02");
        assert!(!put(&mut f, "Mac A", vec![h(3)], "2027-01-01"));
        assert_eq!(f.users[0].hashes, vec![h(3)]);
        assert_eq!(f.users[1].hashes, vec![h(2)], "B untouched");
        assert_eq!(find(&f, "Mac B").unwrap(), 1);
        assert_eq!(find(&f, &serve::hex(&h(3))[..8]).unwrap(), 0);
        assert!(find(&f, "0303").is_err(), "too short");
        assert!(find(&f, "nobody").is_err());
        // A plain list (the earlier file) becomes the Mac's entry.
        let mut legacy = UsersFile::parse(&serve::hex(&h(9))).unwrap();
        assert!(!put(&mut legacy, "Mac", vec![h(8), h(9)], "2026-12-02"));
        assert_eq!(legacy.users.len(), 1);
        assert_eq!(legacy.users[0].label, "Mac");
        assert_eq!(
            UsersFile::parse(&legacy.render()).unwrap().users,
            legacy.users
        );
        // Hashes, never a credential.
        assert!(parse_hashes(&["x".repeat(43)]).is_err());
        assert!(parse_hashes(&[serve::hex(&h(1)).to_uppercase()]).is_ok());
        assert!(check_label("a\nb").is_err());
    }
}
