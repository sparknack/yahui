//! An image's pixel size from its header (PNG, JPEG, GIF, WebP): the
//! `width` and `height` of an image block whose record does not state them,
//! and of the first chunk of a file read. No pixel is decoded; any other
//! format, and any header that does not read, gives no size.
//!
//! **Cost.** Every read takes a few bytes at an offset the header names:
//! PNG, GIF and WebP read within their first 30 bytes; JPEG one read of
//! 4 bytes per marker, at most [`JPEG_MAX_MARKERS`] markers (fill bytes
//! count as markers), the frame header, and in its first EXIF segment the
//! TIFF header and at most [`EXIF_MAX_ENTRIES`] directory entries of 12
//! bytes. A JPEG whose frame header comes later gives no size. Base64 text
//! is decoded only where a read falls (four characters are three bytes, so
//! an offset is found without decoding what comes before it): at most about
//! 4 KiB of the text, wherever the header lies and however large the image.
//! A file ([`size_at`]) gets one small read at each of those offsets and
//! nothing else, wherever the header lies in it.

use base64::Engine as _;

/// Most JPEG markers walked before the frame header (a photo has about ten:
/// JFIF, EXIF, XMP, ICC profile segments, quantization tables).
pub const JPEG_MAX_MARKERS: usize = 256;
/// Most entries of the EXIF directory read for the orientation.
pub const EXIF_MAX_ENTRIES: usize = 64;

/// The size an image is drawn at, `(width, height)` in pixels, from its
/// bytes. A JPEG whose EXIF orientation turns it a quarter (5 to 8) is drawn
/// with width and height swapped, as browsers draw it.
pub fn size(bytes: &[u8]) -> Option<(u32, u32)> {
    of(Src::Raw(bytes))
}

/// [`size`] for base64 text (the standard alphabet, padded, without line
/// breaks), decoding only the bytes the header reads. The rest of the text
/// is not looked at: the caller checks that the whole decodes where that
/// matters.
pub fn base64_size(text: &str) -> Option<(u32, u32)> {
    of(Src::Base64(text.as_bytes()))
}

/// [`size`] for an image read through `read`: `read(buf, offset)` fills
/// `buf` with the bytes from `offset` and gives how many it read, fewer only
/// at the end of the image (a file's positioned read). Only the bytes the
/// header names are asked for; a short read or an error gives no size.
pub fn size_at(read: &dyn Fn(&mut [u8], u64) -> std::io::Result<usize>) -> Option<(u32, u32)> {
    of(Src::At(read))
}

