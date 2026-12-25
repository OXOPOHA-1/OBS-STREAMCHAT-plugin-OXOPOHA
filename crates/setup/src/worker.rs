//! The step that needs administrator rights, in a process of its own.
//!
//! The window stays what it was, without rights; this program is started a second time, Windows asks,
//! and the second process does nothing but change the files. What to do is on its command line,
//! where nobody can change it any more; what became of it comes back through a pipe as lines of
//! text. It writes no file of the person's own: the log, too, goes through the pipe.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::FromRawHandle;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, HANDLE, HWND};
use windows::Win32::Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_INBOUND};
use windows::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT,
};
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{HSTRING, PCWSTR, w};

use crate::args::Worker;
use crate::computer::Computer;
use crate::engine::{Listener, Noted};
use crate::job::{self, News, Order, Run, Task};
use crate::payload::Payload;
use crate::registry::Hive;
use crate::trouble::{Kind, Trouble};

/// Starts the second process and waits for it. Returns the files it removed.
pub fn run_with_rights(run: &mut Run<'_>, order: &Order, others: &[Noted]) -> Result<Vec<PathBuf>, Trouble> {
    let fail = |error: std::io::Error| Trouble::new(Kind::Other, Path::new(""), format!("the second process: {error}"));
    let name = format!("stream-chat-setup-{}-{:016x}", std::process::id(), random());
    let pipe = listen(&name).map_err(fail)?;
    let (lines, news) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        for line in BufReader::new(accept(pipe)).lines().map_while(Result::ok) {
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let process = start(run.computer, &command_line(&name, order, others), run.window);
    let process = match process {
        Ok(process) => process,
        Err(error) => {
            hang_up(&name);
            let _ = reader.join();
            let declined = error.raw_os_error() == Some(ERROR_CANCELLED.0 as i32);
            return Err(if declined {
                Trouble::new(Kind::Declined, Path::new(""), "administrator rights were not given")
            } else {
                fail(error)
            });
        }
    };
    (run.news)(News::Working);
    // The reader ends when the second process does; if that one never called, this does it.
    let name = name.clone();
    let waiter = std::thread::spawn(move || {
        let code = process.wait();
        hang_up(&name);
        code
    });
    let mut removed = Vec::new();
    let mut result = None;
    for line in news {
        match Line::parse(&line) {
            Some(Line::Progress(done, of)) => run.progress(done, of),
            Some(Line::Log(text)) => run.log(&format!("[administrator] {text}")),
            Some(Line::Removed(path)) => removed.push(path),
            Some(Line::Done) => result = Some(Ok(())),
            Some(Line::Failed(trouble)) => result = Some(Err(trouble)),
            None => run.log(&format!("an unknown line from the second process: {line}")),
        }
    }
    let code = waiter.join().unwrap_or(u32::MAX);
    let _ = reader.join();
    result.unwrap_or_else(|| {
        Err(Trouble::new(Kind::Other, Path::new(""), format!("the second process ended with code {code}")))
    })?;
    Ok(removed)
}

/// The second process itself. Returns its exit code.
pub fn work(computer: &Computer, payload: Option<&Payload>, worker: &Worker) -> i32 {
    // Only a pipe of ours: the name must not lead anywhere else.
    if !worker.pipe.chars().all(|letter| letter.is_ascii_alphanumeric() || letter == '-') {
        return 1;
    }
    /// Whoever listens may learn who calls, but not act in this process's name.
    const SECURITY_IDENTIFICATION: u32 = 0x0001_0000;
    let call = std::fs::OpenOptions::new()
        .write(true)
        .security_qos_flags(SECURITY_IDENTIFICATION)
        .open(pipe_path(&worker.pipe));
    let Ok(pipe) = call else { return 1 };
    let mut caller = Caller(pipe);
    let hive = if computer.administrator() { Hive::Machine } else { Hive::User };
    let (last, code) = match job::change_files(computer, payload, &worker.order, &worker.others, hive, &mut caller) {
        Ok(removed) => {
            for path in removed {
                caller.send(&Line::Removed(path));
            }
            (Line::Done, 0)
        }
        Err(trouble) => (Line::Failed(trouble), 1),
    };
    caller.send(&last);
    code
}

/// The process that waits for the result. If it is gone, the work goes on all the same.
struct Caller(std::fs::File);

impl Caller {
    fn send(&mut self, line: &Line) {
        let _ = self.0.write_all(format!("{}\n", line.text()).as_bytes());
    }
}

impl Listener for Caller {
    fn progress(&mut self, done: usize, of: usize) {
        self.send(&Line::Progress(done, of));
    }

    fn log(&mut self, line: &str) {
        self.send(&Line::Log(line.replace(['\r', '\n'], " ")));
    }
}

#[derive(Debug, PartialEq)]
enum Line {
    Progress(usize, usize),
    Log(String),
    Removed(PathBuf),
    Done,
    Failed(Trouble),
}

impl Line {
    fn text(&self) -> String {
        match self {
            Line::Progress(done, of) => format!("progress\t{done}\t{of}"),
            Line::Log(text) => format!("log\t{text}"),
            Line::Removed(path) => format!("removed\t{}", path.display()),
            Line::Done => "done\t".to_owned(),
            Line::Failed(trouble) => format!("failed\t{}", trouble.to_line()),
        }
    }

    fn parse(line: &str) -> Option<Self> {
        let (kind, rest) = line.split_once('\t')?;
        Some(match kind {
            "progress" => {
                let (done, of) = rest.split_once('\t')?;
                Line::Progress(done.parse().ok()?, of.parse().ok()?)
            }
            "log" => Line::Log(rest.to_owned()),
            "removed" => Line::Removed(PathBuf::from(rest)),
            "done" => Line::Done,
            "failed" => Line::Failed(Trouble::from_line(rest)?),
            _ => return None,
        })
    }
}

fn command_line(pipe: &str, order: &Order, others: &[Noted]) -> String {
    let mut line = format!("--worker {pipe}");
    if order.task != Task::Install {
        line.push_str(" --uninstall");
    }
    for folder in &order.folders {
        line.push_str(&format!(" --obs-dir {}", quoted(&folder.display().to_string())));
    }
    for (folder, version) in others {
        line.push_str(&format!(" --other {}", quoted(&format!("{version}|{folder}"))));
    }
    line
}

/// A path as one argument. It cannot contain a quotation mark; a backslash before the closing one has
/// to be written twice.
fn quoted(text: &str) -> String {
    let end = if text.ends_with('\\') { "\\" } else { "" };
    format!("\"{text}{end}\"")
}

fn pipe_path(name: &str) -> OsString {
    format!(r"\\.\pipe\{name}").into()
}

struct Pipe(HANDLE);
unsafe impl Send for Pipe {}

fn listen(name: &str) -> std::io::Result<Pipe> {
    let path = HSTRING::from(pipe_path(name));
    let kind = PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    let pipe = unsafe {
        CreateNamedPipeW(&path, PIPE_ACCESS_INBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE, kind, 1, 4096, 65536, 0, None)
    };
    if pipe.is_invalid() { Err(std::io::Error::last_os_error()) } else { Ok(Pipe(pipe)) }
}

/// Waits for the call. An error here means that the caller was quicker, or has gone already.
fn accept(pipe: Pipe) -> std::fs::File {
    unsafe {
        let _ = ConnectNamedPipe(pipe.0, None);
        std::fs::File::from_raw_handle(pipe.0.0)
    }
}

/// Ends the wait of [`accept`] if nobody has called.
fn hang_up(name: &str) {
    let _ = std::fs::OpenOptions::new().write(true).open(pipe_path(name));
}

enum Process {
    Started(isize),
    Child(std::process::Child),
}

impl Process {
    fn wait(self) -> u32 {
        match self {
            Process::Started(handle) => unsafe {
                let handle = HANDLE(handle as *mut _);
                WaitForSingleObject(handle, INFINITE);
                let mut code = u32::MAX;
                let _ = GetExitCodeProcess(handle, &mut code);
                let _ = CloseHandle(handle);
                code
            },
            Process::Child(mut child) => {
                child.wait().ok().and_then(|status| status.code()).map_or(u32::MAX, |code| code as u32)
            }
        }
    }
}

/// Starts this program again as administrator. On a made-up computer Windows is not asked.
fn start(computer: &Computer, arguments: &str, window: isize) -> std::io::Result<Process> {
    let program = std::env::current_exe()?;
    if cfg!(debug_assertions) && computer.is_made_up() {
        if std::env::var_os("STREAM_CHAT_SETUP_DECLINE").is_some() {
            return Err(std::io::Error::from_raw_os_error(ERROR_CANCELLED.0 as i32));
        }
        let child = std::process::Command::new(program)
            .raw_arg(arguments)
            .env("STREAM_CHAT_SETUP_ADMINISTRATOR", "1")
            .spawn()?;
        return Ok(Process::Child(child));
    }
    let program: Vec<u16> = program.as_os_str().encode_wide().chain([0]).collect();
    let arguments = HSTRING::from(arguments);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        hwnd: HWND(window as *mut _),
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut info).is_err() {
            return Err(std::io::Error::last_os_error());
        }
    }
    if info.hProcess.is_invalid() {
        Err(std::io::Error::other("no process was started"))
    } else {
        Ok(Process::Started(info.hProcess.0 as isize))
    }
}

