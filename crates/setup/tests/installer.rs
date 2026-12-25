//! The built installer, run without a window on a computer that is nothing but a folder (see
//! `Computer::made_up`): its command line, its exit codes, its second process with administrator
//! rights and the removal of itself.
#![cfg(windows)]

#[path = "../src/payload.rs"]
#[allow(dead_code)]
mod payload;
#[path = "../src/registry.rs"]
#[allow(dead_code)]
mod registry;

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};

use payload::Carried;
use registry::{Hive, Registry, Value};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
use windows::Win32::UI::Input::KeyboardAndMouse::{VIRTUAL_KEY, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_KEYDOWN, WM_KEYUP,
};
use windows::core::BOOL;

const BUILT: &str = env!("CARGO_BIN_EXE_stream-chat-setup");
const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\StreamChatForOBS";

struct World {
    folder: tempfile::TempDir,
}

impl World {
    fn new() -> Self {
        let world = Self { folder: tempfile::Builder::new().prefix("компьютер ").tempdir().unwrap() };
        std::fs::create_dir_all(world.path("Downloads")).unwrap();
        world.release("2.0");
        world
    }

    fn path(&self, below: &str) -> PathBuf {
        self.folder.path().join(below)
    }

    /// The installer as people download it, with a plugin that says which one it is.
    fn release(&self, plugin: &str) {
        let file = |name: &str| Carried { name: name.into(), bytes: format!("{plugin} {name}").into_bytes() };
        let whole = payload::pack(std::fs::read(BUILT).unwrap(), &[file("stream_chat.dll")]).unwrap();
        std::fs::write(self.path(r"Downloads\setup.exe"), whole).unwrap();
    }

    fn obs(&self, below: &str, version: &str) -> PathBuf {
        let folder = self.path(below);
        std::fs::create_dir_all(folder.join(r"bin\64bit")).unwrap();
        std::fs::create_dir_all(folder.join(r"obs-plugins\64bit")).unwrap();
        std::fs::write(folder.join(r"bin\64bit\obs64.exe"), "").unwrap();
        std::fs::write(folder.join(r"bin\64bit\obs64.version"), version).unwrap();
        folder
    }

    /// OBS where its installer puts it, in a folder only administrators may write to.
    fn protected_obs(&self) -> PathBuf {
        let folder = self.obs(r"Program Files\obs-studio", "33.0.3");
        std::fs::write(self.path(r"Program Files\.administrators-only"), "").unwrap();
        folder
    }

    fn run(&self, program: &Path, arguments: &[&str]) -> Output {
        self.command(program, arguments).output().unwrap()
    }

    fn command(&self, program: &Path, arguments: &[&str]) -> Command {
        let mut command = Command::new(program);
        command.args(arguments).env("STREAM_CHAT_SETUP_COMPUTER", self.folder.path());
        command
    }

    fn setup(&self, arguments: &[&str]) -> i32 {
        let output = self.run(&self.path(r"Downloads\setup.exe"), arguments);
        println!("{arguments:?}: {}", String::from_utf8_lossy(&output.stdout));
        output.status.code().unwrap()
    }

    fn registry(&self) -> Registry {
        Registry::in_file(&self.path("registry.dat"), false).unwrap()
    }

    fn log(&self) -> String {
        std::fs::read_to_string(self.path(r"Temp\Stream-Chat-Setup.log")).unwrap_or_default()
    }
}

fn plugin(obs: &Path) -> String {
    std::fs::read_to_string(obs.join(r"obs-plugins\64bit\stream_chat.dll")).unwrap_or_default()
}

#[test]
fn a_protected_obs_is_updated_and_cleaned_by_a_second_process_with_rights() {
    let world = World::new();
    let obs = world.protected_obs();
    let old_program = obs.join(r"obs-plugins\64bit\stream-chat-overlay.exe");
    std::fs::write(obs.join(r"obs-plugins\64bit\stream_chat.dll"), "beta.1").unwrap();
    std::fs::write(&old_program, "beta.1").unwrap();
    assert_eq!(world.setup(&["--silent"]), 0);
    assert_eq!(plugin(&obs), "2.0 stream_chat.dll");
    assert!(!old_program.exists());
    assert!(world.log().contains("[administrator] wrote"), "{}", world.log());
    world.release("2.1");
    assert_eq!(world.setup(&["/S"]), 0);
    assert_eq!(plugin(&obs), "2.1 stream_chat.dll");

    // Removed the way Windows does it: with the command from the list of installed apps.
    let text = |name| world.registry().text(Hive::Machine, ENTRY, name).unwrap();
    let own = PathBuf::from(text("InstallLocation"));
    let uninstaller = own.join("uninstall.exe");
    assert_eq!(text("QuietUninstallString"), format!("\"{}\" --uninstall --silent", uninstaller.display()));
    assert_eq!(
        std::fs::read(&uninstaller).unwrap(),
        std::fs::read(BUILT).unwrap(),
        "without what the installer carries"
    );
    let settings = world.path(r"Users\me\AppData\Roaming\obs-studio\plugin_config\stream_chat");
    std::fs::create_dir_all(&settings).unwrap();
    let output = world.run(&uninstaller, &["--uninstall", "--silent"]);
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(plugin(&obs), "");
    assert!(settings.is_dir() && !own.exists(), "{}", world.log());
    assert!(!world.registry().exists(Hive::Machine, ENTRY));
    // Nothing is left, and to remove it again is no error.
    assert_eq!(world.setup(&["--silent", "--uninstall", "--delete-settings"]), 0);
}

