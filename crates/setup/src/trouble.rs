//! What can go wrong, sorted by what the person can do about it.

use std::io;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// OBS was started again in the meantime.
    ObsRunning,
    InUse,
    NoRights,
    /// The person said no to the administrator prompt.
    Declined,
    /// A file vanished or was changed right after it was written, or Windows says it is infected.
    Antivirus,
    DiskFull,
    /// A folder that was there is gone.
    Missing,
    Other,
}

const KINDS: [(Kind, &str); 8] = [
    (Kind::ObsRunning, "obs-running"),
    (Kind::InUse, "in-use"),
    (Kind::NoRights, "no-rights"),
    (Kind::Declined, "declined"),
    (Kind::Antivirus, "antivirus"),
    (Kind::DiskFull, "disk-full"),
    (Kind::Missing, "missing"),
    (Kind::Other, "other"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trouble {
    pub kind: Kind,
    pub path: PathBuf,
    /// What Windows said, for the log.
    pub detail: String,
    /// Whether everything is as it was before.
    pub restored: bool,
}

impl Trouble {
    pub fn new(kind: Kind, path: &Path, detail: impl Into<String>) -> Self {
        Self { kind, path: path.to_path_buf(), detail: detail.into(), restored: true }
    }

    pub fn from(error: &io::Error, path: &Path) -> Self {
        let kind = match error.raw_os_error() {
            // sharing violation, lock violation, a mapped file
            Some(32 | 33 | 1224) => Kind::InUse,
            // access denied, write protected, elevation required, blocked by policy
            Some(5 | 19 | 740 | 1260) => Kind::NoRights,
            // disk full, quota
            Some(39 | 112 | 1295) => Kind::DiskFull,
            // infected, removed as infected
            Some(225 | 226) => Kind::Antivirus,
            // no such file, path or drive
            Some(2 | 3 | 15 | 21) => Kind::Missing,
            _ => Kind::Other,
        };
        Self::new(kind, path, error.to_string())
    }

    /// One line, for the pipe between the two processes.
    pub fn to_line(&self) -> String {
        let name = KINDS.iter().find(|(kind, _)| *kind == self.kind).map_or("other", |(_, name)| name);
        let detail = self.detail.replace(['\t', '\r', '\n'], " ");
        format!("{name}\t{}\t{}\t{detail}", u8::from(self.restored), self.path.display())
    }

    pub fn from_line(line: &str) -> Option<Self> {
        let mut parts = line.splitn(4, '\t');
        let name = parts.next()?;
        let kind = KINDS.iter().find(|(_, other)| *other == name)?.0;
        let restored = parts.next()? == "1";
        Some(Self { kind, restored, path: PathBuf::from(parts.next()?), detail: parts.next()?.to_owned() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_kind_survives_the_way_through_the_pipe() {
        for (kind, _) in KINDS {
            let mut trouble = Trouble::new(kind, Path::new(r"D:\Игры\OBS"), "двe\tстроки");
            trouble.restored = kind != Kind::InUse;
            let back = Trouble::from_line(&trouble.to_line()).unwrap();
            assert_eq!(back, Trouble { detail: "двe строки".into(), ..trouble });
        }
        assert_eq!(Trouble::from_line("nonsense"), None);
    }
}
