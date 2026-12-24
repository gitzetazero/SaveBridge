//! The console side. It answers the PC and never decides anything.

use alloc::{borrow::ToOwned, collections::BTreeSet, string::String, vec, vec::Vec};

use crate::{
    Channel, Fingerprint, Identity, Io, Key, LinkError, Listing, MAX_FILES, MAX_ICON, Mode,
    Refusal, Request, Response, Rng, SaveId, SaveInfo, Session, Token, Told, User, VERSION,
    new_code,
};

const PAIRING_MS: u64 = 120_000;
const MAX_PATH: usize = 240;
const BLOCK: u64 = 16 * 1024;
/// For the tables of files and folders. The rest of the console's own data is
/// stored apart. If it is not enough, writing fails before the commit and the
/// save stays as it was.
const RESERVED_BLOCKS: u64 = 4;

/// What the agent needs from the console.
pub trait Console {
    /// Milliseconds that never go backwards.
    fn now_ms(&self) -> u64;
    /// Remembers the paired PC and its name across restarts, or forgets it.
    fn save_peer(&mut self, peer: Option<(&Key, &str)>) -> Result<(), Refusal>;
    /// The saves of these games, or all of them.
    fn saves(&mut self, titles: Option<&[u64]>) -> Result<Vec<SaveInfo>, Refusal>;
    fn users(&mut self) -> Result<Vec<User>, Refusal>;
    /// Name and picture (JPEG). Both can be empty.
    fn game(&mut self, title: u64) -> Result<(String, Vec<u8>), Refusal>;
    fn game_open(&mut self, title: u64) -> Result<bool, Refusal>;
    /// Reads and hashes the current save.
    fn listing(&mut self, id: &SaveId) -> Result<Listing, Refusal>;
    fn read(
        &mut self,
        id: &SaveId,
        path: &str,
        offset: u64,
        out: &mut [u8],
    ) -> Result<usize, Refusal>;
    fn stage_clear(&mut self) -> Result<(), Refusal>;
    /// Creates the staged file if needed, even when `data` is empty.
    fn stage_append(&mut self, path: &str, data: &[u8]) -> Result<(), Refusal>;
    /// Reads and hashes the staged files again.
    fn stage_listing(&mut self) -> Result<Listing, Refusal>;
    /// Replaces the whole save with the staged files in ONE commit. Keeps
    /// `.nx_save_meta.bin` and `.yuzu_save_size`. Must fail if the game is open.
    /// Remembers `token` once it is done, and only then.
    fn replace(&mut self, id: &SaveId, new: &Listing, token: &Token) -> Result<(), Refusal>;
    /// The saves that the PC keeps in sync.
    fn active(&mut self, _saves: &[SaveId]) {}
    /// A PC called: true if it has another version of SaveBridge.
    fn outdated(&mut self, _outdated: bool) {}
    /// What the PC says about the last synchronization.
    fn told(&mut self, _id: &SaveId, _told: Told) {}
    /// Bytes of a save received so far.
    fn progress(&mut self, _id: &SaveId, _done: u64, _total: u64) {}
    /// The connection ended. Nothing may stay open.
    fn idle(&mut self) {}
}

struct Pairing {
    code: String,
    since_ms: u64,
}

pub struct Agent<C> {
    console: C,
    identity: Identity,
    name: String,
    peer: Option<Key>,
    disabled: Vec<u64>,
    rng: Rng,
    pairing: Option<Pairing>,
}

impl<C: Console> Agent<C> {
    /// `disabled` holds the title IDs that the PC may not use.
    pub fn new(
        console: C,
        identity: Identity,
        name: String,
        peer: Option<Key>,
        disabled: Vec<u64>,
        rng: Rng,
    ) -> Agent<C> {
        Agent {
            console,
            identity,
            name,
            peer,
            disabled,
            rng,
            pairing: None,
        }
    }

    /// Returns a new code for one attempt. Any earlier code stops working.
    pub fn begin_pairing(&mut self) -> String {
        let code = new_code(self.rng);
        self.pairing = Some(Pairing {
            code: code.clone(),
            since_ms: self.console.now_ms(),
        });
        code
    }

    /// Time left to use the code, or `None` if there is no valid one.
    pub fn pairing_left_ms(&self) -> Option<u64> {
        let p = self.pairing.as_ref()?;
        let used = self.console.now_ms().saturating_sub(p.since_ms);
        PAIRING_MS.checked_sub(used).filter(|left| *left > 0)
    }

    pub fn peer(&self) -> Option<Key> {
        self.peer
    }

    pub fn set_disabled(&mut self, titles: Vec<u64>) {
        self.disabled = titles;
    }

    pub fn console(&mut self) -> &mut C {
        &mut self.console
    }

    pub fn cancel_pairing(&mut self) {
        self.pairing = None;
    }

    pub fn forget_peer(&mut self) -> Result<(), Refusal> {
        self.peer = None;
        self.console.save_peer(None)
    }

    /// Attends one connection until it ends. An error is no reason to stop:
    /// the caller goes on to accept the next one.
    pub fn serve(&mut self, io: impl Io) -> Result<(), LinkError> {
        let result = self.attend(io);
        self.console.idle();
        result
    }

