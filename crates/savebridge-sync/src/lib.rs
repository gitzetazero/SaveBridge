//! PC side of SaveBridge: finds the console, decides and synchronizes.

mod client;
mod decide;
mod engine;
mod error;
mod find;
mod listings;
mod state;

pub use client::{Catalog, Client, PairedConsole, Saves, folder_listing, pair};
pub use decide::{Decision, Side, decide};
pub use engine::{EmulatorOpen, Engine, Link, Outcome, Report, Restored, Wait};
pub use error::SyncError;
pub use find::{discover, find, random, search, search_any};
pub use state::{Choice, GameState, State};
