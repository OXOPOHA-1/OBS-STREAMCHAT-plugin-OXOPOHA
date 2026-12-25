//! Every OBS Studio on the computer, and the plugin in it.
//!
//! The plugin goes into `obs-plugins\64bit` of each OBS that was chosen, next to OBS's own modules:
//! OBS 30 to 33 look there whether they are installed, from Steam or portable (also when started
//! with `--portable`, which nothing on the disk tells), and its updater and Steam only touch files
//! from their own lists. `%ProgramData%\obs-studio\plugins`, the other place, is not read by a
//! portable OBS and would put the plugin into every other one at once. Copies found there, or in
//! the `plugins` folder of OBS 33, are removed: OBS would load them instead of, or besides, ours.

use std::path::{Path, PathBuf};

use crate::computer::{Computer, Process, file_version, key};
use crate::registry::Hive;

pub const PLUGIN: &str = "stream_chat.dll";
/// What is put into an OBS.
pub const FILES: [&str; 1] = [PLUGIN];
/// The chat over the game, which was a program of its own in earlier versions.
pub const OVERLAY: &str = "stream-chat-overlay.exe";
/// Every file that any version has put there.
pub const OURS: [&str; 2] = [PLUGIN, OVERLAY];

const PROGRAM: &str = "obs64.exe";
/// The first OBS that has everything the plugin asks for.
const OLDEST: u16 = 30;
/// OBS in Steam's shop.
const STEAM_APP: &str = "1905180";
const WINDOWS_LIST: &str = r"Microsoft\Windows\CurrentVersion\Uninstall\OBS Studio";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Installed,
    Steam,
    Portable,
}

/// Why the plugin cannot go into an OBS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Problem {
    TooOld,
    ThirtyTwoBit,
    Arm,
}

/// One OBS Studio.
#[derive(Clone, Debug)]
pub struct Obs {
    pub folder: PathBuf,
    pub kind: Kind,
    /// `None`: it does not say.
    pub version: Option<[u16; 3]>,
    pub problem: Option<Problem>,
    pub plugin: Plugin,
    pub running: bool,
}

/// The plugin as it was found in an OBS.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Plugin {
    Absent,
    /// The very files this installer carries.
    Same,
    /// Other files, with their version if the installer that put them there wrote it down.
    Other(Option<String>),
}

impl Obs {
    pub fn usable(&self) -> bool {
        self.problem.is_none()
    }

    pub fn has_plugin(&self) -> bool {
        self.plugin != Plugin::Absent
    }

    pub fn program(&self) -> PathBuf {
        program(&self.folder)
    }

    /// For example `33.0.3`.
    pub fn version_text(&self) -> String {
        self.version.map(|[major, minor, patch]| format!("{major}.{minor}.{patch}")).unwrap_or_default()
    }
}

pub fn program(folder: &Path) -> PathBuf {
    folder.join(r"bin\64bit").join(PROGRAM)
}

/// The folder the plugin goes into.
pub fn modules(folder: &Path) -> PathBuf {
    folder.join(r"obs-plugins\64bit")
}

fn is_obs(folder: &Path) -> bool {
    program(folder).is_file() || folder.join(r"bin\32bit\obs32.exe").is_file()
}

/// Whether an OBS keeps its settings in its own folder (the same marks OBS looks for). The one other
/// way, the switch `--portable`, leaves no trace on the disk.
pub fn portable(folder: &Path) -> bool {
    ["portable_mode", "obs_portable_mode", "portable_mode.txt", "obs_portable_mode.txt"]
        .iter()
        .any(|name| folder.join(name).exists())
}

/// Where the plugin's settings are for an OBS.
pub fn settings(computer: &Computer, folder: &Path) -> PathBuf {
    let config = if portable(folder) { folder.join("config") } else { computer.places.roaming.clone() };
    config.join(r"obs-studio\plugin_config\stream_chat")
}

