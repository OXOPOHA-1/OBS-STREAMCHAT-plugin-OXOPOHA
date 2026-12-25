//! The computer as the installer sees it: folders, registry, running programs, rights.
//!
//! Everything the installer reads or changes goes through a [`Computer`]. [`Computer::real`] is this
//! one. [`Computer::made_up`] lives in a single folder with a registry of its own and sees only
//! the programs that run from that folder; the tests install there, and a debug build does too when
//! `STREAM_CHAT_SETUP_COMPUTER` names such a folder.

use std::io;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, ERROR_ACCESS_DENIED, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetFileVersionInfoSizeW, GetFileVersionInfoW, MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW,
    VS_FIXEDFILEINFO, VerQueryValueW,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows::Win32::UI::Input::KeyboardAndMouse::IsWindowEnabled;
use windows::Win32::UI::Shell::{
    FOLDERID_LocalAppData, FOLDERID_ProgramData, FOLDERID_ProgramFilesX64, FOLDERID_ProgramFilesX86,
    FOLDERID_RoamingAppData, FOLDERID_Windows, KF_FLAG_DEFAULT, SHGetKnownFolderPath,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, EnumWindows, GW_OWNER, GetWindow, GetWindowTextW, GetWindowThreadProcessId, PostMessageW,
    WM_CLOSE,
};
use windows::core::{BOOL, GUID, HSTRING, PCWSTR, PWSTR};

use crate::registry::Registry;

/// The folders everything else is found from.
#[derive(Clone, Debug)]
pub struct Places {
    pub program_files: PathBuf,
    pub program_files_x86: PathBuf,
    pub program_data: PathBuf,
    /// `%APPDATA%`: where OBS keeps its settings.
    pub roaming: PathBuf,
    pub local: PathBuf,
    pub temp: PathBuf,
    /// The folder for temporary files of Windows itself.
    pub windows_temp: PathBuf,
}

pub struct Computer {
    pub places: Places,
    pub registry: Registry,
    administrator: bool,
    /// The folder a made-up computer lives in.
    made_up: Option<PathBuf>,
    /// A test's say on every change to a file, before it is made.
    #[cfg(test)]
    pub obstacle: Option<Obstacle>,
}

#[cfg(test)]
pub type Obstacle = Box<dyn Fn(Change, &Path) -> io::Result<()> + Send + Sync>;

/// A change to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Write,
    Rename,
    Delete,
}

/// A program that is running.
#[derive(Clone, Debug)]
pub struct Process {
    pub id: u32,
    /// `None`: Windows does not say where it runs from.
    pub path: Option<PathBuf>,
}

/// What came of asking a program to close.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Asked {
    Sent,
    /// It runs with more rights than this program and does not take messages from it.
    Refused,
    /// It has no window to send the message to, or shows a question that must be answered first.
    Busy,
}

/// A folder in which a made-up computer lets only an administrator write has a file of this name.
#[cfg(debug_assertions)]
pub const ADMINISTRATORS_ONLY: &str = ".administrators-only";

impl Computer {
    pub fn real() -> Self {
        let folder = |id: &GUID, usual: &str| known_folder(id).unwrap_or_else(|| PathBuf::from(usual));
        Self {
            places: Places {
                program_files: folder(&FOLDERID_ProgramFilesX64, r"C:\Program Files"),
                program_files_x86: folder(&FOLDERID_ProgramFilesX86, r"C:\Program Files (x86)"),
                program_data: folder(&FOLDERID_ProgramData, r"C:\ProgramData"),
                roaming: folder(&FOLDERID_RoamingAppData, ""),
                local: folder(&FOLDERID_LocalAppData, ""),
                temp: std::env::temp_dir(),
                windows_temp: folder(&FOLDERID_Windows, r"C:\Windows").join("Temp"),
            },
            registry: Registry::real(),
            administrator: elevated(),
            made_up: None,
            #[cfg(test)]
            obstacle: None,
        }
    }

