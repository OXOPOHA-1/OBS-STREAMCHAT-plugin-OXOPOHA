//! Image formats, recognised by their first bytes and checked for completeness.
//!
//! The `Content-Type` a server sends is not trusted (Kick, for one, answers
//! `binary/octet-stream`), so the format is decided from the bytes alone. A download that was cut
//! off can still start with valid magic bytes; [`intact`] catches that before such a file is cached
//! and shown with only its first frames.

/// The image formats the cache accepts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Png,
    Jpeg,
    Gif,
    Webp,
    Avif,
}

impl Kind {
    pub const ALL: [Kind; 5] = [Kind::Png, Kind::Jpeg, Kind::Gif, Kind::Webp, Kind::Avif];

    /// File extension used in the cache directory.
    pub fn ext(self) -> &'static str {
        match self {
            Kind::Png => "png",
            Kind::Jpeg => "jpg",
            Kind::Gif => "gif",
            Kind::Webp => "webp",
            Kind::Avif => "avif",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Kind::Png => "image/png",
            Kind::Jpeg => "image/jpeg",
            Kind::Gif => "image/gif",
            Kind::Webp => "image/webp",
            Kind::Avif => "image/avif",
        }
    }

    pub fn from_ext(ext: &str) -> Option<Kind> {
        Kind::ALL.into_iter().find(|k| k.ext() == ext)
    }
}

/// The format of `b`, judged by its magic bytes.
pub fn sniff(b: &[u8]) -> Option<Kind> {
    if b.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some(Kind::Png)
    } else if b.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(Kind::Jpeg)
    } else if b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a") {
        Some(Kind::Gif)
    } else if b.len() >= 12 && b.starts_with(b"RIFF") && b.get(8..12) == Some(b"WEBP") {
        Some(Kind::Webp)
    } else if matches!(b.get(4..12), Some(b"ftypavif") | Some(b"ftypavis")) {
        Some(Kind::Avif)
    } else {
        None
    }
}

/// `true` when `b` looks like a complete file of format `kind` rather than one cut short.
pub fn intact(b: &[u8], kind: Kind) -> bool {
    let n = b.len();
    match kind {
        // The last chunk is IEND: 4 length bytes, "IEND", 4 CRC bytes.
        Kind::Png => n >= 20 && b.get(n - 8..n - 4) == Some(b"IEND"),
        // The trailer byte 0x3B; some encoders pad the file with zeros after it.
        Kind::Gif => {
            let end = b.iter().rposition(|&x| x != 0).unwrap_or(0).max(12);
            n >= 14 && b.get(end) == Some(&0x3b)
        }
        // The end-of-image marker FFD9, sometimes followed by a little junk.
        Kind::Jpeg => {
            let from = n.saturating_sub(64).max(2);
            n >= 4 && b.windows(2).rposition(|w| w == [0xff, 0xd9]).is_some_and(|i| i >= from)
        }
        // The RIFF header states the size of the rest of the file (one pad byte tolerated).
        Kind::Webp => match b.get(4..8) {
            Some(&[a, b1, c, d]) => {
                let size = u64::from(u32::from_le_bytes([a, b1, c, d])) + 8;
                let n = n as u64;
                size <= n && n - size <= 1
            }
            _ => false,
        },
        Kind::Avif => avif_boxes_fill(b),
    }
}

/// The top-level ISO-BMFF boxes of an AVIF file must add up to exactly its length.
fn avif_boxes_fill(b: &[u8]) -> bool {
    let n = b.len() as u64;
    let mut pos: u64 = 0;
    while pos + 8 <= n {
        let size = match read_u32_be(b, pos) {
            Some(1) => match read_u64_be(b, pos + 8) {
                Some(large) => large,
                None => return false,
            },
            Some(0) => n - pos,
            Some(s) => u64::from(s),
            None => return false,
        };
        if size < 8 {
            return false;
        }
        pos = pos.saturating_add(size);
    }
    pos == n
}

