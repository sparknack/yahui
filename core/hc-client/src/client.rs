//! An async connection to a core, over any byte stream: the core's Unix
//! socket, or the stdin/stdout of `hc connect` (locally or through ssh).
//!
//! Plain mode is JSON-RPC 2.0, one message per line. [`Client::framed`]
//! sends `hello {framed: true}` and switches to framed mode after its reply:
//! channel 0 carries JSON-RPC, other channels carry attach and event streams
//! (`[channel u32 LE][kind u8][len u32 LE][payload]`, see [`crate::wire`]).

use std::collections::HashMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot};

use crate::events::Notification;
use crate::rpc::RpcError;
use crate::{Method, types, wire};

#[derive(Debug)]
pub enum Error {
    Io(std::io::Error),
    /// The core answered with a JSON-RPC error (stable `kind`, plus a hint).
    Rpc(RpcError),
    /// A reply that does not match the expected type.
    Decode(serde_json::Error),
    Closed,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Io(e) => write!(f, "io: {e}"),
            Error::Rpc(e) => write!(f, "{} ({}): {}", e.message, e.kind, e.hint),
            Error::Decode(e) => write!(f, "decode: {e}"),
            Error::Closed => write!(f, "connection closed"),
        }
    }
}

impl std::error::Error for Error {}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e)
    }
}

/// One frame received on a stream channel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StreamFrame {
    pub kind: u8,
    pub payload: Vec<u8>,
}

type Pending = Arc<Mutex<HashMap<u64, oneshot::Sender<Result<Value, Error>>>>>;

#[derive(Default)]
struct Channels {
    open: HashMap<u32, mpsc::UnboundedSender<StreamFrame>>,
    /// Frames that arrived before the caller asked for their channel (the
    /// attach reply precedes its stream's frames, but the caller registers
    /// only after reading the reply).
    early: HashMap<u32, Vec<StreamFrame>>,
}

enum Outgoing {
    Line(Vec<u8>),
    Frame(Vec<u8>),
}

pub struct Client {
    out: mpsc::UnboundedSender<Outgoing>,
    pending: Pending,
    next_id: AtomicU64,
    framed: bool,
    channels: Arc<Mutex<Channels>>,
    notifications: mpsc::UnboundedReceiver<Notification>,
}

/// A stream channel (attach, or events in framed mode).
pub struct Stream {
    pub channel: u32,
    rx: mpsc::UnboundedReceiver<StreamFrame>,
    out: mpsc::UnboundedSender<Outgoing>,
}

impl Stream {
    pub async fn recv(&mut self) -> Option<StreamFrame> {
        self.rx.recv().await
    }

    pub fn send(&self, kind: u8, payload: &[u8]) -> Result<(), Error> {
        self.out
            .send(Outgoing::Frame(wire::encode(self.channel, kind, payload)))
            .map_err(|_| Error::Closed)
    }

    /// Acknowledge `bytes` of DATA as consumed (flow control).
    pub fn credit(&self, bytes: u32) -> Result<(), Error> {
        self.send(wire::CREDIT, &bytes.to_le_bytes())
    }

    pub fn resize(&self, cols: u16, rows: u16) -> Result<(), Error> {
        let mut size = cols.to_le_bytes().to_vec();
        size.extend_from_slice(&rows.to_le_bytes());
        self.send(wire::RESIZE, &size)
    }
}

