//! Reads and replaces saves for the agent.

use alloc::{
    borrow::ToOwned,
    format,
    string::{String, ToString},
    vec,
    vec::Vec,
};

use savebridge_link::{
    Console, FileMeta, Key, Listing, MAX_FILES, Refusal, SaveId, SaveInfo, Told, is_local,
};
use sha2::{Digest, Sha256};

use crate::{
    Config, Known, Peer, Platform, Root,
    config::{FOLDER, load_known, save_known},
};

const CHUNK: usize = 64 * 1024;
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
}

pub struct Store<P: Platform> {
    platform: P,
    config: Config,
    board: Board,
    /// The save that is open for reading.
    mounted: Option<SaveId>,
    /// Names and sizes of the files on the card. There they are only numbered,
    /// so no name is too long or forbidden.
    staged: Vec<(String, u64)>,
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
        platform.publish(&board);
        Store {
            platform,
            config,
            board,
            mounted: None,
            staged: Vec::new(),
        }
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

    pub fn platform(&mut self) -> &mut P {
        &mut self.platform
    }

    fn publish(&mut self) {
        self.platform.publish(&self.board);
    }

    /// A game cannot start while its save is open here.
    fn close(&mut self) {
        if self.mounted.take().is_some() {
            self.platform.unmount();
        }
    }

    fn open(&mut self, id: &SaveId) -> Result<(), Refusal> {
        if self.mounted.as_ref() != Some(id) {
            self.close();
            self.platform.mount(id, false).map_err(refuse)?;
            self.mounted = Some(*id);
        }
        Ok(())
    }

    fn hash(&mut self, root: Root, path: &str) -> Result<([u8; 32], u64), u32> {
        let mut buf = vec![0; CHUNK];
        let mut hash = Sha256::new();
        let mut size = 0;
        loop {
            let n = self.platform.read(root, path, size, &mut buf)?;
            if n == 0 {
                return Ok((hash.finalize().into(), size));
            }
            hash.update(&buf[..n]);
            size += n as u64;
        }
    }

    fn walk(&mut self, folder: &str, depth: usize, out: &mut Listing) -> Result<(), Refusal> {
        if depth > MAX_DEPTH {
            return Err(Refusal::TooBig);
        }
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
                self.walk(&path, depth + 1, out)?;
            } else {
                let (sha256, size) = self.hash(Root::Save, &format!("/{path}")).map_err(refuse)?;
                out.files.push(FileMeta { path, size, sha256 });
            }
        }
        Ok(())
    }

    /// Fills the open save. Nothing is permanent yet.
    fn fill(&mut self, new: &Listing) -> Result<(), u32> {
        for e in self.platform.list(Root::Save, "/")? {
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
            self.platform.create_dir(Root::Save, &format!("/{d}"))?;
        }
        let mut buf = vec![0; CHUNK];
        for (n, (path, size)) in self.staged.clone().into_iter().enumerate() {
            let to = format!("/{path}");
            self.platform.create(Root::Save, &to, size)?;
            let mut at = 0;
            while at < size {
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
        let _ = save_known(&mut self.platform, &[]);
        self.publish();
        Ok(())
    }

    fn saves(&mut self) -> Result<Vec<SaveInfo>, Refusal> {
        self.close();
        self.board.seen_ms = Some(self.platform.now_ms());
        self.publish();
        self.platform.saves().map_err(refuse)
    }

    fn game_open(&mut self, title: u64) -> Result<bool, Refusal> {
        let open = self.platform.open_title().map_err(refuse)?;
        Ok(open == Some(title))
    }

    fn listing(&mut self, id: &SaveId) -> Result<Listing, Refusal> {
        self.open(id)?;
        let mut out = Listing::default();
        let done = self.walk("", 0, &mut out);
        self.close();
        done.map(|()| out)
    }

    fn read(
        &mut self,
        id: &SaveId,
        path: &str,
        offset: u64,
        out: &mut [u8],
    ) -> Result<usize, Refusal> {
        self.open(id)?;
        self.platform
            .read(Root::Save, &format!("/{path}"), offset, out)
            .map_err(refuse)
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
            let (sha256, size) = self.hash(Root::Card, &stage_file(n)).map_err(refuse)?;
            out.files.push(FileMeta { path, size, sha256 });
        }
        Ok(out)
    }

    fn replace(&mut self, id: &SaveId, new: &Listing) -> Result<(), Refusal> {
        self.close();
        self.platform.mount(id, true).map_err(refuse)?;
        let mut done = self.fill(new).map_err(refuse);
        if done.is_ok() {
            done = match self.game_open(id.title) {
                Ok(false) => self.platform.commit().map_err(refuse),
                Ok(true) => Err(Refusal::GameOpen),
                Err(e) => Err(e),
            };
        }
        self.platform.unmount();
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
        games.retain(|k| k.id != *id);
        games.push(Known {
            id: *id,
            told,
            at,
            moved,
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
        self.close();
        if self.board.progress.take().is_some() {
            self.publish();
        }
    }
}
