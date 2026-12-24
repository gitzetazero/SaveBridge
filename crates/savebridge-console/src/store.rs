//! Reads and replaces saves for the agent.

use alloc::{
    borrow::ToOwned,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};
use core::mem;

use savebridge_link::{
    Console, FileMeta, Key, Listing, MAX_FILES, Refusal, SaveId, SaveInfo, Token, Told, User,
    is_local,
};
use sha2::{Digest, Sha256};

use crate::{
    Config, Known, Peer, Platform, Root,
    config::{FOLDER, load_known, load_received, save_known, save_received},
};

const CHUNK: usize = 64 * 1024;
/// Read from a save each time that it is opened to send it.
const BLOCK: usize = 256 * 1024;
/// Folders inside folders in one save.
const MAX_DEPTH: usize = 16;
/// The console's error for a save that a game is using.
const IN_USE: u32 = 0xe02;

/// What the screen may show.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Board {
    pub peer: Option<String>,
    pub games: Vec<Known>,
    /// A save that is arriving: bytes so far, and in all.
    pub progress: Option<(SaveId, u64, u64)>,
    /// When the PC last connected, in the clock that never goes back.
    pub seen_ms: Option<u64>,
    /// The last PC that called has another version of SaveBridge.
    pub outdated: bool,
}

pub struct Store<P: Platform> {
    platform: P,
    config: Config,
    board: Board,
    /// Part of a save that is being sent. The save itself is not open while
    /// the network waits, because its game could not open it then.
    block: Option<Block>,
    /// Commit numbers when the PC last asked.
    commits: Vec<(SaveId, u64)>,
    /// The PC asked about these saves and has not said how they are.
    asked: Vec<SaveId>,
    received: u32,
    tokens: Vec<(SaveId, Token)>,
    /// Names and sizes of the files on the card. There they are only numbered,
    /// so no name is too long or forbidden.
    staged: Vec<(String, u64)>,
}

struct Block {
    id: SaveId,
    path: String,
    offset: u64,
    data: Vec<u8>,
}

impl Block {
    /// What it has of a file from `offset`.
    fn get(&self, id: &SaveId, path: &str, offset: u64) -> Option<&[u8]> {
        let at = usize::try_from(offset.checked_sub(self.offset)?).ok()?;
        let rest = self.data.get(at..).filter(|rest| !rest.is_empty())?;
        (self.id == *id && self.path == path).then_some(rest)
    }
}

fn refuse(code: u32) -> Refusal {
    match code {
        IN_USE => Refusal::GameOpen,
        other => Refusal::Storage(other),
    }
}

fn stage_folder() -> String {
    format!("{FOLDER}/incoming")
}

fn stage_file(n: usize) -> String {
    format!("{FOLDER}/incoming/{n}")
}

impl<P: Platform> Store<P> {
    pub fn new(mut platform: P, config: Config) -> Store<P> {
        let board = Board {
            peer: config.peer.as_ref().map(|p| p.name.clone()),
            games: load_known(&mut platform),
            ..Board::default()
        };
        let tokens = load_received(&mut platform);
        platform.publish(&board);
        let mut store = Store {
            platform,
            config,
            board,
            block: None,
            commits: Vec::new(),
            asked: Vec::new(),
            received: 0,
            tokens,
            staged: Vec::new(),
        };
        // From a transfer that was cut. If it fails, the next one says so.
        let _ = store.stage_clear();
        store
    }

    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Changes the settings. After an error they are the old ones.
    pub fn configure(&mut self, change: impl FnOnce(&mut Config)) -> Result<(), u32> {
        let mut config = self.config.clone();
        change(&mut config);
        config.save(&mut self.platform)?;
        self.config = config;
        Ok(())
    }

    /// Saves received since the last call.
    pub fn take_received(&mut self) -> u32 {
        mem::take(&mut self.received)
    }

    /// A game closed, so the PC has to look at its save again.
    pub fn outdate(&mut self, title: u64) {
        let games = self.board.games.iter_mut();
        games
            .filter(|k| k.id.title == title)
            .for_each(|k| k.current = false);
        self.publish();
    }

    pub fn platform(&mut self) -> &mut P {
        &mut self.platform
    }

