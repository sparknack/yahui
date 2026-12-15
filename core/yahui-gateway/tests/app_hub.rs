//! The Mac app's hub and its machines (`app-hub`, `machines …`,
//! `remote-bridge`) against a fake ssh: a script that plays the remote by
//! running the command locally under another HOME (and swaps Herdr for the
//! fake backend, since no Herdr runs here). Covers adding over ssh (upload,
//! Herdr check, online), the ssh problems and their remedies, the
//! automatic update of an outdated remote gateway, removal with and without
//! the remote files, adding this Mac, and a restart that keeps everything.

use serde_json::{json, Value};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use yahui_client::{ConnectOptions, Connection, Invite};

const TIMEOUT: Duration = Duration::from_secs(30);

fn gateway() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    exe.ancestors()
        .skip(1)
        .map(|d| d.join("yahui-gateway"))
        .find(|p| p.is_file())
        .expect("yahui-gateway is built by `cargo test`")
}

fn wait<T>(what: &str, mut f: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + TIMEOUT;
    loop {
        if let Some(v) = f() {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

const FAKE_SSH: &str = r#"#!/bin/sh
# A fake ssh: options are skipped, the destination decides how it fails,
# and the command runs here with the "remote" HOME.
while [ $# -gt 0 ]; do
  case "$1" in
    -o) shift 2 ;;
    --) shift; break ;;
    -*) shift ;;
    *) break ;;
  esac
done
target="$1"; shift
cmd="$*"
case "$target" in
  *denied*) echo "$target: Permission denied (publickey,password)." >&2; exit 255 ;;
  *newhost*) echo "Host key verification failed." >&2; exit 255 ;;
  *nowhere*) echo "ssh: Could not resolve hostname nowhere: Name or service not known" >&2; exit 255 ;;
esac
echo "$target" >> "$FAKE_LOG"
cmd=$(printf '%s' "$cmd" | sed "s|--backend herdr|--backend fake --fake-world $FAKE_WORLD|")
HOME="$FAKE_REMOTE_HOME" exec /bin/sh -c "$cmd"
"#;

struct World {
    dir: tempfile::TempDir,
}

