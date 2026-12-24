//! The functions written in C, made safe to call.

use alloc::{ffi::CString, string::String, vec::Vec};
use core::{
    alloc::{GlobalAlloc, Layout},
    cell::UnsafeCell,
    ffi::{CStr, c_char, c_int, c_void},
    ptr::null,
    slice,
};

use savebridge_console::{Board, Entry, Platform, Root, Salts};
use savebridge_link::{Io, LinkError, SaveId, SaveInfo, User};

#[repr(C)]
pub struct RawSave {
    title: u64,
    user: [u8; 16],
    commit: u64,
    capacity: u64,
    journal: u64,
}

#[cfg(feature = "app")]
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct RawMoment {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
}

type Each = unsafe extern "C" fn(*mut c_void, *const c_char, bool, u64);
type EachSave = unsafe extern "C" fn(*mut c_void, *const RawSave);
type EachUser = unsafe extern "C" fn(*mut c_void, *const u8, *const c_char);
type GotGame = unsafe extern "C" fn(*mut c_void, *const c_char, *const u8, usize);

unsafe extern "C" {
    fn sbc_now_ms() -> u64;
    fn sbc_time() -> i64;
    #[cfg(feature = "app")]
    fn sbc_moment(time: i64, out: *mut RawMoment) -> bool;
    fn sbc_random(out: *mut c_void, len: usize);
    fn sbc_stop() -> !;
    fn sbc_alloc(align: usize, size: usize) -> *mut c_void;
    fn sbc_free(p: *mut c_void);
    fn sbc_lock();
    fn sbc_unlock();
    fn sbc_saves(titles: *const u64, count: u32, each: EachSave, context: *mut c_void) -> u32;
    fn sbc_users(each: EachUser, context: *mut c_void) -> u32;
    fn sbc_game(title: u64, got: GotGame, context: *mut c_void) -> u32;
    fn sbc_open_title(out: *mut u64) -> u32;
    fn sbc_mount(title: u64, user: *const u8, write: bool) -> u32;
    fn sbc_unmount();
    fn sbc_commit() -> u32;
    fn sbc_list(root: c_int, path: *const c_char, each: Each, context: *mut c_void) -> u32;
    fn sbc_exists(root: c_int, path: *const c_char, out: *mut bool) -> u32;
    fn sbc_read(
        root: c_int,
        path: *const c_char,
        offset: u64,
        out: *mut c_void,
        len: u32,
        got: *mut u32,
    ) -> u32;
    fn sbc_create(root: c_int, path: *const c_char, size: u64) -> u32;
    fn sbc_write(
        root: c_int,
        path: *const c_char,
        offset: u64,
        data: *const c_void,
        len: u32,
    ) -> u32;
    fn sbc_create_dir(root: c_int, path: *const c_char) -> u32;
    fn sbc_remove_file(root: c_int, path: *const c_char) -> u32;
    fn sbc_remove_dir_all(root: c_int, path: *const c_char) -> u32;
    fn sbc_rename(root: c_int, from: *const c_char, to: *const c_char) -> u32;
    fn sbc_recv(socket: c_int, out: *mut c_void, len: usize) -> bool;
    fn sbc_send(socket: c_int, data: *const c_void, len: usize) -> bool;
}

struct Memory;

// SAFETY: `sbc_alloc` and `sbc_free` are the C library's, with an alignment.
unsafe impl GlobalAlloc for Memory {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { sbc_alloc(layout.align().max(16), layout.size()).cast() }
    }

    unsafe fn dealloc(&self, p: *mut u8, _: Layout) {
        unsafe { sbc_free(p.cast()) }
    }
}

#[global_allocator]
static MEMORY: Memory = Memory;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    // SAFETY: it has no conditions.
    unsafe { sbc_stop() }
}

/// Something that both threads use.
pub struct Shared<T>(UnsafeCell<T>);

// SAFETY: `with` is the only way in, and it takes the lock.
unsafe impl<T: Send> Sync for Shared<T> {}

impl<T> Shared<T> {
    pub const fn new(value: T) -> Shared<T> {
        Shared(UnsafeCell::new(value))
    }

    /// `f` must not use another `Shared`: there is a single lock.
    pub fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        // SAFETY: the lock makes this the only reference while `f` runs, and
        // panicking ends the program.
        unsafe {
            sbc_lock();
            let result = f(&mut *self.0.get());
            sbc_unlock();
            result
        }
    }
}

pub fn random(out: &mut [u8]) {
    // SAFETY: the pointer and length are those of `out`.
    unsafe { sbc_random(out.as_mut_ptr().cast(), out.len()) }
}

pub fn now_ms() -> u64 {
    // SAFETY: it has no conditions.
    unsafe { sbc_now_ms() }
}

#[cfg(feature = "app")]
pub fn moment(time: i64) -> Option<RawMoment> {
    let mut out = RawMoment::default();
    // SAFETY: `out` is writable.
    unsafe { sbc_moment(time, &mut out) }.then_some(out)
}