#[test]
fn an_obs_of_the_persons_own_needs_no_rights_and_settings_go_when_asked() {
    let world = World::new();
    let obs = world.obs(r"Игры\OBS", "31.0.0");
    std::fs::write(obs.join("portable_mode.txt"), "").unwrap();
    let folder = obs.display().to_string();
    assert_eq!(world.setup(&["--silent", "--obs-dir", &folder]), 0);
    assert!(!world.log().contains("[administrator]"));
    assert_eq!(plugin(&obs), "2.0 stream_chat.dll");
    let settings = obs.join(r"config\obs-studio\plugin_config\stream_chat");
    std::fs::create_dir_all(&settings).unwrap();
    // The folder is known now.
    assert_eq!(world.setup(&["--silent", "--uninstall", "--delete-settings"]), 0);
    assert!(plugin(&obs).is_empty() && !settings.exists());
    assert!(!world.registry().exists(Hive::User, ENTRY));
}

#[test]
fn the_plugin_goes_although_obs_itself_is_gone() {
    let world = World::new();
    let obs = world.obs(r"Игры\OBS", "31.0.0");
    assert_eq!(world.setup(&["--silent", "--obs-dir", &obs.display().to_string()]), 0);
    std::fs::remove_dir_all(obs.join("bin")).unwrap();
    assert_eq!(world.setup(&["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "--uninstall"]), 0);
    assert!(plugin(&obs).is_empty());
    assert!(!world.registry().exists(Hive::User, ENTRY));
}

#[test]
fn an_entry_of_one_user_becomes_one_for_everybody() {
    let world = World::new();
    let mine = world.obs("OBS", "33.0.3");
    assert_eq!(world.setup(&["--silent", "--obs-dir", &mine.display().to_string()]), 0);
    assert!(world.registry().exists(Hive::User, ENTRY));
    let protected = world.protected_obs();
    assert_eq!(world.setup(&["--silent", "--obs-dir", &protected.display().to_string()]), 0);
    let registry = world.registry();
    assert!(
        !registry.exists(Hive::User, ENTRY)
            && !world.path(r"Users\me\AppData\Local\Programs\Stream Chat for OBS Studio").exists()
    );
    assert_eq!(registry.values(Hive::Machine, &format!(r"{ENTRY}\Copies")).len(), 2);
    drop(registry);
    assert_eq!(world.setup(&["--silent", "--uninstall"]), 0);
    assert!(plugin(&mine).is_empty() && plugin(&protected).is_empty());
}

#[test]
fn every_way_to_fail_has_its_exit_code_and_changes_nothing() {
    let world = World::new();
    assert_eq!(world.setup(&["--silent"]), 3);
    assert_eq!(world.setup(&["--silent", "--frob"]), 1);
    let old = world.obs(r"Program Files\obs-studio", "29.1.3");
    assert_eq!(world.setup(&["--silent"]), 3, "too old");
    assert_eq!(plugin(&old), "");

    let obs = world.protected_obs();
    let setup = world.path(r"Downloads\setup.exe");
    let declined = world.command(&setup, &["--silent"]).env("STREAM_CHAT_SETUP_DECLINE", "1").status().unwrap();
    assert_eq!(declined.code(), Some(4));
    assert_eq!(world.run(Path::new(BUILT), &["--silent"]).status.code(), Some(1), "an installer without its files");
    assert_eq!(plugin(&obs), "");
    assert!(!world.registry().exists(Hive::Machine, ENTRY));

    let program = obs.join(r"bin\64bit\obs64.exe");
    std::fs::copy(std::env::current_exe().unwrap(), &program).unwrap();
    let mut running = Command::new(&program)
        .args(["--ignored", "--exact", "a_program_that_runs"])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let code = world.setup(&["--silent"]);
    running.kill().unwrap();
    running.wait().unwrap();
    assert_eq!(code, 2);
    assert_eq!(plugin(&obs), "");
    let log = world.log();
    assert!(log.contains("no suitable OBS Studio") && log.contains("ObsRunning") && log.contains("Declined"), "{log}");
}

/// Not a test: what stands in for a running OBS.
#[test]
#[ignore = "started by another test as a program of its own"]
fn a_program_that_runs() {
    std::thread::sleep(std::time::Duration::from_secs(60));
}

/// The window of a program, once there is one.
fn window_of(process: u32) -> HWND {
    unsafe extern "system" fn look(window: HWND, wanted: LPARAM) -> BOOL {
        let wanted = unsafe { &mut *(wanted.0 as *mut (u32, HWND)) };
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        let mut title = [0; 64];
        let length = unsafe { GetWindowTextW(window, &mut title) } as usize;
        let shown = unsafe { IsWindowVisible(window) }.as_bool();
        if process == wanted.0 && shown && String::from_utf16_lossy(&title[..length]).contains("Stream Chat") {
            wanted.1 = window;
        }
        true.into()
    }
    let mut wanted = (process, HWND::default());
    until("a window", || {
        let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut wanted as isize)) };
        !wanted.1.is_invalid()
    });
    wanted.1
}

