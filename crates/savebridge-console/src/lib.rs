//! The console side of SaveBridge. A [`Platform`] does what needs a real
//! console, so everything else can be tested on a PC.
#![no_std]

extern crate alloc;

mod config;
mod platform;
mod salts;
mod store;

pub use config::{Config, Known, Loaded, Peer};
pub use platform::{Entry, Platform, Root};
pub use salts::Salts;
pub use store::{Board, Store};
