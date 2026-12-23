//! The pictures that `build.rs` drew.

use core::ffi::c_int;

mod data {
    include!(concat!(env!("OUT_DIR"), "/notices.rs"));
}

use data::{HEIGHT, NOTICES, WIDTH};

/// # Safety
/// `pixels` has `HEIGHT` rows of `stride` bytes, and each one has room for
/// `WIDTH` pixels of two bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_notice_draw(which: c_int, spanish: bool, pixels: *mut u8, stride: u32) {
    let which = usize::from(which != 0) * 2 + usize::from(!spanish);
    let runs = NOTICES[which].iter();
    let colors = runs.flat_map(|(len, color)| core::iter::repeat_n(*color, usize::from(*len)));
    for (n, color) in colors.take(WIDTH * HEIGHT).enumerate() {
        let at = n / WIDTH * stride as usize + n % WIDTH * 2;
        // SAFETY: `at` is inside the picture, as promised by the caller.
        unsafe { pixels.add(at).cast::<u16>().write_unaligned(color) };
    }
}
