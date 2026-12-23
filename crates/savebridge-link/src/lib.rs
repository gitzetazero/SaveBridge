//! Encrypted link between a PC and a console.
//!
//! This is the code both sides share. It builds without an operating system,
//! because one side runs inside a console module.
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

mod error;
mod session;

pub use error::{LinkError, Refusal};
pub use session::{Identity, Key, Mode, Rng, Session, new_code};