    /// A computer that is nothing but a folder.
    #[cfg(debug_assertions)]
    pub fn made_up(root: &Path, administrator: bool) -> io::Result<Self> {
        Self::in_folder(root, administrator, || Registry::in_file(&root.join("registry.dat"), administrator))
    }

    #[cfg(debug_assertions)]
    pub fn in_folder(
        root: &Path,
        administrator: bool,
        registry: impl FnOnce() -> io::Result<Registry>,
    ) -> io::Result<Self> {
        let places = Places {
            program_files: root.join("Program Files"),
            program_files_x86: root.join("Program Files (x86)"),
            program_data: root.join("ProgramData"),
            roaming: root.join(r"Users\me\AppData\Roaming"),
            local: root.join(r"Users\me\AppData\Local"),
            temp: root.join("Temp"),
            windows_temp: root.join(r"Windows\Temp"),
        };
        for folder in [&places.temp, &places.windows_temp, &places.roaming, &places.local] {
            std::fs::create_dir_all(folder)?;
        }
        Ok(Self {
            places,
            registry: registry()?,
            administrator,
            made_up: Some(root.to_path_buf()),
            #[cfg(test)]
            obstacle: None,
        })
    }

    /// This computer, or the made-up one a debug build was told to use.
    pub fn current() -> io::Result<Self> {
        #[cfg(debug_assertions)]
        if let Some(root) = std::env::var_os("STREAM_CHAT_SETUP_COMPUTER") {
            return Self::made_up(Path::new(&root), std::env::var_os("STREAM_CHAT_SETUP_ADMINISTRATOR").is_some());
        }
        Ok(Self::real())
    }

    pub fn is_made_up(&self) -> bool {
        self.made_up.is_some()
    }

    /// Whether this process has administrator rights.
    pub fn administrator(&self) -> bool {
        self.administrator
    }

