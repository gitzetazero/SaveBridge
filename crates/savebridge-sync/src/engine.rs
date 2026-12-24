//! Leaves the right save on both sides.
//!
//! The PC keeps a copy of each console save in `<data>/switch`. It is brought
//! up to date before anything on the console is replaced, so the history of
//! that copy also holds the console's earlier saves.

use std::{
    fs::{self, File, TryLockError},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use savebridge_core::{
    Archive, Error, Limits, Recovery, RecoveryOutcome, SourceTitle, build_archive, check_paths,
    history::{Version, VersionKind, list_versions},
    receive_titles_checked, recover_if,
    transaction::Check,
};
use savebridge_link::{Fingerprint, Key, LinkError, Listing, Refusal, SaveId, Token, Told, fits};
use sha2::{Digest, Sha256};

use crate::{
    Choice, Client, Decision, Saves, Side, State, SyncError, decide, folder_listing,
    listings::Listings,
    random,
    state::{self, GameState},
};

/// A save on both devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// The game on the console.
    pub title: u64,
    /// Console user that owns the save.
    pub user: [u8; 16],
    /// Save folder of the emulator. Its parent must exist.
    pub pc_folder: PathBuf,
}

impl Link {
    pub fn id(&self) -> SaveId {
        SaveId {
            title: self.title,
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
    /// The console has saves of this game, but none of the linked user.
    OtherUser,
    TooBig,
    /// The game was turned off on the console.
    TurnedOff,
    Failed(String),
}

#[derive(Debug, Default)]
pub struct Report {
    pub outcomes: Vec<(SaveId, Outcome)>,
    /// What ended the synchronization early. The missing games were not
    /// finished.
    pub error: Option<LinkError>,
}

/// If the emulator that uses this save folder is open. If it is not known,
/// it counts as open.
pub type EmulatorOpen = Box<dyn Fn(&Path) -> bool + Send>;

/// What [`Engine::restore`] did. The save is unchanged unless it is `Done`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Restored {
    Done,
    EmulatorOpen,
    Changed,
}

/// A write that the console could not finish.
struct Broken {
    id: SaveId,
    pc: Option<Fingerprint>,
    commit: u64,
    at: Instant,
    why: Refusal,
}

/// Before trying again the same write. Each one wears the console's storage.
const AGAIN: Duration = Duration::from_secs(30 * 60);

pub struct Engine {
    data: PathBuf,
    links: Vec<Link>,
    /// Saves that cannot be synchronized now.
    stuck: Vec<SaveId>,
    state: State,
    listings: Listings,
    emulator_open: EmulatorOpen,
    /// Not reported yet.
    set_aside: Vec<PathBuf>,
    broken: Vec<Broken>,
    _lock: File,
}

const EMULATOR_OPEN: Outcome = Outcome::Waiting(Wait::EmulatorOpen);

impl Engine {
    /// `data` belongs to SaveBridge. Finishes any interrupted restore, except
    /// those of PC saves while the emulator is open.
    pub fn new(
        data: PathBuf,
        links: Vec<Link>,
        emulator_open: EmulatorOpen,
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
        let mut engine = Engine {
            state: State::load(&data.join("state.json"))?,
            data,
            links,
            stuck: Vec::new(),
            listings: Listings::default(),
            emulator_open,
            set_aside: Vec::new(),
            broken: Vec::new(),
            _lock: lock,
        };
        engine.recover()?;
        Ok(engine)
    }

    fn recover(&mut self) -> Result<Vec<Recovery>, SyncError> {
        let own = std::path::absolute(&self.data)?;
        let open = &self.emulator_open;
        let done = recover_if(&self.data.join("transactions"), &mut |folders| {
            let mut folders = folders.iter();
            folders.all(|f| f.starts_with(&own) || !open(f))
        })?;
        self.set_aside
            .extend(done.iter().flat_map(|r| r.conflicts.iter().cloned()));
        Ok(done)
    }

    /// Saves that the user chose but have no link now. The console shows that
    /// they failed.
    pub fn set_stuck(&mut self, stuck: Vec<SaveId>) {
        self.stuck = stuck;
    }

    /// The user wants another try of what failed.
    pub fn try_again(&mut self) {
        self.broken.clear();
    }

    /// Saves that recovering an interrupted restore moved to the history since
    /// the last call. They may have newer progress, so the user should know.
    pub fn take_set_aside(&mut self) -> Vec<PathBuf> {
        std::mem::take(&mut self.set_aside)
    }

