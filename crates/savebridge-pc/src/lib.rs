//! SaveBridge for Windows.
//!
//! A worker thread owns the synchronization engine and publishes what the
//! window shows. The window only draws it and sends orders.

pub mod config;
pub mod fritchii;
pub mod system;