    fn attend(&mut self, mut io: impl Io) -> Result<(), LinkError> {
        let mut mode = [0];
        io.read_exact(&mut mode)?;
        match Mode::from_byte(mode[0]).ok_or(LinkError::Protocol)? {
            Mode::Pair => self.serve_pairing(io),
            Mode::Sync => self.serve_sync(io),
        }
    }

    fn serve_pairing(&mut self, io: impl Io) -> Result<(), LinkError> {
        let valid = self.pairing_left_ms().is_some();
        // Whatever happens next, this code is spent.
        let pairing = self.pairing.take().filter(|_| valid);
        let code = pairing.ok_or(LinkError::Code)?.code;
        let session = Session::pair(false, &self.identity, &code, self.rng)?;
        let mut c = Channel::accept(io, session)?;
        self.greet(&mut c, |agent, peer, name| {
            // It is only for the screen, so any length limit will do.
            let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
            agent.console.save_peer(Some((&peer, &name)))?;
            agent.peer = Some(peer);
            Ok(())
        })
    }

    fn serve_sync(&mut self, io: impl Io) -> Result<(), LinkError> {
        let peer = self.peer.ok_or(LinkError::Crypto)?;
        let session = Session::sync(false, &self.identity, &peer, self.rng)?;
        let mut c = Channel::accept(io, session)?;
        self.greet(&mut c, |_, _, _| Ok(()))?;
        loop {
            let request = match c.recv() {
                Err(LinkError::Io) => return Ok(()),
                other => other?,
            };
            match self.answer(&mut c, request) {
                Err(LinkError::Refused(r)) => c.send(&Response::Refused(r))?,
                other => other?,
            }
        }
    }

    /// Checks the version. `before` runs once the PC is known to be good and
    /// before it is told so.
    fn greet<T: Io>(
        &mut self,
        c: &mut Channel<T>,
        before: impl FnOnce(&mut Self, Key, &str) -> Result<(), LinkError>,
    ) -> Result<(), LinkError> {
        let Request::Hello { version, name } = c.recv()? else {
            return Err(LinkError::Protocol);
        };
        self.console.outdated(version != VERSION);
        if version == VERSION {
            before(self, c.peer(), &name)?;
        }
        // A PC with another version learns why it is turned away.
        c.send(&Response::Hello {
            version: VERSION,
            name: self.name.clone(),
        })?;
        if version == VERSION {
            Ok(())
        } else {
            Err(LinkError::Version(version))
        }
    }

    /// `Refused` errors keep the connection. Use them only between messages.
    fn answer<T: Io>(&mut self, c: &mut Channel<T>, request: Request) -> Result<(), LinkError> {
        match request {
            Request::Hello { .. } => Err(LinkError::Protocol),
            Request::Commit => Err(Refusal::BadData.into()),
            Request::List { active } => {
                self.console.active(&active);
                let mut on: Vec<u64> = active.iter().map(|id| id.title).collect();
                on.sort_unstable();
                on.dedup();
                let (off, on): (Vec<u64>, Vec<u64>) =
                    on.into_iter().partition(|t| self.disabled.contains(t));
                let saves = self.console.saves(Some(&on))?;
                c.send(&Response::Saves { saves, off })
            }
            Request::Stands(id) => {
                let commit = self.info(id)?.commit;
                self.check_closed(id)?;
                let listing = self.console.listing(&id)?.without_local_files();
                // As when reading, a save made meanwhile has a newer number.
                self.check_closed(id)?;
                c.send(&Response::Stands {
                    commit,
                    fingerprint: listing.fingerprint(),
                })
            }
            Request::Catalog => {
                // Without names, the PC numbers them.
                let users = self.console.users().unwrap_or_default();
                let saves = self.console.saves(None)?;
                c.send(&Response::Catalog { users, saves })
            }
            Request::Game(title) => {
                let (name, mut icon) = self.console.game(title)?;
                if icon.len() > MAX_ICON {
                    icon.clear();
                }
                c.send(&Response::Game {
                    name,
                    icon: icon.len() as u32,
                })?;
                c.send_data(&icon)
            }
            Request::Read(id) => self.read(c, id),
            Request::Tell { id, told } => {
                if self.disabled.contains(&id.title) {
                    return Err(Refusal::NotEnabled.into());
                }
                self.console.told(&id, told);
                c.send(&Response::Ready)
            }
            Request::Replace {
                id,
                expected,
                new,
                token,
            } => {
                let result = self.replace(c, id, expected, new, token);
                let _ = self.console.stage_clear();
                result
            }
        }
    }

    fn info(&mut self, id: SaveId) -> Result<SaveInfo, Refusal> {
        if self.disabled.contains(&id.title) {
            return Err(Refusal::NotEnabled);
        }
        let saves = self.console.saves(Some(&[id.title]))?;
        saves
            .into_iter()
            .find(|s| s.id == id)
            .ok_or(Refusal::UnknownSave)
    }

    fn check_closed(&mut self, id: SaveId) -> Result<(), Refusal> {
        if self.console.game_open(id.title)? {
            return Err(Refusal::GameOpen);
        }
        Ok(())
    }

