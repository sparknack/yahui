//! Telling the core's repaints apart from the program's bytes.
//!
//! Every paint the core writes into an attach stream is built by
//! `paint_state` (herdr-core viewers.rs:496): it starts with CAN (`0x18`,
//! cancelling whatever sequence a dropped backlog left unfinished) followed
//! by the screen paint of `ghostty_vt::Terminal::paint` (ghostty-vt
//! lib.rs:704), which always begins with a soft reset, `CSI ! p`. So every
//! repaint starts with the five bytes [`REPAINT_MARK`] = `CAN ESC [ ! p`:
//! the first paint of an attach, the repaint after a viewer fell 4 MiB
//! behind (viewers.rs:210), the repaint after a scrollback read
//! (stitch.rs:210) and a recovering viewer's paint (viewers.rs:188). The
//! last two are queued behind bytes already pending, so a repaint can
//! start anywhere inside a DATA frame, and the mark can be split across
//! frames.
//!
//! A program could print these five bytes itself; nothing in the stream
//! distinguishes that, and it is then treated as a repaint too. The client
//! then resets its emulator where a real terminal would only have done a
//! soft reset (the paint that follows the mark always clears and redraws the
//! whole screen, so a real repaint loses nothing). No common program emits
//! CAN directly followed by DECSTR.

/// `CAN ESC [ ! p`: the first bytes of every paint the core writes.
pub const REPAINT_MARK: &[u8] = b"\x18\x1b[!p";

/// One piece of a stream chunk, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Piece {
    /// Bytes that continue the terminal's stream (`append`).
    Append(Vec<u8>),
    /// A repaint, from its mark on (`full`). When the mark began in an
    /// earlier chunk, its first bytes (already sent as `append`) are
    /// repeated here, so a `full` always starts with the whole mark.
    Full(Vec<u8>),
}

/// Finds [`REPAINT_MARK`] across chunk boundaries.
#[derive(Debug, Default, Clone)]
pub struct PaintScanner {
    matched: usize,
}

impl PaintScanner {
    /// Forgets a partial mark (call after a first paint of a new attach).
    pub fn reset(&mut self) {
        self.matched = 0;
    }

    /// Splits `chunk` at every repaint mark.
    pub fn split(&mut self, chunk: &[u8]) -> Vec<Piece> {
        let mut out = Vec::new();
        // The piece being built: its start in `chunk`, whether it is a
        // repaint, and the mark bytes it carries from earlier chunks.
        let mut start = 0usize;
        let mut full = false;
        let mut carried: &[u8] = &[];
        for (i, &b) in chunk.iter().enumerate() {
            if b == REPAINT_MARK[self.matched] {
                self.matched += 1;
            } else {
                // CAN only occurs at the start of the mark.
                self.matched = usize::from(b == REPAINT_MARK[0]);
            }
            if self.matched < REPAINT_MARK.len() {
                continue;
            }
            self.matched = 0;
            let begin = (i + 1) as isize - REPAINT_MARK.len() as isize;
            let cut = begin.max(0) as usize;
            push(&mut out, full, carried, &chunk[start..cut]);
            start = cut;
            full = true;
            carried = if begin < 0 {
                &REPAINT_MARK[..(-begin) as usize]
            } else {
                &[]
            };
        }
        push(&mut out, full, carried, &chunk[start..]);
        out
    }
}

fn push(out: &mut Vec<Piece>, full: bool, carried: &[u8], bytes: &[u8]) {
    if full {
        let mut v = carried.to_vec();
        v.extend_from_slice(bytes);
        out.push(Piece::Full(v));
    } else if !bytes.is_empty() {
        out.push(Piece::Append(bytes.to_vec()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(s: &[u8]) -> Piece {
        Piece::Append(s.to_vec())
    }

    fn f(s: &[u8]) -> Piece {
        Piece::Full(s.to_vec())
    }

    #[test]
    fn plain_bytes_are_appended() {
        let mut s = PaintScanner::default();
        assert_eq!(s.split(b"hello\r\n"), [a(b"hello\r\n")]);
        assert_eq!(s.split(b""), []);
        // CAN alone, or a soft reset alone, is program output.
        assert_eq!(s.split(b"x\x18y\x1b[!pz"), [a(b"x\x18y\x1b[!pz")]);
    }

    #[test]
    fn a_repaint_inside_a_chunk_splits_it() {
        let mut s = PaintScanner::default();
        assert_eq!(
            s.split(b"tail\x18\x1b[!p\x1b[H\x1b[2Jscreen"),
            [a(b"tail"), f(b"\x18\x1b[!p\x1b[H\x1b[2Jscreen")]
        );
        assert_eq!(
            s.split(b"\x18\x1b[!pX"),
            [f(b"\x18\x1b[!pX")],
            "at the start"
        );
        assert_eq!(
            s.split(b"more"),
            [a(b"more")],
            "a later chunk continues the stream"
        );
    }

    #[test]
    fn two_repaints_in_one_chunk() {
        let mut s = PaintScanner::default();
        assert_eq!(
            s.split(b"a\x18\x1b[!p1\x18\x1b[!p2"),
            [a(b"a"), f(b"\x18\x1b[!p1"), f(b"\x18\x1b[!p2")]
        );
    }

    #[test]
    fn a_mark_split_across_chunks_at_every_position() {
        let stream = b"before\x18\x1b[!pafter";
        for cut in 0..=stream.len() {
            let mut s = PaintScanner::default();
            let mut pieces = s.split(&stream[..cut]);
            pieces.extend(s.split(&stream[cut..]));
            let at = pieces
                .iter()
                .position(|p| matches!(p, Piece::Full(_)))
                .unwrap_or_else(|| panic!("cut at {cut}: no full in {pieces:?}"));
            let bytes = |ps: &[Piece]| -> Vec<u8> {
                ps.iter()
                    .flat_map(|p| match p {
                        Piece::Append(b) | Piece::Full(b) => b.clone(),
                    })
                    .collect()
            };
            assert_eq!(
                pieces[at + 1..]
                    .iter()
                    .filter(|p| matches!(p, Piece::Full(_)))
                    .count(),
                0,
                "cut at {cut}: one full"
            );
            // The full and what follows it: the whole repaint.
            assert_eq!(bytes(&pieces[at..]), b"\x18\x1b[!pafter", "cut at {cut}");
            // Appended before it: everything up to the mark, plus the part of
            // the mark that arrived in the first chunk.
            let sent = if (7..11).contains(&cut) { cut } else { 6 };
            assert_eq!(
                bytes(&pieces[..at]),
                stream[..sent].to_vec(),
                "cut at {cut}"
            );
        }
    }

    #[test]
    fn a_broken_mark_restarts_on_can() {
        let mut s = PaintScanner::default();
        assert_eq!(s.split(b"\x18\x1b["), [a(b"\x18\x1b[")]);
        // CAN again: the earlier partial mark is abandoned, this one completes.
        assert_eq!(s.split(b"\x18\x1b[!pP"), [f(b"\x18\x1b[!pP")]);
        let mut s = PaintScanner::default();
        assert_eq!(s.split(b"\x18\x1b[!"), [a(b"\x18\x1b[!")]);
        s.reset();
        assert_eq!(s.split(b"p"), [a(b"p")], "reset forgets the partial mark");
    }
}
