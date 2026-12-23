//! Only one SaveBridge runs for each data folder.

use std::{path::Path, ptr, thread};

use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0},
    System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForSingleObject},
};

/// Held while the program runs.
pub struct Instance(HANDLE);

// SAFETY: an event handle can be used from any thread.
unsafe impl Send for Instance {}

impl Instance {
    /// Returns `None` if another one is running, after asking it to show its
    /// window.
    pub fn claim(data: &Path) -> Option<Instance> {
        let folder = std::path::absolute(data).unwrap_or_else(|_| data.into());
        // Names cannot have backslashes.
        let folder = folder.to_string_lossy().to_lowercase().replace('\\', "/");
        let name = format!(r"Local\SaveBridge {folder}");
        let name: Vec<u16> = name.encode_utf16().chain([0]).collect();
        // SAFETY: `name` ends in zero, and the security attributes may be null.
        let (event, exists) = unsafe {
            let event = CreateEventW(ptr::null(), 0, 0, name.as_ptr());
            (event, GetLastError() == ERROR_ALREADY_EXISTS)
        };
        if event.is_null() {
            // It cannot be told; the lock on the data still protects it.
            return Some(Instance(event));
        }
        if exists {
            // SAFETY: the handle is valid.
            unsafe { SetEvent(event) };
            return None;
        }
        Some(Instance(event))
    }

    /// Calls `show` each time that someone starts the program again.
    pub fn on_show(self, show: impl Fn() + Send + 'static) {
        thread::spawn(move || {
            let instance = self;
            // SAFETY: the handle stays valid: this thread never ends.
            while !instance.0.is_null()
                && unsafe { WaitForSingleObject(instance.0, INFINITE) } == WAIT_OBJECT_0
            {
                show();
            }
        });
    }
}
