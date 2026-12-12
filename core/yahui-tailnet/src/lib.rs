//! The device's own Tailscale node (docs/02-gateway/02.09-device-tailnet.md):
//! the safe interface to the C functions of the Go wrapper in `go/`
//! (`include/yahui_tailnet.h`). One node per process; it only dials.
//!
//! - [`available`]: this build has the node (feature `embedded`).
//! - [`start`], [`stop`], [`login`], [`logout`], [`wake`]: its life. The
//!   calls that can block (`start`, `login`, `logout`: up to 20 s) are
//!   awaited and run on a thread of their own.
//! - [`status`], [`wait`], [`next_status`]: its state; every change bumps
//!   the status's `seq`.
//! - [`dial`]: a byte stream to a peer of the tailnet (`host:port`), one
//!   end of a socket pair whose other end the node copies to its TCP
//!   connection.
//!
//! Without `embedded` nothing references Go: [`available`] is false,
//! [`start`], [`login`] and [`logout`] fail, the status is `off` and
//! [`dial`] fails with `not_available`.

use serde_json::Value;
use std::ffi::CString;
use std::io;
use std::os::fd::OwnedFd;
use std::time::{Duration, Instant};

/// What a call fails with when this build has no node.
pub const NOT_AVAILABLE: &str = "not_available";

/// The node's state (the design's table "The node's life").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum State {
    /// Not turned on, or stopped.
    #[default]
    Off,
    /// Started; no answer from the control server yet.
    Starting,
    /// Waits for the user to sign in at [`Status::auth_url`].
    NeedsLogin,
    /// Signed in; the tailnet's admin must approve the device.
    NeedsApproval,
    /// In the tailnet: dials.
    Running,
}

impl State {
    pub fn as_str(self) -> &'static str {
        match self {
            State::Off => "off",
            State::Starting => "starting",
            State::NeedsLogin => "needs_login",
            State::NeedsApproval => "needs_approval",
            State::Running => "running",
        }
    }

    /// The state a word names; a missing or unknown word is `starting`
    /// (neither waiting for the user nor dialling).
    pub fn from_word(word: &str) -> State {
        match word {
            "off" => State::Off,
            "needs_login" => State::NeedsLogin,
            "needs_approval" => State::NeedsApproval,
            "running" => State::Running,
            _ => State::Starting,
        }
    }
}

/// The node's status as `yt_status` gives it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Status {
    /// Bumped on every change ([`wait`]).
    pub seq: i64,
    pub state: State,
    /// The sign-in URL while [`State::NeedsLogin`].
    pub auth_url: String,
    /// The tailnet's name, the node's name and its addresses while running.
    pub tailnet: String,
    pub name: String,
    pub addresses: Vec<String>,
    /// When the node key expires (RFC 3339); none when it does not or is
    /// not known (an empty string).
    pub key_expiry: Option<String>,
    /// The node's own last failure (not a dial's); empty when none.
    pub error: String,
}

impl Status {
    /// The status from its JSON, read field by field: `seq` whenever it is
    /// a number, the state through [`State::from_word`], a missing or
    /// mistyped field as empty. Only a document that is not JSON gives
    /// `off` with `seq` 0 and the reason in `error`.
    pub fn parse(json: &str) -> Status {
        let v: Value = match serde_json::from_str(json) {
            Ok(v) => v,
            Err(e) => {
                return Status {
                    error: format!("unreadable node status: {e}"),
                    ..Status::default()
                }
            }
        };
        let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or_default();
        let addresses = v.get("addresses").and_then(Value::as_array);
        Status {
            seq: v.get("seq").and_then(Value::as_i64).unwrap_or(0),
            state: State::from_word(text("state")),
            auth_url: text("auth_url").into(),
            tailnet: text("tailnet").into(),
            name: text("name").into(),
            addresses: addresses
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            key_expiry: Some(text("key_expiry"))
                .filter(|s| !s.is_empty())
                .map(str::to_owned),
            error: text("error").into(),
        }
    }
}

/// A failed call of the node (`start`, `login`, `logout`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(pub String);

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}

