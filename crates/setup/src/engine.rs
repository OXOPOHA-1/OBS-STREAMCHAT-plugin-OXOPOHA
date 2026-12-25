//! Putting the plugin's files in place and taking them away again: all of it, or nothing.
//!
//! No file is written over. The new one is written beside the old one under another name, read back
//! and compared; then the old one is renamed out of the way and the new one gets its name. Each step
//! is noted, and when one fails, the noted ones are undone in reverse. Only when everything is in
//! place are the old files deleted.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::computer::{Change, Computer};
use crate::obs::{self, FILES, OURS, OVERLAY};
use crate::payload::Payload;
use crate::registry::{Hive, Value};
use crate::trouble::{Kind, Trouble};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const NAME: &str = "Stream Chat for OBS Studio";
/// The entry in the list of installed apps of Windows, and below it the OBS folders the plugin was
/// put into, each with its version.
const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\StreamChatForOBS";
const COPIES: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\StreamChatForOBS\Copies";
/// The program that removes the plugin: this installer without the files it carries.
pub const UNINSTALLER: &str = "uninstall.exe";
const PAPERS: [(&str, &[u8]); 4] = [
    ("LICENSE.txt", include_bytes!("../../../LICENSE")),
    ("NOTICE.txt", include_bytes!("../../../NOTICE")),
    ("THIRD-PARTY.txt", include_bytes!("../../../THIRD-PARTY.md")),
    ("THIRD-PARTY-LICENSES.txt", include_bytes!("../../../THIRD-PARTY-LICENSES.txt")),
];
/// An uninstaller that was running when it removed itself is left under such a name in a folder for
/// temporary files.
const LEFTOVER: &str = "stream-chat-setup-";
/// How long to wait for a file that something still holds: an antivirus looking at it, an OBS that
/// has just closed its window.
const PATIENCE: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 6 });

/// An OBS folder and the version of the plugin in it.
pub type Noted = (String, String);

/// The folder of the uninstaller.
pub fn own_folder(computer: &Computer, hive: Hive) -> PathBuf {
    match hive {
        Hive::Machine => computer.places.program_files.join(NAME),
        Hive::User => computer.places.local.join("Programs").join(NAME),
    }
}

/// The OBS folders written down by earlier installations, in both parts of the registry.
pub fn noted(computer: &Computer) -> Vec<Noted> {
    let mut all: Vec<Noted> = Vec::new();
    for hive in [Hive::Machine, Hive::User] {
        for (folder, value) in computer.registry.values(hive, COPIES) {
            let Value::Text(version) = value else { continue };
            if !all.iter().any(|(other, _)| other.eq_ignore_ascii_case(&folder)) {
                all.push((folder, version));
            }
        }
    }
    all
}

/// Whether Windows lists the plugin among the installed apps.
pub fn listed(computer: &Computer, hive: Hive) -> bool {
    computer.registry.exists(hive, ENTRY)
}

/// The plugin's files in an OBS folder, wherever this OBS would load them from.
pub fn present(computer: &Computer, folder: &Path) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = OURS.iter().map(|name| obs::modules(folder).join(name)).collect();
    files.retain(|file| file.exists());
    files.extend(obs::strays(computer, folder));
    files
}

/// Whether this process lacks the rights to change these OBS folders. `adding`: files will be put
/// there, not only taken away.
pub fn needs_rights(computer: &Computer, folders: &[PathBuf], adding: bool) -> bool {
    let closed = |folder: &PathBuf| {
        (adding && !computer.writable(&obs::modules(folder)))
            || present(computer, folder).iter().any(|file| !computer.removable(file))
    };
    !computer.administrator() && (listed(computer, Hive::Machine) || folders.iter().any(closed))
}

/// Ends the chat over the game that an earlier version runs from these folders as a program of its
/// own. It belongs to an OBS that is closing anyway.
pub fn close_overlay(computer: &Computer, folders: &[PathBuf]) {
    let files: Vec<String> =
        folders.iter().flat_map(|folder| present(computer, folder)).map(|file| crate::computer::key(&file)).collect();
    for process in computer.running(OVERLAY) {
        if process.path.as_deref().is_some_and(|path| files.contains(&crate::computer::key(path))) {
            computer.end(process.id);
        }
    }
}

