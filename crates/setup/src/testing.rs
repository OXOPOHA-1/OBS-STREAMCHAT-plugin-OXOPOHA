//! A made-up computer for the tests.

use std::path::{Path, PathBuf};
use std::process::Child;

use crate::computer::{ADMINISTRATORS_ONLY, Computer};
use crate::engine::Listener;
use crate::obs::PLUGIN;
use crate::payload::{Carried, Payload};
use crate::registry::{Hive, Registry, Value};

pub struct World {
    pub computer: Computer,
    pub root: PathBuf,
    /// Deletes the folder at the end.
    _folder: tempfile::TempDir,
}

pub fn payload() -> Payload {
    let file = |name: &str, text: &str| Carried { name: name.into(), bytes: text.into() };
    Payload { files: vec![file(PLUGIN, "the new plugin")], bare: b"MZ the installer".to_vec() }
}

fn name_of(root: &Path) -> String {
    root.file_name().unwrap().to_string_lossy().into_owned()
}

impl World {
    pub fn new() -> Self {
        Self::as_user(false)
    }

    pub fn as_user(administrator: bool) -> Self {
        let folder = tempfile::Builder::new().prefix("компьютер ").tempdir().unwrap();
        let root = std::fs::canonicalize(folder.path()).unwrap();
        // Without the `\\?\` that canonicalize puts before it.
        let root = PathBuf::from(root.to_string_lossy().trim_start_matches(r"\\?\"));
        let computer =
            Computer::in_folder(&root, administrator, || Ok(Registry::of_test(&name_of(&root), administrator)))
                .unwrap();
        Self { computer, root, _folder: folder }
    }

    fn obs(&self, folder: PathBuf, version: &str) -> PathBuf {
        std::fs::create_dir_all(folder.join(r"bin\64bit")).unwrap();
        std::fs::create_dir_all(folder.join(r"obs-plugins\64bit")).unwrap();
        std::fs::write(folder.join(r"bin\64bit\obs64.exe"), "").unwrap();
        std::fs::write(folder.join(r"bin\64bit\obs64.version"), version).unwrap();
        std::fs::write(folder.join(r"obs-plugins\64bit\obs-browser.dll"), "of OBS").unwrap();
        folder
    }

    /// What the installer of OBS leaves behind. It writes for everybody, which only a registry opened
    /// by an administrator allows, so this opens it a second time.
    pub fn installed_obs(&self, version: &str) -> PathBuf {
        let folder = self.obs(self.root.join(r"Apps\OBS Studio"), version);
        self.write_machine(r"SOFTWARE\WOW6432Node\OBS Studio", "", &folder.display().to_string());
        folder
    }

    pub fn write_machine(&self, key: &str, name: &str, value: &str) {
        let registry = Registry::of_test(&name_of(&self.root), true);
        registry.write(Hive::Machine, key, &[(name.to_owned(), Value::Text(value.to_owned()))]).unwrap();
    }

    pub fn steam_obs(&self, version: &str) -> PathBuf {
        let steam = self.root.join("Steam");
        let library = self.root.join("Игры");
        let apps = library.join("steamapps");
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();
        std::fs::create_dir_all(&apps).unwrap();
        let path = library.display().to_string().replace('\\', r"\\");
        let list = format!("\"libraryfolders\"\n{{\n\t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{path}\"\n\t}}\n}}\n");
        std::fs::write(steam.join(r"steamapps\libraryfolders.vdf"), list).unwrap();
        std::fs::write(
            apps.join("appmanifest_1905180.acf"),
            "\"AppState\"\n{\n\t\"installdir\"\t\t\"OBS Studio\"\n}\n",
        )
        .unwrap();
        let place = steam.display().to_string().replace('\\', "/");
        self.computer
            .registry
            .write(Hive::User, r"Software\Valve\Steam", &[("SteamPath".into(), Value::Text(place))])
            .unwrap();
        self.obs(apps.join(r"common\OBS Studio"), version)
    }

    pub fn portable_obs(&self, name: &str, version: &str) -> PathBuf {
        let folder = self.obs(self.root.join(name), version);
        std::fs::write(folder.join("portable_mode.txt"), "").unwrap();
        folder
    }

    /// Lets only an administrator write into a folder, as Windows does with Program Files.
    pub fn protect(&self, folder: &Path) {
        std::fs::create_dir_all(folder).unwrap();
        std::fs::write(folder.join(ADMINISTRATORS_ONLY), "").unwrap();
    }

    /// Starts something that looks like OBS from the outside: this test program under its name, with
    /// a window nobody sees.
    pub fn run_obs(&self, folder: &Path) -> Child {
        self.run(&crate::obs::program(folder), "OBS 33.0.3 - Profile: Untitled")
    }

    pub fn run(&self, program: &Path, title: &str) -> Child {
        std::fs::copy(std::env::current_exe().unwrap(), program).unwrap();
        let child = std::process::Command::new(program)
            .args(["--ignored", "--exact", "testing::a_program_with_a_window"])
            .env("TITLE", title)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        // It says that its window is there by a file beside it.
        let ready = program.with_extension("ready");
        for _ in 0..400 {
            if ready.exists() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        std::fs::remove_file(ready).expect("the dummy did not start");
        child
    }

    /// Every file of the computer with its contents, except the registry, the log and the marks of a
    /// protected folder.
    pub fn files(&self) -> Vec<(String, Vec<u8>)> {
        fn walk(folder: &Path, root: &Path, out: &mut Vec<(String, Vec<u8>)>) {
            for entry in std::fs::read_dir(folder).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    walk(&path, root, out);
                } else {
                    let name = path.strip_prefix(root).unwrap().display().to_string();
                    let other = name.starts_with("registry.dat")
                        || name.ends_with(".log")
                        || name.ends_with(ADMINISTRATORS_ONLY);
                    if !other {
                        out.push((name, std::fs::read(&path).unwrap()));
                    }
                }
            }
        }
        let mut out = Vec::new();
        walk(&self.root, &self.root, &mut out);
        out.sort();
        out
    }
}

/// Keeps what the work tells.
#[derive(Default)]
pub struct Notes {
    pub progress: Vec<(usize, usize)>,
    pub log: Vec<String>,
}

impl Listener for Notes {
    fn progress(&mut self, done: usize, of: usize) {
        self.progress.push((done, of));
    }

    fn log(&mut self, line: &str) {
        self.log.push(line.to_owned());
    }
}

/// Not a test: what [`World::run`] starts. A window that is never shown, until it is closed.
#[test]
#[ignore = "started by other tests as a program of its own"]
fn a_program_with_a_window() {
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{HSTRING, w};
    let Ok(title) = std::env::var("TITLE") else { return };
    unsafe {
        let style = WS_OVERLAPPEDWINDOW;
        let window = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            &HSTRING::from(title),
            style,
            0,
            0,
            10,
            10,
            None,
            None,
            None,
            None,
        );
        let window = window.unwrap();
        std::fs::write(std::env::current_exe().unwrap().with_extension("ready"), "").unwrap();
        SetTimer(None, 0, 60_000, None);
        let mut message = MSG::default();
        while GetMessageW(&mut message, None, 0, 0).as_bool() {
            // After a minute whoever started it has forgotten it.
            if message.message == WM_TIMER || !IsWindow(Some(window)).as_bool() {
                break;
            }
            DispatchMessageW(&message);
            if !IsWindow(Some(window)).as_bool() {
                break;
            }
        }
    }
}
