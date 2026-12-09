//! Following a growing JSONL file: complete lines from the last offset on,
//! a partial last line held until its newline arrives, and the cases where
//! the file is no longer the one that was read (replaced, truncated,
//! rewritten).
//!
//! Strategy: polling. Each poll `stat`s the file; when it grew, the new
//! bytes are read (at most [`Tail::MAX_READ`] per poll). Rewrite detection
//! compares the file identity (device, inode) and a hash of its first
//! [`HEAD_BYTES`] bytes; a rewrite that keeps the head and grows the file is
//! not detected (agents that rewrite keep their files append-only between
//! rewrites, or rewrite from the header line on).

use sha2::{Digest, Sha256};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

pub const HEAD_BYTES: u64 = 4096;

/// One complete line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub offset: u64,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TailEvent {
    /// New complete lines (possibly none).
    Lines(Vec<Line>),
    /// The file is not there (yet, or any more).
    Missing,
    /// The file is no longer what was read: start over.
    Reset(&'static str),
}

#[derive(Debug)]
pub struct Tail {
    path: PathBuf,
    /// Bytes consumed (through the last complete line).
    offset: u64,
    /// A partial last line (no newline yet).
    pending: Vec<u8>,
    identity: Option<(u64, u64)>,
    head: Option<(u64, [u8; 32])>,
}

fn hash(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}

impl Tail {
    /// Largest read of one poll.
    pub const MAX_READ: usize = 8 * 1024 * 1024;

    pub fn new(path: impl Into<PathBuf>) -> Self {
        Tail {
            path: path.into(),
            offset: 0,
            pending: Vec::new(),
            identity: None,
            head: None,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Bytes read so far, including a held partial line.
    pub fn read_bytes(&self) -> u64 {
        self.offset + self.pending.len() as u64
    }

    /// Whether a partial line is held.
    pub fn has_partial(&self) -> bool {
        !self.pending.is_empty()
    }

    /// A short identity of the file content as read (generation input).
    pub fn fingerprint(&self) -> String {
        let mut h = Sha256::new();
        if let Some((d, i)) = self.identity {
            h.update(d.to_be_bytes());
            h.update(i.to_be_bytes());
        }
        if let Some((n, x)) = &self.head {
            h.update(n.to_be_bytes());
            h.update(x);
        }
        let out = h.finalize();
        out[..6].iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Reads what is new.
    pub fn poll(&mut self) -> std::io::Result<TailEvent> {
        let mut f = match File::open(&self.path) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(if self.identity.is_some() {
                    TailEvent::Reset("file_removed")
                } else {
                    TailEvent::Missing
                })
            }
            Err(e) => return Err(e),
        };
        let meta = f.metadata()?;
        let id = (meta.dev(), meta.ino());
        let size = meta.len();
        match self.identity {
            None => self.identity = Some(id),
            Some(prev) if prev != id => return Ok(TailEvent::Reset("file_replaced")),
            _ => {}
        }
        let read = self.read_bytes();
        if size < read {
            return Ok(TailEvent::Reset("file_truncated"));
        }
        // The head as read must still be the head.
        if let Some((n, h)) = self.head {
            if n > 0 && size >= n {
                let mut buf = vec![0u8; n as usize];
                f.seek(SeekFrom::Start(0))?;
                f.read_exact(&mut buf)?;
                if hash(&buf) != h {
                    return Ok(TailEvent::Reset("file_rewritten"));
                }
            }
        }
        if size == read {
            return Ok(TailEvent::Lines(Vec::new()));
        }
        let want = ((size - read) as usize).min(Self::MAX_READ);
        let mut buf = vec![0u8; want];
        f.seek(SeekFrom::Start(read))?;
        f.read_exact(&mut buf)?;
        // Remember the head (grows until HEAD_BYTES).
        let head_have = self.head.map(|(n, _)| n).unwrap_or(0);
        if head_have < HEAD_BYTES && read + buf.len() as u64 > head_have {
            let n = (read + buf.len() as u64).min(HEAD_BYTES);
            let mut hb = vec![0u8; n as usize];
            f.seek(SeekFrom::Start(0))?;
            f.read_exact(&mut hb)?;
            self.head = Some((n, hash(&hb)));
        }
        let mut data = std::mem::take(&mut self.pending);
        data.extend_from_slice(&buf);
        let mut lines = Vec::new();
        let mut start = 0usize;
        for (i, b) in data.iter().enumerate() {
            if *b == b'\n' {
                let mut line = &data[start..i];
                if line.last() == Some(&b'\r') {
                    line = &line[..line.len() - 1];
                }
                if !line.iter().all(u8::is_ascii_whitespace) {
                    lines.push(Line {
                        offset: self.offset + start as u64,
                        bytes: line.to_vec(),
                    });
                }
                start = i + 1;
            }
        }
        self.offset += start as u64;
        self.pending = data[start..].to_vec();
        Ok(TailEvent::Lines(lines))
    }

    /// Reads one line at `offset` (content reads); `None` when it is not
    /// there any more.
    pub fn read_line_at(path: &Path, offset: u64, len: u32) -> std::io::Result<Vec<u8>> {
        let mut f = File::open(path)?;
        f.seek(SeekFrom::Start(offset))?;
        let mut buf = vec![0u8; len as usize];
        f.read_exact(&mut buf)?;
        Ok(buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn follows_appends_and_holds_partial_lines() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        let mut t = Tail::new(&p);
        assert_eq!(t.poll().unwrap(), TailEvent::Missing);
        let mut f = File::create(&p).unwrap();
        f.write_all(b"{\"a\":1}\n{\"b\":").unwrap();
        f.flush().unwrap();
        let TailEvent::Lines(l) = t.poll().unwrap() else { panic!() };
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].offset, 0);
        assert!(t.has_partial());
        f.write_all(b"2}\n\n{\"c\":3}\n").unwrap();
        f.flush().unwrap();
        let TailEvent::Lines(l) = t.poll().unwrap() else { panic!() };
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].offset, 8);
        assert_eq!(l[0].bytes, b"{\"b\":2}");
        assert_eq!(l[1].offset, 17);
        assert_eq!(Tail::read_line_at(&p, 17, 7).unwrap(), b"{\"c\":3}");
    }

    #[test]
    fn detects_truncation_and_rewrite() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s.jsonl");
        std::fs::write(&p, b"{\"a\":1}\n{\"b\":2}\n").unwrap();
        let mut t = Tail::new(&p);
        assert!(matches!(t.poll().unwrap(), TailEvent::Lines(l) if l.len() == 2));
        std::fs::OpenOptions::new().write(true).open(&p).unwrap().set_len(4).unwrap();
        assert_eq!(t.poll().unwrap(), TailEvent::Reset("file_truncated"));

        let mut t = Tail::new(&p);
        std::fs::write(&p, b"{\"a\":1}\n").unwrap();
        assert!(matches!(t.poll().unwrap(), TailEvent::Lines(l) if l.len() == 1));
        // Same inode, rewritten from the start and longer.
        let mut f = std::fs::OpenOptions::new().write(true).open(&p).unwrap();
        f.write_all(b"{\"x\":9}\n{\"y\":1}\n").unwrap();
        assert_eq!(t.poll().unwrap(), TailEvent::Reset("file_rewritten"));
    }
}
