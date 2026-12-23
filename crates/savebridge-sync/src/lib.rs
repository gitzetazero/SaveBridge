//! PC side of SaveBridge: finds the console, decides and synchronizes.

mod client;
mod error;
mod find;

pub use client::{Client, PairedConsole, folder_listing, pair};
pub use error::SyncError;
pub use find::{find, random, search};
