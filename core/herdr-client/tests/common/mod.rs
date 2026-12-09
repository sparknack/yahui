//! A private Herdr server for integration tests: isolated HOME and XDG
//! directories in a short temp dir (Unix socket paths are length-limited),
//! started detached in its own session like `herdr` itself does
//! (`setsid herdr server`, upstream src/server/autodetect.rs).
#![allow(dead_code)]

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use herdr_client::{ApiClient, SessionSockets, ShellConnection, ShellOptions};

pub const SKIP: &str = "set HERDR_BIN to a herdr v0.9.5 binary to run";

pub fn herdr_bin() -> PathBuf {
    PathBuf::from(std::env::var("HERDR_BIN").expect(SKIP))
}

pub struct TestServer {
    pub dir: tempfile::TempDir,
    pub sockets: SessionSockets,
    child: Option<Child>,
}

impl TestServer {
    pub async fn start() -> Self {
        let dir = tempfile::Builder::new()
            .prefix("hc")
            .tempdir_in("/tmp")
            .expect("temp dir");
        let home = dir.path();
        for sub in [".config", ".state", ".data", ".cache", "run", "work"] {
            std::fs::create_dir_all(home.join(sub)).unwrap();
        }
        // A predictable, quiet shell.
        let rc = "PS1='$ '\nPROMPT_COMMAND=\nHISTFILE=/dev/null\nunset PROMPT_DIRTRIM\n";
        std::fs::write(home.join(".bashrc"), rc).unwrap();
        std::fs::write(home.join(".bash_profile"), ". ~/.bashrc\n").unwrap();
        let sockets = SessionSockets::for_session_with_env(None, |k| match k {
            "XDG_CONFIG_HOME" => Some(home.join(".config").display().to_string()),
            _ => None,
        })
        .unwrap();
        let mut server = Self {
            dir,
            sockets,
            child: None,
        };
        server.spawn().await;
        server
    }

    pub fn home(&self) -> &Path {
        self.dir.path()
    }

    /// A directory panes can start in.
    pub fn work(&self) -> PathBuf {
        self.dir.path().join("work")
    }

    fn command(&self) -> Command {
        let home = self.home();
        let mut cmd = Command::new(herdr_bin());
        cmd.arg("server")
            .current_dir(home)
            .env_clear()
            .env("HOME", home)
            .env(
                "USER",
                std::env::var("USER").unwrap_or_else(|_| "test".into()),
            )
            .env(
                "PATH",
                std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".into()),
            )
            .env("SHELL", "/bin/bash")
            .env("LANG", "C.UTF-8")
            .env("TERM", "xterm-256color")
            .env("XDG_CONFIG_HOME", home.join(".config"))
            .env("XDG_STATE_HOME", home.join(".state"))
            .env("XDG_DATA_HOME", home.join(".data"))
            .env("XDG_CACHE_HOME", home.join(".cache"))
            .env("XDG_RUNTIME_DIR", home.join("run"))
            .stdin(Stdio::null());
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(home.join("server.log"))
            .unwrap();
        cmd.stdout(log.try_clone().unwrap()).stderr(log);
        // SAFETY: setsid is async-signal-safe and touches no Rust state.
        unsafe {
            cmd.pre_exec(|| {
                if libc::setsid() < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        cmd
    }

    async fn spawn(&mut self) {
        let child = self.command().spawn().expect("spawn herdr server");
        self.child = Some(child);
        let api = self.api();
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            if api.ping().await.is_ok() && self.sockets.client.exists() {
                return;
            }
            if let Some(status) = self.child.as_mut().unwrap().try_wait().unwrap() {
                panic!("herdr server exited early: {status}; log:\n{}", self.log());
            }
            assert!(
                Instant::now() < deadline,
                "herdr server did not start; log:\n{}",
                self.log()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    pub fn log(&self) -> String {
        std::fs::read_to_string(self.home().join("server.log")).unwrap_or_default()
    }

    pub fn api(&self) -> ApiClient {
        ApiClient::new(&self.sockets.api).with_timeout(Duration::from_secs(10))
    }

    pub async fn shell(&self, cols: u16, rows: u16) -> ShellConnection {
        self.shell_with(ShellOptions {
            cols,
            rows,
            ..ShellOptions::default()
        })
        .await
    }

    pub async fn shell_with(&self, options: ShellOptions) -> ShellConnection {
        ShellConnection::connect(&self.sockets.client, options)
            .await
            .expect("client shell connect")
    }

    /// Stops the server through the API and waits for the process to exit.
    pub async fn stop(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        let _ = self.api().server_stop().await;
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            if Instant::now() > deadline {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Stops and starts the server again on the same state directory.
    pub async fn restart(&mut self) {
        self.stop().await;
        self.spawn().await;
    }
}

impl Drop for TestServer {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Best effort graceful stop so pane shells exit with the server.
            let api = self.sockets.api.clone();
            let _ = std::thread::spawn(move || {
                use std::io::{BufRead, Write};
                if let Ok(mut s) = std::os::unix::net::UnixStream::connect(api) {
                    let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                    let _ = s
                        .write_all(b"{\"id\":\"stop\",\"method\":\"server.stop\",\"params\":{}}\n");
                    let mut line = String::new();
                    let _ = std::io::BufReader::new(s).read_line(&mut line);
                }
            })
            .join();
            let deadline = Instant::now() + Duration::from_secs(10);
            while Instant::now() < deadline {
                if child.try_wait().ok().flatten().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// Polls an async condition until it returns `Some` or the timeout expires.
pub async fn eventually<T, F, Fut>(timeout: Duration, what: &str, mut f: F) -> T
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = Option<T>>,
{
    let deadline = Instant::now() + timeout;
    loop {
        if let Some(v) = f().await {
            return v;
        }
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Feeds an ANSI frame to a fresh VT parser of the frame's size.
pub fn screen(frame: &herdr_client::PaneFrame) -> vt100::Parser {
    let mut parser = vt100::Parser::new(frame.rows, frame.cols, 0);
    parser.process(&frame.ansi);
    parser
}

pub fn screen_text(frame: &herdr_client::PaneFrame) -> String {
    screen(frame).screen().contents()
}