fn random() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new().build_hasher().finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_line_is_read_back_as_it_was_meant() {
        let order = Order {
            task: Task::Remove { delete_settings: false },
            folders: vec![r"D:\".into(), r"C:\Мои игры\OBS".into()],
        };
        let others = [(r"E:\OBS 2".to_owned(), "2.0.0-beta.1".to_owned())];
        let line = command_line("pipe-1", &order, &others);
        let read = crate::args::parse(split(&line).into_iter().map(OsString::from)).unwrap().worker.unwrap();
        assert_eq!(read.pipe, "pipe-1");
        assert_eq!((read.order.task, read.order.folders), (order.task, order.folders));
        assert_eq!(read.others, others);
    }

    /// The line taken apart by Windows itself.
    fn split(line: &str) -> Vec<String> {
        use windows::Win32::UI::Shell::CommandLineToArgvW;
        unsafe {
            let mut count = 0;
            let words = CommandLineToArgvW(&HSTRING::from(format!("setup.exe {line}")), &mut count);
            (1..count as usize).map(|at| (*words.add(at)).to_string().unwrap()).collect()
        }
    }

    #[test]
    fn lines_survive_the_pipe() {
        let trouble = Trouble::new(Kind::DiskFull, Path::new(r"D:\OBS\x.dll"), "нет места");
        for line in [
            Line::Progress(1, 5),
            Line::Log("a\tb".into()),
            Line::Removed(r"D:\чат.dll".into()),
            Line::Done,
            Line::Failed(trouble),
        ] {
            assert_eq!(Line::parse(&line.text()), Some(line));
        }
        assert_eq!(Line::parse("what"), None);
    }

    #[test]
    fn a_pipe_nobody_calls_does_not_hang() {
        let name = format!("stream-chat-setup-test-{}", std::process::id());
        let pipe = listen(&name).unwrap();
        assert!(listen(&name).is_err(), "a second listener could take the caller away");
        let reader = std::thread::spawn(move || BufReader::new(accept(pipe)).lines().count());
        hang_up(&name);
        assert_eq!(reader.join().unwrap(), 0);
    }
}