    /// Reads the saves of this PC, which can take a while. Afterwards the
    /// console does not have to wait for it.
    pub fn prepare(&self) {
        for link in &self.links {
            if !(self.emulator_open)(&link.pc_folder) {
                // If there is a problem, synchronizing finds it again.
                let _ = self.listings.get(&link.pc_folder);
                let _ = self.listings.get(&self.mirror(&link.id()));
            }
        }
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

    /// Puts an earlier save of either side back on the PC and keeps the current
    /// one in the history. The next synchronization takes it to the console.
    pub fn restore(&mut self, id: &SaveId, version: &Path) -> Result<Restored, SyncError> {
        let link = self.link(id)?.clone();
        let mut known = self.versions(id, Side::Pc)?;
        known.extend(self.versions(id, Side::Switch)?);
        if !known.iter().any(|v| v.path == version) {
            return Err(SyncError::State("unknown version".into()));
        }
        let wanted = folder_listing(version)?.fingerprint();
        if wanted.is_none() {
            return Err(SyncError::State("that version has no files".into()));
        }
        let own = [std::path::absolute(&link.pc_folder)?];
        match blocked(&self.recover()?, &own) {
            None => {}
            Some(EMULATOR_OPEN) => return Ok(Restored::EmulatorOpen),
            Some(_) => return Err(SyncError::State("a restore is unfinished".into())),
        }
        if (self.emulator_open)(&link.pc_folder) {
            return Ok(Restored::EmulatorOpen);
        }
        let before = self.state.get(id);
        let mut game = before;
        // It was about the save that is being replaced.
        game.choice = None;
        // Otherwise the console's newer save would silently replace this one.
        if game.shared == wanted {
            game.shared = None;
        }
        if game.sending.is_some_and(|(_, sent)| Some(sent) == wanted) {
            game.sending = None;
        }
        self.state.set(id, game)?;
        let pc = folder_listing(&link.pc_folder)?.fingerprint();
        if pc == wanted {
            return Ok(Restored::Done);
        }
        let done = self.install_on_pc(&link, version, pc, VersionKind::Previous)?;
        if done.is_some() {
            self.state.set(id, before)?;
        }
        Ok(match done {
            None => Restored::Done,
            Some(Wait::Changed) => Restored::Changed,
            Some(Wait::EmulatorOpen | Wait::GameOpen) => Restored::EmulatorOpen,
        })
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
        } else {
            let done = report.outcomes.iter();
            let done = done.map(|(id, outcome)| (id, told(outcome)));
            for (id, told) in done.chain(self.stuck.iter().map(|id| (id, Told::Failed))) {
                // The saves are already right: this is only for its screen.
                match client.tell(id, told) {
                    Err(SyncError::Link(e)) if !matches!(e, LinkError::Refused(_)) => {
                        report.error = Some(e);
                        break;
                    }
                    _ => {}
                }
            }
        }
        report
    }

    fn sync_all(
        &mut self,
        client: &mut Client,
        outcomes: &mut Vec<(SaveId, Outcome)>,
    ) -> Result<(), LinkError> {
        let links = self.links.clone();
        let ids = links.iter().map(Link::id);
        let active: Vec<SaveId> = ids.chain(self.stuck.iter().copied()).collect();
        // A problem of the console or of this PC with all of them.
        let ready = client.saves(&active).and_then(|saves| {
            let recoveries = self.recover()?;
            Ok((saves, recoveries))
        });
        let (saves, recoveries) = match ready {
            Ok(ready) => ready,
            Err(SyncError::Link(e)) if !matches!(e, LinkError::Refused(_)) => return Err(e),
            Err(e) => {
                let failed = |l: &Link| (l.id(), Outcome::Failed(e.to_string()));
                outcomes.extend(links.iter().map(failed));
                return Ok(());
            }
        };
        for link in links {
            let id = link.id();
            let result = self.sync_if_whole(client, &link, &saves, &recoveries);
            let outcome = match result {
                Ok(outcome) => outcome,
                Err(SyncError::Link(LinkError::Refused(r))) => match r {
                    Refusal::GameOpen => Outcome::Waiting(Wait::GameOpen),
                    Refusal::Changed => Outcome::Waiting(Wait::Changed),
                    Refusal::TooBig => Outcome::TooBig,
                    other => Outcome::Failed(other.to_string()),
                },
                Err(SyncError::Link(e)) => return Err(e),
                Err(e) => Outcome::Failed(e.to_string()),
            };
            outcomes.push((id, outcome));
        }
        Ok(())
    }

