//! Services on the "machine" side of a forward (all on this computer's
//! loopback; the source connects to them as it would to a dev server) and
//! a raw HTTP client for the local side.
#![allow(dead_code)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

/// A tiny HTTP/1.1 server (one request per connection):
/// - `GET /big?n=N`: N bytes (counted in `big_written` as they are written);
/// - `POST /upload` (`?slow`: waits 1.5 s before reading the body):
///   reads `Content-Length` bytes and answers their count;
/// - anything else: `hello <path>`.
pub struct Http {
    pub port: u16,
    pub big_written: Arc<AtomicU64>,
    pub upload_read: Arc<AtomicU64>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Http {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn read_head(s: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    loop {
        let n = s.read(&mut tmp).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&buf[..i]).into_owned();
            return Some((head, buf[i + 4..].to_vec()));
        }
    }
}

fn header(head: &str, name: &str) -> Option<String> {
    head.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim()
            .eq_ignore_ascii_case(name)
            .then(|| v.trim().to_owned())
    })
}

impl Http {
    pub async fn start() -> Http {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let big_written = Arc::new(AtomicU64::new(0));
        let upload_read = Arc::new(AtomicU64::new(0));
        let (bw, ur) = (big_written.clone(), upload_read.clone());
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else {
                    return;
                };
                let (bw, ur) = (bw.clone(), ur.clone());
                tokio::spawn(async move {
                    let Some((head, rest)) = read_head(&mut s).await else {
                        return;
                    };
                    let line = head.lines().next().unwrap_or_default().to_owned();
                    let path = line.split(' ').nth(1).unwrap_or("/").to_owned();
                    if let Some(n) = path.strip_prefix("/big?n=") {
                        let n: u64 = n.parse().unwrap();
                        let h = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {n}\r\nConnection: close\r\n\r\n"
                        );
                        s.write_all(h.as_bytes()).await.unwrap();
                        let chunk = vec![b'x'; 64 * 1024];
                        let mut left = n;
                        while left > 0 {
                            let k = left.min(chunk.len() as u64) as usize;
                            if s.write_all(&chunk[..k]).await.is_err() {
                                return;
                            }
                            bw.fetch_add(k as u64, Ordering::Relaxed);
                            left -= k as u64;
                        }
                        let _ = s.shutdown().await;
                    } else if path.starts_with("/upload") {
                        if path.contains("slow") {
                            tokio::time::sleep(Duration::from_millis(1500)).await;
                        }
                        let len: u64 = header(&head, "content-length").unwrap().parse().unwrap();
                        let mut got = rest.len() as u64;
                        ur.fetch_add(got, Ordering::Relaxed);
                        let mut buf = vec![0u8; 64 * 1024];
                        while got < len {
                            let n = s.read(&mut buf).await.unwrap();
                            if n == 0 {
                                break;
                            }
                            got += n as u64;
                            ur.fetch_add(n as u64, Ordering::Relaxed);
                        }
                        let body = got.to_string();
                        let h = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = s.write_all(h.as_bytes()).await;
                        let _ = s.shutdown().await;
                    } else {
                        let body = format!("hello {path}");
                        let h = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        );
                        let _ = s.write_all(h.as_bytes()).await;
                        let _ = s.shutdown().await;
                    }
                });
            }
        });
        Http {
            port,
            big_written,
            upload_read,
            task,
        }
    }
}

/// An echo server: every connection gets back what it sends.
pub struct Echo {
    pub port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Echo {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Echo {
    pub async fn start() -> Echo {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            loop {
                let Ok((s, _)) = l.accept().await else { return };
                tokio::spawn(async move {
                    let (mut r, mut w) = s.into_split();
                    let _ = tokio::io::copy(&mut r, &mut w).await;
                    let _ = w.shutdown().await;
                });
            }
        });
        Echo { port, task }
    }
}

/// `GET path` on `127.0.0.1:port`: (status line, body).
pub async fn get(port: u16, path: &str) -> (String, Vec<u8>) {
    let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    s.write_all(
        format!("GET {path} HTTP/1.1\r\nHost: localhost:{port}\r\nConnection: close\r\n\r\n")
            .as_bytes(),
    )
    .await
    .unwrap();
    let mut all = Vec::new();
    s.read_to_end(&mut all).await.unwrap();
    let i = all
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .unwrap_or_else(|| panic!("no HTTP head in {:?}", String::from_utf8_lossy(&all)));
    let head = String::from_utf8_lossy(&all[..i]).into_owned();
    (
        head.lines().next().unwrap().to_owned(),
        all[i + 4..].to_vec(),
    )
}

/// Reads the head of an HTTP response; returns what of the body came along.
pub async fn response_head(s: &mut TcpStream) -> Vec<u8> {
    read_head(s).await.expect("a response head").1
}

/// One echo round trip of `msg` on `s`.
pub async fn echo_round(s: &mut TcpStream, msg: &[u8]) {
    s.write_all(msg).await.unwrap();
    let mut back = vec![0u8; msg.len()];
    s.read_exact(&mut back).await.unwrap();
    assert_eq!(back, msg);
}

/// Resident memory of a process (Linux; `None` elsewhere), bytes.
pub fn rss(pid: u32) -> Option<u64> {
    let s = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let kb: u64 = s
        .lines()
        .find(|l| l.starts_with("VmRSS:"))?
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()?;
    Some(kb * 1024)
}

/// Whether a connection to `port` is closed by the other side at once
/// (accepted then closed, or refused).
pub async fn closed_soon(port: u16) -> bool {
    match TcpStream::connect(("127.0.0.1", port)).await {
        Err(_) => true,
        Ok(mut s) => {
            let mut b = [0u8; 1];
            matches!(
                tokio::time::timeout(Duration::from_secs(15), s.read(&mut b)).await,
                Ok(Ok(0)) | Ok(Err(_))
            )
        }
    }
}
