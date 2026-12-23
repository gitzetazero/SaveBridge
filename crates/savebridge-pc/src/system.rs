//! What SaveBridge needs from Windows.

use std::{io, mem, path::PathBuf, ptr};

use windows_sys::Win32::{
    Foundation::{CloseHandle, INVALID_HANDLE_VALUE, LocalFree},
    Globalization::GetUserDefaultUILanguage,
    Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    },
    System::{
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
};
use winreg::{
    HKCU, HKLM,
    enums::{KEY_READ, KEY_WOW64_32KEY, KEY_WOW64_64KEY},
};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const UNINSTALL: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall";
const NAME: &str = "SaveBridge";

/// Encrypts `data` so that only this Windows user can read it.
pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
    crypt(data, true)
}

pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    crypt(data, false)
}

fn crypt(data: &[u8], seal: bool) -> Option<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: data.len().try_into().ok()?,
        pbData: data.as_ptr().cast_mut(),
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: ptr::null_mut(),
    };
    let flags = CRYPTPROTECT_UI_FORBIDDEN;
    let (none, null) = (ptr::null(), ptr::null_mut());
    // SAFETY: `input` describes `data`, which is only read, `out` is writable,
    // and every other argument may be null.
    let done = unsafe {
        if seal {
            CryptProtectData(
                &input,
                none,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                flags,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                null,
                ptr::null(),
                ptr::null(),
                ptr::null(),
                flags,
                &mut out,
            )
        }
    };
    if done == 0 {
        return None;
    }
    // SAFETY: on success `out` describes a buffer that this function must free.
    unsafe {
        let bytes = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Some(bytes)
    }
}

#[derive(Debug, Clone)]
pub struct Process {
    pub name: String,
    /// Unknown for some processes of other users or of the system.
    pub path: Option<PathBuf>,
}

/// Every other running program, or `None` if Windows does not say.
pub fn processes() -> Option<Vec<Process>> {
    // SAFETY: plain call; the result is checked and closed below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return None;
    }
    let mut all = Vec::new();
    // SAFETY: the structure is plain data, and its size is set as required.
    let mut entry: PROCESSENTRY32W = unsafe { mem::zeroed() };
    entry.dwSize = mem::size_of::<PROCESSENTRY32W>() as u32;
    // SAFETY: the snapshot is valid and `entry` is writable.
    let mut more = unsafe { Process32FirstW(snapshot, &mut entry) };
    while more != 0 {
        if entry.th32ProcessID != std::process::id() {
            all.push(Process {
                name: text(&entry.szExeFile),
                path: program_path(entry.th32ProcessID),
            });
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot, &mut entry) };
    }
    // SAFETY: the snapshot is not used again.
    unsafe { CloseHandle(snapshot) };
    (!all.is_empty()).then_some(all)
}

fn text(wide: &[u16]) -> String {
    let end = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

fn program_path(id: u32) -> Option<PathBuf> {
    // SAFETY: plain call; the result is checked and closed below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id) };
    if process.is_null() {
        return None;
    }
    let mut path = [0; 1024];
    let mut len = path.len() as u32;
    // SAFETY: `len` is the size of `path`, and the handle is valid.
    let done = unsafe {
        let done = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(process);
        done
    };
    (done != 0).then(|| text(&path[..len as usize]).into())
}

/// Folders of the programs that Windows can uninstall.
pub fn installed_programs() -> Vec<PathBuf> {
    let mut folders = Vec::new();
    for root in [HKCU, HKLM] {
        for view in [KEY_WOW64_64KEY, KEY_WOW64_32KEY] {
            let Ok(all) = root.open_subkey_with_flags(UNINSTALL, KEY_READ | view) else {
                continue;
            };
            for name in all.enum_keys().flatten() {
                let folder = all
                    .open_subkey_with_flags(name, KEY_READ | view)
                    .and_then(|k| k.get_value::<String, _>("InstallLocation"));
                if let Ok(folder) = folder
                    && !folder.is_empty()
                {
                    folders.push(folder.trim_matches('"').into());
                }
            }
        }
    }
    folders
}

pub fn is_spanish() -> bool {
    // SAFETY: plain call without arguments.
    let language = unsafe { GetUserDefaultUILanguage() };
    // The low ten bits are the language, without the country.
    language & 0x3ff == 0x0a
}

/// True if SaveBridge starts with Windows.
pub fn autostart() -> bool {
    let value = HKCU
        .open_subkey(RUN)
        .and_then(|k| k.get_value::<String, _>(NAME));
    value.is_ok()
}

pub fn set_autostart(on: bool) -> io::Result<()> {
    let run = HKCU.create_subkey(RUN)?.0;
    if on {
        let program = std::env::current_exe()?;
        let command = format!("\"{}\" --background", program.display());
        run.set_value(NAME, &command)
    } else {
        match run.delete_value(NAME) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            done => done,
        }
    }
}

const NOTICES: &str = r"Software\Classes\AppUserModelId\SaveBridge";

/// Lets this program show notices under its own name.
pub fn register_notices() -> io::Result<()> {
    HKCU.create_subkey(NOTICES)?
        .0
        .set_value("DisplayName", &NAME)
}

/// Shows a Windows notice. Calls `open` if the user clicks it.
pub fn notify(text: &str, open: impl Fn() + Send + 'static) {
    // A notice that cannot be shown is not worth an error.
    let _ = tauri_winrt_notification::Toast::new(NAME)
        .title(NAME)
        .text1(text)
        .on_activated(move |_| {
            open();
            Ok(())
        })
        .show();
}
