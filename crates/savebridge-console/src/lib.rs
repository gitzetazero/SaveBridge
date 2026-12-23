//! The console side of SaveBridge. A [`Platform`] does what needs a real
//! console, so everything else can be tested on a PC.
#![no_std]

extern crate alloc;

mod config;
mod platform;
mod store;

pub use config::{Config, Known, Loaded, Peer};
pub use platform::{Entry, Platform, Root};
pub use store::{Board, Store};

/// Games whose saves were checked to work on both devices.
pub const GAMES: &[(u64, &str)] = &[(0x0100_2895_8464_8000, "Pokémon Pokopia")];
