//! What the user chose, and the identity of this PC.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use savebridge_core::write_json;
use savebridge_link::{Identity, Key};
use savebridge_sync::{GAMES, Link, random};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{fritchii, system};

const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Console {
    pub key: Key,
    pub name: String,
}

/// A game that is synchronized: which console user and which emulator profile.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameLink {
    /// Title ID on the console.
    pub title: u64,
    pub user: [u8; 16],
    pub profile: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    version: u32,
    pub console: Option<Console>,
    /// Folder of the emulator's program.
    pub emulator: Option<PathBuf>,
    pub games: Vec<GameLink>,
    pub notify: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            version: VERSION,
            console: None,
            emulator: None,
            games: Vec::new(),
            notify: true,
        }
    }
}

/// Reads a file, or `None` if it is missing. A damaged file is kept with
/// another name; the second value is then `true`.
fn read<T: DeserializeOwned>(path: &Path) -> io::Result<(Option<T>, bool)> {
    match fs::read(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok((None, false)),
        Err(e) => Err(e),
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(value) => Ok((Some(value), false)),
            Err(_) => {
                set_aside(path)?;
                Ok((None, true))
            }
        },
    }
}

/// Renames a file without replacing one that was set aside earlier.
fn set_aside(path: &Path) -> io::Result<()> {
    for n in 1.. {
        let to = path.with_extension(format!("damaged{n}"));
        if !to.exists() {
            return fs::rename(path, to);
        }
    }
    unreachable!()
}

impl Config {
    /// The second value is `true` if the file was damaged and a new
    /// configuration starts.
    pub fn load(path: &Path) -> io::Result<(Config, bool)> {
        let (config, damaged) = read::<Config>(path)?;
        match config {
            Some(c) if c.version != VERSION => Err(io::Error::other(
                "the configuration is from another version of SaveBridge",
            )),
            Some(c) => Ok((c, damaged)),
            None => Ok((Config::default(), damaged)),
        }
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        write_json(path, self)
    }

    /// The games ready to synchronize. Fails if two would share a folder,
    /// because each would replace the other's save.
    pub fn links(&self) -> Result<Vec<Link>, String> {
        let Some(emulator) = &self.emulator else {
            return Ok(Vec::new());
        };
        let mut links: Vec<Link> = Vec::new();
        for g in &self.games {
            let game = GAMES
                .iter()
                .find(|known| known.switch_title == g.title)
                .ok_or("a game is not supported by this version")?;
            let pc_folder = fritchii::save_folder(emulator, &g.profile, game.emulator_title)
                .ok_or("a profile is not valid")?;
            let repeated = |l: &Link| l.pc_folder == pc_folder || l.game == game;
            if links.iter().any(repeated) {
                return Err("two saves would use the same folder".into());
            }
            links.push(Link {
                game,
                user: g.user,
                pc_folder,
            });
        }
        Ok(links)
    }
}

/// The key of this PC, created the first time. Windows encrypts it for this
/// user. The second value is `true` if there was one that cannot be read: it is
/// kept with another name, and the console must be paired again.
pub fn load_identity(path: &Path) -> io::Result<(Identity, bool)> {
    let (stored, mut lost) = read::<Vec<u8>>(path)?;
    if let Some(sealed) = stored {
        let key = system::unprotect(&sealed).and_then(|k| Key::try_from(k).ok());
        if let Some(identity) = key.and_then(|k| Identity::from_private(k).ok()) {
            return Ok((identity, false));
        }
        set_aside(path)?;
        lost = true;
    }
    let identity = Identity::generate(random).map_err(io::Error::other)?;
    let sealed = system::protect(identity.private())
        .ok_or_else(|| io::Error::other("Windows could not protect the key"))?;
    write_json(path, &sealed)?;
    Ok((identity, lost))
}
