//! What the window asks of Windows: a folder, a page in the browser, a program to start.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};

use windows::Win32::Foundation::HWND;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemFree, CoUninitialize, IDispatch, IServiceProvider,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IShellBrowser, IShellDispatch2,
    IShellFolderViewDual, IShellWindows, SID_STopLevelBrowser, SIGDN_FILESYSPATH, SVGIO_BACKGROUND, SWC_DESKTOP,
    SWFO_NEEDDISPATCH, ShellExecuteW, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, SHOW_WINDOW_CMD, SW_SHOWNORMAL};
use windows::core::{BSTR, HSTRING, Interface, PCWSTR, w};

/// Lets the person show a folder. `None`: they did not. Meant for a thread of its own.
pub fn pick_folder(title: &str, window: isize) -> Option<PathBuf> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().ok()?;
        let picked = pick(title, window);
        CoUninitialize();
        picked
    }
}

unsafe fn pick(title: &str, window: isize) -> Option<PathBuf> {
    unsafe {
        let dialog: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog.SetOptions(dialog.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
        let _ = dialog.SetTitle(&HSTRING::from(title));
        dialog.Show((window != 0).then_some(HWND(window as *mut _))).ok()?;
        let raw = dialog.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let path = PathBuf::from(String::from_utf16_lossy(raw.as_wide()));
        CoTaskMemFree(Some(raw.as_ptr() as *const _));
        Some(path)
    }
}

pub fn open_page(address: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), &HSTRING::from(address), PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL);
    }
}

fn explorer() -> std::process::Command {
    let windows = std::env::var_os("WINDIR").map_or_else(|| r"C:\Windows".into(), PathBuf::from);
    std::process::Command::new(windows.join("explorer.exe"))
}

/// Shows a file in its folder.
pub fn show_file(file: &Path) {
    let _ = explorer().raw_arg(format!("/select,\"{}\"", file.display())).spawn();
}

/// Starts OBS from its own folder, without which it does not find its files.
pub fn start(program: &Path, administrator: bool) -> io::Result<()> {
    let folder = program.parent().unwrap_or(program);
    if administrator {
        // The desktop starts it the way a double click does, without this process's rights.
        let (file, place) = (program.to_owned(), folder.to_owned());
        let asked = std::thread::spawn(move || ask_the_desktop(&file, "", &place, SW_SHOWNORMAL)).join();
        match asked {
            Ok(Ok(())) => return Ok(()),
            // There is no desktop to ask, as when another shell is used.
            Ok(Err(error)) => crate::say(&format!("the desktop did not start OBS: {error}")),
            Err(_) => {}
        }
    }
    std::process::Command::new(program).current_dir(folder).spawn().map(drop)
}

/// Has a program started by the desktop, which runs with the ordinary rights of the person. Meant for a thread of its
/// own.
fn ask_the_desktop(program: &Path, arguments: &str, folder: &Path, show: SHOW_WINDOW_CMD) -> windows::core::Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let asked = through_the_desktop(program, arguments, folder, show);
        CoUninitialize();
        asked
    }
}

unsafe fn through_the_desktop(
    program: &Path,
    arguments: &str,
    folder: &Path,
    show: SHOW_WINDOW_CMD,
) -> windows::core::Result<()> {
    let text = |text: &std::ffi::OsStr| BSTR::from(text.to_string_lossy().as_ref());
    unsafe {
        let windows: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_LOCAL_SERVER)?;
        let (desktop, nothing, mut window) = (VARIANT::from(0i32), VARIANT::default(), 0);
        let found = windows.FindWindowSW(&desktop, &nothing, SWC_DESKTOP, &mut window, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser = found.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
        let background: IDispatch = browser.QueryActiveShellView()?.GetItemObject(SVGIO_BACKGROUND)?;
        let shell: IShellDispatch2 = background.cast::<IShellFolderViewDual>()?.Application()?.cast()?;
        // The new window may come to the front.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        shell.ShellExecute(
            &text(program.as_os_str()),
            &VARIANT::from(arguments),
            &VARIANT::from(text(folder.as_os_str())),
            &VARIANT::from("open"),
            &VARIANT::from(show.0),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;

    /// Needs the desktop of a person who is signed in.
    #[test]
    #[ignore = "starts a program, unseen, on the desktop"]
    fn the_desktop_starts_a_program_in_its_folder() {
        let place = tempfile::tempdir().unwrap();
        let folder = place.path().join("a folder");
        std::fs::create_dir(&folder).unwrap();
        let shell = PathBuf::from(std::env::var_os("COMSPEC").unwrap());
        let to = folder.clone();
        std::thread::spawn(move || ask_the_desktop(&shell, "/c cd > here.txt", &to, SW_HIDE)).join().unwrap().unwrap();
        let file = folder.join("here.txt");
        for _ in 0..100 {
            if std::fs::read_to_string(&file).is_ok_and(|text| !text.trim().is_empty()) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(std::fs::read_to_string(&file).unwrap().trim().ends_with("a folder"));
    }
}
