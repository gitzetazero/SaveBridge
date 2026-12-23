//! PC side of SaveBridge: finds the console, decides and synchronizes.

mod client;
mod decide;
mod engine;
mod error;
mod find;
mod state;

pub use client::{Client, PairedConsole, folder_listing, pair};
pub use decide::{Decision, Side, decide};
pub use engine::{Engine, GAMES, Game, Link, Outcome, Report, Wait};
pub use error::SyncError;
pub use find::{find, random, search};
pub use state::{Choice, GameState, State};