#[cfg(feature = "app")]
pub fn time() -> i64 {
    // SAFETY: it has no conditions.
    unsafe { sbc_time() }
}

/// # Safety
/// `text` is null or a string that ends in zero.
pub unsafe fn text(text: *const c_char) -> Option<String> {
    if text.is_null() {
        return None;
    }
    // SAFETY: promised by the caller.
    let text = unsafe { CStr::from_ptr(text) };
    Some(text.to_string_lossy().into_owned())
}

pub fn open_title() -> Result<Option<u64>, u32> {
    let mut title = 0;
    // SAFETY: `title` is writable.
    check(unsafe { sbc_open_title(&mut title) })?;
    Ok((title != 0).then_some(title))
}

/// The saves of these games, or all of them.
pub fn saves(titles: Option<&[u64]>) -> Result<Vec<SaveInfo>, u32> {
    unsafe extern "C" fn each(out: *mut c_void, save: *const RawSave) {
        // SAFETY: `out` is the list below, and `save` is good during the call.
        let (out, s) = unsafe { (&mut *out.cast::<Vec<SaveInfo>>(), &*save) };
        out.push(SaveInfo {
            id: SaveId {
                title: s.title,
                user: s.user,
            },
            commit: s.commit,
            capacity: s.capacity,
            journal: s.journal,
            received: None,
        });
    }
    let mut out: Vec<SaveInfo> = Vec::new();
    // Nothing means all of them only when it is a null pointer.
    let (from, count) = match titles {
        Some([]) => return Ok(out),
        Some(titles) => (titles.as_ptr(), titles.len() as u32),
        None => (null(), 0),
    };
    // SAFETY: `count` is the length of the array, and `each` is only called
    // before this returns.
    check(unsafe { sbc_saves(from, count, each, (&raw mut out).cast()) })?;
    Ok(out)
}

/// Name and picture (JPEG) of a game. Both are empty if it was deleted.
pub fn game(title: u64) -> Result<(String, Vec<u8>), u32> {
    unsafe extern "C" fn got(out: *mut c_void, name: *const c_char, icon: *const u8, len: usize) {
        // SAFETY: `out` is the pair below, `name` is null or ends in zero, and
        // `icon` is null or has `len` bytes.
        unsafe {
            let out = &mut *out.cast::<(String, Vec<u8>)>();
            out.0 = text(name).unwrap_or_default();
            if !icon.is_null() {
                out.1 = slice::from_raw_parts(icon, len).to_vec();
            }
        }
    }
    let mut out = (String::new(), Vec::new());
    // SAFETY: `got` is only called before this returns.
    check(unsafe { sbc_game(title, got, (&raw mut out).cast()) })?;
    Ok(out)
}

fn check(code: u32) -> Result<(), u32> {
    if code == 0 { Ok(()) } else { Err(code) }
}

/// A name with a zero inside, which no console file has.
const BAD_NAME: u32 = 0xffff_fffd;

fn path(path: &str) -> Result<CString, u32> {
    CString::new(path).map_err(|_| BAD_NAME)
}

fn raw(root: Root) -> c_int {
    match root {
        Root::Save => 0,
        Root::Card => 1,
    }
}

/// The real console.
pub struct Sys {
    board: &'static Shared<Board>,
    salts: Salts,
    pub open: Option<u64>,
}

impl Sys {
    pub fn new(board: &'static Shared<Board>) -> Sys {
        Sys {
            board,
            salts: Salts::new(new_salt()),
            open: None,
        }
    }

    /// Notices games that open and close.
    pub fn watch(&mut self) -> Option<u64> {
        // Without an answer nothing is known, so nothing changes.
        if let Ok(open) = open_title() {
            if let Some(closed) = self.open.filter(|_| self.open != open) {
                self.salts.renew(closed, new_salt());
            }
            self.open = open;
        }
        self.open
    }
}

fn new_salt() -> u64 {
    let mut salt = [0; 8];
    random(&mut salt);
    u64::from_le_bytes(salt)
}

impl Platform for Sys {
    fn now_ms(&self) -> u64 {
        now_ms()
    }

    fn time(&self) -> i64 {
        // SAFETY: it has no conditions.
        unsafe { sbc_time() }
    }

    fn saves(&mut self, titles: Option<&[u64]>) -> Result<Vec<SaveInfo>, u32> {
        self.watch();
        let mut all = saves(titles)?;
        for s in &mut all {
            s.commit = self.salts.mix(s.id.title, s.commit);
        }
        Ok(all)
    }

    fn users(&mut self) -> Result<Vec<User>, u32> {
        unsafe extern "C" fn each(out: *mut c_void, id: *const u8, name: *const c_char) {
            // SAFETY: `out` is the list below, `id` has 16 bytes and `name`
            // ends in zero.
            unsafe {
                let id = *id.cast::<[u8; 16]>();
                let name = text(name).unwrap_or_default();
                (*out.cast::<Vec<User>>()).push(User { id, name });
            }
        }
        let mut out: Vec<User> = Vec::new();
        // SAFETY: `each` is only called before this returns.
        check(unsafe { sbc_users(each, (&raw mut out).cast()) })?;
        Ok(out)
    }

