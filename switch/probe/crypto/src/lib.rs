//! Disposable probe: checks that Rust links with libnx. See docs/superpowers/plans.
#![cfg_attr(not(feature = "std"), no_std)]

#[cfg(not(feature = "std"))]
mod console;

#[unsafe(no_mangle)]
pub extern "C" fn sbp_version() -> u32 {
    1
}
