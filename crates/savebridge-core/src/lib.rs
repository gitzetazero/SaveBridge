//! Safe save-data transfer core.
//!
//! An incoming archive is validated, staged beside its destination, verified by
//! SHA-256 and only then swapped in. The replaced save is kept as a version.
//! No operation deletes a save that differs from the archive being restored.

pub mod archive;
mod error;
mod fsutil;
pub mod history;
pub mod manifest;
mod paths;
pub mod transaction;
pub mod transport;
mod zipfile;

pub use archive::{Archive, Inventory, SourceTitle, build_archive, inventory};
pub use error::{Error, Result};
pub use fsutil::write_json;
pub use manifest::{FileEntry, Game, Limits, MANIFEST_NAME, Manifest, Profile, Title};
pub use paths::check_paths;
pub use transaction::{
    Event, Receipt, Recovery, RecoveryOutcome, receive_titles, receive_titles_keeping, recover,
};
pub use transport::{ArchiveServer, ReceiveOptions, download_archive, receive_from_host};
