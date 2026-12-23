use std::{fmt, io};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    /// The manifest is missing, invalid or inconsistent with the archive.
    Manifest(String),
    /// The ZIP is malformed, unsafe, too large or fails verification.
    Archive(String),
    /// The restore failed; the previous save is in place.
    Transaction(String),
    /// The restore failed and the previous save could not be put back yet.
    /// It is still on disk, and recovery will retry.
    RollbackPending(String),
    /// The download failed.
    Transport(String),
    /// No destination is configured for this title ID.
    MissingMapping(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Manifest(m) => write!(f, "invalid manifest: {m}"),
            Error::Archive(m) => write!(f, "invalid archive: {m}"),
            Error::Transaction(m) => write!(f, "restore failed: {m}"),
            Error::RollbackPending(m) => {
                write!(
                    f,
                    "restore failed and the previous save is not back in place yet: {m}"
                )
            }
            Error::Transport(m) => write!(f, "transfer failed: {m}"),
            Error::MissingMapping(t) => write!(f, "no save folder configured for title {t}"),
        }
    }
}

impl std::error::Error for Error {}

pub(crate) trait Context<T> {
    fn archive(self, what: &str) -> Result<T>;
    fn transaction(self, what: &str) -> Result<T>;
    fn transport(self, what: &str) -> Result<T>;
}

impl<T> Context<T> for io::Result<T> {
    fn archive(self, what: &str) -> Result<T> {
        self.map_err(|e| Error::Archive(format!("{what}: {e}")))
    }
    fn transaction(self, what: &str) -> Result<T> {
        self.map_err(|e| Error::Transaction(format!("{what}: {e}")))
    }
    fn transport(self, what: &str) -> Result<T> {
        self.map_err(|e| Error::Transport(format!("{what}: {e}")))
    }
}
