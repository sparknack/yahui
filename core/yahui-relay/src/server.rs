//! The test relay (feature `test-server`): the self-hosted relay
//! ([`crate::serve`]) in process, or, with `YAHUI_TEST_RELAY_SERVE` set to
//! a `yahui-gateway` executable, `yahui-gateway relay serve` as an external
//! process (the same test matrix against the shipped server). Either way it
//! records the binary messages it forwards, so tests can check that it only
//! ever sees TLS records, can change its accepted hashes (a rotation; the
//! external server through its credentials file) and stop (a restart).

use crate::serve;
use std::io::{BufRead, BufReader, Read};
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// What the relay saw (tests).
#[derive(Default)]
pub struct Seen {
    /// Every binary message forwarded, in order (bounded to 64 MiB).
    pub frames: Vec<Vec<u8>>,
    pub bytes: usize,
    pub refused: usize,
    pub connections: usize,
    /// Credentials files applied (the external server).
    pub reloads: usize,
}

impl Seen {
    fn frame(&mut self, b: &[u8]) {
        if self.bytes < 64 << 20 {
            self.bytes += b.len();
            self.frames.push(b.to_vec());
        }
    }
}

struct Recorder(Arc<Mutex<Seen>>);

impl serve::Observer for Recorder {
    fn frame(&self, b: &[u8]) {
        self.0.lock().unwrap().frame(b);
    }
    fn refused(&self) {
        self.0.lock().unwrap().refused += 1;
    }
    fn connection(&self) {
        self.0.lock().unwrap().connections += 1;
    }
    fn credentials(&self, _n: usize) {
        self.0.lock().unwrap().reloads += 1;
    }
}

enum Inner {
    InProcess {
        server: serve::Server,
        creds: Arc<serve::Credentials>,
    },
    External {
        child: Mutex<std::process::Child>,
        dir: PathBuf,
        /// How far the record file has been read.
        offset: Mutex<u64>,
    },
}

pub struct TestRelay {
    pub addr: SocketAddr,
    seen: Arc<Mutex<Seen>>,
    inner: Inner,
}

fn hashes_of(hex: &[String]) -> Vec<[u8; 32]> {
    hex.iter()
        .filter_map(|h| serve::parse_credentials(h).ok())
        .flatten()
        .collect()
}

/// The external server refuses to start without a hash: an unused one
/// stands for "none".
fn credentials_text(hashes: &[String]) -> String {
    if hashes.is_empty() {
        crate::client::token_sha256(&crate::client::new_token()) + "\n"
    } else {
        hashes.join("\n") + "\n"
    }
}

impl TestRelay {
    /// Starts on `addr` (port 0: any) accepting credentials whose SHA-256
    /// is in `hashes`.
    pub async fn start(addr: SocketAddr, hashes: Vec<String>) -> std::io::Result<TestRelay> {
        match std::env::var_os("YAHUI_TEST_RELAY_SERVE").filter(|v| !v.is_empty()) {
            Some(exe) => Self::external(PathBuf::from(exe), addr, hashes).await,
            None => Self::in_process(addr, hashes).await,
        }
    }

    async fn in_process(addr: SocketAddr, hashes: Vec<String>) -> std::io::Result<TestRelay> {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let creds = serve::Credentials::new(hashes_of(&hashes));
        let server = serve::Server::start(
            serve::Config {
                listen: addr,
                tls: None,
                trust_proxy: false,
                limits: serve::Limits::default(),
                version: "test".into(),
                observer: Some(Arc::new(Recorder(seen.clone()))),
                refusal_message: None,
            },
            creds.clone(),
        )
        .await?;
        Ok(TestRelay {
            addr: server.addr,
            seen,
            inner: Inner::InProcess { server, creds },
        })
    }

