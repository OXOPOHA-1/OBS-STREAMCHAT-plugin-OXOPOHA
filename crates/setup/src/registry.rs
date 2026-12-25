//! The few things done with the registry, below two roots that can be put elsewhere: the real ones,
//! or a file that only this program sees ([`Registry::in_file`]), which is how a made-up computer
//! gets its registry.

use std::io;
use std::path::Path;

use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, WIN32_ERROR};
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_ALL_ACCESS, KEY_READ, KEY_WRITE, REG_DWORD,
    REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE, RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegEnumValueW,
    RegLoadAppKeyW, RegOpenKeyExW, RegSetValueExW,
};
use windows::core::{HSTRING, PCWSTR, PWSTR};

/// Whose part of the registry: everybody's on this computer, or the current user's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hive {
    Machine,
    User,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value {
    Text(String),
    Number(u32),
}

pub struct Registry {
    machine: Key,
    user: Key,
    /// A made-up registry lets only an administrator write to [`Hive::Machine`], as Windows does.
    guarded: bool,
}

// The handles are only passed to functions that may be called from any thread.
unsafe impl Send for Registry {}
unsafe impl Sync for Registry {}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        // Closing one of the predefined roots does nothing.
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

fn check(status: WIN32_ERROR) -> io::Result<()> {
    if status == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(status.0 as i32)) }
}

fn create(root: HKEY, path: &str) -> io::Result<Key> {
    let mut key = HKEY::default();
    check(unsafe {
        RegCreateKeyExW(
            root,
            &HSTRING::from(path),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_READ | KEY_WRITE,
            None,
            &mut key,
            None,
        )
    })?;
    Ok(Key(key))
}

impl Registry {
    pub fn real() -> Self {
        Self { machine: Key(HKEY_LOCAL_MACHINE), user: Key(HKEY_CURRENT_USER), guarded: false }
    }

    /// A registry kept in a file of its own, apart from the one of Windows.
    #[cfg_attr(not(debug_assertions), allow(dead_code))]
    pub fn in_file(file: &Path, administrator: bool) -> io::Result<Self> {
        let mut root = HKEY::default();
        check(unsafe { RegLoadAppKeyW(&HSTRING::from(file), &mut root, KEY_ALL_ACCESS.0, 0, None) })?;
        let root = Key(root);
        Ok(Self { machine: create(root.0, "Machine")?, user: create(root.0, "User")?, guarded: !administrator })
    }

    /// The registry of the made-up computer of this name. All of them share one file: to load one
    /// takes Windows seconds when the disk is busy.
    #[cfg(test)]
    pub fn of_test(name: &str, administrator: bool) -> Self {
        static SHARED: std::sync::OnceLock<Registry> = std::sync::OnceLock::new();
        let shared = SHARED.get_or_init(|| {
            let folder = std::env::temp_dir().join("stream-chat-setup-tests");
            std::fs::create_dir_all(&folder).unwrap();
            // Those of earlier runs; one that is in use stays.
            for old in std::fs::read_dir(&folder).unwrap().flatten() {
                let _ = std::fs::remove_file(old.path());
            }
            Self::in_file(&folder.join(format!("{}.dat", std::process::id())), true).unwrap()
        });
        let part = |hive| create(shared.root(hive), name).unwrap();
        Self { machine: part(Hive::Machine), user: part(Hive::User), guarded: !administrator }
    }

    fn root(&self, hive: Hive) -> HKEY {
        match hive {
            Hive::Machine => self.machine.0,
            Hive::User => self.user.0,
        }
    }

    fn may_write(&self, hive: Hive) -> io::Result<()> {
        if self.guarded && hive == Hive::Machine { check(ERROR_ACCESS_DENIED) } else { Ok(()) }
    }

