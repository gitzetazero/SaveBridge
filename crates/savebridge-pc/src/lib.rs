//! SaveBridge for Windows.
//!
//! A worker thread owns the synchronization engine and publishes what the
//! window shows. The window only draws it and sends orders.

mod adding;
pub mod config;
pub mod demo;
pub mod emulator;
pub mod games;
pub mod instance;
pub mod library;
pub mod offers;
pub mod system;
pub mod text;
pub mod theme;
pub mod ui;
pub mod worker;