    fn sync_if_whole(
        &mut self,
        client: &mut Client,
        link: &Link,
        saves: &Saves,
        recoveries: &[Recovery],
    ) -> Result<Outcome, SyncError> {
        let own = [
            std::path::absolute(&link.pc_folder)?,
            std::path::absolute(self.mirror(&link.id()))?,
        ];
        match blocked(recoveries, &own) {
            Some(outcome) => Ok(outcome),
            None => self.sync_game(client, link, saves),
        }
    }

    fn sync_game(
        &mut self,
        client: &mut Client,
        link: &Link,
        saves: &Saves,
    ) -> Result<Outcome, SyncError> {
        if saves.off.contains(&link.title) {
            return Ok(Outcome::TurnedOff);
        }
        let open = |e: &Engine| (e.emulator_open)(&link.pc_folder);
        if open(self) {
            return Ok(EMULATOR_OPEN);
        }
        let id = link.id();
        let pc_listing = self.listings.get(&link.pc_folder)?;
        let pc = pc_listing.fingerprint();
        let Some(info) = saves.saves.iter().find(|s| s.id == id) else {
            let other = saves.saves.iter().any(|s| s.id.title == id.title);
            return Ok(match pc {
                _ if other => Outcome::OtherUser,
                None => Outcome::Nothing,
                Some(_) => Outcome::CreateOnConsole,
            });
        };
        let pair = Some(pair_of(&client.console(), &link.pc_folder)?);
        if self.state.get(&id).pair != pair {
            let new = GameState {
                pair,
                ..GameState::default()
            };
            self.state.set(&id, new)?;
        }
        let mut game = self.state.get(&id);
        if let Some((token, sent)) = game.sending.take() {
            // The answer was lost, but the console remembers what arrived.
            if info.received == Some(token) {
                game.shared = Some(sent);
            }
            self.state.set(&id, game)?;
        }
        let switch = self.refresh_mirror(client, &id, info.commit)?;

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
                self.broken.retain(|b| b.at.elapsed() < AGAIN);
                let same = |b: &&Broken| (b.id, b.pc, b.commit) == (id, pc, info.commit);
                if let Some(broken) = self.broken.iter().find(same) {
                    return Err(LinkError::Refused(broken.why).into());
                }
                if !fits(&pc_listing, info) {
                    return Ok(Outcome::TooBig);
                }
                // What is sent cannot change even if the emulator opens now.
                let copy = self.empty_folder("outgoing")?;
                copy_save(&link.pc_folder, &pc_listing, &copy)?;
                if folder_listing(&copy)?.fingerprint() != pc {
                    self.listings.forget(&link.pc_folder);
                    return Ok(Outcome::Waiting(Wait::Changed));
                }
                if open(self) {
                    return Ok(EMULATOR_OPEN);
                }
                let mut token = Token::default();
                random(&mut token);
                let mut sending = game;
                sending.sending = pc.map(|pc| (token, pc));
                self.state.set(&id, sending)?;
                let done = client.replace(&id, switch, &copy, token);
                if let Err(SyncError::Link(LinkError::Refused(why @ Refusal::Storage(_)))) = done {
                    self.broken.retain(|b| b.id != id);
                    self.broken.push(Broken {
                        id,
                        pc,
                        commit: info.commit,
                        at: Instant::now(),
                        why,
                    });
                }
                let (commit, stored) = done?;
                if Some(stored) != pc {
                    self.state.set(&id, game)?;
                    return Ok(Outcome::Failed("the console stored other data".into()));
                }
                self.install_mirror(&id, &copy)?;
                game.switch = Some((commit, stored));
                game.shared = pc;
                Outcome::Moved { to: Side::Switch }
            }
            Decision::Copy { from: Side::Switch } => {
                if open(self) {
                    return Ok(EMULATOR_OPEN);
                }
                let keep = match choice {
                    Some(_) => VersionKind::Conflict,
                    None => VersionKind::Previous,
                };
                let from = self.mirror(&id);
                if let Some(wait) = self.install_on_pc(link, &from, pc, keep)? {
                    self.listings.forget(&link.pc_folder);
                    return Ok(Outcome::Waiting(wait));
                }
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
        id: &SaveId,
        now: u64,
    ) -> Result<Option<Fingerprint>, SyncError> {
        let copy = self.listings.get(&self.mirror(id))?.fingerprint();
        if let Some((commit, known)) = self.state.get(id).switch
            && commit == now
            && copy == Some(known)
        {
            return Ok(copy);
        }
        // The number also changes when the save does not.
        if let Some(copy) = copy
            && let (commit, Some(stands)) = client.stands(id)?
            && stands == copy
        {
            let mut game = self.state.get(id);
            game.switch = Some((commit, copy));
            self.state.set(id, game)?;
            return Ok(Some(copy));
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
        self.install(id, from, &mirror, keep, &mut |_| Ok(()))
    }

    /// Replaces the PC save if it is still `pc`. Returns why it could not.
    fn install_on_pc(
        &self,
        link: &Link,
        from: &Path,
        pc: Option<Fingerprint>,
        keep: VersionKind,
    ) -> Result<Option<Wait>, SyncError> {
        // Someone can play while the files are being copied, so the save is
        // checked once it is out of the emulator's reach.
        let mut wait = None;
        let mut check = |replaced: Option<&Path>| {
            let now = match replaced {
                Some(folder) => inventory_fingerprint(folder)?,
                None => None,
            };
            if now != pc {
                wait = Some(Wait::Changed);
            } else if (self.emulator_open)(&link.pc_folder) {
                wait = Some(Wait::EmulatorOpen);
            }
            match wait {
                Some(_) => Err(Error::Transaction("the PC save is in use".into())),
                None => Ok(()),
            }
        };
        let result = self.install(&link.id(), from, &link.pc_folder, keep, &mut check);
        match (result, wait) {
            // Any other error means that it could not be put back.
            (Err(SyncError::Core(Error::Transaction(_))), Some(wait)) => Ok(Some(wait)),
            (result, _) => result.map(|()| None),
        }
    }

    /// Replaces the save in `to`, whole or not at all.
    fn install(
        &self,
        id: &SaveId,
        from: &Path,
        to: &Path,
        keep: VersionKind,
        check: Check,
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
            receive_titles_checked(&mut archive, &mut resolve, &state, keep, check)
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

fn told(outcome: &Outcome) -> Told {
    match outcome {
        Outcome::Nothing
        | Outcome::OtherUser
        | Outcome::TurnedOff
        | Outcome::Waiting(Wait::Changed) => Told::Unknown,
        Outcome::InSync => Told::InSync,
        Outcome::Moved { to: Side::Switch } => Told::Received,
        Outcome::Moved { to: Side::Pc } => Told::Sent,
        Outcome::Ask { .. } => Told::Ask,
        Outcome::Waiting(Wait::EmulatorOpen) => Told::EmulatorOpen,
        Outcome::Waiting(Wait::GameOpen) => Told::GameOpen,
        Outcome::CreateOnConsole => Told::CreateSave,
        Outcome::TooBig => Told::TooBig,
        Outcome::Failed(_) => Told::Failed,
    }
}

fn pair_of(console: &Key, folder: &Path) -> Result<[u8; 32], SyncError> {
    let folder = std::path::absolute(folder)?;
    let mut hash = Sha256::new();
    hash.update(console);
    hash.update(folder.as_os_str().to_ascii_lowercase().as_encoded_bytes());
    Ok(hash.finalize().into())
}

/// Why the saves in `folders` cannot be used yet, if a restore is unfinished.
/// Until it is repaired, a folder may not hold the real save.
fn blocked(recoveries: &[Recovery], folders: &[PathBuf]) -> Option<Outcome> {
    recoveries
        .iter()
        .filter(|r| r.destinations.is_empty() || r.destinations.iter().any(|d| folders.contains(d)))
        .find_map(|r| match &r.outcome {
            RecoveryOutcome::Pending(why) => Some(Outcome::Failed(why.clone())),
            RecoveryOutcome::Postponed => Some(EMULATOR_OPEN),
            RecoveryOutcome::RolledBack | RecoveryOutcome::Completed => None,
        })
}

fn inventory_fingerprint(folder: &Path) -> Result<Option<Fingerprint>, Error> {
    match folder_listing(folder) {
        Ok(listing) => Ok(listing.fingerprint()),
        Err(SyncError::Core(e)) => Err(e),
        Err(e) => Err(Error::Transaction(e.to_string())),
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