/// Copies of the plugin in the other places this OBS loads modules from.
pub fn strays(computer: &Computer, folder: &Path) -> Vec<PathBuf> {
    let mut places = vec![folder.join(r"plugins\stream_chat")];
    if !portable(folder) {
        let shared = computer.places.program_data.join(r"obs-studio\plugins\stream_chat");
        places.push(shared.join(r"bin\64bit"));
        places.push(shared);
    }
    places.iter().flat_map(|place| OURS.map(|name| place.join(name))).filter(|file| file.is_file()).collect()
}

/// Looks for every OBS on the computer. `known` are folders to look at besides, for example those the
/// plugin was put into earlier; `ours` are the plugin's files as this installer carries them.
pub fn find(computer: &Computer, known: &[(String, String)], ours: Option<&[u8]>) -> Vec<Obs> {
    let mut folders: Vec<PathBuf> = installed(computer);
    folders.extend(steam(computer));
    folders.extend(running(computer).iter().filter_map(|process| process.path.as_deref()).filter_map(root_of));
    folders.push(computer.places.program_files.join("obs-studio"));
    folders.push(computer.places.program_files_x86.join("obs-studio"));
    folders.extend(known.iter().map(|(folder, _)| PathBuf::from(folder)));
    let mut seen = Vec::new();
    folders.retain(|folder| {
        let new = is_obs(folder) && !seen.contains(&key(folder));
        seen.push(key(folder));
        new
    });
    folders.iter().map(|folder| look_at(computer, folder, known, ours)).collect()
}

/// The OBS in a folder somebody chose: the folder itself, one inside OBS, or one that holds OBS.
pub fn find_in(computer: &Computer, chosen: &Path, known: &[(String, String)], ours: Option<&[u8]>) -> Vec<Obs> {
    let folders = match chosen.ancestors().take(4).find(|folder| is_obs(folder)) {
        Some(folder) => vec![folder.to_path_buf()],
        None => {
            let inside = std::fs::read_dir(chosen).into_iter().flatten().flatten().map(|entry| entry.path());
            inside.filter(|folder| is_obs(folder)).collect()
        }
    };
    folders.iter().map(|folder| look_at(computer, folder, known, ours)).collect()
}

fn look_at(computer: &Computer, folder: &Path, known: &[(String, String)], ours: Option<&[u8]>) -> Obs {
    let place = key(folder);
    let program = program(folder);
    let version =
        made_up_version(computer, &program).or_else(|| file_version(&program)).filter(|version| *version != [0; 3]);
    let problem = if !program.is_file() {
        Some(Problem::ThirtyTwoBit)
    } else if machine(&program) == Some(ARM64) {
        Some(Problem::Arm)
    } else if version.is_some_and(|[major, ..]| major < OLDEST) {
        Some(Problem::TooOld)
    } else {
        None
    };
    let installed = strays(computer, folder).into_iter().find(|file| file.ends_with(PLUGIN));
    let plugin = match std::fs::read(modules(folder).join(PLUGIN)) {
        Ok(bytes) if Some(bytes.as_slice()) == ours => Plugin::Same,
        Err(_) if installed.is_none() && !modules(folder).join(PLUGIN).exists() => Plugin::Absent,
        _ => {
            let noted =
                known.iter().find(|(folder, _)| key(Path::new(folder)) == place).map(|(_, version)| version.clone());
            // The same version with other bytes: somebody has replaced the files since.
            Plugin::Other(noted.filter(|version| version != env!("CARGO_PKG_VERSION")))
        }
    };
    let kind = if portable(folder) {
        Kind::Portable
    } else if place.contains(r"\steamapps\common\") {
        Kind::Steam
    } else {
        Kind::Installed
    };
    let running = running(computer).iter().any(|process| runs_from(process, folder));
    Obs { folder: folder.to_path_buf(), kind, version, problem, plugin, running }
}

/// The OBS programs that are running now.
pub fn running(computer: &Computer) -> Vec<Process> {
    computer.running(PROGRAM)
}

