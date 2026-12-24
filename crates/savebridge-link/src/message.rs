//! What the PC and the console say to each other.

use alloc::{string::String, vec::Vec};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::Refusal;

/// Both sides must use the same version. `Hello` is the same in all of them, so
/// that they can always tell.
pub const VERSION: u16 = 2;
/// Files allowed in one save.
pub const MAX_FILES: usize = 2_000;
/// Largest picture of a game, in bytes.
pub const MAX_ICON: usize = 128 * 1024;

/// Identifies one replacement, so that the PC knows if it was made even when the
/// answer is lost.
pub type Token = [u8; 16];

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
    /// The last replacement that was made here.
    pub received: Option<Token>,
}

/// Someone who plays on the console.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct User {
    pub id: [u8; 16],
    pub name: String,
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
    /// The saves of the games that the PC keeps in sync. The console shows them.
    List {
        active: Vec<SaveId>,
    },
    /// Answered with `Listing`, the data of each file in order, and `ReadDone`.
    Read(SaveId),
    /// After `Ready`, the PC sends the data of each file in order and `Commit`.
    Replace {
        id: SaveId,
        /// The save to be replaced. Any other is left alone.
        expected: Option<Fingerprint>,
        new: Listing,
        token: Token,
    },
    Commit,
    /// For the console's screen only. Answered with `Ready`.
    Tell {
        id: SaveId,
        told: Told,
    },
    /// Which save is there, without sending it.
    Stands(SaveId),
    /// Every save, to choose games. It takes the console a while.
    Catalog,
    /// Name and picture of a game. After the answer comes the picture.
    Game(u64),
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
    Saves {
        saves: Vec<SaveInfo>,
        /// Active games that were turned off on the console.
        off: Vec<u64>,
    },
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
    Stands {
        commit: u64,
        fingerprint: Option<Fingerprint>,
    },
    Catalog {
        users: Vec<User>,
        saves: Vec<SaveInfo>,
    },
    Game {
        /// Empty if the console does not know it, as for a deleted game.
        name: String,
        /// Size of the picture (JPEG).
        icon: u32,
    },
}