    /// Called before every change to a file; an error means the change does not happen.
    pub fn allow(&self, change: Change, path: &Path) -> io::Result<()> {
        #[cfg(test)]
        if let Some(obstacle) = &self.obstacle {
            obstacle(change, path)?;
        }
        #[cfg(debug_assertions)]
        if self.made_up.is_some()
            && !self.administrator
            && path.ancestors().any(|above| above.join(ADMINISTRATORS_ONLY).is_file())
        {
            return Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED.0 as i32));
        }
        let _ = (change, path);
        Ok(())
    }

    /// Whether files can be made and replaced in a folder, asked without changing anything. A folder
    /// that is not there yet is as writable as the one it would be made in.
    pub fn writable(&self, folder: &Path) -> bool {
        use std::os::windows::fs::OpenOptionsExt;
        const ADD_FILE_AND_FOLDER: u32 = 0x2 | 0x4;
        const BACKUP_SEMANTICS: u32 = 0x0200_0000;
        if self.allow(Change::Write, &folder.join("x")).is_err() {
            return false;
        }
        let Some(folder) = folder.ancestors().find(|above| above.is_dir()) else { return false };
        std::fs::OpenOptions::new().access_mode(ADD_FILE_AND_FOLDER).custom_flags(BACKUP_SEMANTICS).open(folder).is_ok()
    }

    /// Whether this process may move a file away, asked without doing it. A file that is not there is
    /// no obstacle, and one that is only in use right now is not a question of rights.
    pub fn removable(&self, file: &Path) -> bool {
        use std::os::windows::fs::OpenOptionsExt;
        const DELETE: u32 = 0x0001_0000;
        if self.allow(Change::Delete, file).is_err() {
            return false;
        }
        match std::fs::OpenOptions::new().access_mode(DELETE).share_mode(7).open(file) {
            Err(error) => error.raw_os_error() != Some(ERROR_ACCESS_DENIED.0 as i32),
            Ok(_) => true,
        }
    }

    /// Bytes free for this user on the drive a folder is on.
    pub fn free_space(&self, folder: &Path) -> Option<u64> {
        let folder = folder.ancestors().find(|above| above.is_dir())?;
        let mut free = 0u64;
        unsafe { GetDiskFreeSpaceExW(&HSTRING::from(folder), Some(&mut free), None, None) }.ok()?;
        Some(free)
    }

    /// Has Windows delete a file, or an empty folder, at the next start. Needs administrator rights.
    pub fn delete_at_restart(&self, path: &Path) -> bool {
        self.administrator
            && !self.is_made_up()
            && unsafe { MoveFileExW(&HSTRING::from(path), PCWSTR::null(), MOVEFILE_DELAY_UNTIL_REBOOT) }.is_ok()
    }

    /// The running programs with this file name.
    pub fn running(&self, name: &str) -> Vec<Process> {
        let mut found = Vec::new();
        unsafe {
            let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return found };
            let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
            let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
            while more {
                let end = entry.szExeFile.iter().position(|unit| *unit == 0).unwrap_or(entry.szExeFile.len());
                if String::from_utf16_lossy(&entry.szExeFile[..end]).eq_ignore_ascii_case(name) {
                    found.push(Process { id: entry.th32ProcessID, path: image_path(entry.th32ProcessID) });
                }
                more = Process32NextW(snapshot, &mut entry).is_ok();
            }
            let _ = CloseHandle(snapshot);
        }
        if let Some(root) = &self.made_up {
            found.retain(|process| process.path.as_deref().is_some_and(|path| inside(path, root)));
        }
        found
    }

    /// Asks a program to close as if its window had been closed by hand: it may ask back or stay.
    pub fn ask_to_close(&self, id: u32) -> Asked {
        let mut windows = Windows { of: id, found: Vec::new() };
        unsafe {
            let _ = EnumWindows(Some(add_window), LPARAM(&raw mut windows as isize));
            // What it asks back should come to the front, not blink in the taskbar.
            let _ = AllowSetForegroundWindow(id);
        }
        let main =
            windows.found.iter().find(|(_, title)| title.starts_with("OBS ")).or(match windows.found.as_slice() {
                [only] => Some(only),
                _ => None,
            });
        let Some((window, _)) = main else { return Asked::Busy };
        unsafe {
            if !IsWindowEnabled(*window).as_bool() {
                return Asked::Busy;
            }
            match PostMessageW(Some(*window), WM_CLOSE, WPARAM(0), LPARAM(0)) {
                Ok(()) => Asked::Sent,
                Err(_) => Asked::Refused,
            }
        }
    }

    /// Ends the on-screen chat: asked first, so that it remembers its place on the screen.
    pub fn end(&self, id: u32) {
        unsafe {
            let Ok(process) = OpenProcess(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, false, id) else { return };
            let asked = self.ask_to_close(id) == Asked::Sent;
            if !asked || WaitForSingleObject(process, 2000).0 != 0 {
                let _ = TerminateProcess(process, 0);
                WaitForSingleObject(process, 2000);
            }
            let _ = CloseHandle(process);
        }
    }
}

struct Windows {
    of: u32,
    found: Vec<(HWND, String)>,
}

unsafe extern "system" fn add_window(window: HWND, windows: LPARAM) -> BOOL {
    let windows = unsafe { &mut *(windows.0 as *mut Windows) };
    let mut id = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut id)) };
    if id == windows.of && unsafe { GetWindow(window, GW_OWNER) }.is_err() {
        let mut title = [0u16; 256];
        let length = unsafe { GetWindowTextW(window, &mut title) }.max(0) as usize;
        // Libraries keep nameless helper windows.
        if length > 0 {
            windows.found.push((window, String::from_utf16_lossy(&title[..length])));
        }
    }
    true.into()
}