fn read_u32_be(b: &[u8], at: u64) -> Option<u32> {
    let at = usize::try_from(at).ok()?;
    let bytes: [u8; 4] = b.get(at..at.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_be_bytes(bytes))
}

fn read_u64_be(b: &[u8], at: u64) -> Option<u64> {
    let at = usize::try_from(at).ok()?;
    let bytes: [u8; 8] = b.get(at..at.checked_add(8)?)?.try_into().ok()?;
    Some(u64::from_be_bytes(bytes))
}

/// Tiny but structurally valid files of every format, for tests in this crate.
#[cfg(test)]
pub(crate) mod samples {
    /// A 1x1 PNG with an IHDR, an IDAT and the IEND chunk (CRCs are not checked by the cache).
    pub fn png() -> Vec<u8> {
        let mut v = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        chunk(&mut v, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
        chunk(&mut v, b"IDAT", &[0x78, 0x9c, 0x63, 0, 0, 0, 0, 1, 0, 1]);
        chunk(&mut v, b"IEND", &[]);
        v
    }

    fn chunk(v: &mut Vec<u8>, name: &[u8; 4], data: &[u8]) {
        v.extend_from_slice(&(data.len() as u32).to_be_bytes());
        v.extend_from_slice(name);
        v.extend_from_slice(data);
        v.extend_from_slice(&[0, 0, 0, 0]);
    }

    pub fn jpeg() -> Vec<u8> {
        let mut v = vec![0xff, 0xd8, 0xff, 0xe0, 0, 16, b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0];
        v.extend_from_slice(&[0xff, 0xda, 0, 2, 1, 2, 3]);
        v.extend_from_slice(&[0xff, 0xd9]);
        v
    }

    pub fn gif() -> Vec<u8> {
        let mut v = b"GIF89a".to_vec();
        v.extend_from_slice(&[1, 0, 1, 0, 0, 0, 0]);
        v.extend_from_slice(&[0x2c, 0, 0, 0, 0, 1, 0, 1, 0, 0, 2, 2, 0x44, 0x01, 0]);
        v.push(0x3b);
        v
    }

    pub fn webp() -> Vec<u8> {
        let body = b"WEBPVP8L\x05\x00\x00\x00\x2f\x00\x00\x00\x00\x00";
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&(body.len() as u32).to_le_bytes());
        v.extend_from_slice(body);
        v
    }

    pub fn avif() -> Vec<u8> {
        let mut v = Vec::new();
        let ftyp = b"avifmif1miaf";
        v.extend_from_slice(&((8 + ftyp.len()) as u32).to_be_bytes());
        v.extend_from_slice(b"ftyp");
        v.extend_from_slice(ftyp);
        v.extend_from_slice(&16u32.to_be_bytes());
        v.extend_from_slice(b"meta");
        v.extend_from_slice(&[0; 8]);
        v.extend_from_slice(&12u32.to_be_bytes());
        v.extend_from_slice(b"mdat");
        v.extend_from_slice(&[1, 2, 3, 4]);
        v
    }

