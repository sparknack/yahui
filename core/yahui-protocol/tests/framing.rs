use std::io::{self, Cursor, Read};
use yahui_protocol::frame::*;
use yahui_protocol::jsonrpc::{Message, Request};

/// A reader that returns at most `chunk` bytes per call.
struct Dribble<'a> {
    data: &'a [u8],
    chunk: usize,
}

impl Read for Dribble<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.chunk.min(buf.len()).min(self.data.len());
        buf[..n].copy_from_slice(&self.data[..n]);
        self.data = &self.data[n..];
        Ok(n)
    }
}

#[test]
fn encode_layout_is_big_endian_length_prefix() {
    let f = encode_frame(b"{}").unwrap();
    assert_eq!(f, [0, 0, 0, 2, b'{', b'}']);
    let f = encode_frame(&vec![b' '; 0x0001_0203]).unwrap();
    assert_eq!(&f[..4], &[0x00, 0x01, 0x02, 0x03]);
}

#[test]
fn empty_input_and_empty_frame() {
    // No bytes at all: clean EOF / need more.
    assert!(read_frame(&mut Cursor::new(Vec::<u8>::new()))
        .unwrap()
        .is_none());
    assert!(decode_frame(&[]).unwrap().is_none());
    // A zero-length frame is valid framing; its payload is not valid JSON.
    let f = encode_frame(b"").unwrap();
    assert_eq!(f, [0, 0, 0, 0]);
    assert_eq!(decode_frame(&f).unwrap(), Some((&b""[..], 4)));
    let mut r = Cursor::new(f.clone());
    assert_eq!(read_frame(&mut r).unwrap(), Some(Vec::new()));
    assert!(read_frame(&mut r).unwrap().is_none());
    assert!(matches!(
        read_message::<Message, _>(&mut Cursor::new(f)),
        Err(FrameError::Json(_))
    ));
}

#[test]
fn exactly_max_is_accepted_and_one_more_is_rejected() {
    let max = vec![b'x'; MAX_FRAME_LEN];
    let f = encode_frame(&max).unwrap();
    assert_eq!(f.len(), MAX_FRAME_LEN + 4);
    let (payload, used) = decode_frame(&f).unwrap().unwrap();
    assert_eq!((payload.len(), used), (MAX_FRAME_LEN, f.len()));
    assert_eq!(
        read_frame(&mut Cursor::new(&f)).unwrap().unwrap().len(),
        MAX_FRAME_LEN
    );

    let over = vec![b'x'; MAX_FRAME_LEN + 1];
    assert!(matches!(encode_frame(&over), Err(FrameError::TooLarge(n)) if n == MAX_FRAME_LEN + 1));
    assert!(matches!(
        write_frame(&mut Vec::new(), &over),
        Err(FrameError::TooLarge(_))
    ));
}

#[test]
fn oversize_header_is_rejected_before_the_body_arrives() {
    let header = ((MAX_FRAME_LEN + 1) as u32).to_be_bytes();
    assert!(matches!(
        decode_frame(&header),
        Err(FrameError::TooLarge(_))
    ));
    assert!(matches!(
        read_frame(&mut Cursor::new(header)),
        Err(FrameError::TooLarge(_))
    ));
    let huge = u32::MAX.to_be_bytes();
    let mut d = FrameDecoder::new();
    d.push(&huge);
    assert!(matches!(d.next_frame(), Err(FrameError::TooLarge(_))));
}

