use std::{fmt, io};

use savebridge_link::{LinkError, Refusal};

#[derive(Debug)]
pub enum SyncError {
    Link(LinkError),
    Core(savebridge_core::Error),
    Io(io::Error),
    /// What the PC remembers cannot be used.
    State(String),
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SyncError::Link(e) => e.fmt(f),
            SyncError::Core(e) => e.fmt(f),
            SyncError::Io(e) => e.fmt(f),
            SyncError::State(m) => write!(f, "saved state: {m}"),
        }
    }
}

impl std::error::Error for SyncError {}

impl From<LinkError> for SyncError {
    fn from(e: LinkError) -> Self {
        SyncError::Link(e)
    }
}

impl From<Refusal> for SyncError {
    fn from(r: Refusal) -> Self {
        SyncError::Link(r.into())
    }
}

impl From<savebridge_core::Error> for SyncError {
    fn from(e: savebridge_core::Error) -> Self {
        SyncError::Core(e)
    }
}

impl From<io::Error> for SyncError {
    fn from(e: io::Error) -> Self {
        SyncError::Io(e)
    }
}