fn runs_from(process: &Process, folder: &Path) -> bool {
    process.path.as_deref().and_then(root_of).is_some_and(|root| key(&root) == key(folder))
}

/// Those running programs that hold files the installer has to replace. One that does not say where
/// it runs from is taken for one of them: better to wait than to break a running OBS.
pub fn in_the_way(computer: &Computer, folders: &[PathBuf]) -> Vec<Process> {
    let shared =
        folders.iter().any(|folder| strays(computer, folder).iter().any(|file| !crate::computer::inside(file, folder)));
    let concerns = |process: &Process| match process.path.as_deref().and_then(root_of) {
        None => true,
        Some(root) => (shared && !portable(&root)) || folders.iter().any(|folder| key(folder) == key(&root)),
    };
    running(computer).into_iter().filter(concerns).collect()
}

/// `<obs>` of `<obs>\bin\64bit\obs64.exe`.
fn root_of(program: &Path) -> Option<PathBuf> {
    program.ancestors().nth(3).map(Path::to_path_buf)
}

/// What the installer of OBS wrote down, in either half of the registry.
fn installed(computer: &Computer) -> Vec<PathBuf> {
    let registry = &computer.registry;
    let mut found = Vec::new();
    for (hive, software) in
        [(Hive::Machine, "SOFTWARE"), (Hive::Machine, r"SOFTWARE\WOW6432Node"), (Hive::User, "Software")]
    {
        found.extend(registry.text(hive, &format!(r"{software}\OBS Studio"), ""));
        let entry = format!(r"{software}\{WINDOWS_LIST}");
        found.extend(registry.text(hive, &entry, "InstallLocation"));
        let uninstaller = registry.text(hive, &entry, "UninstallString");
        found.extend(
            uninstaller.and_then(|line| Some(Path::new(line.trim_matches('"')).parent()?.display().to_string())),
        );
    }
    found.iter().map(|folder| PathBuf::from(folder.trim_matches('"'))).filter(|folder| folder.is_absolute()).collect()
}

/// OBS in every library folder of Steam.
fn steam(computer: &Computer) -> Vec<PathBuf> {
    let registry = &computer.registry;
    let mut places = vec![computer.places.program_files_x86.join("Steam")];
    places.extend(registry.text(Hive::User, r"Software\Valve\Steam", "SteamPath").map(PathBuf::from));
    places.extend(registry.text(Hive::Machine, r"SOFTWARE\WOW6432Node\Valve\Steam", "InstallPath").map(PathBuf::from));
    let mut libraries = places.clone();
    for place in &places {
        for list in [r"steamapps\libraryfolders.vdf", r"config\libraryfolders.vdf"] {
            let text = std::fs::read_to_string(place.join(list)).unwrap_or_default();
            libraries.extend(valve_values(&text, "path").into_iter().map(PathBuf::from));
        }
    }
    let mut found = Vec::new();
    for library in libraries {
        let apps = library.join("steamapps");
        let manifest = std::fs::read_to_string(apps.join(format!("appmanifest_{STEAM_APP}.acf"))).unwrap_or_default();
        let names = valve_values(&manifest, "installdir");
        // The name the folder has had so far, in case the manifest is damaged.
        found.extend(
            names.iter().map(String::as_str).chain(["OBS Studio"]).map(|name| PathBuf::from(windows_path(&apps, name))),
        );
    }
    found
}

fn windows_path(apps: &Path, name: &str) -> String {
    apps.join("common").join(name).to_string_lossy().replace('/', "\\")
}