    fn publish(&mut self) {
        self.platform.publish(&self.board);
    }

    /// A game cannot open its save while it is open here, so this is asked
    /// before each step, and the save is closed as soon as the game appears.
    fn check_closed(&mut self, title: u64) -> Result<(), u32> {
        match self.platform.open_title()? {
            Some(open) if open == title => Err(IN_USE),
            _ => Ok(()),
        }
    }

    /// `save` is the title when the file is in an open save.
    fn hash(&mut self, save: Option<u64>, path: &str) -> Result<([u8; 32], u64), u32> {
        let root = if save.is_some() {
            Root::Save
        } else {
            Root::Card
        };
        let mut buf = vec![0; CHUNK];
        let mut hash = Sha256::new();
        let mut size = 0;
        loop {
            save.map_or(Ok(()), |title| self.check_closed(title))?;
            let n = self.platform.read(root, path, size, &mut buf)?;
            if n == 0 {
                return Ok((hash.finalize().into(), size));
            }
            hash.update(&buf[..n]);
            size += n as u64;
        }
    }

    fn walk(
        &mut self,
        title: u64,
        folder: &str,
        depth: usize,
        out: &mut Listing,
    ) -> Result<(), Refusal> {
        if depth > MAX_DEPTH {
            return Err(Refusal::TooBig);
        }
        self.check_closed(title).map_err(refuse)?;
        let entries = self.platform.list(Root::Save, &format!("/{folder}"));
        for e in entries.map_err(refuse)? {
            let path = match folder {
                "" => e.name,
                _ => format!("{folder}/{}", e.name),
            };
            if out.files.len() > MAX_FILES || out.dirs.len() > MAX_FILES {
                return Err(Refusal::TooBig);
            }
            if e.dir {
                out.dirs.push(path.clone());
                self.walk(title, &path, depth + 1, out)?;
            } else {
                let (sha256, size) = self
                    .hash(Some(title), &format!("/{path}"))
                    .map_err(refuse)?;
                out.files.push(FileMeta { path, size, sha256 });
            }
        }
        Ok(())
    }

    /// Reads up to all of `out` from a file of the open save.
    fn read_block(
        &mut self,
        title: u64,
        path: &str,
        offset: u64,
        out: &mut [u8],
    ) -> Result<usize, u32> {
        let mut len = 0;
        while len < out.len() {
            self.check_closed(title)?;
            let end = out.len().min(len + CHUNK);
            let at = offset + len as u64;
            let n = self
                .platform
                .read(Root::Save, path, at, &mut out[len..end])?;
            if n == 0 {
                break;
            }
            len += n;
        }
        Ok(len)
    }

    /// Fills the open save. Nothing is permanent yet.
    fn fill(&mut self, title: u64, new: &Listing) -> Result<(), u32> {
        self.check_closed(title)?;
        for e in self.platform.list(Root::Save, "/")? {
            self.check_closed(title)?;
            let path = format!("/{}", e.name);
            if e.dir {
                self.platform.remove_dir_all(Root::Save, &path)?;
            } else if !is_local(&e.name) {
                self.platform.remove_file(Root::Save, &path)?;
            }
        }
        let mut dirs = new.dirs.clone();
        for f in &new.files {
            dirs.extend(
                f.path
                    .match_indices('/')
                    .map(|(at, _)| f.path[..at].to_owned()),
            );
        }
        // Sorted, a folder comes before what it holds.
        dirs.sort();
        dirs.dedup();
        for d in &dirs {
            self.check_closed(title)?;
            self.platform.create_dir(Root::Save, &format!("/{d}"))?;
        }
        let mut buf = vec![0; CHUNK];
        for (n, (path, size)) in self.staged.clone().into_iter().enumerate() {
            let to = format!("/{path}");
            self.check_closed(title)?;
            self.platform.create(Root::Save, &to, size)?;
            let mut at = 0;
            while at < size {
                self.check_closed(title)?;
                let read = self
                    .platform
                    .read(Root::Card, &stage_file(n), at, &mut buf)?;
                if read == 0 {
                    return Err(IO);
                }
                self.platform.write(Root::Save, &to, at, &buf[..read])?;
                at += read as u64;
            }
        }
        Ok(())
    }
}

