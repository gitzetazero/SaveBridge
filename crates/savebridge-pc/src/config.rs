//! What the user chose, and the identity of this PC.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use savebridge_core::write_json;
use savebridge_link::{Identity, Key, SaveId};
use savebridge_sync::{Link, random};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    emulator::{Emulator, Folder, Kind, Places, Problem, save_folder},
    games::emulator_title,
    system,
};

const VERSION: u32 = 2;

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
    pub emulator: Kind,
    pub profile: String,
    /// Title ID in the emulator.
    pub emulator_title: u64,
}

impl GameLink {
    pub fn id(&self) -> SaveId {
        SaveId {
            title: self.title,
            user: self.user,
        }
    }
}

/// Whose saves were chosen the last time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Last {
    pub user: [u8; 16],
    pub emulator: Kind,
    pub profile: String,
}

/// Why a game cannot be synchronized with these settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkProblem {
    /// Its emulator was not chosen.
    NoEmulator,
    Folder(Problem),
    /// The emulator shares the save with another one.
    Linked,
    /// Another game uses the same folder, or it is the same game.
    Repeated,
    Profile,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    version: u32,
    pub console: Option<Console>,
    /// At most one of each kind.
    pub emulators: Vec<Emulator>,
    pub games: Vec<GameLink>,
    pub notify: bool,
    pub last: Option<Last>,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            version: VERSION,
            console: None,
            emulators: Vec::new(),
            games: Vec::new(),
            notify: true,
            last: None,
        }
    }
}

/// What version 0.1 wrote. It only knew Fritchii.
#[derive(Deserialize)]
struct Old {
    version: u32,
    console: Option<Console>,
    emulator: Option<PathBuf>,
    games: Vec<OldGame>,
    notify: bool,
}

#[derive(Deserialize)]
struct OldGame {
    title: u64,
    user: [u8; 16],
    profile: String,
}

impl From<Old> for Config {
    fn from(old: Old) -> Config {
        let emulator = old.emulator.map(|program| Emulator {
            kind: Kind::Fritchii,
            program: Some(program),
            data: None,
        });
        let games = old.games.into_iter().map(|g| GameLink {
            title: g.title,
            user: g.user,
            emulator: Kind::Fritchii,
            profile: g.profile,
            emulator_title: emulator_title(Kind::Fritchii, g.title),
        });
        Config {
            console: old.console,
            emulators: emulator.into_iter().collect(),
            games: games.collect(),
            notify: old.notify,
            ..Config::default()
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Stored {
    Now(Config),
    Old(Old),
    Other { version: u32 },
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
        let (stored, damaged) = read::<Stored>(path)?;
        let version = match stored {
            None => return Ok((Config::default(), damaged)),
            Some(Stored::Now(c)) if c.version == VERSION => return Ok((c, false)),
            Some(Stored::Old(old)) if old.version == 1 => return Ok((old.into(), false)),
            Some(Stored::Now(Config { version, .. })) => version,
            Some(Stored::Old(Old { version, .. }) | Stored::Other { version }) => version,
        };
        if version > VERSION {
            return Err(io::Error::other(
                "the configuration is from a newer version of SaveBridge",
            ));
        }
        set_aside(path)?;
        Ok((Config::default(), true))
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        write_json(path, self)
    }

    pub fn emulator(&self, kind: Kind) -> Option<&Emulator> {
        self.emulators.iter().find(|e| e.kind == kind)
    }

    /// Replaces the one of the same kind.
    pub fn set_emulator(&mut self, emulator: Emulator) {
        self.emulators.retain(|e| e.kind != emulator.kind);
        self.emulators.push(emulator);
        self.emulators.sort_by_key(|e| e.kind);
    }

    /// Where the save of each game is, or why it is not known. Two games never
    /// get the same folder, because each would replace the other's save.
    pub fn links(&self, appdata: Option<&Path>) -> Vec<(GameLink, Result<Link, LinkProblem>)> {
        let mut places: BTreeMap<Kind, Result<Places, LinkProblem>> = BTreeMap::new();
        let mut used: Vec<(u64, PathBuf)> = Vec::new();
        let mut link = |g: &GameLink| {
            let places = places.entry(g.emulator).or_insert_with(|| {
                let emulator = self.emulator(g.emulator);
                let emulator = emulator.ok_or(LinkProblem::NoEmulator)?;
                emulator.places(appdata).map_err(LinkProblem::Folder)
            });
            let places = places.as_ref().map_err(|e| *e)?;
            let folder = save_folder(places, &g.profile, g.emulator_title);
            let pc_folder = match folder.ok_or(LinkProblem::Profile)? {
                Folder::Own(folder) => folder,
                Folder::Linked => return Err(LinkProblem::Linked),
            };
            let real = real(&pc_folder);
            if used.iter().any(|(t, f)| *t == g.title || *f == real) {
                return Err(LinkProblem::Repeated);
            }
            used.push((g.title, real));
            Ok(Link {
                title: g.title,
                user: g.user,
                pc_folder,
            })
        };
        self.games.iter().map(|g| (g.clone(), link(g))).collect()
    }
}

/// One text for each folder, however it was written.
fn real(folder: &Path) -> PathBuf {
    let whole = |a: &Path| {
        let rest = folder.strip_prefix(a).ok()?;
        Some(fs::canonicalize(a).ok()?.join(rest))
    };
    let found = folder.ancestors().find_map(whole);
    let found = found.unwrap_or_else(|| folder.into());
    // Also changes the slashes.
    let found: PathBuf = found.components().collect();
    found.to_string_lossy().to_lowercase().into()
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