impl World {
    fn new() -> World {
        let w = World {
            dir: tempfile::Builder::new().prefix("yapp").tempdir().unwrap(),
        };
        let bin = w.root().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("ssh"), FAKE_SSH).unwrap();
        std::fs::set_permissions(bin.join("ssh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        // The gateways the app carries for other machines.
        let payloads = w.root().join("payloads");
        std::fs::create_dir_all(&payloads).unwrap();
        for arch in ["x86_64", "aarch64"] {
            std::fs::copy(
                gateway(),
                payloads.join(format!("yahui-gateway-linux-{arch}")),
            )
            .unwrap();
        }
        std::fs::create_dir_all(w.remote_home()).unwrap();
        std::fs::create_dir_all(w.root().join("mac-home")).unwrap();
        w
    }
    fn root(&self) -> &Path {
        self.dir.path()
    }
    fn home(&self) -> PathBuf {
        self.root().join("app")
    }
    fn remote_home(&self) -> PathBuf {
        self.root().join("remote-home")
    }
    fn remote_dir(&self) -> PathBuf {
        self.remote_home().join(".yahui")
    }
    fn env(&self, c: &mut Command) {
        c.env_clear()
            .env("HOME", self.root().join("mac-home"))
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("YAHUI_SSH", self.root().join("bin/ssh"))
            .env("YAHUI_PAYLOAD_DIR", self.root().join("payloads"))
            .env("FAKE_REMOTE_HOME", self.remote_home())
            .env("FAKE_WORLD", self.root().join("world.json"))
            .env("FAKE_LOG", self.root().join("ssh.log"))
            .env("YAHUI_LOG", "debug")
            .env("YAHUI_NO_TAILSCALE", "1");
    }
    /// `machines …`: every JSON line it printed, and whether it succeeded.
    /// `hub-ctl …`: every JSON line it printed.
    fn hubctl(&self, args: &[&str]) -> Vec<Value> {
        let mut c = Command::new(gateway());
        self.env(&mut c);
        c.arg("hub-ctl").arg("--home").arg(self.home()).args(args);
        let out = c.output().unwrap();
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
            .collect()
    }

    fn machines(&self, args: &[&str]) -> (bool, Vec<Value>) {
        let mut c = Command::new(gateway());
        self.env(&mut c);
        c.arg("machines").arg("--home").arg(self.home()).args(args);
        let out = c.output().unwrap();
        let lines = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{e}: {l}")))
            .collect();
        (out.status.success(), lines)
    }
    fn last(&self, args: &[&str]) -> (bool, Value) {
        let (ok, lines) = self.machines(args);
        (ok, lines.last().cloned().unwrap_or(Value::Null))
    }
    fn links(&self) -> Vec<Value> {
        let (_, v) = self.last(&["list"]);
        v["machines"].as_array().cloned().unwrap_or_default()
    }
    fn online(&self, id: &str) -> Value {
        wait(&format!("{id} online"), || {
            self.links()
                .into_iter()
                .find(|m| m["machine"]["id"] == id && m["link"]["connection"] == "online")
        })
    }
    fn stop_remote_source(&self) {
        let _ = Command::new(gateway())
            .args(["stop", "--state-dir"])
            .arg(self.remote_dir().join("state"))
            .output();
    }
}

impl Drop for World {
    fn drop(&mut self) {
        // What the app started on the remote outlives the app's hub: its
        // machine hub and its source.
        let _ = Command::new(gateway())
            .args(["machine-hub", "stop", "--home"])
            .arg(self.remote_dir())
            .output();
        self.stop_remote_source();
        if std::thread::panicking() {
            for l in [
                "app/logs/hub.log",
                "remote-home/.yahui/state/source.log",
                "ssh.log",
            ] {
                let p = self.root().join(l);
                eprintln!(
                    "===== {} =====\n{}",
                    p.display(),
                    std::fs::read_to_string(&p).unwrap_or_default()
                );
            }
        }
    }
}

/// The app's hub, started the way the app starts it (`hub-ctl start`:
/// detached, it outlives the command and the app).
struct AppHub {
    home: PathBuf,
    envs: Vec<(String, std::ffi::OsString)>,
    ready: Value,
}

impl AppHub {
    fn start(w: &World) -> AppHub {
        let out = w.hubctl(&["start"]);
        let ready = out.last().cloned().unwrap_or(Value::Null);
        assert_eq!(ready["event"], "ready", "{out:?}");
        let mut c = Command::new("true");
        w.env(&mut c);
        AppHub {
            home: w.home(),
            envs: c
                .get_envs()
                .filter_map(|(k, v)| Some((k.to_string_lossy().into_owned(), v?.to_owned())))
                .collect(),
            ready,
        }
    }

    /// Settings › Hub › Stop (also what replaces a hub, and the end of the test).
    fn stop(self) {
        let mut c = Command::new(gateway());
        c.env_clear().envs(self.envs.iter().map(|(k, v)| (k, v)));
        let out = c
            .args(["hub-ctl", "stop", "--home"])
            .arg(&self.home)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stdout));
        std::mem::forget(self);
    }
}

impl Drop for AppHub {
    fn drop(&mut self) {
        let _ = Command::new(gateway())
            .args(["hub-ctl", "stop", "--home"])
            .arg(&self.home)
            .output();
    }
}

fn event<'a>(lines: &'a [Value], step: &str) -> Option<&'a Value> {
    lines.iter().find(|l| l["step"] == step)
}