fn image_path(id: u32) -> Option<PathBuf> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let mut buffer = vec![0u16; 32768];
        let mut length = buffer.len() as u32;
        let result = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut length);
        let _ = CloseHandle(process);
        result.ok()?;
        Some(PathBuf::from(String::from_utf16_lossy(&buffer[..length as usize])))
    }
}

fn elevated() -> bool {
    unsafe {
        let mut token = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut length = 0;
        let size = size_of::<TOKEN_ELEVATION>() as u32;
        let known =
            GetTokenInformation(token, TokenElevation, Some(&raw mut elevation as *mut _), size, &mut length).is_ok();
        let _ = CloseHandle(token);
        known && elevation.TokenIsElevated != 0
    }
}

fn known_folder(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let raw = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let path = PathBuf::from(String::from_utf16_lossy(raw.as_wide()));
        CoTaskMemFree(Some(raw.as_ptr() as *const _));
        Some(path)
    }
}

/// The version a program says it has: major, minor, patch.
pub fn file_version(file: &Path) -> Option<[u16; 3]> {
    let file = HSTRING::from(file);
    unsafe {
        let size = GetFileVersionInfoSizeW(&file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&file, None, size, data.as_mut_ptr() as *mut _).ok()?;
        let mut info: *const VS_FIXEDFILEINFO = std::ptr::null();
        let mut length = 0u32;
        let found =
            VerQueryValueW(data.as_ptr() as *const _, windows::core::w!("\\"), &raw mut info as *mut _, &mut length);
        if !found.as_bool() || info.is_null() {
            return None;
        }
        let (high, low) = ((*info).dwProductVersionMS, (*info).dwProductVersionLS);
        Some([(high >> 16) as u16, high as u16, (low >> 16) as u16])
    }
}

/// A path to compare with others: the real place of the file or folder, in one letter case.
pub fn key(path: &Path) -> String {
    let real = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let text = real.to_string_lossy().replace('/', "\\").to_lowercase();
    text.trim_start_matches(r"\\?\").trim_end_matches('\\').to_owned()
}

/// Whether `path` lies in `folder`.
pub fn inside(path: &Path, folder: &Path) -> bool {
    key(path).strip_prefix(&key(folder)).is_some_and(|rest| rest.starts_with('\\'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_compared_as_windows_does() {
        assert!(inside(Path::new(r"C:\OBS\bin\64bit\obs64.exe"), Path::new(r"c:\obs\")));
        assert!(!inside(Path::new(r"C:\OBS 2\obs64.exe"), Path::new(r"C:\OBS")));
        assert_eq!(key(Path::new("X:/нет/Такой/")), r"x:\нет\такой");
    }

    #[test]
    fn asking_about_rights_changes_nothing() {
        let root = tempfile::tempdir().unwrap();
        let computer = Computer::made_up(root.path(), false).unwrap();
        let folder = root.path().join("folder");
        std::fs::create_dir(&folder).unwrap();
        let file = folder.join("file");
        std::fs::write(&file, "x").unwrap();
        assert!(computer.writable(&folder) && computer.writable(&folder.join("not yet").join("deeper")));
        assert!(computer.removable(&file) && computer.removable(&folder.join("nothing")));
        std::fs::write(folder.join(ADMINISTRATORS_ONLY), "").unwrap();
        assert!(!computer.writable(&folder) && !computer.removable(&file));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        assert!(computer.free_space(&folder).unwrap() > 0);
    }

    #[test]
    fn what_windows_protects_is_seen_as_protected() {
        let computer = Computer::real();
        if !computer.administrator() {
            let system = computer.places.windows_temp.parent().unwrap().join("System32");
            assert!(!computer.writable(&system) && !computer.removable(&system.join("kernel32.dll")));
            assert!(file_version(&system.join("kernel32.dll")).is_some_and(|version| version[0] >= 10));
        }
        assert!(computer.places.program_files.is_dir() && computer.places.roaming.is_dir());
    }
}