fn c_string(what: &str, s: &str) -> Result<CString, Error> {
    CString::new(s).map_err(|_| Error(format!("{what} contains a NUL byte")))
}

/// A timeout as the C interface takes it (milliseconds, saturating).
fn millis(d: Duration) -> i32 {
    d.as_millis().min(i32::MAX as u128) as i32
}

/// Whether this build has the node.
pub fn available() -> bool {
    cfg!(feature = "embedded")
}

/// Runs a blocking call of the node on a thread of its own and awaits it
/// from any executor (the app's: no tokio context needed). The thread ends
/// with the call, also when the caller stopped waiting. Fails when no
/// thread can be made or the call panicked.
async fn on_own_thread<T: Send + 'static>(
    call: impl FnOnce() -> T + Send + 'static,
) -> io::Result<T> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("yahui-tailnet".into())
        .spawn(move || {
            let _ = tx.send(call());
        })?;
    rx.await
        .map_err(|_| io::Error::other("the node's call ended without an answer"))
}

/// The failure of a call whose thread could not be made.
fn no_thread(e: io::Error) -> Error {
    Error(format!("no thread for the node's call: {e}"))
}

/// Starts the node with its state in `dir` under `hostname`, against the
/// control server at `control_url` (empty: Tailscale's). Nothing happens
/// when it is already started.
pub async fn start(dir: &str, hostname: &str, control_url: &str) -> Result<(), Error> {
    let (dir, hostname, control_url) = (
        c_string("the state directory", dir)?,
        c_string("the host name", hostname)?,
        c_string("the control server URL", control_url)?,
    );
    on_own_thread(move || node::start(&dir, &hostname, &control_url))
        .await
        .map_err(no_thread)?
        .map_or(Ok(()), |m| Err(Error(m)))
}

/// Stops the node; returns at once (it is closed in the background). Its
/// identity stays in its directory.
pub fn stop() {
    node::stop()
}

/// The node's status now.
pub fn status() -> Status {
    node::status()
        .map(|j| Status::parse(&j))
        .unwrap_or_default()
}

/// Blocks until the status's `seq` differs from `seen`, or `timeout` has
/// passed; returns the `seq` then.
pub fn wait(seen: i64, timeout: Duration) -> i64 {
    node::wait(seen, millis(timeout))
}

/// The status once its `seq` differs from `seen`, or after `timeout` as it
/// is, waited for on a thread of its own (one per call; it ends with the
/// call, at the latest after `timeout`, also when the caller stopped
/// waiting). It never returns early with `seen` as its `seq`, so a caller
/// that passes back every `seq` it gets cannot spin, also on a status
/// without one (see [`next_change`]).
pub async fn next_status(seen: i64, timeout: Duration) -> Status {
    let call = move || next_change(seen, timeout, wait, status);
    match on_own_thread(call).await {
        Ok(s) => s,
        // No thread: wait here rather than return early (a caller in a
        // loop would spin).
        Err(_) => call(),
    }
}

/// [`next_status`] on this thread, over the node's `wait` and `status`. A
/// status whose `seq` is still `seen` although the node's own sequence is
/// another (a document without a readable `seq`) is not an answer: the
/// wait goes on from the node's sequence until it moves or the time is up.
fn next_change(
    seen: i64,
    timeout: Duration,
    wait: impl Fn(i64, Duration) -> i64,
    status: impl Fn() -> Status,
) -> Status {
    let deadline = Instant::now() + timeout;
    let now = wait(seen, timeout);
    let s = status();
    if s.seq != seen || now == seen || Instant::now() >= deadline {
        return s;
    }
    wait(now, deadline.saturating_duration_since(Instant::now()));
    status()
}

/// Asks for a new sign-in URL (it appears in the status).
pub async fn login() -> Result<(), Error> {
    on_own_thread(node::login)
        .await
        .map_err(no_thread)?
        .map_or(Ok(()), |m| Err(Error(m)))
}

/// Logs the node out of the tailnet; it returns to `needs_login`. Talks to
/// the control server (up to 20 s).
pub async fn logout() -> Result<(), Error> {
    on_own_thread(node::logout)
        .await
        .map_err(no_thread)?
        .map_or(Ok(()), |m| Err(Error(m)))
}

