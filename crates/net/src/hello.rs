//! Reading and cutting a TLS ClientHello.
//!
//! Throttling equipment recognises a connection by the server name (SNI) in the first TLS record
//! the client sends. When that name is cut in two, across two TLS records and/or two TCP
//! segments, the equipment no longer sees it, while the server reassembles the handshake as
//! usual: fragmenting a handshake message across records is legal TLS. These are pure functions
//! over bytes; [`crate::split`] applies them to a live connection.

use std::ops::Range;

use crate::route::Strategy;

/// TLS record type of a handshake record.
const HANDSHAKE: u8 = 0x16;
/// Handshake message type of a ClientHello.
const CLIENT_HELLO: u8 = 0x01;
/// Size of a TLS record header: type, version (2), length (2).
pub const RECORD_HEADER: usize = 5;

fn u8_at(b: &[u8], i: usize) -> Option<usize> {
    b.get(i).map(|&v| usize::from(v))
}

fn u16_at(b: &[u8], i: usize) -> Option<usize> {
    Some(usize::from(*b.get(i)?) << 8 | usize::from(*b.get(i + 1)?))
}

/// The full size (header included) of the TLS handshake record `buf` starts with, once its
/// header is there. `None` for anything that is not a handshake record.
pub fn record_len(buf: &[u8]) -> Option<usize> {
    if buf.first() != Some(&HANDSHAKE) {
        return None;
    }
    u16_at(buf, 3).map(|n| RECORD_HEADER + n)
}

/// Where the server name of a ClientHello is: byte offsets into `b`, which starts with the
/// record header. `None` when `b` is not a ClientHello or carries no usable name.
pub fn find_sni(b: &[u8]) -> Option<Range<usize>> {
    if b.len() < 48 || b.first() != Some(&HANDSHAKE) || b.get(5) != Some(&CLIENT_HELLO) {
        return None;
    }
    let rec_end = b.len().min(RECORD_HEADER + u16_at(b, 3)?);
    // record header, handshake type and length, client version, random
    let mut i = RECORD_HEADER + 4 + 2 + 32;
    if i >= rec_end {
        return None;
    }
    i += 1 + u8_at(b, i)?; // session id
    if i + 2 > rec_end {
        return None;
    }
    i += 2 + u16_at(b, i)?; // cipher suites
    if i + 1 > rec_end {
        return None;
    }
    i += 1 + u8_at(b, i)?; // compression methods
    if i + 2 > rec_end {
        return None;
    }
    let ext_end = rec_end.min(i + 2 + u16_at(b, i)?);
    i += 2;
    while i + 4 <= ext_end {
        let (kind, len, data) = (u16_at(b, i)?, u16_at(b, i + 2)?, i + 4);
        if kind == 0 {
            // server_name: list length (2), name type (1, 0 = host name), name length (2), name
            if data + 5 > ext_end || b.get(data + 2) != Some(&0) {
                return None;
            }
            let n = u16_at(b, data + 3)?;
            let name = data + 5..data + 5 + n;
            return (name.end <= ext_end && n > 1).then_some(name);
        }
        i = data + len;
    }
    None
}

/// Turns one TLS record into several by cutting its body at `cuts` (offsets into `rec`, header
/// included). Each piece gets a copy of the header with its own length. Cuts that do not move
/// forward or fall outside the record are skipped.
fn reframe(rec: &[u8], cuts: &[usize]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut from = RECORD_HEADER;
    for &cut in cuts.iter().chain(std::iter::once(&rec.len())) {
        if cut <= from || cut > rec.len() {
            continue;
        }
        let Some(header) = rec.get(..RECORD_HEADER) else { return out };
        let Ok(len) = u16::try_from(cut - from) else { continue };
        let mut piece = Vec::with_capacity(RECORD_HEADER + cut - from);
        piece.extend_from_slice(&header[..3]);
        piece.extend_from_slice(&len.to_be_bytes());
        piece.extend_from_slice(&rec[from..cut]);
        out.push(piece);
        from = cut;
    }
    out
}