    /// A sample of `kind` padded to about `len` bytes, still intact.
    pub fn sized(kind: super::Kind, len: usize) -> Vec<u8> {
        use super::Kind;
        match kind {
            Kind::Png => {
                let mut v = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
                chunk(&mut v, b"IHDR", &[0, 0, 0, 1, 0, 0, 0, 1, 8, 6, 0, 0, 0]);
                let filler: Vec<u8> = (0..len.saturating_sub(57)).map(|i| (i % 251) as u8).collect();
                chunk(&mut v, b"IDAT", &filler);
                chunk(&mut v, b"IEND", &[]);
                v
            }
            Kind::Avif => {
                let mut v = avif();
                let extra = len.saturating_sub(v.len() + 8);
                v.extend_from_slice(&((8 + extra) as u32).to_be_bytes());
                v.extend_from_slice(b"free");
                v.extend((0..extra).map(|i| (i % 253) as u8));
                v
            }
            Kind::Webp => {
                let mut body = b"WEBPVP8L".to_vec();
                body.extend((0..len.saturating_sub(16)).map(|i| (i % 249) as u8));
                let mut v = b"RIFF".to_vec();
                v.extend_from_slice(&(body.len() as u32).to_le_bytes());
                v.extend_from_slice(&body);
                v
            }
            Kind::Gif => {
                let mut v = gif();
                v.pop();
                v.extend((0..len.saturating_sub(v.len() + 1)).map(|i| (i % 50) as u8 + 1));
                v.push(0x3b);
                v
            }
            Kind::Jpeg => {
                let mut v = jpeg();
                v.truncate(v.len() - 2);
                v.extend((0..len.saturating_sub(v.len() + 2)).map(|i| (i % 200) as u8));
                v.extend_from_slice(&[0xff, 0xd9]);
                v
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Vec<(Kind, Vec<u8>)> {
        vec![
            (Kind::Png, samples::png()),
            (Kind::Jpeg, samples::jpeg()),
            (Kind::Gif, samples::gif()),
            (Kind::Webp, samples::webp()),
            (Kind::Avif, samples::avif()),
        ]
    }

    #[test]
    fn every_sample_is_recognised_and_intact() {
        for (kind, bytes) in all() {
            assert_eq!(sniff(&bytes), Some(kind), "{kind:?}");
            assert!(intact(&bytes, kind), "{kind:?}");
            for len in [1000, 70_000] {
                let big = samples::sized(kind, len);
                assert_eq!(sniff(&big), Some(kind), "{kind:?} {len}");
                assert!(intact(&big, kind), "{kind:?} {len}");
            }
        }
    }

    #[test]
    fn truncated_files_are_not_intact() {
        for (kind, bytes) in all() {
            for cut in [1, 3, bytes.len() / 2] {
                let short = &bytes[..bytes.len() - cut];
                assert!(!intact(short, kind), "{kind:?} cut {cut}");
            }
        }
    }

    #[test]
    fn tolerated_trailers() {
        let mut gif = samples::gif();
        gif.extend_from_slice(&[0, 0, 0]);
        assert!(intact(&gif, Kind::Gif));
        let mut jpeg = samples::jpeg();
        jpeg.extend_from_slice(&[0x11; 20]);
        assert!(intact(&jpeg, Kind::Jpeg));
        jpeg.extend_from_slice(&[0x11; 60]);
        assert!(!intact(&jpeg, Kind::Jpeg));
        let mut webp = samples::webp();
        webp.push(0);
        assert!(intact(&webp, Kind::Webp));
        webp.push(0);
        assert!(!intact(&webp, Kind::Webp));
    }

    #[test]
    fn avif_large_and_open_ended_boxes() {
        let mut v = samples::avif();
        // A box with a 64-bit size field.
        v.extend_from_slice(&1u32.to_be_bytes());
        v.extend_from_slice(b"mdat");
        v.extend_from_slice(&20u64.to_be_bytes());
        v.extend_from_slice(&[9, 9, 9, 9]);
        assert!(intact(&v, Kind::Avif));
        // A box whose size 0 means "to the end of the file".
        v.extend_from_slice(&0u32.to_be_bytes());
        v.extend_from_slice(b"mdat");
        v.extend_from_slice(&[1, 2, 3]);
        assert!(intact(&v, Kind::Avif));
        let mut bad = samples::avif();
        bad.extend_from_slice(&4u32.to_be_bytes());
        bad.extend_from_slice(b"free");
        assert!(!intact(&bad, Kind::Avif));
    }

    #[test]
    fn foreign_bytes_are_not_images() {
        for b in [&b""[..], b"<html>", b"GIF90a......", b"RIFF\0\0\0\0WAVE", b"\0\0\0\x18ftypmp42", b"\xff\xd8"] {
            assert_eq!(sniff(b), None, "{b:?}");
        }
        assert_eq!(sniff(b"\0\0\0\x18ftypavis"), Some(Kind::Avif));
        assert_eq!(Kind::from_ext("jpg"), Some(Kind::Jpeg));
        assert_eq!(Kind::from_ext("svg"), None);
    }
}