/// A file on the card is shorter than when it was checked.
const IO: u32 = 0xffff_fffe;

impl<P: Platform> Console for Store<P> {
    fn now_ms(&self) -> u64 {
        self.platform.now_ms()
    }

    fn save_peer(&mut self, peer: Option<(&Key, &str)>) -> Result<(), Refusal> {
        let peer = peer.map(|(key, name)| Peer {
            key: *key,
            name: name.to_string(),
        });
        let name = peer.as_ref().map(|p| p.name.clone());
        self.configure(|c| c.peer = peer).map_err(refuse)?;
        self.board.peer = name;
        // Another PC may see them in another way.
        self.board.games.clear();
        self.board.seen_ms = None;
        self.board.outdated = false;
        self.tokens.clear();
        let _ = save_known(&mut self.platform, &[]);
        let _ = save_received(&mut self.platform, &[]);
        self.publish();
        Ok(())
    }

    fn outdated(&mut self, outdated: bool) {
        self.board.outdated = outdated;
        if !outdated {
            self.board.seen_ms = Some(self.platform.now_ms());
        }
        self.publish();
    }

    fn active(&mut self, saves: &[SaveId]) {
        self.asked = saves.to_vec();
        let games = &mut self.board.games;
        let before = games.len();
        games.retain(|k| saves.contains(&k.id));
        let mut changed = games.len() != before;
        let at = self.platform.time();
        for id in saves {
            if !games.iter().any(|k| k.id == *id) {
                games.push(Known {
                    id: *id,
                    told: Told::Unknown,
                    at,
                    moved: None,
                    current: false,
                });
                changed = true;
            }
        }
        if changed {
            games.sort_by_key(|k| k.id);
            let _ = save_known(&mut self.platform, &self.board.games);
        }
    }

    fn users(&mut self) -> Result<Vec<User>, Refusal> {
        self.platform.users().map_err(refuse)
    }

    fn game(&mut self, title: u64) -> Result<(String, Vec<u8>), Refusal> {
        self.platform.game(title).map_err(refuse)
    }

    fn saves(&mut self, titles: Option<&[u64]>) -> Result<Vec<SaveInfo>, Refusal> {
        self.board.seen_ms = Some(self.platform.now_ms());
        let mut saves = self.platform.saves(titles).map_err(refuse);
        if let Ok(saves) = &mut saves {
            for s in saves.iter_mut() {
                s.received = self.tokens.iter().find(|t| t.0 == s.id).map(|t| t.1);
            }
            let looked = |id: &SaveId| titles.is_none_or(|t| t.contains(&id.title));
            for k in self.board.games.iter_mut().filter(|k| looked(&k.id)) {
                let now = saves.iter().find(|s| s.id == k.id).map(|s| s.commit);
                let before = self.commits.iter().find(|c| c.0 == k.id).map(|c| c.1);
                k.current &= now == before;
            }
            self.commits.retain(|c| !looked(&c.0));
            self.commits.extend(saves.iter().map(|s| (s.id, s.commit)));
        }
        self.publish();
        saves
    }

    fn game_open(&mut self, title: u64) -> Result<bool, Refusal> {
        let open = self.platform.open_title().map_err(refuse)?;
        Ok(open == Some(title))
    }

    fn listing(&mut self, id: &SaveId) -> Result<Listing, Refusal> {
        self.platform.mount(id, false).map_err(refuse)?;
        let mut out = Listing::default();
        let done = self.walk(id.title, "", 0, &mut out);
        self.platform.unmount();
        done.map(|()| out)
    }

    fn read(
        &mut self,
        id: &SaveId,
        path: &str,
        offset: u64,
        out: &mut [u8],
    ) -> Result<usize, Refusal> {
        let ready = self.block.as_ref().and_then(|b| b.get(id, path, offset));
        if ready.is_none() {
            // The memory of the last one is used again.
            let mut data = self.block.take().map_or(Vec::new(), |b| b.data);
            data.resize(BLOCK, 0);
            self.platform.mount(id, false).map_err(refuse)?;
            let read = self.read_block(id.title, &format!("/{path}"), offset, &mut data);
            self.platform.unmount();
            data.truncate(read.map_err(refuse)?);
            self.block = Some(Block {
                id: *id,
                path: path.to_owned(),
                offset,
                data,
            });
        }
        let ready = self.block.as_ref().and_then(|b| b.get(id, path, offset));
        let ready = ready.unwrap_or_default();
        let n = ready.len().min(out.len());
        out[..n].copy_from_slice(&ready[..n]);
        Ok(n)
    }