/// How to send the first bytes of a connection: a list of writes, each to leave as its own TCP
/// segment. Without a complete ClientHello carrying a server name, `buf` goes out whole. Bytes
/// after the first record become one more write.
pub fn split_hello(buf: &[u8], strategy: Strategy) -> Vec<Vec<u8>> {
    let whole = || vec![buf.to_vec()];
    let Some(sni) = find_sni(buf) else { return whole() };
    let Some(rec_len) = record_len(buf).filter(|&n| n <= buf.len()) else { return whole() };
    let (rec, rest) = buf.split_at(rec_len);
    let mid = sni.start + ((sni.end - sni.start) / 2).max(1);
    let mut parts = match strategy {
        Strategy::Split => vec![rec[..mid].to_vec(), rec[mid..].to_vec()],
        Strategy::Tlsrec => vec![reframe(rec, &[mid]).concat()],
        Strategy::Multi => {
            let mut records = reframe(rec, &[sni.start + 1, mid, (mid + 1).max(sni.end - 1)]).into_iter();
            let Some(first) = records.next() else { return whole() };
            let (head, tail) = first.split_at(1.min(first.len()));
            [head.to_vec(), tail.to_vec()].into_iter().chain(records).collect()
        }
        Strategy::TlsrecSplit => reframe(rec, &[mid]),
    };
    if !rest.is_empty() {
        parts.push(rest.to_vec());
    }
    parts
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A minimal but well-formed ClientHello record for `host`, with extensions around SNI.
    pub(crate) fn hello(host: &str) -> Vec<u8> {
        let name = host.as_bytes();
        let mut sni = Vec::new();
        sni.extend_from_slice(&((name.len() + 3) as u16).to_be_bytes());
        sni.push(0);
        sni.extend_from_slice(&(name.len() as u16).to_be_bytes());
        sni.extend_from_slice(name);
        let mut ext = vec![0x00, 0x17, 0x00, 0x00]; // extended_master_secret, empty
        ext.extend_from_slice(&[0x00, 0x00]);
        ext.extend_from_slice(&(sni.len() as u16).to_be_bytes());
        ext.extend_from_slice(&sni);
        ext.extend_from_slice(&[0x00, 0x15, 0x00, 0x04, 0, 0, 0, 0]); // padding after the name
        let mut body = vec![0x03, 0x03];
        body.extend_from_slice(&[7; 32]);
        body.push(32);
        body.extend_from_slice(&[9; 32]);
        body.extend_from_slice(&[0x00, 0x04, 0x13, 0x01, 0x13, 0x02]);
        body.extend_from_slice(&[0x01, 0x00]);
        body.extend_from_slice(&(ext.len() as u16).to_be_bytes());
        body.extend_from_slice(&ext);
        let mut hs = vec![CLIENT_HELLO, 0];
        hs.extend_from_slice(&(body.len() as u16).to_be_bytes());
        hs.extend_from_slice(&body);
        let mut rec = vec![HANDSHAKE, 0x03, 0x01];
        rec.extend_from_slice(&(hs.len() as u16).to_be_bytes());
        rec.extend_from_slice(&hs);
        rec
    }

    /// Joins the bodies of consecutive TLS records back into one handshake stream.
    pub(crate) fn unframe(mut bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        while let Some(len) = record_len(bytes) {
            out.extend_from_slice(&bytes[RECORD_HEADER..len]);
            bytes = &bytes[len..];
        }
        assert!(bytes.is_empty(), "trailing bytes that are not a record");
        out
    }

    #[test]
    fn finds_the_server_name() {
        let rec = hello("www.youtube.com");
        let sni = find_sni(&rec).unwrap();
        assert_eq!(&rec[sni.clone()], b"www.youtube.com");
        assert_eq!(record_len(&rec), Some(rec.len()));
        // a cut-off record still yields the name when the name itself is inside
        assert_eq!(find_sni(&rec[..sni.end]), Some(sni.clone()));
        assert_eq!(find_sni(&rec[..sni.end - 1]), None);
        assert_eq!(find_sni(&rec[..47]), None);
        let mut not_hello = rec.clone();
        not_hello[5] = 0x02;
        assert_eq!(find_sni(&not_hello), None);
        assert_eq!(find_sni(&[0x17; 100]), None);
        assert_eq!(find_sni(&hello("a")), None, "one-letter names are not cut");
    }

    #[test]
    fn never_panics_on_garbage() {
        let rec = hello("www.youtube.com");
        for len in 0..rec.len() {
            let mut b = rec[..len].to_vec();
            for s in Strategy::ALL {
                split_hello(&b, s);
            }
            if len > 10 {
                b[len / 2] ^= 0xff;
                b[len - 1] = 0xff;
                find_sni(&b);
                for s in Strategy::ALL {
                    split_hello(&b, s);
                }
            }
        }
    }

    #[test]
    fn strategies_cut_in_the_middle_of_the_name() {
        let rec = hello("www.youtube.com");
        let sni = find_sni(&rec).unwrap();
        let mid = sni.start + 7;

        let p = split_hello(&rec, Strategy::Split);
        assert_eq!(p, vec![rec[..mid].to_vec(), rec[mid..].to_vec()]);

        let p = split_hello(&rec, Strategy::TlsrecSplit);
        assert_eq!(p.len(), 2);
        assert_eq!(p[0].len(), mid);
        assert_eq!(&p[0][RECORD_HEADER..], &rec[RECORD_HEADER..mid]);
        assert!(p[0].ends_with(b"www.you") && p[1].ends_with(&rec[rec.len() - 3..]));
        assert_eq!(&p[1][RECORD_HEADER..RECORD_HEADER + 8], b"tube.com");
        assert_eq!(unframe(&p.concat()), unframe(&rec));

        let p = split_hello(&rec, Strategy::Tlsrec);
        assert_eq!(p.len(), 1);
        assert_eq!(p[0], split_hello(&rec, Strategy::TlsrecSplit).concat());

        let p = split_hello(&rec, Strategy::Multi);
        assert_eq!(p.len(), 5);
        assert_eq!(p[0], vec![HANDSHAKE]);
        let joined = p.concat();
        assert_eq!(unframe(&joined), unframe(&rec));
        assert_eq!(joined.len(), rec.len() + 3 * RECORD_HEADER);
    }

    #[test]
    fn trailing_bytes_and_incomplete_records() {
        let rec = hello("i.ytimg.com");
        let mut more = rec.clone();
        more.extend_from_slice(b"extra");
        let p = split_hello(&more, Strategy::Split);
        assert_eq!(p.len(), 3);
        assert_eq!(p[2], b"extra");
        assert_eq!(p.concat(), more);
        // the name is present but the record is not complete: sent as is
        let sni = find_sni(&rec).unwrap();
        let cut = &rec[..sni.end + 2];
        assert_eq!(split_hello(cut, Strategy::TlsrecSplit), vec![cut.to_vec()]);
        assert_eq!(split_hello(b"GET / HTTP/1.1\r\n", Strategy::Multi), vec![b"GET / HTTP/1.1\r\n".to_vec()]);
    }

    #[test]
    fn reframe_skips_bad_cuts() {
        let rec = hello("www.youtube.com");
        let r = reframe(&rec, &[3, 20, 20, 10, rec.len() + 5]);
        assert_eq!(r.len(), 2);
        assert_eq!(r[0].len(), 20);
        assert_eq!(unframe(&r.concat()), unframe(&rec));
    }
}
