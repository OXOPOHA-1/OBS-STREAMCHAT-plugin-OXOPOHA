//! The command line.

use std::ffi::OsString;
use std::path::PathBuf;

use crate::engine::Noted;
use crate::job::{Order, Task};
use crate::text::Lang;

pub const HELP: &str = "\
Stream Chat for OBS Studio: setup

  (no options)        open the window
  --silent            install, update or repair without a window
  --uninstall         remove the plugin; with --silent without a window
  --obs-dir FOLDER    an OBS Studio folder (for a portable one); may be given several times.
                      Without it: every OBS that has the plugin, or else every OBS found
  --delete-settings   with --silent --uninstall: delete channels, styles and the sign-in too
  --lang en|ru|uk     the language of the window

Exit codes: 0 done, 1 failed, 2 OBS Studio is running, 3 no suitable OBS Studio found,
4 administrator rights were not given.
What was done is in %TEMP%\\Stream-Chat-Setup.log.";

#[derive(Debug, Default)]
pub struct Arguments {
    pub silent: bool,
    pub uninstall: bool,
    pub delete_settings: bool,
    pub folders: Vec<PathBuf>,
    pub lang: Option<Lang>,
    pub help: bool,
    /// This is the second process, the one with administrator rights.
    pub worker: Option<Worker>,
}

#[derive(Debug)]
pub struct Worker {
    pub pipe: String,
    pub order: Order,
    pub others: Vec<Noted>,
}

/// Whether this word, in small letters, asks for no window.
pub fn is_silent(word: &str) -> bool {
    const WORDS: [&str; 9] = ["--silent", "--quiet", "-s", "-q", "/s", "/q", "/silent", "/verysilent", "/quiet"];
    WORDS.contains(&word)
}

pub fn parse(arguments: impl Iterator<Item = OsString>) -> Result<Arguments, String> {
    let mut out = Arguments::default();
    let mut pipe = None;
    let mut others = Vec::new();
    let mut arguments = arguments.map(|argument| argument.to_string_lossy().into_owned());
    while let Some(argument) = arguments.next() {
        // Both `--name value` and `--name=value`.
        let (name, inline) = match argument.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name.to_owned(), Some(value.to_owned())),
            _ => (argument, None),
        };
        let mut value = || inline.clone().or_else(|| arguments.next()).ok_or_else(|| format!("{name} needs a value"));
        match name.to_ascii_lowercase().as_str() {
            word if is_silent(word) => out.silent = true,
            // Package managers say these to every installer. This one does neither anyway.
            "/norestart" | "/suppressmsgboxes" | "/sp-" => {}
            "--uninstall" | "/uninstall" => out.uninstall = true,
            "--delete-settings" => out.delete_settings = true,
            "--obs-dir" => {
                let folder = PathBuf::from(value()?);
                out.folders.push(std::path::absolute(&folder).map_err(|error| format!("--obs-dir: {error}"))?);
            }
            "--lang" => out.lang = Some(Lang::by_code(&value()?).ok_or("--lang is one of en, ru, uk")?),
            "--worker" => pipe = Some(value()?),
            "--other" => {
                let text = value()?;
                let (version, folder) = text.split_once('|').ok_or("--other needs a version and a folder")?;
                others.push((folder.to_owned(), version.to_owned()));
            }
            "--help" | "-h" | "/?" | "/help" => out.help = true,
            _ => return Err(format!("unknown option: {name}")),
        }
    }
    if let Some(pipe) = pipe {
        let task = if out.uninstall { Task::Remove { delete_settings: false } } else { Task::Install };
        out.worker = Some(Worker { pipe, order: Order { task, folders: std::mem::take(&mut out.folders) }, others });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(line: &[&str]) -> Result<Arguments, String> {
        parse(line.iter().map(OsString::from))
    }

    #[test]
    fn options_are_read_in_the_ways_people_and_package_managers_write_them() {
        let out = read(&["--silent", "--obs-dir", r"D:\OBS", r"--obs-dir=E:\OBS = 2", "--LANG", "uk"]).unwrap();
        assert!(out.silent && !out.uninstall && out.worker.is_none());
        assert_eq!(out.folders, [PathBuf::from(r"D:\OBS"), PathBuf::from(r"E:\OBS = 2")]);
        assert_eq!(out.lang, Some(Lang::Uk));
        let out = read(&["/S", "/uninstall", "--delete-settings"]).unwrap();
        assert!(out.silent && out.uninstall && out.delete_settings);
        assert!(read(&["/?"]).unwrap().help);
    }

    #[test]
    fn a_mistake_is_named() {
        assert_eq!(read(&["--frob"]).unwrap_err(), "unknown option: --frob");
        assert_eq!(read(&["--obs-dir"]).unwrap_err(), "--obs-dir needs a value");
        assert!(read(&["--lang", "de"]).is_err());
    }
}
