//! The file that remembers signed-in accounts between runs.
//!
//! One file, `accounts.dat`, in the folder given to [`crate::Accounts::new`]. It holds the
//! tokens, so it is never written in clear text where the platform offers something better:
//!
//! - **Windows**: the JSON is sealed with DPAPI (`CryptProtectData`, current-user scope, plus an
//!   application-specific entropy). Only the same Windows account on the same machine can open
//!   it; a copy taken elsewhere is useless.
//! - **Other systems**: there is no comparable per-user store without extra dependencies, so the
//!   JSON is written as is, in a file created with owner-only permissions (`0600`). Anyone who can
//!   read the user's files can read the tokens.
//!
//! A missing, damaged or foreign file (another account, another machine, an older format) simply
//! means "nobody is signed in". Its contents never reach the log.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

const FILE_NAME: &str = "accounts.dat";
/// Format marker in front of the (protected) payload.
const MAGIC: &[u8] = b"SCAC1\n";

/// Everything the file holds. Each platform owns one optional field.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct Saved {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub twitch: Option<SavedTwitch>,
}

/// A Twitch account. With `expired` set the tokens are empty and only the names are kept.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SavedTwitch {
    pub login: String,
    pub name: String,
    pub user_id: String,
    #[serde(default)]
    pub access: String,
    #[serde(default)]
    pub refresh: String,
    /// Wall-clock expiry of `access`, in Unix milliseconds.
    #[serde(default)]
    pub expires_at_ms: u64,
    #[serde(default)]
    pub expired: bool,
}

// Hand-written so that a stray `{:?}` can never print a token.
impl std::fmt::Debug for SavedTwitch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SavedTwitch")
            .field("login", &self.login)
            .field("user_id", &self.user_id)
            .field("expired", &self.expired)
            .finish_non_exhaustive()
    }
}

/// Reads and writes `accounts.dat`.
pub(crate) struct TokenFile {
    path: PathBuf,
}

impl TokenFile {
    pub fn new(dir: &Path) -> TokenFile {
        TokenFile { path: dir.join(FILE_NAME) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// What the file holds; empty when it is missing or cannot be read.
    pub fn load(&self) -> Saved {
        self.try_load().unwrap_or_else(|e| {
            log::warn!(target: "accounts", "cannot read {}: {e}", self.path.display());
            Saved::default()
        })
    }

    /// Like [`TokenFile::load`], but tells a file that cannot be read now (another program holds
    /// it) from a missing one.
    pub fn try_load(&self) -> std::io::Result<Saved> {
        let bytes = match fs::read(&self.path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Saved::default()),
            read => read?,
        };
        Ok(decode(&bytes).unwrap_or_else(|| {
            log::warn!(target: "accounts", "{} is damaged or belongs to another account; signed out", self.path.display());
            Saved::default()
        }))
    }

    pub fn save(&self, saved: &Saved) -> std::io::Result<()> {
        let json = serde_json::to_vec(saved).map_err(std::io::Error::other)?;
        let sealed = protect::seal(&json)?;
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&sealed);
        write_private(&self.path, &bytes)
    }

    pub fn remove(&self) {
        if let Err(e) = fs::remove_file(&self.path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            log::warn!(target: "accounts", "cannot remove {}: {e}", self.path.display());
        }
    }
}

fn decode(bytes: &[u8]) -> Option<Saved> {
    let sealed = bytes.strip_prefix(MAGIC)?;
    let json = protect::open(sealed)?;
    serde_json::from_slice(&json).ok()
}

#[cfg(windows)]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    streamchat_core::store::write_atomic(path, bytes)
}

/// Like `write_atomic`, but the temporary file is created `0600`, so the tokens are never
/// readable by others, not even for a moment.
#[cfg(not(windows))]
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;

    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let result = (|| {
        let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        drop(f);
        fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

#[cfg(windows)]
mod protect {
    //! DPAPI, current-user scope.

    use std::ptr;

    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };

    /// Ties the sealed data to this application: other programs of the same user that call
    /// DPAPI without it cannot open the file by accident.
    const ENTROPY: &[u8] = b"Stream Chat accounts";

    fn blob(bytes: &[u8]) -> std::io::Result<CRYPT_INTEGER_BLOB> {
        let len = u32::try_from(bytes.len()).map_err(std::io::Error::other)?;
        // DPAPI never writes through an input blob; the cast only satisfies the C signature.
        Ok(CRYPT_INTEGER_BLOB { cbData: len, pbData: bytes.as_ptr().cast_mut() })
    }

    /// Copies a blob allocated by DPAPI and releases it.
    fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        if out.pbData.is_null() {
            return Vec::new();
        }
        // SAFETY: on success DPAPI returns `cbData` readable bytes at `pbData`, allocated with
        // `LocalAlloc`; we copy them once and free the allocation exactly once.
        unsafe {
            let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData.cast());
            bytes
        }
    }

    pub fn seal(data: &[u8]) -> std::io::Result<Vec<u8>> {
        let input = blob(data)?;
        let entropy = blob(ENTROPY)?;
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: ptr::null_mut() };
        // SAFETY: every pointer refers to a live blob for the duration of the call; the
        // description, reserved and prompt arguments may be null.
        let ok = unsafe {
            CryptProtectData(
                &input,
                ptr::null(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(take(out))
    }

    pub fn open(sealed: &[u8]) -> Option<Vec<u8>> {
        let input = blob(sealed).ok()?;
        let entropy = blob(ENTROPY).ok()?;
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: ptr::null_mut() };
        // SAFETY: as in `seal`; the description output pointer may be null.
        let ok = unsafe {
            CryptUnprotectData(
                &input,
                ptr::null_mut(),
                &entropy,
                ptr::null(),
                ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        (ok != 0).then(|| take(out))
    }
}

#[cfg(not(windows))]
mod protect {
    //! No sealing: the file's permissions are the protection (see the module docs).

    pub fn seal(data: &[u8]) -> std::io::Result<Vec<u8>> {
        Ok(data.to_vec())
    }

    pub fn open(sealed: &[u8]) -> Option<Vec<u8>> {
        Some(sealed.to_vec())
    }
}