#[test]
fn add_a_machine_over_ssh_update_it_remove_it_and_restart() {
    let w = World::new();
    let hub = AppHub::start(&w);
    let gateway_id = hub.ready["gateway_id"].as_str().unwrap().to_owned();
    // The socket is private; there is no TCP port.
    let run = std::fs::metadata(w.home().join("run")).unwrap();
    assert_eq!(run.permissions().mode() & 0o777, 0o700);
    assert!(!w.home().join("hub/endpoints.json").exists());

    // Herdr is not running there yet: said plainly, nothing is added.
    let (ok, lines) = w.machines(&["add", "--target", "me@box"]);
    assert!(!ok);
    let e = lines.last().unwrap();
    assert_eq!(e["event"], "error");
    assert_eq!(e["code"], "herdr_not_installed", "{e}");
    assert!(
        e["remedy"]
            .as_str()
            .unwrap()
            .contains("herdr.dev/install.sh"),
        "{e}"
    );
    assert!(
        event(&lines, "upload").is_some(),
        "the gateway was copied first"
    );
    assert!(w.links().is_empty());

    // Herdr runs there (its default socket answers): the machine is added.
    let herdr_dir = w.remote_home().join(".config/herdr");
    std::fs::create_dir_all(&herdr_dir).unwrap();
    let _herdr = std::os::unix::net::UnixListener::bind(herdr_dir.join("herdr.sock")).unwrap();
    let (ok, lines) = w.machines(&["add", "--target", "me@box"]);
    assert!(ok, "{lines:?}");
    assert!(event(&lines, "connect").is_some());
    assert_eq!(
        event(&lines, "detect").unwrap()["uploaded"],
        false,
        "already up to date"
    );
    let done = lines.last().unwrap();
    assert_eq!(done["event"], "done", "{done}");
    assert_eq!(done["herdr"], "running");
    let id = done["machine"]["id"].as_str().unwrap().to_owned();
    assert_eq!(
        done["machine"]["label"], "me@box",
        "the name defaults to user@host"
    );
    assert_eq!(done["hub_key"], format!("static:{id}"));
    let gw = w.remote_dir().join("yahui-gateway");
    assert!(gw.is_file());
    assert_eq!(
        std::fs::metadata(w.remote_dir())
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o700
    );
    // Online through the hub (its bridge, the remote's source).
    let m = w.online(&id);
    let machine_id = m["link"]["machine_id"].as_str().unwrap().to_owned();

    // The same machine twice is refused.
    let (ok, e) = w.last(&["add", "--target", "me@box"]);
    assert!(!ok);
    assert_eq!(e["code"], "already_added");

    // Rename.
    let (ok, _) = w.last(&["rename", "--id", &id, "--label", "Box"]);
    assert!(ok);
    wait("renamed", || {
        w.links().into_iter().find(|m| m["link"]["label"] == "Box")
    });

    // An outdated gateway there: the next connection replaces it and
    // restarts only Yahui's own process.
    std::fs::rename(&gw, w.remote_dir().join("real-gateway")).unwrap();
    std::fs::write(&gw, "#!/bin/sh\necho 'yahui-gateway 0.0.0 (old)'\n").unwrap();
    std::fs::set_permissions(&gw, std::fs::Permissions::from_mode(0o755)).unwrap();
    w.stop_remote_source(); // the link drops; the bridge comes back
    wait("updated", || {
        let prev = std::fs::read_to_string(w.remote_dir().join("yahui-gateway.prev")).ok()?;
        prev.contains("0.0.0 (old)").then_some(())
    });
    let m = w.online(&id);
    assert_eq!(
        m["link"]["machine_id"],
        machine_id.as_str(),
        "same machine identity"
    );
    let v = Command::new(&gw).arg("--version").output().unwrap();
    let cur = Command::new(gateway()).arg("--version").output().unwrap();
    assert_eq!(
        v.stdout, cur.stdout,
        "the remote runs this build's gateway now"
    );
    let log = std::fs::read_to_string(w.home().join("logs/hub.log")).unwrap();
    assert!(
        log.contains("yahui-status: updating"),
        "the hub heard the update"
    );

    // Restart: the hub is stopped (Settings › Hub); a new one has the same
    // identity and the machine comes back with the same id.
    hub.stop();
    assert!(!w.home().join("run/hub.sock").exists());
    let hub = AppHub::start(&w);
    assert_eq!(hub.ready["gateway_id"], gateway_id.as_str());
    let m = w.online(&id);
    assert_eq!(m["link"]["machine_id"], machine_id.as_str());
    assert_eq!(m["machine"]["label"], "Box");

    // Remove, keeping the remote files (the default): Yahui's process there stops.
    let (ok, r) = w.last(&["remove", "--id", &id]);
    assert!(ok, "{r}");
    assert_eq!(r["remote_files"], "kept", "{r}");
    assert!(r["message"].as_str().unwrap().contains("~/.yahui"), "{r}");
    assert!(gw.is_file());
    wait("link closed", || w.links().is_empty().then_some(()));
    wait("remote source stopped", || {
        let o = Command::new(gateway())
            .args(["stop", "--state-dir"])
            .arg(w.remote_dir().join("state"))
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout)
            .contains("\"stopped\":false")
            .then_some(())
    });

    // Add again and remove with the remote files.
    let (ok, done) = w.last(&["add", "--target", "me@box", "--label", "Again"]);
    assert!(ok, "{done}");
    let id2 = done["machine"]["id"].as_str().unwrap().to_owned();
    w.online(&id2);
    std::fs::remove_file(w.remote_dir().join("real-gateway")).unwrap();
    let (ok, r) = w.last(&["remove", "--id", &id2, "--delete-remote-files"]);
    assert!(ok, "{r}");
    assert_eq!(r["remote_files"], "deleted", "{r}");
    assert!(!w.remote_dir().exists());
    hub.stop();
}