/// Tells the node to rebind its sockets and look at the links again (back
/// from the background, a network change); it replaces itself when it does
/// not recover.
pub fn wake() {
    node::wake()
}

/// A byte stream to `addr` (`host:port`; names are resolved by the node)
/// within `timeout`. Fails with `not_a_peer` for an address outside the
/// tailnet, `not_running` while the node is not running, `not_available`
/// without the node.
pub async fn dial(addr: &str, timeout: Duration) -> io::Result<tokio::net::UnixStream> {
    let addr = CString::new(addr)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "address contains a NUL byte"))?;
    // The C interface takes a positive timeout.
    let ms = millis(timeout).max(1);
    adopt(move || node::dial(&addr, ms)).await
}

/// Runs a blocking dial on a blocking thread and hands its socket to
/// tokio. Until then the socket belongs to that thread: when this future is
/// dropped first, the socket is closed as soon as the call returns.
async fn adopt(
    dial: impl FnOnce() -> io::Result<OwnedFd> + Send + 'static,
) -> io::Result<tokio::net::UnixStream> {
    let fd = tokio::task::spawn_blocking(dial)
        .await
        .map_err(io::Error::other)??;
    let s = std::os::unix::net::UnixStream::from(fd);
    s.set_nonblocking(true)?;
    tokio::net::UnixStream::from_std(s)
}

/// The Go wrapper's C functions.
#[cfg(feature = "embedded")]
mod node {
    use std::ffi::{c_char, c_int, CStr};
    use std::io;
    use std::os::fd::{FromRawFd, OwnedFd};

    extern "C" {
        fn yt_start(
            dir: *const c_char,
            hostname: *const c_char,
            control_url: *const c_char,
        ) -> *mut c_char;
        fn yt_stop();
        fn yt_status() -> *mut c_char;
        fn yt_wait(seen: i64, timeout_ms: i32) -> i64;
        fn yt_login() -> *mut c_char;
        fn yt_logout() -> *mut c_char;
        fn yt_dial(addr: *const c_char, timeout_ms: i32, fd: *mut c_int) -> *mut c_char;
        fn yt_wake();
        fn yt_free(p: *mut c_char);
    }

    /// A returned string (an error, or the status), released.
    fn take(p: *mut c_char) -> Option<String> {
        if p.is_null() {
            return None;
        }
        // SAFETY: a non-null result is a NUL-terminated string the wrapper
        // allocated; it is read once and released with `yt_free`.
        let s = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
        unsafe { yt_free(p) };
        Some(s)
    }

    pub fn start(dir: &CStr, hostname: &CStr, control_url: &CStr) -> Option<String> {
        // SAFETY: valid NUL-terminated strings for the call's duration.
        take(unsafe { yt_start(dir.as_ptr(), hostname.as_ptr(), control_url.as_ptr()) })
    }

    pub fn stop() {
        unsafe { yt_stop() }
    }

    pub fn status() -> Option<String> {
        take(unsafe { yt_status() })
    }

    pub fn wait(seen: i64, timeout_ms: i32) -> i64 {
        unsafe { yt_wait(seen, timeout_ms) }
    }

    pub fn login() -> Option<String> {
        take(unsafe { yt_login() })
    }

    pub fn logout() -> Option<String> {
        take(unsafe { yt_logout() })
    }

    pub fn wake() {
        unsafe { yt_wake() }
    }

    pub fn dial(addr: &CStr, timeout_ms: i32) -> io::Result<OwnedFd> {
        let mut fd: c_int = -1;
        // SAFETY: a valid string and a valid out pointer for the call.
        let err = take(unsafe { yt_dial(addr.as_ptr(), timeout_ms, &mut fd) });
        // SAFETY: a socket the wrapper returned belongs to the caller.
        let socket = (fd >= 0).then(|| unsafe { OwnedFd::from_raw_fd(fd) });
        match (err, socket) {
            (None, Some(s)) => Ok(s),
            (Some(m), _) => Err(io::Error::other(m)),
            (None, None) => Err(io::Error::other("the node returned no socket")),
        }
    }
}