/// Where an image's bytes are read from.
#[derive(Clone, Copy)]
enum Src<'a> {
    Raw(&'a [u8]),
    /// Base64 text: byte `i` is in the four characters from `4 * (i / 3)`.
    Base64(&'a [u8]),
    /// Bytes read at an offset ([`size_at`]).
    At(&'a dyn Fn(&mut [u8], u64) -> std::io::Result<usize>),
}

impl Src<'_> {
    /// `N` bytes at `off`; `None` past the end, where the text does not
    /// decode, or where the read fails.
    fn get<const N: usize>(self, off: usize) -> Option<[u8; N]> {
        let end = off.checked_add(N)?;
        match self {
            Src::Raw(b) => b.get(off..end)?.try_into().ok(),
            Src::Base64(t) => {
                let (first, last) = (off / 3, end.div_ceil(3));
                let chars = t.get(first * 4..(last * 4).min(t.len()))?;
                let bytes = base64::engine::general_purpose::STANDARD.decode(chars).ok()?;
                bytes.get(off - first * 3..end - first * 3)?.try_into().ok()
            }
            Src::At(read) => {
                let mut b = [0; N];
                (read(&mut b, u64::try_from(off).ok()?).ok()? == N).then_some(b)
            }
        }
    }
}

fn of(src: Src) -> Option<(u32, u32)> {
    let head: [u8; 4] = src.get(0)?;
    let (w, h) = match head {
        [0x89, b'P', b'N', b'G'] => png(src)?,
        [0xff, 0xd8, 0xff, _] => jpeg(src)?,
        [b'G', b'I', b'F', b'8'] => gif(src)?,
        [b'R', b'I', b'F', b'F'] => webp(src)?,
        _ => return None,
    };
    (w > 0 && h > 0).then_some((w, h))
}

/// The signature, then the first chunk, `IHDR` (length 13): width and
/// height, big-endian, at most 2³¹ − 1 each.
fn png(src: Src) -> Option<(u32, u32)> {
    let b: [u8; 24] = src.get(0)?;
    if &b[..8] != b"\x89PNG\r\n\x1a\n" || &b[8..16] != b"\0\0\0\x0dIHDR" {
        return None;
    }
    let (w, h) = (be32(&b[16..20]), be32(&b[20..24]));
    (w <= i32::MAX as u32 && h <= i32::MAX as u32).then_some((w, h))
}

/// The logical screen: width and height, little-endian, after the version.
fn gif(src: Src) -> Option<(u32, u32)> {
    let b: [u8; 10] = src.get(0)?;
    if &b[..6] != b"GIF87a" && &b[..6] != b"GIF89a" {
        return None;
    }
    Some((le16(&b[6..8]).into(), le16(&b[8..10]).into()))
}

/// The first chunk after `RIFF....WEBP`: `VP8X` (the canvas, 24-bit sizes
/// minus one), `VP8L` (14-bit sizes minus one after its signature byte) or
/// `VP8 ` (a key frame's 14-bit sizes after its start code).
fn webp(src: Src) -> Option<(u32, u32)> {
    let b: [u8; 16] = src.get(0)?;
    if &b[8..12] != b"WEBP" {
        return None;
    }
    match &b[12..16] {
        b"VP8X" => {
            let d: [u8; 10] = src.get(20)?;
            Some((1 + le24(&d[4..7]), 1 + le24(&d[7..10])))
        }
        b"VP8L" => {
            let d: [u8; 5] = src.get(20)?;
            let bits = u32::from_le_bytes([d[1], d[2], d[3], d[4]]);
            (d[0] == 0x2f).then_some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1))
        }
        b"VP8 " => {
            let d: [u8; 10] = src.get(20)?;
            (d[0] & 1 == 0 && d[3..6] == [0x9d, 0x01, 0x2a]).then_some(((le16(&d[6..8]) & 0x3fff).into(), (le16(&d[8..10]) & 0x3fff).into()))
        }
        _ => None,
    }
}

/// The markers after the start of image, up to the first frame header
/// (`SOFn`: height, then width, big-endian); the orientation from the first
/// EXIF segment before it. The scan's start or the end of image first: no
/// size.
fn jpeg(src: Src) -> Option<(u32, u32)> {
    let mut pos = 2;
    let mut orientation = None;
    for _ in 0..JPEG_MAX_MARKERS {
        let [ff, m, l0, l1]: [u8; 4] = src.get(pos)?;
        if ff != 0xff {
            return None;
        }
        match m {
            // A fill byte before the marker.
            0xff => pos += 1,
            // Markers without a length: start of image, TEM, RSTn.
            0xd8 | 0x01 | 0xd0..=0xd7 => pos += 2,
            // Start of scan, end of image; a stuffed zero is no marker.
            0xda | 0xd9 | 0x00 => return None,
            _ => {
                let len = u16::from_be_bytes([l0, l1]) as usize;
                if len < 2 {
                    return None;
                }
                if matches!(m, 0xc0..=0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf) {
                    if len < 7 {
                        return None;
                    }
                    let f: [u8; 5] = src.get(pos + 4)?;
                    let (h, w) = (u32::from(be16(&f[1..3])), u32::from(be16(&f[3..5])));
                    return Some(if matches!(orientation, Some(5..=8)) { (h, w) } else { (w, h) });
                }
                if m == 0xe1 && orientation.is_none() {
                    orientation = exif_orientation(src, pos + 4, len - 2);
                }
                pos += 2 + len;
            }
        }
    }
    None
}

/// The orientation (tag 0x0112, one SHORT) in the first directory of an
/// EXIF segment's TIFF data: `Exif\0\0`, the byte order (`II` or `MM`), 42,
/// the directory's offset; entries in tag order. Only within the segment
/// (`seg` = start of its payload, `len` its length); `None` otherwise.
fn exif_orientation(src: Src, seg: usize, len: usize) -> Option<u16> {
    let h: [u8; 14] = src.get(seg)?;
    if len < 14 || &h[..6] != b"Exif\0\0" {
        return None;
    }
    let little = match &h[6..8] {
        b"II" => true,
        b"MM" => false,
        _ => return None,
    };
    let u16_ = |b: &[u8]| if little { le16(b) } else { be16(b) };
    let u32_ = |b: &[u8]| if little { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { be32(b) };
    if u16_(&h[8..10]) != 42 {
        return None;
    }
    let tiff = seg + 6;
    let tiff_len = len - 6;
    let dir = u32_(&h[10..14]) as usize;
    if dir.checked_add(2)? > tiff_len {
        return None;
    }
    let n: [u8; 2] = src.get(tiff + dir)?;
    for i in 0..usize::from(u16_(&n)).min(EXIF_MAX_ENTRIES) {
        let at = dir + 2 + 12 * i;
        if at + 12 > tiff_len {
            return None;
        }
        let e: [u8; 12] = src.get(tiff + at)?;
        match u16_(&e[0..2]) {
            0x0112 if u16_(&e[2..4]) == 3 && u32_(&e[4..8]) == 1 => return Some(u16_(&e[8..10])),
            0x0112 => return None,
            t if t > 0x0112 => return None,
            _ => {}
        }
    }
    None
}

fn be16(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}

fn le16(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}

fn le24(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], 0])
}