#[test]
fn ssh_that_needs_the_user_says_what_to_run() {
    let w = World::new();
    for (target, code, remedy) in [
        ("me@denied", "auth", "ssh-copy-id me@denied"),
        ("me@newhost", "host_key_unknown", "ssh me@newhost"),
        ("me@nowhere", "unknown_host", "~/.ssh/config"),
    ] {
        let (ok, e) = w.last(&["add", "--target", target]);
        assert!(!ok);
        assert_eq!(e["code"], code, "{e}");
        assert!(e["remedy"].as_str().unwrap().contains(remedy), "{e}");
    }
    let (ok, e) = w.last(&["add", "--target=-oProxyCommand=evil"]);
    assert!(!ok);
    assert_eq!(e["code"], "bad_target");
    assert!(!w.home().join("machines.json").exists() || w.links().is_empty());
}

#[test]
fn this_mac_needs_its_herdr_running_and_stops_with_the_hub() {
    let w = World::new();
    let (ok, e) = w.last(&["add-local"]);
    assert!(!ok);
    assert!(
        e["code"] == "herdr_not_installed" || e["code"] == "herdr_not_running",
        "{e}"
    );
    // The user's Herdr (default session) answers: added, first in the list.
    let herdr_dir = w.root().join("mac-home/.config/herdr");
    std::fs::create_dir_all(&herdr_dir).unwrap();
    let _herdr = std::os::unix::net::UnixListener::bind(herdr_dir.join("herdr.sock")).unwrap();
    let (ok, done) = w.last(&["add-local"]);
    assert!(ok, "{done}");
    assert_eq!(done["machine"]["label"], "This Mac");
    assert_eq!(done["hub_key"], "static:this-mac");
    let (ok, e) = w.last(&["add-local"]);
    assert!(!ok);
    assert_eq!(e["code"], "already_added");
    let hub = AppHub::start(&w);
    // Its link exists (a real Herdr would bring it online; here the source
    // finds a socket that speaks no Herdr).
    wait("this Mac listed", || {
        w.links()
            .into_iter()
            .find(|m| m["link"]["key"] == "static:this-mac")
    });
    // A second hub for the same home is refused.
    let mut c = Command::new(gateway());
    w.env(&mut c);
    let out = c
        .arg("app-hub")
        .arg("--home")
        .arg(w.home())
        .stdin(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(3));
    assert!(String::from_utf8_lossy(&out.stdout).contains("already_running"));
    hub.stop();
    let (ok, r) = w.last(&["remove", "--id", "this-mac"]);
    assert!(ok, "{r}");
    let _ = std::io::stdout().flush();
}

