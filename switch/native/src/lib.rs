//! Joins SaveBridge's Rust code to the C programs of the console. The
//! functions are described in `include/savebridge.h`.
#![no_std]

extern crate alloc;

mod agent;
#[cfg(feature = "app")]
mod app;
mod notice;
mod sys;