/// What the work tells while it goes on: how much is done, and a line for the log.
pub trait Listener {
    fn progress(&mut self, done: usize, of: usize);
    fn log(&mut self, line: &str);
}

/// Puts the plugin into `folders`. `others` are the OBS folders that have it already and are left
/// alone. The entry in the list of installed apps goes into `hive`.
pub fn install(
    computer: &Computer,
    payload: &Payload,
    folders: &[PathBuf],
    others: &[Noted],
    hive: Hive,
    listener: &mut dyn Listener,
) -> Result<(), Trouble> {
    let mut work = Work::new(computer, listener);
    let result = (|| {
        work.check_obs(folders)?;
        work.check_space(payload, folders, hive)?;
        let own = own_folder(computer, hive);
        let of = folders.len() * FILES.len() + 2;
        let mut done = 0;
        for folder in folders {
            for name in FILES {
                work.listener.progress(done, of);
                let bytes =
                    payload.file(name).ok_or_else(|| Trouble::new(Kind::Other, Path::new(name), "not carried"))?;
                work.replace(&obs::modules(folder).join(name), bytes)?;
                done += 1;
            }
            work.retire(&obs::modules(folder).join(OVERLAY))?;
            for stray in obs::strays(computer, folder) {
                work.log(&format!("another copy, removed: {}", stray.display()));
                work.set_aside(&stray)?;
            }
        }
        work.listener.progress(done, of);
        work.replace(&own.join(UNINSTALLER), &payload.bare)?;
        for (name, bytes) in PAPERS {
            work.replace(&own.join(name), bytes)?;
        }
        work.listener.progress(done + 1, of);
        let mut copies: Vec<Noted> =
            folders.iter().map(|folder| (folder.display().to_string(), VERSION.to_owned())).collect();
        copies.extend(others.iter().filter(|(folder, _)| !folders.iter().any(|new| same_place(new, folder))).cloned());
        work.list(hive, &copies, payload.bare.len())?;
        // An antivirus may take its time: what was written must still be there at the end.
        for folder in folders {
            for name in FILES {
                work.verify(&obs::modules(folder).join(name), payload.file(name).unwrap_or_default())?;
            }
        }
        work.check_obs(folders)
    })();
    work.finish(result)
}

/// Takes the plugin out of `folders` and returns the files that were removed. `others` are the OBS
/// folders that keep it; without any, the uninstaller and the entry in the list of apps go too.
pub fn remove(
    computer: &Computer,
    folders: &[PathBuf],
    others: &[Noted],
    hive: Hive,
    listener: &mut dyn Listener,
) -> Result<Vec<PathBuf>, Trouble> {
    let mut work = Work::new(computer, listener);
    let mut removed = Vec::new();
    let result = (|| {
        work.check_running(folders)?;
        for (done, folder) in folders.iter().enumerate() {
            work.listener.progress(done, folders.len() + 1);
            for file in present(computer, folder) {
                work.set_aside(&file)?;
                removed.push(file);
            }
        }
        work.listener.progress(folders.len(), folders.len() + 1);
        match others {
            [] => work.unlist(hive),
            _ if listed(computer, hive) => work.list(hive, others, 0),
            _ => Ok(()),
        }
    })();
    work.finish(result)?;
    if others.is_empty() {
        remove_own_folder(computer, hive, listener);
    }
    Ok(removed)
}

/// Forgets the current user's entry and uninstaller, after the same was written for everybody or
/// the plugin was removed by a process of an administrator.
pub fn drop_user_entry(computer: &Computer, listener: &mut dyn Listener) {
    if listed(computer, Hive::User) {
        match computer.registry.delete(Hive::User, ENTRY) {
            Ok(()) => listener.log("the entry of the current user was removed"),
            Err(error) => listener.log(&format!("the entry of the current user stays: {error}")),
        }
    }
    if own_folder(computer, Hive::User).exists() {
        remove_own_folder(computer, Hive::User, listener);
    }
}

