//! What the console remembers, on the SD card.

use alloc::{format, string::String, vec, vec::Vec};

use savebridge_link::{Key, SaveId, Token, Told};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};

use crate::{Platform, Root};

pub const FOLDER: &str = "/config/SaveBridge";
const MAGIC: &[u8] = b"SBF1";
/// Far more than any of these files needs.
const MAX: usize = 64 * 1024;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Peer {
    pub key: Key,
    pub name: String,
}

/// It has no `Debug` so the key cannot be logged.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    /// Private key of this console.
    pub identity: Key,
    pub peer: Option<Peer>,
    /// Games that the user turned off.
    pub disabled: Vec<u64>,
    pub notices: bool,
}

/// A save that the PC keeps in sync, and what it last said about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Known {
    pub id: SaveId,
    pub told: Told,
    pub at: i64,
    /// The last copy: `Received` or `Sent`, and when.
    pub moved: Option<(Told, i64)>,
    /// The PC said it about the save as it is now. It is not remembered.
    #[serde(skip)]
    pub current: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loaded {
    Ok,
    New,
    /// It could not be read. It was kept with another name, and the PC has to
    /// be linked again.
    Damaged,
}

impl Config {
    fn new(identity: Key) -> Config {
        Config {
            identity,
            peer: None,
            disabled: Vec::new(),
            notices: true,
        }
    }

    /// `identity` is used only if there is none yet. An error means that the
    /// card cannot be used, not that the file is damaged.
    pub fn load(p: &mut impl Platform, identity: Key) -> Result<(Config, Loaded), u32> {
        let (config, state) = match load(p, "config")? {
            (Some(config), _) => return Ok((config, Loaded::Ok)),
            (None, false) => (Config::new(identity), Loaded::New),
            (None, true) => (Config::new(identity), Loaded::Damaged),
        };
        config.save(p)?;
        Ok((config, state))
    }

    pub fn save(&self, p: &mut impl Platform) -> Result<(), u32> {
        save(p, "config", self)
    }
}

/// Only for the screen, so anything wrong means that nothing is known.
pub(crate) fn load_known(p: &mut impl Platform) -> Vec<Known> {
    load(p, "games")
        .ok()
        .and_then(|(k, _)| k)
        .unwrap_or_default()
}

pub(crate) fn save_known(p: &mut impl Platform, known: &[Known]) -> Result<(), u32> {
    save(p, "games", &known)
}

/// The last replacement of each save. Without them, the PC asks when it could
/// have known.
pub(crate) fn load_received(p: &mut impl Platform) -> Vec<(SaveId, Token)> {
    load(p, "received")
        .ok()
        .and_then(|(r, _)| r)
        .unwrap_or_default()
}

pub(crate) fn save_received(
    p: &mut impl Platform,
    received: &[(SaveId, Token)],
) -> Result<(), u32> {
    save(p, "received", &received)
}

fn read_all(p: &mut impl Platform, path: &str) -> Result<Vec<u8>, u32> {
    let mut out = Vec::new();
    let mut buf = vec![0; 4096];
    while out.len() < MAX {
        let n = p.read(Root::Card, path, out.len() as u64, &mut buf)?;
        if n == 0 {
            break;
        }
        out.extend_from_slice(&buf[..n]);
    }
    Ok(out)
}

fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    let (hash, data) = bytes.strip_prefix(MAGIC)?.split_at_checked(32)?;
    if hash != &Sha256::digest(data)[..] {
        return None;
    }
    postcard::from_bytes(data).ok()
}

/// The content, and whether there was a file at all. The damaged ones are kept
/// with another name.
fn load<T: DeserializeOwned>(p: &mut impl Platform, name: &str) -> Result<(Option<T>, bool), u32> {
    let mut found = false;
    // The new file is complete but unused if the console stopped while saving.
    for file in [format!("{FOLDER}/{name}"), format!("{FOLDER}/{name}.new")] {
        if !p.exists(Root::Card, &file)? {
            continue;
        }
        if let Some(value) = parse(&read_all(p, &file)?) {
            return Ok((Some(value), true));
        }
        found = true;
        let kept = format!("{file}.damaged");
        if p.exists(Root::Card, &kept)? {
            p.remove_file(Root::Card, &kept)?;
        }
        p.rename(Root::Card, &file, &kept)?;
    }
    Ok((None, found))
}

/// The old file stays until the new one is complete.
fn save<T: Serialize>(p: &mut impl Platform, name: &str, value: &T) -> Result<(), u32> {
    let data = postcard::to_allocvec(value).map_err(|_| u32::MAX)?;
    let bytes = [MAGIC, &Sha256::digest(&data)[..], &data].concat();
    for folder in ["/config", FOLDER] {
        if !p.exists(Root::Card, folder)? {
            p.create_dir(Root::Card, folder)?;
        }
    }
    let (file, new) = (format!("{FOLDER}/{name}"), format!("{FOLDER}/{name}.new"));
    if p.exists(Root::Card, &new)? {
        // It may be the only good one, after a cut before the rename.
        if p.exists(Root::Card, &file)? {
            p.remove_file(Root::Card, &new)?;
        } else {
            p.rename(Root::Card, &new, &file)?;
        }
    }
    p.create(Root::Card, &new, bytes.len() as u64)?;
    p.write(Root::Card, &new, 0, &bytes)?;
    if p.exists(Root::Card, &file)? {
        p.remove_file(Root::Card, &file)?;
    }
    p.rename(Root::Card, &new, &file)
}