/// No node in this build.
#[cfg(not(feature = "embedded"))]
mod node {
    use super::NOT_AVAILABLE;
    use std::ffi::CStr;
    use std::io;
    use std::os::fd::OwnedFd;
    use std::time::Duration;

    pub fn start(_dir: &CStr, _hostname: &CStr, _control_url: &CStr) -> Option<String> {
        Some(NOT_AVAILABLE.into())
    }

    pub fn stop() {}

    pub fn status() -> Option<String> {
        None
    }

    /// The status never changes from `seq` 0: as the node's wait, it
    /// returns at once for another `seen`, else after the timeout.
    pub fn wait(seen: i64, timeout_ms: i32) -> i64 {
        if seen == 0 {
            std::thread::sleep(Duration::from_millis(timeout_ms.max(0) as u64));
        }
        0
    }

    pub fn login() -> Option<String> {
        Some(NOT_AVAILABLE.into())
    }

    pub fn logout() -> Option<String> {
        Some(NOT_AVAILABLE.into())
    }

    pub fn wake() {}

    pub fn dial(_addr: &CStr, _timeout_ms: i32) -> io::Result<OwnedFd> {
        Err(io::Error::new(io::ErrorKind::Unsupported, NOT_AVAILABLE))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn the_status_reads_as_the_node_writes_it() {
        let s = Status::parse(
            r#"{ "seq": 12, "state": "running", "auth_url": "", "tailnet": "example.ts.net",
                 "name": "yahui-phone.example.ts.net", "addresses": ["100.64.0.7", "fd7a:115c:a1e0::7"],
                 "key_expiry": "2027-06-01T00:00:00Z", "error": "" }"#,
        );
        assert_eq!(
            s,
            Status {
                seq: 12,
                state: State::Running,
                auth_url: String::new(),
                tailnet: "example.ts.net".into(),
                name: "yahui-phone.example.ts.net".into(),
                addresses: vec!["100.64.0.7".into(), "fd7a:115c:a1e0::7".into()],
                key_expiry: Some("2027-06-01T00:00:00Z".into()),
                error: String::new(),
            }
        );
        let words = [
            ("off", State::Off),
            ("starting", State::Starting),
            ("needs_login", State::NeedsLogin),
            ("needs_approval", State::NeedsApproval),
            ("running", State::Running),
        ];
        for (word, state) in words {
            let s = Status::parse(&format!(r#"{{"seq": 1, "state": "{word}"}}"#));
            assert_eq!(s.state, state);
            assert_eq!(state.as_str(), word);
        }
    }

    #[test]
    fn a_sign_in_status_and_missing_or_empty_fields() {
        let s = Status::parse(
            r#"{"seq": 3, "state": "needs_login", "auth_url": "https://login.example.com/a/1",
                "key_expiry": "", "error": "key expired"}"#,
        );
        assert_eq!(s.state, State::NeedsLogin);
        assert_eq!(s.auth_url, "https://login.example.com/a/1");
        assert_eq!(s.key_expiry, None);
        assert!(s.addresses.is_empty() && s.tailnet.is_empty());
        assert_eq!(s.error, "key expired");
        assert_eq!(
            Status::parse(r#"{"seq": 4, "key_expiry": null}"#).key_expiry,
            None
        );
    }

    /// What is not fully understood keeps what is: the sequence, an
    /// unknown state word as `starting`, mistyped fields as empty.
    #[test]
    fn a_status_partly_understood_keeps_its_sequence() {
        let s = Status::parse(
            r#"{"seq": 7, "state": "sleeping", "tailnet": 3, "addresses": ["100.64.0.7", 1]}"#,
        );
        assert_eq!(
            s,
            Status {
                seq: 7,
                state: State::Starting,
                addresses: vec!["100.64.0.7".into()],
                ..Status::default()
            }
        );
        for doc in ["{}", r#"{"seq": "7"}"#, "[]", "42"] {
            let s = Status::parse(doc);
            assert_eq!((s.seq, s.state), (0, State::Starting), "{doc}");
            assert!(s.error.is_empty(), "{doc}");
        }
    }

    #[test]
    fn a_document_that_is_not_json_is_off_with_the_reason() {
        for bad in ["", "not json", r#"{"seq": 1"#] {
            let s = Status::parse(bad);
            assert_eq!((s.seq, s.state), (0, State::Off), "{bad}");
            assert!(
                s.error.starts_with("unreadable node status"),
                "{bad}: {}",
                s.error
            );
        }
    }

    /// The node's status and its sequence played here: `wait` behaves as
    /// `yt_wait`, `status` gives the status with `seq` (or 0 for a
    /// document without one).
    struct Played {
        now: std::sync::Mutex<(i64, State)>,
        moved: std::sync::Condvar,
        has_seq: bool,
    }

    impl Played {
        fn new(seq: i64, has_seq: bool) -> std::sync::Arc<Played> {
            std::sync::Arc::new(Played {
                now: std::sync::Mutex::new((seq, State::Running)),
                moved: std::sync::Condvar::new(),
                has_seq,
            })
        }

        fn set(&self, state: State) {
            let mut now = self.now.lock().unwrap();
            *now = (now.0 + 1, state);
            self.moved.notify_all();
        }

        fn wait(&self, seen: i64, d: Duration) -> i64 {
            let now = self.now.lock().unwrap();
            let (now, _) = self
                .moved
                .wait_timeout_while(now, d, |n| n.0 == seen)
                .unwrap();
            now.0
        }

        fn status(&self) -> Status {
            let (seq, state) = *self.now.lock().unwrap();
            Status {
                seq: if self.has_seq { seq } else { 0 },
                state,
                ..Status::default()
            }
        }

        /// [`next_change`] on this node, and how long it took.
        fn next(self: &std::sync::Arc<Self>, seen: i64, timeout: Duration) -> (Status, Duration) {
            let t0 = Instant::now();
            let (a, b) = (self.clone(), self.clone());
            let s = next_change(seen, timeout, move |s, d| a.wait(s, d), move || b.status());
            (s, t0.elapsed())
        }
    }

    /// A change, such as the node stopping, answers a waiter at once.
    #[test]
    fn a_waiter_hears_the_node_stop_at_once() {
        let node = Played::new(3, true);
        let n = node.clone();
        let stopper = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            n.set(State::Off);
        });
        let (s, took) = node.next(3, Duration::from_secs(20));
        stopper.join().unwrap();
        assert_eq!((s.seq, s.state), (4, State::Off));
        assert!(took < Duration::from_secs(5), "{took:?}");
        // Another sequence than the node's: at once.
        let (s, took) = node.next(1, Duration::from_secs(20));
        assert_eq!(s.seq, 4);
        assert!(took < Duration::from_secs(1), "{took:?}");
    }