/// Deletes the uninstaller and its papers. It is usually this very program: a running program cannot
/// be deleted, but it can be moved to a folder for temporary files.
fn remove_own_folder(computer: &Computer, hive: Hive, listener: &mut dyn Listener) {
    let own = own_folder(computer, hive);
    let temp = if hive == Hive::Machine { &computer.places.windows_temp } else { &computer.places.temp };
    delete_leftovers(temp);
    // A program that runs can only be moved within its drive, and the folder for temporary files may be on another one.
    let above = own.parent().unwrap_or(temp);
    delete_leftovers(above);
    for name in PAPERS.map(|(name, _)| name).into_iter().chain([UNINSTALLER]) {
        let file = own.join(name);
        if !file.exists() || delete(computer, &file).is_ok() {
            continue;
        }
        let name = format!("{LEFTOVER}{}.tmp", std::process::id());
        let away = [temp, above].map(|place| place.join(&name));
        if let Some(away) = away.into_iter().find(|away| std::fs::rename(&file, away).is_ok()) {
            let later = computer.delete_at_restart(&away);
            listener.log(&format!(
                "{} is running and was moved to {} (deleted at the next start: {later})",
                file.display(),
                away.display()
            ));
        } else {
            let later = computer.delete_at_restart(&file) && computer.delete_at_restart(&own);
            listener.log(&format!("{} could not be deleted (deleted at the next start: {later})", file.display()));
        }
    }
    if std::fs::remove_dir(&own).is_ok() {
        listener.log(&format!("removed {}", own.display()));
    }
}

fn delete_leftovers(temp: &Path) {
    for entry in std::fs::read_dir(temp).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(LEFTOVER) && name.ends_with(".tmp") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// What became of a folder with settings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Settings {
    Kept(PathBuf),
    Deleted(PathBuf),
    /// Another OBS that still has the plugin uses them too.
    Shared(PathBuf),
    /// Something in the folder could not be deleted.
    Stuck(PathBuf),
}

/// The settings (channels, styles, sign-in) of the OBS folders the plugin was removed from.
pub fn settings(computer: &Computer, folders: &[PathBuf], others: &[Noted], delete: bool) -> Vec<Settings> {
    let mut places: Vec<PathBuf> = Vec::new();
    for folder in folders {
        let place = obs::settings(computer, folder);
        if place.is_dir() && !places.contains(&place) {
            places.push(place);
        }
    }
    let used = |place: &PathBuf| others.iter().any(|(folder, _)| obs::settings(computer, Path::new(folder)) == *place);
    let decide = |place: PathBuf| {
        if !delete {
            Settings::Kept(place)
        } else if used(&place) {
            Settings::Shared(place)
        } else if std::fs::remove_dir_all(&place).is_ok() || !place.exists() {
            Settings::Deleted(place)
        } else {
            Settings::Stuck(place)
        }
    };
    places.into_iter().map(decide).collect()
}

fn same_place(folder: &Path, other: &str) -> bool {
    crate::computer::key(folder) == crate::computer::key(Path::new(other))
}

/// Deletes a file, also one marked read-only.
fn delete(computer: &Computer, file: &Path) -> io::Result<()> {
    computer.allow(Change::Delete, file)?;
    clear_read_only(file);
    std::fs::remove_file(file)
}

fn clear_read_only(file: &Path) {
    if let Ok(about) = std::fs::metadata(file) {
        let mut permissions = about.permissions();
        if permissions.readonly() {
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            let _ = std::fs::set_permissions(file, permissions);
        }
    }
}

/// Tries again for a while as long as something holds the file.
fn patiently(mut attempt: impl FnMut() -> io::Result<()>) -> io::Result<()> {
    let until = Instant::now() + PATIENCE;
    loop {
        match attempt() {
            Err(error) if matches!(error.raw_os_error(), Some(32 | 33 | 1224)) && Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(100));
            }
            result => return result,
        }
    }
}

/// `stream_chat.dll` -> `stream_chat.dll.new`. OBS loads `*.dll` only, so neither name can be taken
/// for a plugin.
fn beside(file: &Path, ending: &str) -> PathBuf {
    let mut name = file.as_os_str().to_owned();
    name.push(ending);
    PathBuf::from(name)
}