    async fn external(
        exe: PathBuf,
        addr: SocketAddr,
        hashes: Vec<String>,
    ) -> std::io::Result<TestRelay> {
        let dir = std::env::temp_dir().join(format!(
            "yahui-relay-serve-{}",
            crate::client::new_relay_id()
        ));
        std::fs::create_dir_all(&dir)?;
        let creds = dir.join("credentials");
        write_private(&creds, credentials_text(&hashes).as_bytes())?;
        let mut child = std::process::Command::new(exe)
            .args([
                "relay",
                "serve",
                "--listen",
                &addr.to_string(),
                "--credentials-file",
            ])
            .arg(&creds)
            .arg("--test-record")
            .arg(dir.join("record"))
            .args(["--reload-interval-ms", "100", "--log-level", "debug"])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::fs::File::create(dir.join("serve.log"))?)
            .spawn()?;
        let out = child.stdout.take().expect("piped");
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut line = String::new();
            let _ = BufReader::new(out).read_line(&mut line);
            let _ = tx.send(line);
        });
        let line = tokio::task::spawn_blocking(move || rx.recv_timeout(Duration::from_secs(20)))
            .await
            .ok()
            .and_then(Result::ok)
            .unwrap_or_default();
        let v: serde_json::Value = serde_json::from_str(&line).unwrap_or_default();
        let Some(addr) = v["addr"].as_str().and_then(|a| a.parse().ok()) else {
            let _ = child.kill();
            let _ = child.wait();
            let log = std::fs::read_to_string(dir.join("serve.log")).unwrap_or_default();
            let _ = std::fs::remove_dir_all(&dir);
            return Err(std::io::Error::other(format!(
                "relay serve did not start: {}",
                log.lines().last().unwrap_or("")
            )));
        };
        let r = TestRelay {
            addr,
            seen: Arc::default(),
            inner: Inner::External {
                child: Mutex::new(child),
                dir,
                offset: Mutex::new(0),
            },
        };
        Ok(r)
    }

    pub fn url(&self) -> String {
        format!("http://{}", self.addr)
    }

    /// Whether this is `relay serve` in another process.
    pub fn is_external(&self) -> bool {
        matches!(self.inner, Inner::External { .. })
    }

    /// What the relay saw so far.
    pub fn seen(&self) -> MutexGuard<'_, Seen> {
        self.sync();
        self.seen.lock().unwrap()
    }

    /// Reads the external server's new records.
    fn sync(&self) {
        let Inner::External { dir, offset, .. } = &self.inner else {
            return;
        };
        let mut off = offset.lock().unwrap();
        let Ok(mut f) = std::fs::File::open(dir.join("record")) else {
            return;
        };
        let mut buf = Vec::new();
        use std::io::Seek;
        if f.seek(std::io::SeekFrom::Start(*off)).is_err() || f.read_to_end(&mut buf).is_err() {
            return;
        }
        let mut seen = self.seen.lock().unwrap();
        let mut i = 0;
        while i < buf.len() {
            match buf[i] {
                b'F' => {
                    if i + 5 > buf.len() {
                        break;
                    }
                    let n = u32::from_be_bytes(buf[i + 1..i + 5].try_into().unwrap()) as usize;
                    if i + 5 + n > buf.len() {
                        break; // being written
                    }
                    seen.frame(&buf[i + 5..i + 5 + n]);
                    i += 5 + n;
                }
                t => {
                    match t {
                        b'R' => seen.refused += 1,
                        b'C' => seen.connections += 1,
                        b'H' => seen.reloads += 1,
                        _ => {}
                    }
                    i += 1;
                }
            }
        }
        *off += i as u64;
    }

    /// Replaces the accepted credential hashes (a rotation). The external
    /// server gets a new credentials file and SIGHUP; this returns once it
    /// has applied it.
    pub fn set_hashes(&self, hashes: Vec<String>) {
        match &self.inner {
            Inner::InProcess { creds, .. } => creds.set(hashes_of(&hashes)),
            Inner::External { .. } => self.write_credentials(&credentials_text(&hashes)),
        }
    }

    /// Replaces the credentials by a users file (several users, see
    /// [`serve::UsersFile`]); returns once the relay has applied it.
    pub fn set_users_file(&self, text: &str) {
        match &self.inner {
            Inner::InProcess { creds, .. } => {
                creds.set_users(serve::UsersFile::parse(text).expect("a users file").users)
            }
            Inner::External { .. } => self.write_credentials(text),
        }
    }

    fn write_credentials(&self, text: &str) {
        match &self.inner {
            Inner::InProcess { .. } => unreachable!(),
            Inner::External { child, dir, .. } => {
                let before = self.seen().reloads;
                let tmp = dir.join("credentials.tmp");
                write_private(&tmp, text.as_bytes()).unwrap();
                std::fs::rename(&tmp, dir.join("credentials")).unwrap();
                #[cfg(unix)]
                send_signal(child.lock().unwrap().id(), "HUP");
                let deadline = Instant::now() + Duration::from_secs(10);
                while self.seen().reloads == before {
                    assert!(Instant::now() < deadline, "relay serve did not reload");
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        }
    }

    /// Stops listening and drops every connection (a relay restart).
    pub fn stop(&self) {
        match &self.inner {
            Inner::InProcess { server, .. } => server.abort(),
            Inner::External { child, .. } => {
                let mut c = child.lock().unwrap();
                let _ = c.kill();
                let _ = c.wait();
            }
        }
    }
}

/// Sends a signal by name with `kill` (no libc dependency here).
#[cfg(unix)]
fn send_signal(pid: u32, sig: &str) {
    let _ = std::process::Command::new("kill")
        .arg(format!("-{sig}"))
        .arg(pid.to_string())
        .status();
}

fn write_private(p: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(p)?.write_all(data)
}

impl Drop for TestRelay {
    fn drop(&mut self) {
        self.stop();
        if let Inner::External { dir, .. } = &self.inner {
            if std::thread::panicking() {
                eprintln!(
                    "===== relay serve log =====\n{}",
                    std::fs::read_to_string(dir.join("serve.log")).unwrap_or_default()
                );
            }
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}