    /// A status without a sequence (0) is waited on as the node's own
    /// sequence: a caller passing back 0 waits for the next change or the
    /// full time, it does not get the same status again at once.
    #[test]
    fn a_status_without_a_sequence_does_not_answer_at_once() {
        let node = Played::new(5, false);
        let (s, took) = node.next(0, Duration::from_millis(300));
        assert_eq!(s.seq, 0);
        assert!(took >= Duration::from_millis(300), "{took:?}");
        let n = node.clone();
        let changer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(50));
            n.set(State::NeedsLogin);
        });
        let (s, took) = node.next(0, Duration::from_secs(20));
        changer.join().unwrap();
        assert_eq!(s.state, State::NeedsLogin);
        assert!(
            took >= Duration::from_millis(50) && took < Duration::from_secs(5),
            "{took:?}"
        );
    }

    /// A call whose caller stopped waiting still ends: its thread is not
    /// left behind.
    #[tokio::test]
    async fn a_call_given_up_on_still_ends() {
        let (done_tx, done_rx) = std::sync::mpsc::channel();
        let call = on_own_thread(move || {
            std::thread::sleep(Duration::from_millis(100));
            done_tx.send(()).unwrap();
        });
        assert!(tokio::time::timeout(Duration::from_millis(10), call)
            .await
            .is_err());
        done_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    }

    /// Without the feature: nothing to start, the status is `off`, a dial
    /// fails with `not_available`, and waiting behaves as the node's wait
    /// on a status that never changes.
    #[cfg(not(feature = "embedded"))]
    #[tokio::test]
    async fn without_the_node_nothing_runs() {
        assert!(!available());
        assert_eq!(
            start("/Users/example/tailnet", "yahui-phone", "")
                .await
                .unwrap_err()
                .0,
            NOT_AVAILABLE
        );
        assert_eq!(login().await.unwrap_err().0, NOT_AVAILABLE);
        assert_eq!(logout().await.unwrap_err().0, NOT_AVAILABLE);
        stop();
        wake();
        assert_eq!(status(), Status::default());
        assert_eq!(status().state, State::Off);
        let e = dial("100.64.0.7:7443", Duration::from_secs(1))
            .await
            .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::Unsupported);
        assert_eq!(e.to_string(), NOT_AVAILABLE);
        let t0 = std::time::Instant::now();
        assert_eq!(wait(5, Duration::from_secs(10)), 0);
        assert!(t0.elapsed() < Duration::from_secs(1));
        assert_eq!(wait(0, Duration::from_millis(50)), 0);
        assert!(t0.elapsed() >= Duration::from_millis(50));
        assert_eq!(
            next_status(0, Duration::from_millis(10)).await,
            Status::default()
        );
    }

    /// The linked node, never started (no network): it reports `off`, its
    /// status reads, and a dial fails as not running without a socket.
    #[cfg(feature = "embedded")]
    #[tokio::test]
    async fn a_node_never_started_is_off_and_dials_nothing() {
        assert!(available());
        let s = status();
        assert_eq!(s.state, State::Off);
        assert!(s.error.is_empty(), "{s:?}");
        assert_eq!(wait(s.seq, Duration::from_millis(10)), s.seq);
        let t0 = Instant::now();
        assert_eq!(next_status(s.seq, Duration::from_millis(50)).await, s);
        assert!(t0.elapsed() >= Duration::from_millis(50));
        let e = dial("100.64.0.7:7443", Duration::ZERO).await.unwrap_err();
        assert_eq!(e.to_string(), "not_running");
        assert!(start("/Users/example/tailnet\0", "yahui-phone", "")
            .await
            .is_err());
        assert!(login().await.is_err() && logout().await.is_err());
    }

    /// A dial's socket reaches tokio as a stream.
    #[tokio::test]
    async fn a_dialled_socket_becomes_a_stream() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        let mut s = adopt(move || Ok(OwnedFd::from(ours))).await.unwrap();
        s.write_all(b"ping").await.unwrap();
        let mut got = [0u8; 4];
        theirs.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"ping");
        theirs.write_all(b"pong").unwrap();
        s.read_exact(&mut got).await.unwrap();
        assert_eq!(&got, b"pong");
        let e = adopt(|| Err(io::Error::other("not_a_peer")))
            .await
            .unwrap_err();
        assert_eq!(e.to_string(), "not_a_peer");
    }

    /// The caller gives up while the blocking call still runs: the socket
    /// it returns afterwards is closed, not leaked (its peer reads the end).
    #[tokio::test]
    async fn a_socket_returned_after_the_caller_gave_up_is_closed() {
        let (ours, mut theirs) = std::os::unix::net::UnixStream::pair().unwrap();
        // Before the other end can close: macOS refuses socket options on
        // a socket whose peer has gone.
        theirs
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let (returned_tx, returned_rx) = std::sync::mpsc::channel();
        let slow = move || {
            std::thread::sleep(Duration::from_millis(200));
            returned_tx.send(()).unwrap();
            Ok(OwnedFd::from(ours))
        };
        let gave_up = tokio::time::timeout(Duration::from_millis(20), adopt(slow)).await;
        assert!(gave_up.is_err(), "the dial was still running");
        returned_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let mut b = [0u8; 1];
        assert_eq!(theirs.read(&mut b).unwrap(), 0, "the socket was closed");
    }
}
