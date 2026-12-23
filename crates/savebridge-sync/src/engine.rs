//! Leaves the right save on both sides.
//!
//! The PC keeps a copy of each console save in `<data>/switch`. It is brought
//! up to date before anything on the console is replaced, so the history of
//! that copy also holds the console's earlier saves.

use std::{
    fs::{self, File, TryLockError},
    path::{Path, PathBuf},
};

use savebridge_core::{
    Archive, Limits, RecoveryOutcome, SourceTitle, build_archive, check_paths,
    history::{Version, VersionKind, list_versions},
    receive_titles_keeping, recover,
};
use savebridge_link::{Fingerprint, LinkError, Listing, Refusal, SaveId, SaveInfo, fits};

use crate::{Choice, Client, Decision, Side, State, SyncError, decide, folder_listing, state};

/// The same game on both devices.
#[derive(Debug, PartialEq, Eq)]
pub struct Game {
    pub name: &'static str,
    pub switch_title: u64,
    pub emulator_title: u64,
}

pub const GAMES: &[Game] = &[Game {
    name: "Pokémon Pokopia",
    switch_title: 0x0100_2895_8464_8000,
    emulator_title: 0x0400_A3A0_1EE4_C000,
}];

#[derive(Debug, Clone)]
pub struct Link {
    pub game: &'static Game,
    /// Console user that owns the save.
    pub user: [u8; 16],
    /// Save folder of the emulator. Its parent must exist.
    pub pc_folder: PathBuf,
}

