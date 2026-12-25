//! The installer of Stream Chat: one program with one window.
//!
//! It finds every OBS Studio on the computer, waits until the chosen ones are closed, puts the plugin
//! into them and writes itself into the list of installed apps, from where it removes everything
//! again. See [`args::HELP`] for the way without a window.

#![cfg(windows)]
#![cfg_attr(not(test), windows_subsystem = "windows")]

mod args;
mod computer;
mod engine;
mod job;
mod log;
mod logo;
mod obs;
mod payload;
mod registry;
#[cfg(test)]
mod testing;
mod text;
mod trouble;
mod ui;
mod worker;

use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::Arc;

use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_ICONINFORMATION, MESSAGEBOX_STYLE, MessageBoxW};
use windows::core::HSTRING;

use args::Arguments;
use computer::{Computer, key};
use job::{Order, Run, Task};
use obs::{Obs, PLUGIN};
use payload::Payload;
use text::Lang;
use trouble::Kind;

const DONE: u8 = 0;
const FAILED: u8 = 1;
const OBS_RUNNING: u8 = 2;
const NO_OBS: u8 = 3;
const NO_RIGHTS: u8 = 4;

fn main() -> ExitCode {
    libraries_from_windows_only();
    let arguments = match args::parse(std::env::args_os().skip(1)) {
        Ok(arguments) => arguments,
        Err(mistake) => {
            // Without a window a wrong option must not wait for somebody to press OK.
            let quiet = std::env::args_os().any(|word| args::is_silent(&word.to_string_lossy().to_ascii_lowercase()));
            tell(&format!("{mistake}\n\n{}", args::HELP), quiet, MB_ICONERROR);
            return FAILED.into();
        }
    };
    if arguments.help {
        tell(args::HELP, arguments.silent, MB_ICONINFORMATION);
        return DONE.into();
    }
    let computer = match Computer::current() {
        Ok(computer) => computer,
        Err(error) => {
            tell(&error.to_string(), arguments.silent, MB_ICONERROR);
            return FAILED.into();
        }
    };
    let payload = std::env::current_exe().and_then(std::fs::read).ok().and_then(payload::unpack);
    if let Some(worker) = &arguments.worker {
        return (worker::work(&computer, payload.as_ref(), worker) as u8).into();
    }
    if arguments.silent {
        return silent(&computer, payload.as_ref(), &arguments).into();
    }
    let lang = arguments.lang.unwrap_or_else(Lang::of_windows);
    let shown = ui::show(Arc::new(computer), payload.map(Arc::new), lang, arguments.uninstall, arguments.folders);
    if let Err(error) = shown {
        tell(&format!("The window could not be opened: {error}\n\n{}", args::HELP), false, MB_ICONERROR);
        return FAILED.into();
    }
    DONE.into()
}

/// Does the work without a window and without waiting for anything.
fn silent(computer: &Computer, payload: Option<&Payload>, arguments: &Arguments) -> u8 {
    let known = engine::noted(computer);
    let ours = payload.and_then(|payload| payload.file(PLUGIN));
    let found: Vec<Obs> = if arguments.folders.is_empty() {
        obs::find(computer, &known, ours)
    } else {
        arguments.folders.iter().flat_map(|folder| obs::find_in(computer, folder, &known, ours)).collect()
    };
    let with_plugin = found.iter().any(Obs::has_plugin);
    // As in the window: an update goes where the plugin is, a first installation everywhere.
    let everywhere = !arguments.uninstall && (!arguments.folders.is_empty() || !with_plugin);
    let mut folders: Vec<PathBuf> = Vec::new();
    for obs in &found {
        let fits =
            if arguments.uninstall { obs.has_plugin() } else { obs.usable() && (everywhere || obs.has_plugin()) };
        if fits && !folders.iter().any(|folder| key(folder) == key(&obs.folder)) {
            folders.push(obs.folder.clone());
        }
    }
    let task =
        if arguments.uninstall { Task::Remove { delete_settings: arguments.delete_settings } } else { Task::Install };
    if folders.is_empty() && task == Task::Install {
        log::write(computer, &format!("no suitable OBS Studio among {found:?}"));
        say("no suitable OBS Studio was found; name its folder with --obs-dir");
        return NO_OBS;
    }
    let mut run = Run { computer, payload, news: &mut |_| {}, cancelled: None, window: 0 };
    match run.run(&Order { task, folders: folders.clone() }) {
        Ok(_) => {
            let done = if arguments.uninstall { "removed from" } else { "installed in" };
            for folder in folders {
                say(&format!("{done} {}", folder.display()));
            }
            DONE
        }
        Err(trouble) => {
            let [what, advice] = match trouble.kind {
                Kind::ObsRunning => ["OBS Studio is running.", "Close it first."],
                Kind::Declined => ["Administrator rights were not given.", "Run this command as an administrator."],
                kind => Lang::En.text().trouble(kind),
            };
            let place = trouble.path.display();
            say(&format!("{what} {place}\n{advice}\n{}\nlog: {}", trouble.detail, log::file(computer).display()));
            match trouble.kind {
                Kind::ObsRunning => OBS_RUNNING,
                Kind::Declined => NO_RIGHTS,
                _ => FAILED,
            }
        }
    }
}

/// Writes a line to the console this program was started from, if it was.
fn say(line: &str) {
    use std::io::Write;
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // Fails if the output goes to a file or a pipe already, which is as well.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    let _ = writeln!(std::io::stdout(), "{line}");
}

fn tell(words: &str, silent: bool, icon: MESSAGEBOX_STYLE) {
    say(words);
    if !silent {
        unsafe { MessageBoxW(None, &HSTRING::from(words), &HSTRING::from("Stream Chat"), icon) };
    }
}

/// People start the installer among their other downloads, and one of those may be named like a
/// library of Windows. Those named in the program itself are seen to by the build script.
fn libraries_from_windows_only() {
    use windows::Win32::System::LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories};
    unsafe {
        let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
    }
}