/// A step to undo.
enum Undo {
    Delete(PathBuf),
    /// A folder that was made.
    Folder(PathBuf),
    /// Move the first back to the second.
    Rename(PathBuf, PathBuf),
    /// Put the entry in the list of apps back as it was.
    Entry(Hive, Option<[Vec<(String, Value)>; 2]>),
}

struct Work<'a> {
    computer: &'a Computer,
    listener: &'a mut dyn Listener,
    undo: Vec<Undo>,
    /// Old files, deleted when everything else has succeeded.
    old: Vec<PathBuf>,
}

impl<'a> Work<'a> {
    fn new(computer: &'a Computer, listener: &'a mut dyn Listener) -> Self {
        Self { computer, listener, undo: Vec::new(), old: Vec::new() }
    }

    fn log(&mut self, line: &str) {
        self.listener.log(line);
    }

    fn check_obs(&mut self, folders: &[PathBuf]) -> Result<(), Trouble> {
        for folder in folders {
            if !obs::program(folder).is_file() {
                return Err(Trouble::new(Kind::Missing, folder, "there is no OBS in the folder"));
            }
        }
        self.check_running(folders)
    }

    fn check_running(&mut self, folders: &[PathBuf]) -> Result<(), Trouble> {
        match obs::in_the_way(self.computer, folders).first() {
            Some(process) => Err(Trouble::new(Kind::ObsRunning, Path::new(""), format!("process {}", process.id))),
            None => Ok(()),
        }
    }

    /// Room for everything that is about to be written, asked before anything is touched.
    fn check_space(&mut self, payload: &Payload, folders: &[PathBuf], hive: Hive) -> Result<(), Trouble> {
        const SPARE: u64 = 4 << 20;
        let plugin: u64 = payload.files.iter().map(|file| file.bytes.len() as u64).sum();
        let own = own_folder(self.computer, hive);
        let places =
            folders.iter().map(|folder| (folder.as_path(), plugin)).chain([(own.as_path(), payload.bare.len() as u64)]);
        let mut drives: Vec<(PathBuf, u64)> = Vec::new();
        for (folder, bytes) in places {
            let drive: PathBuf = folder.components().take(2).collect();
            match drives.iter_mut().find(|(other, _)| *other == drive) {
                Some((_, sum)) => *sum += bytes,
                None => drives.push((drive, bytes)),
            }
        }
        for (drive, bytes) in drives {
            if let Some(free) = self.computer.free_space(&drive)
                && free < bytes + SPARE
            {
                return Err(Trouble::new(Kind::DiskFull, &drive, format!("{free} bytes free, {bytes} needed")));
            }
        }
        Ok(())
    }

    fn make_folder(&mut self, folder: &Path) -> Result<(), Trouble> {
        if folder.is_dir() {
            return Ok(());
        }
        if let Some(parent) = folder.parent() {
            self.make_folder(parent)?;
        }
        let made = self.computer.allow(Change::Write, folder).and_then(|()| std::fs::create_dir(folder));
        made.map_err(|error| Trouble::from(&error, folder))?;
        self.undo.push(Undo::Folder(folder.to_path_buf()));
        Ok(())
    }

    /// Puts a file in place, instead of the one that may be there.
    fn replace(&mut self, file: &Path, bytes: &[u8]) -> Result<(), Trouble> {
        let new = beside(file, ".new");
        self.tidy(file)?;
        if let Some(folder) = file.parent() {
            self.make_folder(folder)?;
        }
        self.undo.push(Undo::Delete(new.clone()));
        let computer = self.computer;
        patiently(|| {
            use std::io::Write;
            computer.allow(Change::Write, &new)?;
            let mut out = std::fs::File::create(&new)?;
            out.write_all(bytes)?;
            // On the disk, not only on the way there, before the old file goes. The tests do without:
            // on a busy disk it takes seconds.
            if cfg!(test) { Ok(()) } else { out.sync_all() }
        })
        .map_err(|error| Trouble::from(&error, file))?;
        self.verify(&new, bytes).map_err(|trouble| Trouble { path: file.to_path_buf(), ..trouble })?;
        if file.exists() {
            self.set_aside(file)?;
        }
        self.rename(&new, file).map_err(|error| Trouble::from(&error, file))?;
        self.undo.push(Undo::Delete(file.to_path_buf()));
        self.verify(file, bytes)?;
        self.log(&format!("wrote {} ({} bytes)", file.display(), bytes.len()));
        Ok(())
    }

