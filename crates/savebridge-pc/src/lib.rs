//! SaveBridge for Windows.
//!
//! A worker thread owns the synchronization engine and publishes what the
//! window shows. The window only draws it and sends orders.

pub mod config;
pub mod demo;
pub mod fritchii;
pub mod instance;
pub mod system;
pub mod text;
pub mod theme;
pub mod ui;
pub mod worker;