    /// The values of a key; empty if there is no such key. The name of the default value is "".
    pub fn values(&self, hive: Hive, path: &str) -> Vec<(String, Value)> {
        let mut key = HKEY::default();
        if check(unsafe { RegOpenKeyExW(self.root(hive), &HSTRING::from(path), None, KEY_READ, &mut key) }).is_err() {
            return Vec::new();
        }
        let key = Key(key);
        let mut out = Vec::new();
        // Names may be 16383 characters long; ours are folders and short words.
        let (mut name, mut data) = (vec![0u16; 16384], vec![0u8; 65536]);
        for index in 0.. {
            let (mut name_length, mut length, mut kind) = (name.len() as u32, data.len() as u32, 0u32);
            let status = unsafe {
                RegEnumValueW(
                    key.0,
                    index,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut name_length,
                    None,
                    Some(&mut kind),
                    Some(data.as_mut_ptr()),
                    Some(&mut length),
                )
            };
            match status {
                ERROR_SUCCESS => {}
                // Too long for the room given: none of the values looked for.
                windows::Win32::Foundation::ERROR_MORE_DATA => continue,
                _ => break,
            }
            let name = String::from_utf16_lossy(&name[..name_length as usize]);
            let bytes = &data[..length as usize];
            if kind == REG_SZ.0 {
                let units: Vec<u16> = bytes.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
                let end = units.iter().position(|unit| *unit == 0).unwrap_or(units.len());
                out.push((name, Value::Text(String::from_utf16_lossy(&units[..end]))));
            } else if kind == REG_DWORD.0
                && let Ok(number) = bytes.try_into()
            {
                out.push((name, Value::Number(u32::from_le_bytes(number))));
            }
        }
        out
    }

    pub fn text(&self, hive: Hive, path: &str, name: &str) -> Option<String> {
        self.values(hive, path).into_iter().find_map(|(other, value)| match value {
            Value::Text(text) if other.eq_ignore_ascii_case(name) => Some(text),
            _ => None,
        })
    }

    pub fn exists(&self, hive: Hive, path: &str) -> bool {
        let mut key = HKEY::default();
        let found =
            check(unsafe { RegOpenKeyExW(self.root(hive), &HSTRING::from(path), None, KEY_READ, &mut key) }).is_ok();
        if found {
            drop(Key(key));
        }
        found
    }

    /// Writes values into a key, which is made if it is not there. Other values stay.
    pub fn write(&self, hive: Hive, path: &str, values: &[(String, Value)]) -> io::Result<()> {
        self.may_write(hive)?;
        let key = create(self.root(hive), path)?;
        for (name, value) in values {
            let (kind, bytes): (REG_VALUE_TYPE, Vec<u8>) = match value {
                Value::Text(text) => (REG_SZ, text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()),
                Value::Number(number) => (REG_DWORD, number.to_le_bytes().to_vec()),
            };
            check(unsafe { RegSetValueExW(key.0, &HSTRING::from(name.as_str()), None, kind, Some(&bytes)) })?;
        }
        Ok(())
    }

    /// Deletes a key with everything in it. A key that is not there is no error.
    pub fn delete(&self, hive: Hive, path: &str) -> io::Result<()> {
        if !self.exists(hive, path) {
            return Ok(());
        }
        self.may_write(hive)?;
        match unsafe { RegDeleteTreeW(self.root(hive), &HSTRING::from(path)) } {
            ERROR_FILE_NOT_FOUND => Ok(()),
            status => check(status),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(text: &str) -> Value {
        Value::Text(text.into())
    }

    #[test]
    fn a_registry_in_a_file_keeps_values_and_guards_the_machines_part() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("registry.dat");
        let key = r"Software\Стрим\Copies";
        {
            let registry = Registry::in_file(&file, true).unwrap();
            let values = [("D:\\OBS".to_owned(), text("2.0.0")), ("Size".to_owned(), Value::Number(7))];
            registry.write(Hive::Machine, key, &values).unwrap();
            assert_eq!(registry.values(Hive::Machine, key), values);
            assert_eq!(registry.text(Hive::Machine, key, "d:\\obs").as_deref(), Some("2.0.0"));
            assert!(registry.values(Hive::User, key).is_empty());
        }
        let registry = Registry::in_file(&file, false).unwrap();
        assert_eq!(registry.text(Hive::Machine, key, "D:\\OBS").as_deref(), Some("2.0.0"));
        let denied = registry.write(Hive::Machine, key, &[]).unwrap_err();
        assert_eq!(denied.kind(), io::ErrorKind::PermissionDenied);
        assert!(registry.delete(Hive::Machine, key).is_err());
        registry.write(Hive::User, key, &[(String::new(), text("x"))]).unwrap();
        assert!(registry.exists(Hive::User, r"Software\Стрим"));
        registry.delete(Hive::User, r"Software\Стрим").unwrap();
        assert!(!registry.exists(Hive::User, r"Software\Стрим"));
        registry.delete(Hive::User, r"Software\Стрим").unwrap();
    }

    #[test]
    fn the_real_registry_can_be_read() {
        let version =
            Registry::real().text(Hive::Machine, r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuild");
        assert!(version.is_some_and(|build| build.parse::<u32>().is_ok()));
    }
}