    fn stage_clear(&mut self) -> Result<(), Refusal> {
        self.staged.clear();
        if self.board.progress.take().is_some() {
            self.publish();
        }
        let folder = stage_folder();
        let p = &mut self.platform;
        if p.exists(Root::Card, &folder).map_err(refuse)? {
            p.remove_dir_all(Root::Card, &folder).map_err(refuse)?;
        }
        p.create_dir(Root::Card, &folder).map_err(refuse)
    }

    fn stage_append(&mut self, path: &str, data: &[u8]) -> Result<(), Refusal> {
        let n = match self.staged.iter().position(|(p, _)| p == path) {
            Some(n) => n,
            None => {
                let n = self.staged.len();
                self.platform
                    .create(Root::Card, &stage_file(n), 0)
                    .map_err(refuse)?;
                self.staged.push((path.to_owned(), 0));
                n
            }
        };
        if !data.is_empty() {
            let at = self.staged[n].1;
            self.platform
                .write(Root::Card, &stage_file(n), at, data)
                .map_err(refuse)?;
            self.staged[n].1 += data.len() as u64;
        }
        Ok(())
    }

    fn stage_listing(&mut self) -> Result<Listing, Refusal> {
        let mut out = Listing::default();
        for (n, (path, _)) in self.staged.clone().into_iter().enumerate() {
            let (sha256, size) = self.hash(None, &stage_file(n)).map_err(refuse)?;
            out.files.push(FileMeta { path, size, sha256 });
        }
        Ok(out)
    }

    fn replace(&mut self, id: &SaveId, new: &Listing, token: &Token) -> Result<(), Refusal> {
        self.block = None;
        self.platform.mount(id, true).map_err(refuse)?;
        let mut done = self.fill(id.title, new).map_err(refuse);
        if done.is_ok() {
            done = match self.game_open(id.title) {
                Ok(false) => self.platform.commit().map_err(refuse),
                Ok(true) => Err(Refusal::GameOpen),
                Err(e) => Err(e),
            };
        }
        self.platform.unmount();
        if done.is_ok() {
            self.tokens.retain(|t| t.0 != *id);
            self.tokens.push((*id, *token));
            // The save is already the new one, so this is not a failure.
            let _ = save_received(&mut self.platform, &self.tokens);
        }
        done
    }

    fn told(&mut self, id: &SaveId, told: Told) {
        let at = self.platform.time();
        let games = &mut self.board.games;
        let before = games.iter().find(|k| k.id == *id).cloned();
        let moved = match told {
            Told::Received | Told::Sent => Some((told, at)),
            _ => before.as_ref().and_then(|k| k.moved),
        };
        self.asked.retain(|a| a != id);
        self.received += u32::from(told == Told::Received);
        games.retain(|k| k.id != *id);
        games.push(Known {
            id: *id,
            told,
            at,
            moved,
            current: true,
        });
        games.sort_by_key(|k| k.id);
        // The PC repeats this every few seconds. The card is written only when
        // something else than the time changes.
        if before.is_none_or(|k| k.told != told || matches!(told, Told::Received | Told::Sent)) {
            let _ = save_known(&mut self.platform, &self.board.games);
        }
        self.publish();
    }

    fn progress(&mut self, id: &SaveId, done: u64, total: u64) {
        let before = self.board.progress.replace((*id, done, total));
        // A hundred steps are enough for a bar.
        let step = |n: u64| n.saturating_mul(100).checked_div(total);
        if before.is_none_or(|(_, d, _)| step(d) != step(done)) {
            self.publish();
        }
    }

    fn idle(&mut self) {
        self.block = None;
        // It left without saying how these are.
        for k in &mut self.board.games {
            k.current &= !self.asked.contains(&k.id);
        }
        self.asked.clear();
        self.board.progress = None;
        self.publish();
    }
}
