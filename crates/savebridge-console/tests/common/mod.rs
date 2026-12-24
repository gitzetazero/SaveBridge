//! A console in memory. A save changes only when it is committed, and power
//! can be cut before any operation.
#![allow(dead_code)]

use std::{
    collections::BTreeMap,
    fs,
    net::{SocketAddr, TcpListener},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicU32, Ordering},
    },
    thread,
    time::Duration,
};

use savebridge_console::{Board, Config, Entry, Loaded, Platform, Root, Store};
use savebridge_link::{Agent, Identity, SaveId, SaveInfo, User};
use savebridge_sync::random;

pub const GAME: SaveId = SaveId {
    title: 0x0100_2895_8464_8000,
    user: [1; 16],
};
pub const OFF: u32 = 0xdead;
pub const FULL: u32 = 0x7802;

/// `None` is a folder.
pub type Tree = BTreeMap<String, Option<Vec<u8>>>;

#[derive(Default)]
pub struct Inner {
    pub now_ms: u64,
    pub card: Tree,
    pub saves: BTreeMap<SaveId, (Tree, u64)>,
    pub users: Vec<User>,
    mounted: Option<(SaveId, bool, Tree)>,
    pub open: Option<u64>,
    pub commits: u64,
    pub operations: usize,
    /// Every operation from this one fails, as if there was no power.
    pub cut_at: Option<usize>,
    /// Bytes that the card still takes.
    pub room: Option<usize>,
    /// Bytes that a save still takes before its commit.
    pub journal: Option<usize>,
    /// The game starts when this operation comes.
    pub play_at: Option<usize>,
    pub boards: Vec<Board>,
    /// A save was committed with its game open.
    pub unsafe_commit: bool,
    /// Operations with a save open after its game started. The game needs it.
    pub held: usize,
}

#[derive(Clone, Default)]
pub struct Sim(pub Arc<Mutex<Inner>>);

fn parent(path: &str) -> &str {
    match path.rfind('/') {
        Some(0) | None => "/",
        Some(at) => &path[..at],
    }
}

impl Inner {
    fn step(&mut self) -> Result<(), u32> {
        if self.play_at == Some(self.operations) {
            self.open = Some(GAME.title);
        }
        let theirs = self.mounted.as_ref().map(|m| m.0.title);
        if theirs.is_some() && theirs == self.open {
            self.held += 1;
        }
        let on = self.cut_at.is_none_or(|n| self.operations < n);
        self.operations += 1;
        if on { Ok(()) } else { Err(OFF) }
    }

    fn tree(&mut self, root: Root, write: bool) -> Result<&mut Tree, u32> {
        self.step()?;
        match root {
            Root::Card => Ok(&mut self.card),
            Root::Save => match &mut self.mounted {
                Some((_, can_write, tree)) if *can_write || !write => Ok(tree),
                _ => Err(0xbad),
            },
        }
    }
}

impl Sim {
    pub fn inner(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap()
    }

    /// The same console after losing power and starting again.
    pub fn restart(&self) {
        let mut i = self.inner();
        (i.mounted, i.cut_at, i.play_at, i.operations) = (None, None, None, 0);
    }

    pub fn set_save(&self, files: &[(&str, &[u8])]) {
        self.set_save_of(GAME, files);
    }

    pub fn set_save_of(&self, id: SaveId, files: &[(&str, &[u8])]) {
        let mut tree = Tree::new();
        for (p, d) in files {
            for (at, _) in p.match_indices('/') {
                tree.insert(format!("/{}", &p[..at]), None);
            }
            tree.insert(format!("/{p}"), Some(d.to_vec()));
        }
        let mut i = self.inner();
        i.commits += 1;
        let commit = i.commits;
        i.saves.insert(id, (tree, commit));
    }

    pub fn save(&self) -> Tree {
        self.inner().saves[&GAME].0.clone()
    }

    pub fn is_mounted(&self) -> bool {
        self.inner().mounted.is_some()
    }

    pub fn board(&self) -> Board {
        self.inner().boards.last().cloned().unwrap_or_default()
    }
}

impl Platform for Sim {
    fn now_ms(&self) -> u64 {
        self.inner().now_ms
    }

    fn time(&self) -> i64 {
        1_700_000_000
    }

    fn users(&mut self) -> Result<Vec<User>, u32> {
        let mut i = self.inner();
        i.step()?;
        Ok(i.users.clone())
    }

    fn game(&mut self, title: u64) -> Result<(String, Vec<u8>), u32> {
        self.inner().step()?;
        Ok((format!("Game {title:x}"), vec![1, 2, 3]))
    }

    fn saves(&mut self, titles: Option<&[u64]>) -> Result<Vec<SaveInfo>, u32> {
        let mut i = self.inner();
        i.step()?;
        let info = |(id, (_, commit)): (&SaveId, &(Tree, u64))| SaveInfo {
            id: *id,
            commit: *commit,
            capacity: 64 << 20,
            journal: 32 << 20,
            received: None,
        };
        let wanted = |id: &SaveId| titles.is_none_or(|t| t.contains(&id.title));
        Ok(i.saves.iter().filter(|s| wanted(s.0)).map(info).collect())
    }

    fn open_title(&mut self) -> Result<Option<u64>, u32> {
        let mut i = self.inner();
        i.step()?;
        Ok(i.open)
    }

    fn mount(&mut self, id: &SaveId, write: bool) -> Result<(), u32> {
        let mut i = self.inner();
        i.step()?;
        assert!(i.mounted.is_none(), "one save at a time");
        if i.open == Some(id.title) {
            return Err(0xe02);
        }
        let tree = i.saves.get(id).ok_or(0x7d402u32)?.0.clone();
        i.mounted = Some((*id, write, tree));
        Ok(())
    }

