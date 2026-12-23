//! Encrypted link between a PC and a console.
//!
//! This is the code both sides share. It builds without an operating system,
//! because one side runs inside a console module.
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

mod agent;
mod channel;
pub mod discovery;
mod error;
#[cfg(feature = "fake")]
pub mod fake;
mod message;
mod session;

pub use agent::{Agent, Console, fits};
pub use channel::{Channel, Io, MAX_DATA, MAX_MESSAGE};
pub use error::{LinkError, Refusal};
pub use message::{
    FileMeta, Fingerprint, Listing, MAX_FILES, MAX_ICON, Request, Response, SaveId, SaveInfo,
    Token, Told, User, VERSION, is_local,
};
pub use session::{Identity, Key, Mode, Rng, Session, new_code};