impl Link {
    pub fn id(&self) -> SaveId {
        SaveId {
            title: self.game.switch_title,
            user: self.user,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wait {
    GameOpen,
    EmulatorOpen,
    /// Someone played meanwhile. The next synchronization will see it.
    Changed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Neither side has a save.
    Nothing,
    InSync,
    Moved {
        to: Side,
    },
    /// Both sides have progress. Answer with [`Engine::choose`].
    Ask {
        pc: Fingerprint,
        switch: Fingerprint,
    },
    Waiting(Wait),
    /// The game must be opened once on the console to create its save.
    CreateOnConsole,
    TooBig,
    Failed(String),
}

#[derive(Debug, Default)]
pub struct Report {
    pub outcomes: Vec<(SaveId, Outcome)>,
    /// What ended the synchronization early. The missing games were not
    /// finished.
    pub error: Option<SyncError>,
}

pub struct Engine {
    data: PathBuf,
    links: Vec<Link>,
    state: State,
    emulator_open: Box<dyn Fn() -> bool + Send>,
    _lock: File,
}

impl Engine {
    /// `data` belongs to SaveBridge. Finishes any interrupted restore.
    pub fn new(
        data: PathBuf,
        links: Vec<Link>,
        emulator_open: Box<dyn Fn() -> bool + Send>,
    ) -> Result<Engine, SyncError> {
        fs::create_dir_all(&data)?;
        let lock = File::create(data.join("lock"))?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(SyncError::State("SaveBridge is already running".into()));
            }
            Err(TryLockError::Error(e)) => return Err(e.into()),
        }
        recover(&data.join("transactions"))?;
        Ok(Engine {
            state: State::load(&data.join("state.json"))?,
            data,
            links,
            emulator_open,
            _lock: lock,
        })
    }

    /// Records the user's answer. The next synchronization applies it if both
    /// saves are still the ones in `choice`.
    pub fn choose(&mut self, id: &SaveId, choice: Choice) -> Result<(), SyncError> {
        self.link(id)?;
        let mut game = self.state.get(id);
        game.choice = Some(choice);
        self.state.set(id, game)
    }

    /// Earlier saves of one side, oldest first.
    pub fn versions(&self, id: &SaveId, side: Side) -> Result<Vec<Version>, SyncError> {
        let link = self.link(id)?;
        let folder = match side {
            Side::Pc => link.pc_folder.clone(),
            Side::Switch => self.mirror(id),
        };
        Ok(list_versions(&folder)?)
    }

    fn link(&self, id: &SaveId) -> Result<&Link, SyncError> {
        let found = self.links.iter().find(|l| l.id() == *id);
        found.ok_or_else(|| SyncError::State("unknown game".into()))
    }

    /// Copy of the console save.
    fn mirror(&self, id: &SaveId) -> PathBuf {
        self.data.join("switch").join(state::key(id)).join("save")
    }

    /// Synchronizes every game. Problems with one do not affect the others,
    /// except losing the connection.
    pub fn sync(&mut self, client: &mut Client) -> Report {
        let mut report = Report::default();
        if let Err(e) = self.sync_all(client, &mut report.outcomes) {
            report.error = Some(e);
        }
        report
    }

    fn sync_all(
        &mut self,
        client: &mut Client,
        outcomes: &mut Vec<(SaveId, Outcome)>,
    ) -> Result<(), SyncError> {
        let recoveries = recover(&self.data.join("transactions"))?;
        let saves = client.saves()?;
        for link in self.links.clone() {
            let id = link.id();
            let own = [
                std::path::absolute(&link.pc_folder)?,
                std::path::absolute(self.mirror(&id))?,
            ];
            // Until it is repaired, that folder may not hold the real save.
            let blocked = recoveries.iter().find_map(|r| match &r.outcome {
                RecoveryOutcome::Pending(why)
                    if r.destinations.is_empty()
                        || r.destinations.iter().any(|d| own.contains(d)) =>
                {
                    Some(why.clone())
                }
                _ => None,
            });
            let result = match blocked {
                Some(why) => Ok(Outcome::Failed(why)),
                None => self.sync_game(client, &link, &saves),
            };
            let outcome = match result {
                Ok(outcome) => outcome,
                Err(SyncError::Link(LinkError::Refused(r))) => match r {
                    Refusal::GameOpen => Outcome::Waiting(Wait::GameOpen),
                    Refusal::Changed => Outcome::Waiting(Wait::Changed),
                    Refusal::TooBig => Outcome::TooBig,
                    other => Outcome::Failed(other.to_string()),
                },
                Err(SyncError::Link(e)) => return Err(e.into()),
                Err(e) => Outcome::Failed(e.to_string()),
            };
            outcomes.push((id, outcome));
        }
        Ok(())
    }

    fn sync_game(
        &mut self,
        client: &mut Client,
        link: &Link,
        saves: &[SaveInfo],
    ) -> Result<Outcome, SyncError> {
        const EMULATOR_OPEN: Outcome = Outcome::Waiting(Wait::EmulatorOpen);
        if (self.emulator_open)() {
            return Ok(EMULATOR_OPEN);
        }
        let id = link.id();
        let pc_listing = folder_listing(&link.pc_folder)?;
        let pc = pc_listing.fingerprint();
        let Some(info) = saves.iter().find(|s| s.id == id) else {
            return Ok(match pc {
                None => Outcome::Nothing,
                Some(_) => Outcome::CreateOnConsole,
            });
        };
        let switch = self.refresh_mirror(client, info)?;

        let mut game = self.state.get(&id);
        let choice = game
            .choice
            .filter(|c| pc == Some(c.pc) && switch == Some(c.switch));
        let decision = match (decide(pc, switch, game.shared), choice) {
            (Decision::Ask, Some(c)) => Decision::Copy { from: c.keep },
            (other, _) => other,
        };
        let outcome = match decision {
            Decision::Nothing => Outcome::Nothing,
            Decision::InSync => {
                game.shared = pc;
                Outcome::InSync
            }
            Decision::Ask => match (pc, switch) {
                (Some(pc), Some(switch)) => Outcome::Ask { pc, switch },
                _ => Outcome::Nothing,
            },
            Decision::Copy { from: Side::Pc } => {
                if !fits(&pc_listing, info) {
                    return Ok(Outcome::TooBig);
                }
                // What is sent cannot change even if the emulator opens now.
                let copy = self.empty_folder("outgoing")?;
                copy_save(&link.pc_folder, &pc_listing, &copy)?;
                if folder_listing(&copy)?.fingerprint() != pc {
                    return Ok(Outcome::Waiting(Wait::Changed));
                }
                if (self.emulator_open)() {
                    return Ok(EMULATOR_OPEN);
                }
                let (commit, stored) = client.replace(&id, switch, &copy)?;
                if Some(stored) != pc {
                    return Ok(Outcome::Failed("the console stored other data".into()));
                }
                self.install_mirror(&id, &copy)?;
                game.switch = Some((commit, stored));
                game.shared = pc;
                Outcome::Moved { to: Side::Switch }
            }
            Decision::Copy { from: Side::Switch } => {
                if (self.emulator_open)() {
                    return Ok(EMULATOR_OPEN);
                }
                if folder_listing(&link.pc_folder)?.fingerprint() != pc {
                    return Ok(Outcome::Waiting(Wait::Changed));
                }
                let keep = match choice {
                    Some(_) => VersionKind::Conflict,
                    None => VersionKind::Previous,
                };
                self.install(&id, &self.mirror(&id), &link.pc_folder, keep)?;
                game.switch = self.state.get(&id).switch;
                game.shared = switch;
                Outcome::Moved { to: Side::Pc }
            }
        };
        // An answer is good for one use, or none if someone played since.
        game.choice = None;
        if game != self.state.get(&id) {
            self.state.set(&id, game)?;
        }
        Ok(outcome)
    }

    /// Brings the copy of the console save up to date and returns its
    /// fingerprint, or `None` if the console's save is empty.
    fn refresh_mirror(
        &mut self,
        client: &mut Client,
        info: &SaveInfo,
    ) -> Result<Option<Fingerprint>, SyncError> {
        let id = &info.id;
        let copy = folder_listing(&self.mirror(id))?.fingerprint();
        if let Some((commit, known)) = self.state.get(id).switch
            && commit == info.commit
            && copy == Some(known)
        {
            return Ok(copy);
        }
        let incoming = self.empty_folder("incoming")?;
        let (commit, current) = client.download(id, &incoming)?;
        if let Some(current) = current {
            if copy != Some(current) {
                self.install_mirror(id, &incoming)?;
            }
            let mut game = self.state.get(id);
            game.switch = Some((commit, current));
            self.state.set(id, game)?;
        }
        Ok(current)
    }

    fn install_mirror(&self, id: &SaveId, from: &Path) -> Result<(), SyncError> {
        let mirror = self.mirror(id);
        // After a cut the choice is still pending, so the save that the user
        // discarded is recognized here.
        let discarded = match self.state.get(id).choice {
            Some(c) if c.keep == Side::Pc => Some(c.switch),
            _ => None,
        };
        let is_discarded =
            discarded.is_some() && folder_listing(&mirror)?.fingerprint() == discarded;
        let keep = if is_discarded {
            VersionKind::Conflict
        } else {
            VersionKind::Previous
        };
        if let Some(parent) = mirror.parent() {
            fs::create_dir_all(parent)?;
        }
        self.install(id, from, &mirror, keep)
    }

    /// Replaces the save in `to`, whole or not at all.
    fn install(
        &self,
        id: &SaveId,
        from: &Path,
        to: &Path,
        keep: VersionKind,
    ) -> Result<(), SyncError> {
        let limits = Limits::default();
        let zip = self.data.join("install.zip");
        let source = SourceTitle {
            title_id: format!("{:016X}", id.title),
            folder: from.into(),
            name: None,
            profile: None,
        };
        build_archive(&zip, &[source], &limits)?;
        let result = Archive::open(&zip, &limits).and_then(|mut archive| {
            let mut resolve = |_: &savebridge_core::Title| Some(to.to_path_buf());
            let state = self.data.join("transactions");
            receive_titles_keeping(&mut archive, &mut resolve, &state, keep)
        });
        let _ = fs::remove_file(&zip);
        result?;
        Ok(())
    }

    /// A folder for temporary copies. What an earlier use left is deleted.
    fn empty_folder(&self, name: &str) -> Result<PathBuf, SyncError> {
        let path = self.data.join("tmp").join(name);
        if path.exists() {
            fs::remove_dir_all(&path)?;
        }
        fs::create_dir_all(&path)?;
        Ok(path)
    }
}

fn copy_save(from: &Path, listing: &Listing, to: &Path) -> Result<(), SyncError> {
    check_paths(
        listing.files.iter().map(|f| f.path.as_str()),
        listing.dirs.iter().map(String::as_str),
        &Limits::default(),
    )?;
    for d in &listing.dirs {
        fs::create_dir_all(to.join(d))?;
    }
    for f in &listing.files {
        fs::copy(from.join(&f.path), to.join(&f.path))?;
    }
    Ok(())
}
