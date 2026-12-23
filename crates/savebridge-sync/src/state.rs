//! What the PC remembers about each game between synchronizations.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use savebridge_core::write_json;
use savebridge_link::{Fingerprint, SaveId, Token};
use serde::{Deserialize, Serialize};

use crate::{Side, SyncError};

const VERSION: u64 = 1;

/// The user's answer, valid only for the two saves they were shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub keep: Side,
    pub pc: Fingerprint,
    pub switch: Fingerprint,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameState {
    /// Console and PC folder that the rest is about. With any other pair
    /// nothing is known.
    #[serde(default)]
    pub pair: Option<[u8; 32]>,
    /// Last save that both sides had.
    pub shared: Option<Fingerprint>,
    /// Commit number and fingerprint of the console save copied to this PC.
    pub switch: Option<(u64, Fingerprint)>,
    pub choice: Option<Choice>,
    /// What was sent to the console without knowing yet if it arrived.
    #[serde(default)]
    pub sending: Option<(Token, Fingerprint)>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Data {
    version: u64,
    games: BTreeMap<String, GameState>,
}

pub struct State {
    path: PathBuf,
    data: Data,
}

/// Names a game and user in files and folders.
pub(crate) fn key(id: &SaveId) -> String {
    let user: String = id.user.iter().map(|b| format!("{b:02x}")).collect();
    format!("{:016x}-{user}", id.title)
}

impl State {
    /// A missing file is an empty state. A damaged one is kept with another
    /// name and also gives an empty state, so the user is asked again.
    pub fn load(path: &Path) -> Result<State, SyncError> {
        let empty = Data {
            version: VERSION,
            games: BTreeMap::new(),
        };
        let data = match fs::read(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => empty,
            Err(e) => return Err(e.into()),
            Ok(bytes) => {
                let version = serde_json::from_slice::<serde_json::Value>(&bytes)
                    .ok()
                    .and_then(|v| v.get("version")?.as_u64());
                if version.is_some_and(|v| v != VERSION) {
                    return Err(SyncError::State("made by another version".into()));
                }
                match serde_json::from_slice(&bytes) {
                    Ok(data) => data,
                    Err(_) => {
                        fs::rename(path, path.with_extension("json.damaged"))?;
                        empty
                    }
                }
            }
        };
        Ok(State {
            path: path.into(),
            data,
        })
    }

    pub fn get(&self, id: &SaveId) -> GameState {
        self.data.games.get(&key(id)).copied().unwrap_or_default()
    }

    /// Returns once the change is on disk. After an error nothing changed.
    pub fn set(&mut self, id: &SaveId, game: GameState) -> Result<(), SyncError> {
        let mut data = self.data.clone();
        data.games.insert(key(id), game);
        write_json(&self.path, &data)?;
        self.data = data;
        Ok(())
    }
}
