//! Joins SaveBridge's Rust code to the C programs of the console. The
//! functions are described in `include/savebridge.h`.
#![no_std]

extern crate alloc;

mod agent;
#[cfg(feature = "app")]
mod app;
mod notice;
mod sys;

#[unsafe(no_mangle)]
pub extern "C" fn sb_title(n: u32) -> u64 {
    savebridge_console::GAMES.get(n as usize).map_or(0, |g| g.0)
}