/// The system's host name (`gethostname`).
fn host_name() -> String {
    let mut buf = [0u8; 256];
    // SAFETY: buf is writable for its length.
    assert_eq!(
        unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) },
        0
    );
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    String::from_utf8_lossy(&buf[..end]).into_owned()
}

/// The names the Mac's Herdr gives the machines, in the list a device
/// watches (`herdr_name`): This Mac's is its host name as herdr-core names
/// a machine; an ssh machine's is the label Herdr saved for its target in
/// the default session (Herdr's saved machines in the test HOME), and a
/// rename there is followed.
#[test]
fn machines_are_named_as_the_macs_herdr_names_them() {
    let w = World::new();
    let saved = w
        .root()
        .join("mac-home/.local/state/herdr/client/endpoints.json");
    std::fs::create_dir_all(saved.parent().unwrap()).unwrap();
    let save = |label: &str| {
        let file = json!({"version": 1, "ssh": [
            {"id": "p1", "label": label, "target": "me@box", "session": "default", "enabled": true},
            {"id": "p2", "label": "box/agents", "target": "me@box", "session": "agents", "enabled": true}
        ]});
        std::fs::write(&saved, file.to_string()).unwrap();
    };
    save("Box in Herdr");
    // This Mac's Herdr and the remote's answer on their default sockets.
    let mac_herdr = w.root().join("mac-home/.config/herdr");
    let remote_herdr = w.remote_home().join(".config/herdr");
    std::fs::create_dir_all(&mac_herdr).unwrap();
    std::fs::create_dir_all(&remote_herdr).unwrap();
    let _mac = std::os::unix::net::UnixListener::bind(mac_herdr.join("herdr.sock")).unwrap();
    let _remote = std::os::unix::net::UnixListener::bind(remote_herdr.join("herdr.sock")).unwrap();
    let (ok, done) = w.last(&["add-local"]);
    assert!(ok, "{done}");
    let hub = AppHub::start(&w);
    let (ok, done) = w.last(&["add", "--target", "me@box"]);
    assert!(ok, "{done}");
    let box_key = done["hub_key"].as_str().unwrap().to_owned();

    // The list a device watches, on the hub's own socket.
    let rt = tokio::runtime::Runtime::new().unwrap();
    let invite = Invite::local(
        hub.ready["gateway_id"].as_str().unwrap(),
        Path::new(hub.ready["socket"].as_str().unwrap()),
    );
    let (conn, _) = rt
        .block_on(Connection::connect(&invite, &ConnectOptions::default()))
        .unwrap();
    // A link's `herdr_name`, listed or not reached yet.
    let herdr_name = |key: &str| -> Option<Value> {
        let r = rt
            .block_on(conn.request("machines.watch", json!({})))
            .ok()?;
        let s = &r["snapshot"];
        let listed = s["machines"].as_array().into_iter().flatten();
        let pending = s["unresolved"].as_array().into_iter().flatten();
        listed
            .chain(pending)
            .find(|m| m["hub_key"] == key)
            .map(|m| m["herdr_name"].clone())
    };
    let this_mac = yahui_hub::discovery::herdr_machine_name(&host_name());
    wait("This Mac named by its host name", || {
        (herdr_name("static:this-mac")? == this_mac.as_str()).then_some(())
    });
    wait("the ssh machine named by its Herdr profile", || {
        (herdr_name(&box_key)? == "Box in Herdr").then_some(())
    });

    // Renamed in Herdr: the list follows.
    save("Box renamed");
    wait("the Herdr rename", || {
        (herdr_name(&box_key)? == "Box renamed").then_some(())
    });
    drop(conn);
    hub.stop();
}