#[test]
fn truncated_input_is_an_error() {
    let f = encode_frame(br#"{"a":1}"#).unwrap();
    for cut in 1..f.len() {
        let err = read_frame(&mut Cursor::new(&f[..cut])).unwrap_err();
        assert!(
            matches!(err, FrameError::Truncated { .. }),
            "cut at {cut}: {err}"
        );
        assert!(decode_frame(&f[..cut]).unwrap().is_none(), "cut at {cut}");
        let mut d = FrameDecoder::new();
        d.push(&f[..cut]);
        assert!(d.next_frame().unwrap().is_none());
        assert!(matches!(d.finish(), Err(FrameError::Truncated { .. })));
    }
}

#[test]
fn split_reads_reassemble_frames() {
    let msgs: Vec<String> = (0..5)
        .map(|i| format!(r#"{{"jsonrpc":"2.0","id":"r{i}","method":"m","params":{{"n":{i}}}}}"#))
        .collect();
    let mut stream = Vec::new();
    for m in &msgs {
        encode_frame_into(m.as_bytes(), &mut stream).unwrap();
    }
    for chunk in [1, 2, 3, 5, 7, 64, stream.len()] {
        // Blocking reader with short reads.
        let mut r = Dribble {
            data: &stream,
            chunk,
        };
        for m in &msgs {
            assert_eq!(
                read_frame(&mut r).unwrap().unwrap(),
                m.as_bytes(),
                "chunk {chunk}"
            );
        }
        assert!(read_frame(&mut r).unwrap().is_none());
        // Incremental decoder fed in pieces.
        let mut d = FrameDecoder::new();
        let mut out = Vec::new();
        for piece in stream.chunks(chunk) {
            d.push(piece);
            while let Some(p) = d.next_frame().unwrap() {
                out.push(String::from_utf8(p).unwrap());
            }
        }
        assert_eq!(out, msgs, "chunk {chunk}");
        assert_eq!(d.buffered(), 0);
        d.finish().unwrap();
    }
}

#[test]
fn message_helpers_roundtrip() {
    let req = Request::new("r1", "catalog.get", serde_json::json!({"machine_id": "m"}));
    let mut buf = Vec::new();
    write_message(&mut buf, &req).unwrap();
    write_message(&mut buf, &req).unwrap();
    assert_eq!(
        buf,
        [encode_message(&req).unwrap(), encode_message(&req).unwrap()].concat()
    );
    let mut r = Cursor::new(buf);
    let a: Request = read_message(&mut r).unwrap().unwrap();
    let b: Request = read_message(&mut r).unwrap().unwrap();
    assert_eq!(a, req);
    assert_eq!(b, req);
    assert!(read_message::<Request, _>(&mut r).unwrap().is_none());
}

#[test]
fn invalid_utf8_payload_is_rejected_as_json() {
    let f = encode_frame(&[0xff, 0xfe]).unwrap();
    assert!(matches!(
        read_message::<serde_json::Value, _>(&mut Cursor::new(f)),
        Err(FrameError::Json(_))
    ));
}

// ---- Compressed payloads (protocol/README.md "Compressed frames") ----

/// Every JSON fixture of this crate, compact as a sender writes it.
fn fixture_payloads() -> Vec<(String, Vec<u8>)> {
    fn walk(dir: &std::path::Path, out: &mut Vec<(String, Vec<u8>)>) {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        entries.sort();
        for p in entries {
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|e| e == "json") {
                let v: serde_json::Value =
                    serde_json::from_slice(&std::fs::read(&p).unwrap()).unwrap();
                out.push((p.display().to_string(), serde_json::to_vec(&v).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    walk(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures"),
        &mut out,
    );
    assert!(out.len() > 20, "fixtures found: {}", out.len());
    out
}

fn fixture(rel: &str) -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(rel);
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
    serde_json::to_vec(&v).unwrap()
}

#[test]
fn every_fixture_round_trips_through_compression() {
    let mut compressed = 0;
    for (name, p) in fixture_payloads() {
        match compress_payload(&p) {
            Some(c) => {
                compressed += 1;
                assert!(is_compressed(&c), "{name}");
                assert!(c.len() < p.len(), "{name}: {} >= {}", c.len(), p.len());
                assert_eq!(decompress_payload(c).unwrap(), p, "{name}");
            }
            None => assert!(
                p.len() < COMPRESS_MIN,
                "{name}: {} bytes left uncompressed",
                p.len()
            ),
        }
        // A payload that was not compressed comes out as it went in.
        assert_eq!(decompress_payload(p.clone()).unwrap(), p, "{name}");
    }
    assert!(compressed > 10);
}

/// The size on the wire of typical messages: a conversation snapshot (the
/// `agent.watch` answer) and a catalog snapshot shrink to well under half.
#[test]
fn fixture_snapshots_shrink_to_under_half() {
    for (rel, at_most) in [
        ("agent/conversation_snapshot.json", 0.40),
        ("catalog_snapshot.json", 0.40),
        ("messages/terminal_view_events.json", 0.50),
        ("messages/machines_watch_response.json", 0.60),
    ] {
        let raw = fixture(rel);
        let wire = compress_payload(&raw).map_or(raw.len(), |c| c.len());
        let ratio = wire as f64 / raw.len() as f64;
        println!("{rel}: {} -> {wire} bytes ({ratio:.2})", raw.len());
        assert!(
            ratio <= at_most,
            "{rel}: {} -> {wire} bytes ({ratio:.2} > {at_most})",
            raw.len()
        );
    }
}

#[test]
fn short_stream_and_incompressible_payloads_are_sent_as_they_are() {
    // Below the threshold.
    let short = br#"{"jsonrpc":"2.0","id":"r1","result":{}}"#;
    assert!(short.len() < COMPRESS_MIN);
    assert_eq!(compress_payload(short), None);
    let mut at_min = br#"{"jsonrpc":"2.0","method":"x","params":{"t":""#.to_vec();
    at_min.resize(COMPRESS_MIN - 3, b'a');
    at_min.extend_from_slice(b"\"}}");
    assert_eq!(at_min.len(), COMPRESS_MIN);
    assert!(compress_payload(&at_min).is_some());
    // A stream frame, however long and repetitive.
    let mut stream = vec![0u8, 1];
    stream.extend(std::iter::repeat_n(b'a', 4096));
    assert_eq!(compress_payload(&stream), None);
    // Random bytes do not get smaller.
    let mut x: u64 = 0x2545_f491_4f6c_dd1d;
    let noise: Vec<u8> = std::iter::once(b'{')
        .chain((0..4096).map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x as u8
        }))
        .collect();
    assert_eq!(compress_payload(&noise), None);
}

#[test]
fn a_compressed_payload_that_inflates_past_the_limit_or_is_not_deflate_is_refused() {
    // Many zero bytes compress to a few KiB: one byte past the limit is refused.
    let bomb = [
        vec![COMPRESSED],
        miniz_oxide::deflate::compress_to_vec(&vec![b' '; MAX_FRAME_LEN + 1], 9),
    ]
    .concat();
    assert!(bomb.len() < 64 * 1024);
    assert!(matches!(
        decompress_payload(bomb),
        Err(FrameError::Compressed(_))
    ));
    // Exactly the limit is accepted.
    let max = [
        vec![COMPRESSED],
        miniz_oxide::deflate::compress_to_vec(&vec![b' '; MAX_FRAME_LEN], 9),
    ]
    .concat();
    assert_eq!(decompress_payload(max).unwrap().len(), MAX_FRAME_LEN);
    // Not DEFLATE.
    assert!(matches!(
        decompress_payload(vec![COMPRESSED, 0xff, 0xff, 0xff]),
        Err(FrameError::Compressed(_))
    ));
}

#[test]
fn the_hub_picks_deflate_only_when_offered() {
    let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
    assert_eq!(pick_codec(&s(&["deflate"])), Some(DEFLATE));
    assert_eq!(pick_codec(&s(&["zstd", "deflate"])), Some(DEFLATE));
    assert_eq!(pick_codec(&s(&["zstd"])), None);
    assert_eq!(pick_codec(&[]), None);
}