    fn read<T: Io>(&mut self, c: &mut Channel<T>, id: SaveId) -> Result<(), LinkError> {
        let commit = self.info(id)?.commit;
        self.check_closed(id)?;
        let listing = self.console.listing(&id)?.without_local_files();
        if listing.files.len() > MAX_FILES || listing.dirs.len() > MAX_FILES {
            return Err(Refusal::TooBig.into());
        }
        let sent = c.send(&Response::Listing {
            commit,
            listing: listing.clone(),
        });
        match sent {
            // Nothing was sent, so the PC can still be told.
            Err(LinkError::TooLong) => return Err(Refusal::TooBig.into()),
            other => other?,
        }
        // From here on a storage error cannot be told apart from data, so it
        // ends the connection.
        let mut buf = vec![0; 32 * 1024];
        for f in &listing.files {
            let mut offset = 0;
            while offset < f.size {
                let want = buf
                    .len()
                    .min(usize::try_from(f.size - offset).unwrap_or(usize::MAX));
                let n = self
                    .console
                    .read(&id, &f.path, offset, &mut buf[..want])
                    .map_err(|_| LinkError::Io)?;
                if n == 0 {
                    return Err(LinkError::Io);
                }
                c.send_data(&buf[..n])?;
                offset += n as u64;
            }
        }
        let commit = self.info(id).map_err(|_| LinkError::Io)?.commit;
        c.send(&Response::ReadDone { commit })
    }

    fn replace<T: Io>(
        &mut self,
        c: &mut Channel<T>,
        id: SaveId,
        expected: Option<Fingerprint>,
        new: Listing,
        token: Token,
    ) -> Result<(), LinkError> {
        let info = self.info(id)?;
        // An empty save counts as missing, and that never replaces anything.
        let wanted = new.fingerprint().ok_or(Refusal::BadData)?;
        check_listing(&new)?;
        if !fits(&new, &info) {
            return Err(Refusal::TooBig.into());
        }
        self.check_closed(id)?;
        self.console.stage_clear()?;
        c.send(&Response::Ready)?;

        // The PC sends everything before it listens, so a full card is
        // reported at the end.
        let mut staged = Ok(());
        let total = new
            .files
            .iter()
            .fold(0, |n: u64, f| n.saturating_add(f.size));
        let mut done = 0;
        self.console.progress(&id, done, total);
        for f in &new.files {
            staged = staged.and_then(|()| self.console.stage_append(&f.path, &[]));
            c.recv_data(f.size, &mut |data| {
                staged = staged.and_then(|()| self.console.stage_append(&f.path, data));
                done += data.len() as u64;
                self.console.progress(&id, done, total);
                Ok(())
            })?;
        }
        if c.recv::<Request>()? != Request::Commit {
            return Err(LinkError::Protocol);
        }
        staged?;
        if self.console.stage_listing()?.fingerprint() != Some(wanted) {
            return Err(Refusal::BadData.into());
        }
        self.check_closed(id)?;
        let current = self.console.listing(&id)?.without_local_files();
        if current.fingerprint() != expected {
            return Err(Refusal::Changed.into());
        }
        // Hashing the save takes a while.
        self.check_closed(id)?;
        self.console.replace(&id, &new, &token)?;

        // In this order, a save made meanwhile has a newer number than ours.
        let commit = self.info(id)?.commit;
        let stored = self.console.listing(&id)?.without_local_files();
        let fingerprint = stored.fingerprint().ok_or(Refusal::BadData)?;
        c.send(&Response::Replaced {
            commit,
            fingerprint,
        })
    }
}

fn check_listing(l: &Listing) -> Result<(), Refusal> {
    let good = |p: &str| {
        p.len() <= MAX_PATH
            && !p.contains(['\\', ':', '\0'])
            && p.split('/').all(|c| !matches!(c, "" | "." | ".."))
    };
    if l.files.len() > MAX_FILES || l.dirs.len() > MAX_FILES {
        return Err(Refusal::TooBig);
    }
    let files: BTreeSet<&str> = l.files.iter().map(|f| f.path.as_str()).collect();
    let mut all = l
        .files
        .iter()
        .map(|f| &f.path)
        .chain(l.dirs.iter())
        .map(|p| p.to_owned());
    let is_file_parent = |p: &str| p.match_indices('/').any(|(at, _)| files.contains(&p[..at]));
    if files.len() != l.files.len()
        || l.dirs.iter().any(|d| files.contains(d.as_str()))
        || !all.all(|p| good(&p) && !is_file_parent(&p))
    {
        return Err(Refusal::BadData);
    }
    Ok(())
}

/// True if the save fits on the console and in a single commit.
pub fn fits(new: &Listing, info: &SaveInfo) -> bool {
    let files = new.files.iter().map(|f| f.size.div_ceil(BLOCK) + 1);
    let blocks = files.fold(RESERVED_BLOCKS + new.dirs.len() as u64, u64::saturating_add);
    blocks.saturating_mul(BLOCK) <= info.capacity.min(info.journal)
}
