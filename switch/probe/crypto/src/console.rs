//! C interface, allocator and panic handler for the console.

use alloc::boxed::Box;
use core::alloc::{GlobalAlloc, Layout};
use core::ffi::{CStr, c_char, c_void};
use core::ptr::null_mut;
use core::slice::{from_raw_parts, from_raw_parts_mut};

use crate::{CODE_LEN, Session, new_code};

unsafe extern "C" {
    fn memalign(align: usize, size: usize) -> *mut c_void;
    fn free(ptr: *mut c_void);
    fn abort() -> !;
    /// libnx.
    fn randomGet(buf: *mut c_void, len: usize);
}

struct CAllocator;

unsafe impl GlobalAlloc for CAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { memalign(layout.align().max(16), layout.size()).cast() }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, _: Layout) {
        unsafe { free(ptr.cast()) }
    }
}

#[global_allocator]
static ALLOCATOR: CAllocator = CAllocator;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    unsafe { abort() }
}

fn rng(out: &mut [u8]) {
    unsafe { randomGet(out.as_mut_ptr().cast(), out.len()) }
}

#[unsafe(no_mangle)]
pub extern "C" fn sbp_version() -> u32 {
    1
}

/// Writes 16 characters and a zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sbp_new_code(out: *mut u8) {
    let out = unsafe { from_raw_parts_mut(out, CODE_LEN + 1) };
    out[..CODE_LEN].copy_from_slice(&new_code(rng));
    out[CODE_LEN] = 0;
}

unsafe fn session(code: *const c_char, initiator: bool) -> *mut Session {
    let Ok(code) = unsafe { CStr::from_ptr(code) }.to_str() else {
        return null_mut();
    };
    let new = if initiator {
        Session::initiator
    } else {
        Session::responder
    };
    new(code, rng).map_or(null_mut(), |s| Box::into_raw(Box::new(s)))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sbp_responder_new(code: *const c_char) -> *mut Session {
    unsafe { session(code, false) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sbp_initiator_new(code: *const c_char) -> *mut Session {
    unsafe { session(code, true) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sbp_write(
    s: *mut Session,
    data: *const u8,
    len: u32,
    out: *mut u8,
    cap: u32,
) -> i32 {
    let (data, out) = unsafe {
        (
            from_raw_parts(data, len as usize),
            from_raw_parts_mut(out, cap as usize),
        )
    };
    unsafe { &mut *s }.write(data, out).map_or(-1, |n| n as i32)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sbp_read(
    s: *mut Session,
    data: *const u8,
    len: u32,
    out: *mut u8,
    cap: u32,
) -> i32 {
    let (data, out) = unsafe {
        (
            from_raw_parts(data, len as usize),
            from_raw_parts_mut(out, cap as usize),
        )
    };
    unsafe { &mut *s }.read(data, out).map_or(-1, |n| n as i32)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sbp_is_ready(s: *const Session) -> bool {
    unsafe { &*s }.is_ready()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn sbp_free(s: *mut Session) {
    if !s.is_null() {
        drop(unsafe { Box::from_raw(s) });
    }
}
