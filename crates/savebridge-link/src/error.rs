use core::fmt;

use serde::{Deserialize, Serialize};

/// Why the console did not do what the PC asked. The save is unchanged, except
/// that `Storage` can also mean that it was replaced and a later step failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Refusal {
    NotEnabled,
    UnknownSave,
    GameOpen,
    /// The save is not the one the PC has seen.
    Changed,
    TooBig,
    /// The received files are not the announced ones.
    BadData,
    /// Console storage failed, with its own error code.
    Storage(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkError {
    /// The connection was lost or took too long.
    Io,
    /// A message is not from the expected device, or was altered.
    Crypto,
    /// The pairing code does not have 16 valid characters.
    Code,
    /// The session failed earlier and cannot be used again.
    Closed,
    TooLong,
    /// The other side does not follow the protocol.
    Protocol,
    /// The other side has this version of SaveBridge's protocol, not ours.
    Version(u16),
    Refused(Refusal),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refusal::NotEnabled => f.write_str("the game is not enabled on the console"),
            Refusal::UnknownSave => f.write_str("the console has no such save"),
            Refusal::GameOpen => f.write_str("the game is open"),
            Refusal::Changed => f.write_str("the save changed meanwhile"),
            Refusal::TooBig => f.write_str("the save does not fit on the console"),
            Refusal::BadData => f.write_str("the received files are damaged"),
            Refusal::Storage(code) => write!(f, "console storage failed ({code:#x})"),
        }
    }
}

impl fmt::Display for LinkError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LinkError::Io => f.write_str("the connection was lost"),
            LinkError::Crypto => f.write_str("the other device could not be verified"),
            LinkError::Code => f.write_str("the code must have 16 valid characters"),
            LinkError::Closed => f.write_str("the session is closed"),
            LinkError::TooLong => f.write_str("the message is too long"),
            LinkError::Protocol => f.write_str("the other device sent something unexpected"),
            LinkError::Version(_) => {
                f.write_str("the other device has another version of SaveBridge")
            }
            LinkError::Refused(r) => r.fmt(f),
        }
    }
}

impl core::error::Error for LinkError {}

impl From<Refusal> for LinkError {
    fn from(r: Refusal) -> Self {
        LinkError::Refused(r)
    }
}
