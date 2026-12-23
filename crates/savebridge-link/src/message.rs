//! What the PC and the console say to each other.

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Refusal;

/// Both sides must use the same version.
pub const VERSION: u16 = 1;
/// Files allowed in one save.
pub const MAX_FILES: usize = 2_000;

/// Files that belong to one device, not to the save. They stay where they are.
const LOCAL_FILES: [&str; 2] = [".yuzu_save_size", ".nx_save_meta.bin"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SaveId {
    /// Title ID on the console.
    pub title: u64,
    pub user: [u8; 16],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveInfo {
    pub id: SaveId,
    /// Changes whenever the console stores the save.
    pub commit: u64,
    pub capacity: u64,
    /// Bytes that one commit can hold.
    pub journal: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileMeta {
    /// Relative to the save, with forward slashes.
    pub path: String,
    pub size: u64,
    pub sha256: [u8; 32],
}

impl FileMeta {
    pub fn new(path: &str, data: &[u8]) -> FileMeta {
        FileMeta {
            path: path.into(),
            size: data.len() as u64,
            sha256: Sha256::digest(data).into(),
        }
    }
}

/// Everything in a save. Folders are listed so that empty ones are copied.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    pub dirs: Vec<String>,
    pub files: Vec<FileMeta>,
}

/// Identifies the content of a save on any device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Fingerprint(pub [u8; 32]);

impl Listing {
    /// `None` for a save without files, which counts as missing. Folders do not
    /// change the fingerprint.
    pub fn fingerprint(&self) -> Option<Fingerprint> {
        if self.files.is_empty() {
            return None;
        }
        let mut files: Vec<&FileMeta> = self.files.iter().collect();
        files.sort_by(|a, b| a.path.as_bytes().cmp(b.path.as_bytes()));
        let mut hash = Sha256::new();
        for f in files {
            hash.update((f.path.len() as u32).to_le_bytes());
            hash.update(f.path.as_bytes());
            hash.update(f.size.to_le_bytes());
            hash.update(f.sha256);
        }
        Some(Fingerprint(hash.finalize().into()))
    }

    pub fn without_local_files(mut self) -> Listing {
        self.files.retain(|f| !is_local(&f.path));
        self
    }
}

/// True for a file that belongs to one device, not to the save.
pub fn is_local(path: &str) -> bool {
    LOCAL_FILES.iter().any(|l| l.eq_ignore_ascii_case(path))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    Hello {
        version: u16,
        name: String,
    },
    List,
    /// Answered with `Listing`, the data of each file in order, and `ReadDone`.
    Read(SaveId),
    /// After `Ready`, the PC sends the data of each file in order and `Commit`.
    Replace {
        id: SaveId,
        /// The save to be replaced. Any other is left alone.
        expected: Option<Fingerprint>,
        new: Listing,
    },
    Commit,
    /// For the console's screen only. Answered with `Ready`.
    Tell {
        id: SaveId,
        told: Told,
    },
}

/// How a synchronization left a game, seen from the console.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Told {
    /// The saves could not be compared.
    Unknown,
    InSync,
    /// The console got the PC's save.
    Received,
    /// The PC got the console's save.
    Sent,
    /// Both sides have progress, and the PC asks which to use.
    Ask,
    EmulatorOpen,
    GameOpen,
    /// The game has to be opened once.
    CreateSave,
    TooBig,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Response {
    Hello {
        version: u16,
        name: String,
    },
    Saves(Vec<SaveInfo>),
    Listing {
        commit: u64,
        listing: Listing,
    },
    /// The save was stable while it was read only if `commit` did not change.
    ReadDone {
        commit: u64,
    },
    Ready,
    Replaced {
        commit: u64,
        /// Read back from the console after the commit.
        fingerprint: Fingerprint,
    },
    Refused(Refusal),
}