fn be32(b: &[u8]) -> u32 {
    u32::from_be_bytes([b[0], b[1], b[2], b[3]])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(bytes: &[u8]) -> String {
        base64::engine::general_purpose::STANDARD.encode(bytes)
    }

    /// A positioned reader of `bytes`, as a file is read: short only at the
    /// end.
    fn reader(bytes: &[u8]) -> impl Fn(&mut [u8], u64) -> std::io::Result<usize> + '_ {
        move |buf: &mut [u8], off: u64| {
            let rest = usize::try_from(off).ok().and_then(|o| bytes.get(o..)).unwrap_or_default();
            let n = buf.len().min(rest.len());
            buf[..n].copy_from_slice(&rest[..n]);
            Ok(n)
        }
    }

    /// The size from the bytes, from their base64 and from a reader of them,
    /// which must agree.
    fn both(bytes: &[u8]) -> Option<(u32, u32)> {
        let s = size(bytes);
        assert_eq!(base64_size(&b64(bytes)), s, "base64 and bytes disagree");
        assert_eq!(size_at(&reader(bytes)), s, "a reader and bytes disagree");
        s
    }

    /// Every cut of `bytes` gives no size or the whole one, from the bytes
    /// and from base64, and never panics.
    fn cuts(bytes: &[u8], whole: (u32, u32)) {
        for n in 0..bytes.len() {
            let s = both(&bytes[..n]);
            assert!(s.is_none() || s == Some(whole), "cut at {n}: {s:?}");
        }
    }

    fn png_head(w: u32, h: u32) -> Vec<u8> {
        let mut b = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&[8, 0, 0, 0, 0, 0, 0, 0, 0]);
        b
    }

    fn gif_head(w: u16, h: u16) -> Vec<u8> {
        let mut b = b"GIF89a".to_vec();
        b.extend_from_slice(&w.to_le_bytes());
        b.extend_from_slice(&h.to_le_bytes());
        b.extend_from_slice(&[0, 0, 0]);
        b
    }

    fn riff(chunk: &[u8; 4], data: &[u8]) -> Vec<u8> {
        let mut b = b"RIFF".to_vec();
        b.extend_from_slice(&((12 + data.len()) as u32).to_le_bytes());
        b.extend_from_slice(b"WEBP");
        b.extend_from_slice(chunk);
        b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        b.extend_from_slice(data);
        b
    }

    /// A JPEG segment: marker, big-endian length (with itself), payload.
    fn seg(marker: u8, payload: &[u8]) -> Vec<u8> {
        let mut b = vec![0xff, marker];
        b.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
        b.extend_from_slice(payload);
        b
    }

    /// A baseline frame header of one component.
    fn sof(marker: u8, w: u16, h: u16) -> Vec<u8> {
        let mut p = vec![8];
        p.extend_from_slice(&h.to_be_bytes());
        p.extend_from_slice(&w.to_be_bytes());
        p.extend_from_slice(&[1, 1, 0x11, 0]);
        seg(marker, &p)
    }

    /// An EXIF segment's payload with one directory: `tags` (tag, type,
    /// count, value) in that order, in the byte order `II` or `MM`.
    fn exif(order: &[u8; 2], tags: &[(u16, u16, u32, u16)]) -> Vec<u8> {
        let little = order == b"II";
        let w16 = |v: u16| if little { v.to_le_bytes() } else { v.to_be_bytes() };
        let w32 = |v: u32| if little { v.to_le_bytes() } else { v.to_be_bytes() };
        let mut b = b"Exif\0\0".to_vec();
        b.extend_from_slice(order);
        b.extend_from_slice(&w16(42));
        b.extend_from_slice(&w32(8));
        b.extend_from_slice(&w16(tags.len() as u16));
        for &(tag, ty, count, value) in tags {
            b.extend_from_slice(&w16(tag));
            b.extend_from_slice(&w16(ty));
            b.extend_from_slice(&w32(count));
            b.extend_from_slice(&w16(value));
            b.extend_from_slice(&[0, 0]);
        }
        b.extend_from_slice(&w32(0));
        b
    }

    /// A JPEG of `segments` between the start of image and the frame
    /// header, then a scan and the end of image.
    fn jpeg_of(segments: &[Vec<u8>], frame: Vec<u8>) -> Vec<u8> {
        let mut b = vec![0xff, 0xd8];
        for s in segments {
            b.extend_from_slice(s);
        }
        b.extend_from_slice(&frame);
        b.extend_from_slice(&seg(0xda, &[1, 1, 0, 0, 0x3f, 0]));
        b.extend_from_slice(&[0x12, 0x34, 0xff, 0xd9]);
        b
    }

    fn jfif() -> Vec<u8> {
        seg(0xe0, b"JFIF\0\x01\x01\0\0\x01\0\x01\0\0")
    }

    #[test]
    fn png_gif_and_webp_headers() {
        let p = png_head(640, 480);
        assert_eq!(both(&p), Some((640, 480)));
        cuts(&p, (640, 480));
        let g = gif_head(17, 3);
        assert_eq!(both(&g), Some((17, 3)));
        cuts(&g, (17, 3));
        assert_eq!(both(&[&b"GIF87a"[..], &[1, 0, 2, 0]].concat()), Some((1, 2)));

        // VP8X: canvas 1000×300 (stored minus one, 24 bits).
        let x = riff(b"VP8X", &[0x10, 0, 0, 0, 0xe7, 0x03, 0x00, 0x2b, 0x01, 0x00]);
        assert_eq!(both(&x), Some((1000, 300)));
        cuts(&x, (1000, 300));
        // VP8L: 14 bits each, minus one: 400×250.
        let bits: u32 = 399 | (249 << 14);
        let l = riff(b"VP8L", &[&[0x2f][..], &bits.to_le_bytes(), &[0]].concat());
        assert_eq!(both(&l), Some((400, 250)));
        cuts(&l, (400, 250));
        // VP8: a key frame, start code, 14-bit sizes (scale bits ignored).
        let k = riff(b"VP8 ", &[0x50, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x20, 0x43, 0xc8, 0x00, 0, 0]);
        assert_eq!(both(&k), Some((800, 200)));
        cuts(&k, (800, 200));
    }

    #[test]
    fn jpeg_frame_header_after_large_metadata() {
        // An EXIF segment and an ICC profile segment of nearly 64 KiB each,
        // lengths that put the frame header at an offset not a multiple of
        // three, a comment and fill bytes before it.
        let big_exif = [exif(b"II", &[(0x010f, 2, 4, 0)]), vec![0x5a; 65_000]].concat();
        let icc = [&b"ICC_PROFILE\0\x01\x01"[..], &vec![0xa5; 60_001]].concat();
        let mut fill = vec![0xff, 0xff];
        fill.extend_from_slice(&seg(0xfe, b"made here"));
        let j = jpeg_of(&[jfif(), seg(0xe1, &big_exif), seg(0xe2, &icc), fill, seg(0xdb, &[0; 65])], sof(0xc0, 3024, 4032));
        assert!(j.len() > 125_000);
        assert_eq!(both(&j), Some((3024, 4032)));
        // Progressive frames too.
        assert_eq!(both(&jpeg_of(&[jfif()], sof(0xc2, 5, 7))), Some((5, 7)));
        // Standalone markers between segments.
        let mut rst = vec![0xff, 0xd0];
        rst.extend_from_slice(&seg(0xdd, &[0, 4]));
        assert_eq!(both(&jpeg_of(&[jfif(), rst], sof(0xc1, 9, 2))), Some((9, 2)));
        let small = jpeg_of(&[jfif(), seg(0xdb, &[0; 65])], sof(0xc0, 33, 22));
        cuts(&small, (33, 22));
    }

    #[test]
    fn jpeg_exif_orientation_turns_a_quarter() {
        let o = |order: &[u8; 2], tags: &[(u16, u16, u32, u16)]| both(&jpeg_of(&[seg(0xe1, &exif(order, tags))], sof(0xc0, 4032, 3024)));
        // A phone photo held upright: stored landscape, drawn portrait.
        assert_eq!(o(b"II", &[(0x010f, 2, 4, 0), (0x0112, 3, 1, 6)]), Some((3024, 4032)));
        assert_eq!(o(b"MM", &[(0x0112, 3, 1, 8)]), Some((3024, 4032)));
        assert_eq!(o(b"MM", &[(0x0112, 3, 1, 5)]), Some((3024, 4032)));
        // Upside down or mirrored: the same shape.
        assert_eq!(o(b"II", &[(0x0112, 3, 1, 3)]), Some((4032, 3024)));
        assert_eq!(o(b"II", &[(0x0112, 3, 1, 1)]), Some((4032, 3024)));
        // No orientation, a tag that is not one SHORT, tags past it.
        assert_eq!(o(b"II", &[(0x010f, 2, 4, 0), (0x011a, 5, 1, 6)]), Some((4032, 3024)));
        assert_eq!(o(b"II", &[(0x0112, 4, 1, 6)]), Some((4032, 3024)));
        assert_eq!(o(b"II", &[(0x0112, 3, 2, 6)]), Some((4032, 3024)));
        // An APP1 that is not EXIF (XMP) is skipped.
        let xmp = seg(0xe1, b"http://ns.adobe.com/xap/1.0/\0<x/>");
        let j = jpeg_of(&[xmp, seg(0xe1, &exif(b"MM", &[(0x0112, 3, 1, 6)]))], sof(0xc0, 40, 30));
        assert_eq!(both(&j), Some((30, 40)));
        let j = jpeg_of(&[seg(0xe1, &exif(b"II", &[(0x0112, 3, 1, 6)]))], sof(0xc0, 40, 30));
        cuts(&j, (30, 40));
        // A directory offset outside the segment: no orientation.
        let mut bad = exif(b"II", &[(0x0112, 3, 1, 6)]);
        bad[10..14].copy_from_slice(&9000u32.to_le_bytes());
        assert_eq!(both(&jpeg_of(&[seg(0xe1, &bad)], sof(0xc0, 40, 30))), Some((40, 30)));
    }

    #[test]
    fn malformed_headers_give_no_size() {
        assert_eq!(both(b""), None);
        assert_eq!(both(b"hello, world, this is not an image"), None);
        // PNG: a zero side, a side past 2^31 - 1, no IHDR first, a bad signature.
        assert_eq!(both(&png_head(0, 5)), None);
        assert_eq!(both(&png_head(1 << 31, 5)), None);
        let mut p = png_head(4, 4);
        p[12..16].copy_from_slice(b"CgBI");
        assert_eq!(both(&p), None);
        let mut p = png_head(4, 4);
        p[4] = b'x';
        assert_eq!(both(&p), None);
        // PNG signature then zeros (no IHDR).
        let mut z = b"\x89PNG\r\n\x1a\n".to_vec();
        z.resize(4096, 0);
        assert_eq!(both(&z), None);
        assert_eq!(both(&gif_head(0, 3)), None);
        assert_eq!(both(b"GIF88a\x01\0\x01\0"), None);
        assert_eq!(both(&riff(b"VP8 ", &[0x51, 0x01, 0x00, 0x9d, 0x01, 0x2a, 0x20, 0x03, 0xc8, 0x00, 0, 0])), None, "not a key frame");
        assert_eq!(both(&riff(b"VP8 ", &[0x50, 0x01, 0x00, 0x9d, 0x01, 0x2b, 0x20, 0x03, 0xc8, 0x00, 0, 0])), None, "no start code");
        assert_eq!(both(&riff(b"VP8L", &[0x2e, 0, 0, 0, 0, 0])), None);
        assert_eq!(both(&riff(b"ALPH", &[0; 10])), None);
        let mut w = riff(b"VP8X", &[0; 10]);
        w[8..12].copy_from_slice(b"WAVE");
        assert_eq!(both(&w), None);
        // JPEG: the scan or the end of image first, a length below 2, a
        // short frame header, a zero height, a byte that is no marker.
        assert_eq!(both(&jpeg_of(&[jfif()], vec![])), None);
        assert_eq!(both(&[0xff, 0xd8, 0xff, 0xd9]), None);
        assert_eq!(both(&[0xff, 0xd8, 0xff, 0xe0, 0x00, 0x01, 0, 0, 0, 0, 0, 0]), None);
        assert_eq!(both(&jpeg_of(&[], seg(0xc0, &[8, 0, 1, 0]))), None);
        assert_eq!(both(&jpeg_of(&[jfif()], sof(0xc0, 640, 0))), None);
        assert_eq!(both(&[&[0xff, 0xd8][..], &jfif(), &[0x00, 0xc0, 0, 11]].concat()), None);
        assert_eq!(both(&[&[0xff, 0xd8][..], &jfif(), &[0xff, 0x00, 0, 4, 0, 0], &sof(0xc0, 8, 8)].concat()), None);
        // A table marker (DHT) is not a frame header.
        assert_eq!(both(&jpeg_of(&[seg(0xc4, &[0; 20])], vec![])), None);
        // Any one byte changed: a size or none, never a panic.
        let samples = [
            png_head(3, 2),
            gif_head(3, 2),
            riff(b"VP8X", &[0x10, 0, 0, 0, 2, 0, 0, 1, 0, 0]),
            jpeg_of(&[seg(0xe1, &exif(b"MM", &[(0x010f, 2, 4, 0), (0x0112, 3, 1, 6)]))], sof(0xc0, 3, 2)),
        ];
        for s in samples {
            for i in 0..s.len() {
                for v in [0x00, 0x01, 0x7f, 0xff] {
                    let mut m = s.clone();
                    m[i] = v;
                    both(&m);
                }
            }
        }
    }

    #[test]
    fn a_jpeg_frame_header_past_the_marker_bound_gives_no_size() {
        let comments = |n: usize| (0..n).map(|_| seg(0xfe, b"c")).collect::<Vec<_>>();
        assert_eq!(both(&jpeg_of(&comments(JPEG_MAX_MARKERS - 1), sof(0xc0, 8, 8))), Some((8, 8)));
        assert_eq!(both(&jpeg_of(&comments(JPEG_MAX_MARKERS), sof(0xc0, 8, 8))), None);
        // Fill bytes count as markers.
        let fill = vec![vec![0xff; JPEG_MAX_MARKERS]];
        assert_eq!(both(&jpeg_of(&fill, sof(0xc0, 8, 8))), None);
    }

    /// Only the header is decoded: text that is not base64 past it (an
    /// image's pixels, a JPEG's metadata) is never looked at.
    #[test]
    fn base64_is_decoded_only_where_the_header_lies() {
        let mut t = b64(&png_head(12, 34));
        t.push_str(&"!".repeat(3 << 20));
        assert_eq!(base64_size(&t), Some((12, 34)));

        let meta = seg(0xe2, &[0x77; 60_000]);
        let j = jpeg_of(&[jfif(), meta], sof(0xc0, 21, 13));
        let t = b64(&j);
        // Spoil the text inside the metadata segment, away from its ends.
        let (a, b) = (4 * (30_000 / 3), 4 * (50_000 / 3));
        let spoiled = format!("{}{}{}", &t[..a], "*".repeat(b - a), &t[b..]);
        assert_eq!(base64_size(&spoiled), Some((21, 13)));
        // Text that is not base64 where the header is: no size.
        assert_eq!(base64_size("iVBO!!!!"), None);
        assert_eq!(base64_size("iVBORw0KGgo"), None);
        assert_eq!(base64_size("====="), None);
    }

    /// A reader is asked only for the bytes the header names, past any
    /// amount of metadata; a read that fails gives no size.
    #[test]
    fn a_reader_is_read_only_where_the_header_lies() {
        let big_exif = [exif(b"II", &[(0x0112, 3, 1, 6)]), vec![0x5a; 60_000]].concat();
        let j = jpeg_of(&[jfif(), seg(0xe1, &big_exif), seg(0xe2, &[0x77; 60_000])], sof(0xc0, 40, 30));
        let r = reader(&j);
        let asked = std::cell::Cell::new(0);
        let counted = |buf: &mut [u8], off: u64| {
            asked.set(asked.get() + buf.len());
            r(buf, off)
        };
        assert_eq!(size_at(&counted), Some((30, 40)));
        assert!(asked.get() < 100, "{} bytes asked for", asked.get());
        let failing = |_: &mut [u8], _: u64| -> std::io::Result<usize> { Err(std::io::Error::other("gone")) };
        assert_eq!(size_at(&failing), None);
        // The first 100 bytes read; a read past them fails.
        let cut = |buf: &mut [u8], off: u64| if off < 100 { r(buf, off) } else { Err(std::io::Error::other("gone")) };
        assert_eq!(size_at(&cut), None);
    }
}
