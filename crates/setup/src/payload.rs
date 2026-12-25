//! What the installer carries: files appended to its own executable after it was built, so that
//! one download holds everything, and the executable without them is what stays on the computer to
//! remove the plugin later.
//!
//! The file ends with a trailer: how many files there are (u32), where they start (u64), the
//! SHA-256 of everything before it and `SCHATSET`. Each file is its name's length (u16), its name
//! in UTF-8, its size (u64), its packed size (u64) and the bytes packed with Deflate.
//!
//! `examples/pack.rs` appends the files with [`pack`].

use std::io::{Read, Write};

use sha2::{Digest, Sha256};

const MAGIC: &[u8; 8] = b"SCHATSET";
const TRAILER: usize = 4 + 8 + 32 + 8;

/// One file the installer carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Carried {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Everything the installer carries, and the installer itself without it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Payload {
    pub files: Vec<Carried>,
    pub bare: Vec<u8>,
}

impl Payload {
    pub fn file(&self, name: &str) -> Option<&[u8]> {
        self.files.iter().find(|file| file.name == name).map(|file| file.bytes.as_slice())
    }
}

/// Takes an installer apart. `None` if it carries nothing or was damaged on the way: a download
/// that was cut short, a changed byte.
pub fn unpack(mut whole: Vec<u8>) -> Option<Payload> {
    let trailer = whole.len().checked_sub(TRAILER)?;
    let mut end = &whole[trailer..];
    let count = u32::from_le_bytes(take(&mut end)?);
    let start = usize::try_from(u64::from_le_bytes(take(&mut end)?)).ok()?;
    let hash: [u8; 32] = take(&mut end)?;
    if end != MAGIC || start > trailer || count > 64 || digest(&whole[..trailer + 12]) != hash {
        return None;
    }
    let mut rest = &whole[start..trailer];
    let mut files = Vec::new();
    for _ in 0..count {
        let length = u16::from_le_bytes(take(&mut rest)?);
        let name = String::from_utf8(cut(&mut rest, length.into())?.to_vec()).ok()?;
        let size = u64::from_le_bytes(take(&mut rest)?);
        let packed = usize::try_from(u64::from_le_bytes(take(&mut rest)?)).ok()?;
        let mut bytes = Vec::new();
        // One byte more than expected is enough to see that the size is wrong.
        let mut reader = flate2::read::DeflateDecoder::new(cut(&mut rest, packed)?).take(size.saturating_add(1));
        reader.read_to_end(&mut bytes).ok()?;
        if bytes.len() as u64 != size {
            return None;
        }
        files.push(Carried { name, bytes });
    }
    if !rest.is_empty() {
        return None;
    }
    whole.truncate(start);
    Some(Payload { files, bare: whole })
}

/// Appends files to an executable.
#[allow(dead_code)]
pub fn pack(mut exe: Vec<u8>, files: &[Carried]) -> std::io::Result<Vec<u8>> {
    let start = exe.len() as u64;
    for file in files {
        let mut packer = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        packer.write_all(&file.bytes)?;
        let packed = packer.finish()?;
        exe.extend((file.name.len() as u16).to_le_bytes());
        exe.extend(file.name.as_bytes());
        exe.extend((file.bytes.len() as u64).to_le_bytes());
        exe.extend((packed.len() as u64).to_le_bytes());
        exe.extend(packed);
    }
    exe.extend((files.len() as u32).to_le_bytes());
    exe.extend(start.to_le_bytes());
    exe.extend(digest(&exe));
    exe.extend(MAGIC);
    Ok(exe)
}

fn digest(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn cut<'a>(from: &mut &'a [u8], length: usize) -> Option<&'a [u8]> {
    let (head, tail) = from.split_at_checked(length)?;
    *from = tail;
    Some(head)
}

fn take<const N: usize>(from: &mut &[u8]) -> Option<[u8; N]> {
    cut(from, N)?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files() -> Vec<Carried> {
        vec![
            Carried { name: "stream_chat.dll".into(), bytes: (0..9000u32).map(|n| (n / 7) as u8).collect() },
            Carried { name: "пусто.txt".into(), bytes: Vec::new() },
        ]
    }

    #[test]
    fn what_was_packed_comes_back_and_the_bare_installer_is_as_before() {
        let packed = pack(b"MZ the installer".to_vec(), &files()).unwrap();
        let payload = unpack(packed).unwrap();
        assert_eq!(payload.files, files());
        assert_eq!(payload.bare, b"MZ the installer");
        assert_eq!(payload.file("stream_chat.dll").map(<[u8]>::len), Some(9000));
        assert_eq!(payload.file("other"), None);
    }

    #[test]
    fn a_bare_or_a_damaged_installer_carries_nothing() {
        assert_eq!(unpack(b"MZ the installer".to_vec()), None);
        assert_eq!(unpack(Vec::new()), None);
        let whole = pack(b"MZ the installer".to_vec(), &files()).unwrap();
        for length in [whole.len() - 1, whole.len() / 2, 20] {
            assert_eq!(unpack(whole[..length].to_vec()), None, "cut to {length}");
        }
        for at in 0..whole.len() {
            let mut changed = whole.clone();
            changed[at] ^= 0x10;
            assert_eq!(unpack(changed), None, "a changed byte at {at} went unnoticed");
        }
    }
}