    /// Deals with what an installation that was cut off (a power failure) left beside a file.
    fn tidy(&mut self, file: &Path) -> Result<(), Trouble> {
        let old = beside(file, ".old");
        if old.exists() {
            if file.exists() {
                let _ = delete(self.computer, &old);
            } else {
                self.log(&format!("an earlier installation was cut off: {} is put back first", file.display()));
                self.rename(&old, file).map_err(|error| Trouble::from(&error, file))?;
            }
        }
        Ok(())
    }

    /// Takes away a file that only earlier versions had, and what a cut off installation left of it.
    fn retire(&mut self, file: &Path) -> Result<(), Trouble> {
        for scrap in [".old", ".new"].map(|ending| beside(file, ending)) {
            if scrap.exists() {
                let _ = delete(self.computer, &scrap);
            }
        }
        if file.exists() {
            self.log(&format!("not needed any more, removed: {}", file.display()));
            self.set_aside(file)?;
        }
        Ok(())
    }

    /// Moves a file out of the way, to be deleted at the end.
    fn set_aside(&mut self, file: &Path) -> Result<(), Trouble> {
        // A name that is still taken belongs to an old file somebody holds.
        let old = (0..100)
            .map(|number| beside(file, &if number == 0 { ".old".to_owned() } else { format!(".old{number}") }))
            .find(|old| !old.exists() || delete(self.computer, old).is_ok())
            .ok_or_else(|| Trouble::new(Kind::InUse, file, "no free name for the old file"))?;
        self.rename(file, &old).map_err(|error| Trouble::from(&error, file))?;
        self.undo.push(Undo::Rename(old.clone(), file.to_path_buf()));
        self.old.push(old);
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        patiently(|| {
            self.computer.allow(Change::Rename, from)?;
            std::fs::rename(from, to)
        })
    }

    /// Reads a file back. One that is gone or different right after it was written was taken by an
    /// antivirus: nothing else does that.
    fn verify(&self, file: &Path, bytes: &[u8]) -> Result<(), Trouble> {
        let mut there = Vec::new();
        let read = patiently(|| {
            there = std::fs::read(file)?;
            Ok(())
        });
        match read {
            Err(error) => {
                let trouble = Trouble::from(&error, file);
                let taken = matches!(trouble.kind, Kind::Missing | Kind::NoRights);
                Err(if taken { Trouble { kind: Kind::Antivirus, ..trouble } } else { trouble })
            }
            Ok(()) if there == bytes => Ok(()),
            Ok(()) => Err(Trouble::new(Kind::Antivirus, file, "the file is not what was written")),
        }
    }

    /// Notes the entry as it is now, to put it back if something fails.
    fn note_entry(&mut self, hive: Hive) {
        let registry = &self.computer.registry;
        let before = registry.exists(hive, ENTRY).then(|| [ENTRY, COPIES].map(|path| registry.values(hive, path)));
        self.undo.push(Undo::Entry(hive, before));
    }