/// Every value with this name in a file of Valve's format: `"name" "value"`, with `\` written twice.
fn valve_values(text: &str, name: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut rest = text;
    while let Some(start) = rest.find('"') {
        let mut word = String::new();
        let mut letters = rest[start + 1..].char_indices();
        let mut end = None;
        while let Some((at, letter)) = letters.next() {
            match letter {
                '"' => {
                    end = Some(at);
                    break;
                }
                '\\' => word.extend(letters.next().map(|(_, next)| next)),
                _ => word.push(letter),
            }
        }
        let Some(end) = end else { break };
        rest = &rest[start + 1 + end + 1..];
        // A name is followed by its value on the same line; one that is not opens a block.
        let line_ends = rest.split('"').next().is_some_and(|gap| gap.contains(['\n', '{', '}']));
        words.push((word, line_ends));
    }
    let mut found = Vec::new();
    let mut before: Option<String> = None;
    for (word, line_ends) in words {
        match before.take() {
            Some(key) => {
                if key.eq_ignore_ascii_case(name) {
                    found.push(word);
                }
            }
            None if !line_ends => before = Some(word),
            None => {}
        }
    }
    found
}

const ARM64: u16 = 0xAA64;

/// What processor a program is for, from its header.
fn machine(program: &Path) -> Option<u16> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(program).ok()?;
    let mut start = [0u8; 64];
    file.read_exact(&mut start).ok()?;
    if &start[..2] != b"MZ" {
        return None;
    }
    let header = u32::from_le_bytes(start[60..64].try_into().ok()?);
    file.seek(SeekFrom::Start(header.into())).ok()?;
    let mut signature = [0u8; 6];
    file.read_exact(&mut signature).ok()?;
    (&signature[..4] == b"PE\0\0").then(|| u16::from_le_bytes([signature[4], signature[5]]))
}