    fn unmount(&mut self) {
        assert!(self.inner().mounted.take().is_some());
    }

    fn commit(&mut self) -> Result<(), u32> {
        let mut i = self.inner();
        i.unsafe_commit |= i.open == Some(GAME.title);
        i.step()?;
        let (id, write, tree) = i.mounted.clone().ok_or(0xbadu32)?;
        assert!(write);
        i.commits += 1;
        let commit = i.commits;
        i.saves.insert(id, (tree, commit));
        Ok(())
    }

    fn list(&mut self, root: Root, path: &str) -> Result<Vec<Entry>, u32> {
        let mut i = self.inner();
        let tree = i.tree(root, false)?;
        let inside = tree.iter().filter(|(p, _)| parent(p) == path);
        Ok(inside
            .map(|(p, d)| Entry {
                name: p.rsplit('/').next().unwrap().into(),
                dir: d.is_none(),
                size: d.as_ref().map_or(0, |d| d.len() as u64),
            })
            .collect())
    }

    fn exists(&mut self, root: Root, path: &str) -> Result<bool, u32> {
        Ok(self.inner().tree(root, false)?.contains_key(path))
    }

    fn read(&mut self, root: Root, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, u32> {
        let mut i = self.inner();
        let file = i.tree(root, false)?.get(path).cloned().flatten();
        let file = file.ok_or(0x202u32)?;
        let rest = &file[(offset as usize).min(file.len())..];
        let n = rest.len().min(out.len());
        out[..n].copy_from_slice(&rest[..n]);
        Ok(n)
    }

    fn create(&mut self, root: Root, path: &str, size: u64) -> Result<(), u32> {
        let mut i = self.inner();
        let tree = i.tree(root, true)?;
        if parent(path) != "/" && tree.get(parent(path)) != Some(&None) {
            return Err(0x202);
        }
        if tree.contains_key(path) {
            return Err(0x402);
        }
        tree.insert(path.into(), Some(vec![0; size as usize]));
        Ok(())
    }

    fn write(&mut self, root: Root, path: &str, offset: u64, data: &[u8]) -> Result<(), u32> {
        let mut i = self.inner();
        if let (Root::Card, Some(room)) = (root, i.room) {
            i.room = Some(room.checked_sub(data.len()).ok_or(FULL)?);
        }
        if let (Root::Save, Some(room)) = (root, i.journal) {
            i.journal = Some(room.checked_sub(data.len()).ok_or(FULL)?);
        }
        let file = i.tree(root, true)?.get_mut(path).ok_or(0x202u32)?;
        let file = file.as_mut().ok_or(0x202u32)?;
        let end = offset as usize + data.len();
        file.resize(file.len().max(end), 0);
        file[offset as usize..end].copy_from_slice(data);
        Ok(())
    }

    fn create_dir(&mut self, root: Root, path: &str) -> Result<(), u32> {
        let mut i = self.inner();
        let tree = i.tree(root, true)?;
        if parent(path) != "/" && tree.get(parent(path)) != Some(&None) {
            return Err(0x202);
        }
        match tree.insert(path.into(), None) {
            None => Ok(()),
            Some(_) => Err(0x402),
        }
    }

    fn remove_file(&mut self, root: Root, path: &str) -> Result<(), u32> {
        let mut i = self.inner();
        i.tree(root, true)?.remove(path).map(|_| ()).ok_or(0x202)
    }

    fn remove_dir_all(&mut self, root: Root, path: &str) -> Result<(), u32> {
        let mut i = self.inner();
        let inside = format!("{path}/");
        i.tree(root, true)?
            .retain(|p, _| p != path && !p.starts_with(&inside));
        Ok(())
    }

    fn rename(&mut self, root: Root, from: &str, to: &str) -> Result<(), u32> {
        let mut i = self.inner();
        let tree = i.tree(root, true)?;
        assert!(!tree.contains_key(to));
        let file = tree.remove(from).ok_or(0x202u32)?;
        tree.insert(to.into(), file);
        Ok(())
    }

    fn publish(&mut self, board: &Board) {
        self.inner().boards.push(board.clone());
    }
}

/// A folder of its own for each test, deleted at the end.
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new() -> Temp {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("savebridge-console-{}-{n}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Temp(p)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub fn write_files(root: &Path, files: &[(&str, &[u8])]) {
    let _ = fs::remove_dir_all(root);
    for (p, d) in files {
        let p = root.join(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, d).unwrap();
    }
}

/// Runs the console's real agent on this computer.
pub struct Running {
    pub addr: SocketAddr,
    pub agent: Arc<Mutex<Agent<Store<Sim>>>>,
}

pub fn start(sim: &Sim, name: &str) -> (Running, Loaded) {
    let mut p = sim.clone();
    let fresh = Identity::generate(random).unwrap();
    let (config, loaded) = Config::load(&mut p, *fresh.private()).unwrap();
    let identity = Identity::from_private(config.identity).unwrap();
    let (peer, disabled) = (config.peer.as_ref().map(|p| p.key), config.disabled.clone());
    let store = Store::new(p, config);
    let agent = Agent::new(store, identity, name.into(), peer, disabled, random);
    let agent = Arc::new(Mutex::new(agent));
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let shared = agent.clone();
    thread::spawn(move || {
        for s in listener.incoming().flatten() {
            let limit = Some(Duration::from_secs(5));
            s.set_read_timeout(limit).unwrap();
            s.set_write_timeout(limit).unwrap();
            s.set_nodelay(true).unwrap();
            let _ = shared.lock().unwrap().serve(s);
        }
    });
    (Running { addr, agent }, loaded)
}