    /// Writes the entry in the list of installed apps. `size` is that of the uninstaller, or 0 if the
    /// entry is there and only loses some of its copies.
    fn list(&mut self, hive: Hive, copies: &[Noted], size: usize) -> Result<(), Trouble> {
        self.note_entry(hive);
        let registry = &self.computer.registry;
        let own = own_folder(self.computer, hive);
        let uninstaller = own.join(UNINSTALLER).display().to_string();
        let text = |name: &str, value: String| (name.to_owned(), Value::Text(value));
        let number = |name: &str, value: u32| (name.to_owned(), Value::Number(value));
        let plugin = |folder: &str| {
            let sizes = FILES.map(|name| {
                std::fs::metadata(obs::modules(Path::new(folder)).join(name)).map_or(0, |about| about.len())
            });
            sizes.iter().sum::<u64>()
        };
        let bytes = size as u64 + copies.iter().map(|(folder, _)| plugin(folder)).sum::<u64>();
        let mut values = vec![number("EstimatedSize", (bytes / 1024) as u32)];
        if size > 0 {
            values.extend([
                text("DisplayName", NAME.to_owned()),
                text("DisplayVersion", VERSION.to_owned()),
                text("Publisher", "OXOPOHA".to_owned()),
                text("DisplayIcon", uninstaller.clone()),
                text("InstallLocation", own.display().to_string()),
                text("InstallDate", crate::log::today()),
                text("UninstallString", format!("\"{uninstaller}\" --uninstall")),
                text("QuietUninstallString", format!("\"{uninstaller}\" --uninstall --silent")),
                text("URLInfoAbout", env!("CARGO_PKG_REPOSITORY").to_owned()),
                text("HelpLink", format!("{}/issues", env!("CARGO_PKG_REPOSITORY"))),
                number("NoModify", 1),
                number("NoRepair", 1),
            ]);
        }
        let copies: Vec<(String, Value)> =
            copies.iter().map(|(folder, version)| text(folder, version.clone())).collect();
        let written = registry
            .write(hive, ENTRY, &values)
            .and_then(|()| registry.delete(hive, COPIES))
            .and_then(|()| registry.write(hive, COPIES, &copies));
        written.map_err(|error| Trouble::from(&error, Path::new(ENTRY)))
    }

    fn unlist(&mut self, hive: Hive) -> Result<(), Trouble> {
        self.note_entry(hive);
        self.computer.registry.delete(hive, ENTRY).map_err(|error| Trouble::from(&error, Path::new(ENTRY)))
    }

    /// The end: the old files go, or everything is put back.
    fn finish(mut self, result: Result<(), Trouble>) -> Result<(), Trouble> {
        match result {
            Ok(()) => {
                for old in std::mem::take(&mut self.old) {
                    if let Err(error) = delete(self.computer, &old) {
                        let later = self.computer.delete_at_restart(&old);
                        self.log(&format!(
                            "{} stays for now: {error} (deleted at the next start: {later})",
                            old.display()
                        ));
                    }
                    prune(self.computer, &old);
                }
                Ok(())
            }
            Err(mut trouble) => {
                self.log(&format!("failed: {}: {}", trouble.path.display(), trouble.detail));
                trouble.restored = self.roll_back();
                Err(trouble)
            }
        }
    }

    fn roll_back(&mut self) -> bool {
        let mut all = true;
        while let Some(step) = self.undo.pop() {
            let undone = match &step {
                Undo::Delete(file) => patiently(|| if file.exists() { delete(self.computer, file) } else { Ok(()) }),
                Undo::Folder(folder) => std::fs::remove_dir(folder),
                Undo::Rename(from, to) => patiently(|| std::fs::rename(from, to)),
                Undo::Entry(hive, before) => self.restore_entry(*hive, before.as_ref()),
            };
            if let Err(error) = undone {
                all = false;
                let what = match step {
                    Undo::Delete(path) | Undo::Folder(path) | Undo::Rename(_, path) => path,
                    Undo::Entry(..) => PathBuf::from(ENTRY),
                };
                self.log(&format!("could not be put back: {}: {error}", what.display()));
            }
        }
        if all {
            self.log("everything is as it was before");
        }
        all
    }

    fn restore_entry(&self, hive: Hive, before: Option<&[Vec<(String, Value)>; 2]>) -> io::Result<()> {
        let registry = &self.computer.registry;
        registry.delete(hive, ENTRY)?;
        if let Some([entry, copies]) = before {
            registry.write(hive, ENTRY, entry)?;
            registry.write(hive, COPIES, copies)?;
        }
        Ok(())
    }
}

/// Removes the folders a stray copy of the plugin leaves empty.
fn prune(computer: &Computer, file: &Path) {
    let shared = computer.places.program_data.join(r"obs-studio\plugins\stream_chat");
    for folder in file.ancestors().skip(1).take(3) {
        let own = folder.starts_with(&shared) || folder.ends_with(r"plugins\stream_chat");
        if !own || std::fs::remove_dir(folder).is_err() {
            break;
        }
    }
}

#[cfg(test)]
mod tests;
