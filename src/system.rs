//! The Windows calls: process list, console, title bar and message box.

use std::{
    ffi::{OsStr, OsString},
    io, mem,
    os::windows::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    ptr::null_mut,
};

use windows_sys::Win32::{
    Foundation::{CloseHandle, HWND, INVALID_HANDLE_VALUE},
    Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DwmSetWindowAttribute,
    },
    System::{
        Console::{ATTACH_PARENT_PROCESS, AttachConsole},
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
    },
    UI::WindowsAndMessaging::{
        MB_ICONERROR, MessageBoxW, SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
    },
};

const PROCESS: &str = "Porofessor Standalone.exe";

pub fn storage_dir() -> PathBuf {
    let profiles = PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default());
    profiles.join(r"Porofessor Standalone\Local Storage\leveldb")
}

/// Matches by name, which also works when Porofessor runs as administrator.
pub fn porofessor_is_running() -> bool {
    // SAFETY: PROCESSENTRY32W is plain data and all-zero is a valid value once its
    // size is set. The snapshot handle is closed exactly once.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return false;
        }
        let mut entry: PROCESSENTRY32W = mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;
        let mut more = Process32FirstW(snapshot, &mut entry);
        while more != 0 && !found {
            let name = entry.szExeFile.split(|&unit| unit == 0).next();
            let name = String::from_utf16_lossy(name.unwrap_or_default());
            found = name.eq_ignore_ascii_case(PROCESS);
            more = Process32NextW(snapshot, &mut entry);
        }
        CloseHandle(snapshot);
        found
    }
}

pub fn show_in_explorer(path: &Path) -> io::Result<()> {
    let mut arg = OsString::from("/select,\"");
    arg.push(path);
    arg.push("\"");
    Command::new("explorer.exe").raw_arg(arg).spawn().map(drop)
}

/// A windowed program starts without a console; borrow the one it was run from.
pub fn attach_console() {
    // SAFETY: no memory is involved. It fails harmlessly when there is no console.
    unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
}

/// Paints the title bar and border in the window's own colors. Windows 10 ignores this.
pub fn blend_title_bar(window: HWND, background: [u8; 3], text: [u8; 3]) {
    for (attribute, [r, g, b]) in [
        (DWMWA_CAPTION_COLOR, background),
        (DWMWA_BORDER_COLOR, background),
        (DWMWA_TEXT_COLOR, text),
    ] {
        let color = u32::from_le_bytes([r, g, b, 0]);
        // SAFETY: the pointer and size describe `color`, which outlives the call.
        unsafe { DwmSetWindowAttribute(window, attribute as u32, (&raw const color).cast(), 4) };
    }
}

/// The "Animation effects" switch in the Windows accessibility settings.
pub fn animations_enabled() -> bool {
    let mut enabled = 1i32;
    // SAFETY: this query writes one BOOL, which `enabled` has room for.
    unsafe {
        SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut enabled).cast(), 0);
    }
    enabled != 0
}

pub fn error_box(text: &str) {
    let (text, title) = (wide(text), wide("PorofessorPatch"));
    // SAFETY: both strings are NUL-terminated and outlive the call.
    unsafe { MessageBoxW(null_mut(), text.as_ptr(), title.as_ptr(), MB_ICONERROR) };
}

fn wide(text: impl AsRef<OsStr>) -> Vec<u16> {
    text.as_ref().encode_wide().chain([0]).collect()
}