impl Client {
    /// A plain-mode connection.
    pub fn plain<R, W>(reader: R, writer: W) -> Client
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        Self::start(BufReader::new(reader), writer, false)
    }

    /// Sends `hello {framed: true}` in plain mode, then continues in framed
    /// mode. Returns the hello result with the client.
    pub async fn framed<R, W>(reader: R, mut writer: W) -> Result<(Client, types::HelloResult), Error>
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let mut reader = BufReader::new(reader);
        let params = types::HelloParams {
            calls_you: None,
            core: None,
            features: vec![],
            framed: true,
            generation: Some(1),
        };
        let request = json!({"jsonrpc": "2.0", "id": 0, "method": "hello", "params": params});
        let mut line = serde_json::to_vec(&request).map_err(Error::Decode)?;
        line.push(b'\n');
        writer.write_all(&line).await?;
        writer.flush().await?;
        // The reply is the last plain-mode line; frames follow it.
        let mut reply = String::new();
        if reader.read_line(&mut reply).await? == 0 {
            return Err(Error::Closed);
        }
        let reply: Value = serde_json::from_str(&reply).map_err(Error::Decode)?;
        if let Some(error) = reply.get("error") {
            return Err(Error::Rpc(RpcError::from_json(error)));
        }
        let hello: types::HelloResult =
            serde_json::from_value(reply["result"].clone()).map_err(Error::Decode)?;
        Ok((Self::start(reader, writer, true), hello))
    }

    fn start<R, W>(reader: BufReader<R>, mut writer: W, framed: bool) -> Client
    where
        R: AsyncRead + Unpin + Send + 'static,
        W: AsyncWrite + Unpin + Send + 'static,
    {
        let (out, mut out_rx) = mpsc::unbounded_channel::<Outgoing>();
        let (note_tx, notifications) = mpsc::unbounded_channel();
        let pending: Pending = Arc::default();
        let channels: Arc<Mutex<Channels>> = Arc::default();

        tokio::spawn(async move {
            while let Some(message) = out_rx.recv().await {
                let bytes = match message {
                    Outgoing::Line(bytes) | Outgoing::Frame(bytes) => bytes,
                };
                if writer.write_all(&bytes).await.is_err() || writer.flush().await.is_err() {
                    break;
                }
            }
        });

        let reader_pending = pending.clone();
        let reader_channels = channels.clone();
        tokio::spawn(async move {
            let deliver = |message: Value| dispatch(message, &reader_pending, &note_tx);
            let mut reader = reader;
            if framed {
                while let Ok(Some((channel, kind, payload))) = wire::read_frame(&mut reader).await {
                    if channel == 0 {
                        if kind == wire::DATA {
                            if let Ok(message) = serde_json::from_slice(&payload) {
                                deliver(message);
                            }
                        }
                        continue;
                    }
                    let frame = StreamFrame { kind, payload };
                    let mut channels = reader_channels.lock().unwrap();
                    match channels.open.get(&channel) {
                        Some(tx) => {
                            let _ = tx.send(frame);
                        }
                        None => channels.early.entry(channel).or_default().push(frame),
                    }
                }
            } else {
                let mut line = String::new();
                while reader.read_line(&mut line).await.is_ok_and(|n| n > 0) {
                    if let Ok(message) = serde_json::from_str(&line) {
                        deliver(message);
                    }
                    line.clear();
                }
            }
            // Connection over: fail every outstanding call.
            for (_, tx) in reader_pending.lock().unwrap().drain() {
                let _ = tx.send(Err(Error::Closed));
            }
            reader_channels.lock().unwrap().open.clear();
        });

        Client {
            out,
            pending,
            next_id: AtomicU64::new(1),
            framed,
            channels,
            notifications,
        }
    }

    /// Calls a method with untyped params.
    pub async fn call_raw(&self, method: &str, params: Value) -> Result<Value, Error> {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().unwrap().insert(id, tx);
        let request = json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params});
        let body = serde_json::to_vec(&request).map_err(Error::Decode)?;
        let message = if self.framed {
            Outgoing::Frame(wire::encode(0, wire::DATA, &body))
        } else {
            let mut line = body;
            line.push(b'\n');
            Outgoing::Line(line)
        };
        self.out.send(message).map_err(|_| Error::Closed)?;
        rx.await.map_err(|_| Error::Closed)?
    }

    /// Calls `M` with typed params and decodes its typed result.
    pub async fn call<M: Method>(&self, params: &M::Params) -> Result<M::Result, Error> {
        let params = serde_json::to_value(params).map_err(Error::Decode)?;
        let result = self.call_raw(M::NAME, params).await?;
        serde_json::from_value(result).map_err(Error::Decode)
    }

    /// The next notification (plain mode: `events.subscribe` turns the
    /// connection into a notification stream).
    pub async fn notification(&mut self) -> Option<Notification> {
        self.notifications.recv().await
    }

    /// Takes the frames of a stream channel (from `terminal.attach` or a
    /// framed `events.subscribe`), including any that arrived already.
    pub fn stream(&self, channel: u32) -> Stream {
        let (tx, rx) = mpsc::unbounded_channel();
        let mut channels = self.channels.lock().unwrap();
        for frame in channels.early.remove(&channel).unwrap_or_default() {
            let _ = tx.send(frame);
        }
        channels.open.insert(channel, tx);
        Stream {
            channel,
            rx,
            out: self.out.clone(),
        }
    }
}

fn dispatch(message: Value, pending: &Pending, notes: &mpsc::UnboundedSender<Notification>) {
    match message.get("id").and_then(Value::as_u64) {
        Some(id) => {
            let Some(tx) = pending.lock().unwrap().remove(&id) else {
                return;
            };
            let result = match message.get("error") {
                Some(error) => Err(Error::Rpc(RpcError::from_json(error))),
                None => Ok(message.get("result").cloned().unwrap_or(Value::Null)),
            };
            let _ = tx.send(result);
        }
        None => {
            if let Ok(note) = serde_json::from_value(message) {
                let _ = notes.send(note);
            }
        }
    }
}

/// Connects to a core's Unix socket (see herdr-core `paths.rs`: `HC_SOCKET`,
/// else `<runtime dir>/<prefix><HC_SESSION>.sock`).
#[cfg(unix)]
pub async fn connect_unix(path: &std::path::Path) -> Result<Client, Error> {
    let stream = tokio::net::UnixStream::connect(path).await?;
    let (r, w) = stream.into_split();
    Ok(Client::plain(r, w))
}

/// Runs `hc connect` (or e.g. `ssh host hc connect`) and talks to it over
/// its stdin/stdout. The child is returned so the caller owns its lifetime.
pub fn connect_stdio(
    mut command: tokio::process::Command,
) -> Result<(Client, tokio::process::Child), Error> {
    use std::process::Stdio;
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    let stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    Ok((Client::plain(stdout, stdin), child))
}