fn until(what: &str, mut holds: impl FnMut() -> bool) {
    for _ in 0..1200 {
        if holds() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("waited in vain for {what}");
}

/// Ends the program also when the test fails.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The program as a person uses it, with a window that is drawn but not shown: Enter installs, Esc
/// closes.
#[test]
fn the_window_opens_installs_and_closes() {
    let world = World::new();
    let obs = world.protected_obs();
    let running = world
        .command(&world.path(r"Downloads\setup.exe"), &["--lang", "en"])
        .env("STREAM_CHAT_SETUP_UNSEEN", "1")
        .spawn()
        .unwrap();
    let mut running = Running(running);
    let window = window_of(running.0.id());
    // An error means that the window is gone: a program takes a moment to end after that.
    let press = |key: VIRTUAL_KEY, scan: isize| unsafe {
        let _ = PostMessageW(Some(window), WM_KEYDOWN, WPARAM(key.0.into()), LPARAM(scan << 16 | 1));
        let _ = PostMessageW(Some(window), WM_KEYUP, WPARAM(key.0.into()), LPARAM(scan << 16 | 0xC000_0001));
    };
    // Its header is drawn: a grey no window has by itself.
    until("the picture", || unsafe {
        let screen = GetDC(Some(window));
        let colour = GetPixel(screen, 8, 8);
        ReleaseDC(Some(window), screen);
        colour.0 == 0x0016_1616
    });
    // The search for OBS takes a moment; until then Enter does nothing.
    until("the plugin", || {
        press(VK_RETURN, 0x1C);
        std::thread::sleep(std::time::Duration::from_millis(500));
        !plugin(&obs).is_empty()
    });
    until("the end of the work", || world.log().contains("done: "));
    // Esc is not heard while the work goes on.
    until("the end", || {
        press(VK_ESCAPE, 0x01);
        std::thread::sleep(std::time::Duration::from_millis(200));
        running.0.try_wait().unwrap().is_some()
    });
    assert_eq!(running.0.wait().unwrap().code(), Some(0));
    assert_eq!(plugin(&obs), "2.0 stream_chat.dll");
}

#[test]
fn a_made_up_registry_is_written_by_the_administrators_process_only() {
    let world = World::new();
    let key = [("a".to_owned(), Value::Number(1))];
    assert!(world.registry().write(Hive::Machine, "Software", &key).is_err());
}

/// People start the installer from a folder full of other downloads, so it must not take a library
/// from there; and Windows shows its name when it asks for administrator rights.
#[test]
fn the_program_says_who_it_is_and_takes_libraries_from_windows_only() {
    let file = std::fs::read(BUILT).unwrap();
    let number = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap()) as usize;
    let header = number(0x3C);
    let (sections, optional) = (u16::from_le_bytes([file[header + 6], file[header + 7]]), 24 + header);
    let tables = header + 24 + usize::from(u16::from_le_bytes([file[header + 20], file[header + 21]]));
    let on_disk = |address: usize| {
        let table = (0..usize::from(sections)).map(|index| tables + 40 * index);
        table
            .filter(|at| (number(at + 12)..number(at + 12) + number(at + 8)).contains(&address))
            .map(|at| address - number(at + 12) + number(at + 20))
            .next()
            .unwrap()
    };
    // The tenth directory of a 64-bit program is its load configuration; the flag is 78 bytes in.
    let configuration = on_disk(number(optional + 112 + 10 * 8));
    assert_eq!(u16::from_le_bytes([file[configuration + 78], file[configuration + 79]]), 0x800);

    let contains = |bytes: &[u8]| file.windows(bytes.len()).any(|window| window == bytes);
    assert!(contains(b"level=\"asInvoker\"") && contains(b"PerMonitorV2"));
    for words in ["OXOPOHA", "Stream Chat for OBS Studio: setup"] {
        let wide: Vec<u8> = words.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(contains(&wide), "{words}");
    }
}