/// The OBS of a made-up computer is an empty file; its version lies beside it.
fn made_up_version(computer: &Computer, program: &Path) -> Option<[u16; 3]> {
    if !computer.is_made_up() {
        return None;
    }
    let text = std::fs::read_to_string(program.with_extension("version")).ok()?;
    let mut parts = text.trim().split('.').map(|part| part.parse().unwrap_or(0));
    Some([parts.next()?, parts.next().unwrap_or(0), parts.next().unwrap_or(0)])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{self, World};

    #[test]
    fn valves_format_is_read_with_its_escapes_and_blocks() {
        let text = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"C:\\\\Program Files (x86)\\\\Steam\"\n\t\t\"label\"\t\t\"\"\n\
                    \t\t\"apps\"\n\t\t{\n\t\t\t\"1905180\"\t\t\"437\"\n\t\t}\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\Игры\"\n\t}\n}\n";
        assert_eq!(valve_values(text, "path"), [r"C:\Program Files (x86)\Steam", r"D:\Игры"]);
        assert_eq!(valve_values("\"path\" \"unfinished", "path"), Vec::<String>::new());
        assert!(valve_values("", "path").is_empty());
    }

    #[test]
    fn an_installed_a_steam_and_a_portable_obs_are_found_once_each() {
        let world = World::new();
        let installed = world.installed_obs("33.0.3");
        let steam = world.steam_obs("32.1.0");
        let portable = world.portable_obs("Portable OBS", "31.0.0");
        let known = [(portable.display().to_string(), "2.0.0-beta.1".to_owned())];
        let found = find(&world.computer, &known, None);
        let seen: Vec<_> =
            found.iter().map(|obs| (key(&obs.folder), obs.kind, obs.version_text(), obs.problem)).collect();
        assert_eq!(
            seen,
            [
                (key(&installed), Kind::Installed, "33.0.3".to_owned(), None),
                (key(&steam), Kind::Steam, "32.1.0".to_owned(), None),
                (key(&portable), Kind::Portable, "31.0.0".to_owned(), None),
            ]
        );
        assert!(found.iter().all(|obs| !obs.has_plugin() && !obs.running));
    }

    #[test]
    fn an_obs_that_cannot_take_the_plugin_is_found_with_the_reason() {
        let world = World::new();
        world.installed_obs("29.1.3");
        let small = world.root.join("Old");
        std::fs::create_dir_all(small.join(r"bin\32bit")).unwrap();
        std::fs::write(small.join(r"bin\32bit\obs32.exe"), "").unwrap();
        let arm = world.portable_obs("Arm", "33.0.0");
        let mut header = vec![0u8; 80];
        header[..2].copy_from_slice(b"MZ");
        header[60] = 64;
        header[64..70].copy_from_slice(b"PE\0\0\x64\xAA");
        std::fs::write(program(&arm), header).unwrap();
        let unknown = world.portable_obs("Unknown", "");
        assert_eq!(find(&world.computer, &[], None)[0].problem, Some(Problem::TooOld));
        assert_eq!(find_in(&world.computer, &small, &[], None)[0].problem, Some(Problem::ThirtyTwoBit));
        assert_eq!(find_in(&world.computer, &arm, &[], None)[0].problem, Some(Problem::Arm));
        let unknown = &find_in(&world.computer, &unknown, &[], None)[0];
        assert_eq!((unknown.problem, unknown.version), (None, None));
    }

    #[test]
    fn a_chosen_folder_may_be_obs_itself_one_inside_it_or_the_one_that_holds_it() {
        let world = World::new();
        let obs = world.portable_obs(r"Программы\OBS", "33.0.3");
        for chosen in [obs.clone(), obs.join("bin"), obs.join(r"bin\64bit"), obs.parent().unwrap().to_path_buf()] {
            let found = find_in(&world.computer, &chosen, &[], None);
            assert_eq!(found.len(), 1, "{}", chosen.display());
            assert_eq!(key(&found[0].folder), key(&obs));
        }
        assert!(find_in(&world.computer, &world.computer.places.temp, &[], None).is_empty());
    }

    #[test]
    fn the_installed_plugin_is_recognised() {
        let world = World::new();
        let folder = world.installed_obs("33.0.3");
        let ours = testing::payload().file(PLUGIN).unwrap().to_vec();
        let look = |known: &[(String, String)]| find(&world.computer, known, Some(&ours))[0].plugin.clone();
        assert_eq!(look(&[]), Plugin::Absent);
        let file = modules(&folder).join(PLUGIN);
        std::fs::write(&file, &ours).unwrap();
        assert_eq!(look(&[]), Plugin::Same);
        std::fs::write(&file, "older").unwrap();
        assert_eq!(look(&[]), Plugin::Other(None));
        let noted = |version: &str| [(folder.display().to_string(), version.to_owned())];
        assert_eq!(look(&noted("2.0.0-beta.1")), Plugin::Other(Some("2.0.0-beta.1".into())));
        assert_eq!(look(&noted(env!("CARGO_PKG_VERSION"))), Plugin::Other(None));
        std::fs::remove_file(&file).unwrap();
        assert_eq!(look(&noted("2.0.0-beta.1")), Plugin::Absent);
        let shared = world.computer.places.program_data.join(r"obs-studio\plugins\stream_chat\bin\64bit");
        std::fs::create_dir_all(&shared).unwrap();
        std::fs::write(shared.join(PLUGIN), &ours).unwrap();
        assert_eq!(look(&[]), Plugin::Other(None));
    }

    #[test]
    fn a_running_obs_is_in_the_way_only_of_its_own_folder() {
        let world = World::new();
        let one = world.portable_obs("One", "33.0.3");
        let two = world.portable_obs("Two", "33.0.3");
        let mut dummy = world.run_obs(&one);
        assert_eq!(in_the_way(&world.computer, std::slice::from_ref(&one)).len(), 1);
        assert!(in_the_way(&world.computer, std::slice::from_ref(&two)).is_empty());
        assert_eq!(in_the_way(&world.computer, &[two, one.clone()]).len(), 1);
        // A running OBS is found although nothing else tells where it is.
        let found = find(&world.computer, &[], None);
        assert!(found.len() == 1 && found[0].running && key(&found[0].folder) == key(&one));
        dummy.kill().unwrap();
        dummy.wait().unwrap();
        assert!(in_the_way(&world.computer, &[one]).is_empty());
    }
}