    fn game(&mut self, title: u64) -> Result<(String, Vec<u8>), u32> {
        game(title)
    }

    fn open_title(&mut self) -> Result<Option<u64>, u32> {
        open_title()
    }

    fn mount(&mut self, id: &SaveId, write: bool) -> Result<(), u32> {
        // SAFETY: `user` has the 16 bytes that are read.
        check(unsafe { sbc_mount(id.title, id.user.as_ptr(), write) })
    }

    fn unmount(&mut self) {
        // SAFETY: it has no conditions.
        unsafe { sbc_unmount() }
    }

    fn commit(&mut self) -> Result<(), u32> {
        // SAFETY: it has no conditions.
        check(unsafe { sbc_commit() })
    }

    fn list(&mut self, root: Root, p: &str) -> Result<Vec<Entry>, u32> {
        unsafe extern "C" fn each(out: *mut c_void, name: *const c_char, dir: bool, size: u64) {
            // SAFETY: `out` is the list below, and `name` ends in zero.
            unsafe {
                // A name that is not UTF-8 gets another one, so opening it
                // fails and the save is left alone.
                let name = text(name).unwrap_or_default();
                (*out.cast::<Vec<Entry>>()).push(Entry { name, dir, size });
            }
        }
        let mut out: Vec<Entry> = Vec::new();
        let p = path(p)?;
        // SAFETY: `each` is only called before this returns.
        check(unsafe { sbc_list(raw(root), p.as_ptr(), each, (&raw mut out).cast()) })?;
        Ok(out)
    }

    fn exists(&mut self, root: Root, p: &str) -> Result<bool, u32> {
        let p = path(p)?;
        let mut out = false;
        // SAFETY: `out` is writable.
        check(unsafe { sbc_exists(raw(root), p.as_ptr(), &mut out) })?;
        Ok(out)
    }

    fn read(&mut self, root: Root, p: &str, offset: u64, out: &mut [u8]) -> Result<usize, u32> {
        let p = path(p)?;
        let mut got = 0;
        // SAFETY: the pointer and length are those of `out`.
        check(unsafe {
            sbc_read(
                raw(root),
                p.as_ptr(),
                offset,
                out.as_mut_ptr().cast(),
                out.len() as u32,
                &mut got,
            )
        })?;
        Ok((got as usize).min(out.len()))
    }

    fn create(&mut self, root: Root, p: &str, size: u64) -> Result<(), u32> {
        let p = path(p)?;
        // SAFETY: `p` ends in zero.
        check(unsafe { sbc_create(raw(root), p.as_ptr(), size) })
    }

    fn write(&mut self, root: Root, p: &str, offset: u64, data: &[u8]) -> Result<(), u32> {
        let p = path(p)?;
        let (from, len) = (data.as_ptr().cast(), data.len() as u32);
        // SAFETY: the pointer and length are those of `data`.
        check(unsafe { sbc_write(raw(root), p.as_ptr(), offset, from, len) })
    }

    fn create_dir(&mut self, root: Root, p: &str) -> Result<(), u32> {
        let p = path(p)?;
        // SAFETY: `p` ends in zero.
        check(unsafe { sbc_create_dir(raw(root), p.as_ptr()) })
    }

    fn remove_file(&mut self, root: Root, p: &str) -> Result<(), u32> {
        let p = path(p)?;
        // SAFETY: `p` ends in zero.
        check(unsafe { sbc_remove_file(raw(root), p.as_ptr()) })
    }

    fn remove_dir_all(&mut self, root: Root, p: &str) -> Result<(), u32> {
        let p = path(p)?;
        // SAFETY: `p` ends in zero.
        check(unsafe { sbc_remove_dir_all(raw(root), p.as_ptr()) })
    }

    fn rename(&mut self, root: Root, from: &str, to: &str) -> Result<(), u32> {
        let (from, to) = (path(from)?, path(to)?);
        // SAFETY: both end in zero.
        check(unsafe { sbc_rename(raw(root), from.as_ptr(), to.as_ptr()) })
    }

    fn publish(&mut self, board: &Board) {
        let copy = board.clone();
        self.board.with(|b| *b = copy);
    }
}

/// An open connection. C closes it.
pub struct Socket(pub c_int);

impl Io for Socket {
    fn read_exact(&mut self, out: &mut [u8]) -> Result<(), LinkError> {
        // SAFETY: the pointer and length are those of `out`.
        let done = unsafe { sbc_recv(self.0, out.as_mut_ptr().cast(), out.len()) };
        if done { Ok(()) } else { Err(LinkError::Io) }
    }

    fn write_all(&mut self, data: &[u8]) -> Result<(), LinkError> {
        // SAFETY: the pointer and length are those of `data`.
        let done = unsafe { sbc_send(self.0, data.as_ptr().cast(), data.len()) };
        if done { Ok(()) } else { Err(LinkError::Io) }
    }
}
