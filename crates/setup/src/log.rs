//! The log file next to the temporary files, one for all runs.

use std::io::Write;
use std::path::PathBuf;

use windows::Win32::System::SystemInformation::GetLocalTime;

use crate::computer::Computer;

const FILE: &str = "Stream-Chat-Setup.log";
const LARGEST: u64 = 512 << 10;

pub fn file(computer: &Computer) -> PathBuf {
    computer.places.temp.join(FILE)
}

/// Adds a line. That it could not be written is no reason to stop.
pub fn write(computer: &Computer, line: &str) {
    let file = file(computer);
    if std::fs::metadata(&file).is_ok_and(|about| about.len() > LARGEST) {
        let _ = std::fs::remove_file(&file);
    }
    if let Ok(mut out) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let now = unsafe { GetLocalTime() };
        let _ = writeln!(
            out,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}  {line}",
            now.wYear, now.wMonth, now.wDay, now.wHour, now.wMinute, now.wSecond
        );
    }
}

/// The date as the list of installed apps wants it: `20261222`.
pub fn today() -> String {
    let now = unsafe { GetLocalTime() };
    format!("{:04}{:02}{:02}", now.wYear, now.wMonth, now.wDay)
}
