//! A simulated console in memory. It runs the real agent.

use std::{
    boxed::Box,
    collections::{BTreeMap, BTreeSet},
    net::{SocketAddr, TcpListener, TcpStream},
    string::{String, ToString},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::Duration,
    vec::Vec,
};

use crate::{
    Agent, Console, FileMeta, Key, Listing, Refusal, SaveId, SaveInfo, Token, Told, User,
    message::is_local,
};

const MB: u64 = 1 << 20;

/// When the next `replace` fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaceFault {
    BeforeCommit,
    /// The save is replaced, but the console stops before saying so.
    AfterCommit,
    /// It also stops before remembering which one it was.
    BeforeNoting,
}

type Files = BTreeMap<String, Vec<u8>>;
type Action = Box<dyn FnOnce(&FakeSwitch) + Send>;

#[derive(Default)]
struct Save {
    files: Files,
    dirs: Vec<String>,
    commit: u64,
    received: Option<Token>,
}

#[derive(Default)]
struct Inner {
    users: Vec<User>,
    games: BTreeMap<u64, (String, Vec<u8>)>,
    /// Capacity and journal, if they are not the usual ones.
    limits: BTreeMap<SaveId, (u64, u64)>,
    active: Vec<SaveId>,
    outdated: bool,
    now_ms: u64,
    peer: Option<Key>,
    saves: BTreeMap<SaveId, Save>,
    open: BTreeSet<u64>,
    staged: Files,
    stage_fails: bool,
    replace_fault: Option<ReplaceFault>,
    play_on_read: Option<(SaveId, String, Vec<u8>)>,
    /// Listings to let pass, and what happens right after the next one.
    on_listing: Option<(usize, Action)>,
    reads: usize,
    told: BTreeMap<SaveId, Told>,
    progress: Vec<(u64, u64)>,
    /// Never reused, so a commit number never comes back.
    commits: u64,
}

impl Inner {
    fn commit(&mut self, id: SaveId, files: Files, dirs: Vec<String>) {
        self.commits += 1;
        let commit = self.commits;
        let received = self.saves.get(&id).and_then(|s| s.received);
        self.saves.insert(
            id,
            Save {
                files,
                dirs,
                commit,
                received,
            },
        );
    }

    fn play(&mut self, id: SaveId, path: &str, data: &[u8]) {
        let old = self.saves.get(&id);
        let (mut files, dirs) =
            old.map_or_else(Default::default, |s| (s.files.clone(), s.dirs.clone()));
        files.insert(path.to_string(), data.to_vec());
        self.commit(id, files, dirs);
    }

    fn save(&self, id: &SaveId) -> Result<&Save, Refusal> {
        self.saves.get(id).ok_or(Refusal::UnknownSave)
    }
}

/// Clones share the same console.
#[derive(Clone, Default)]
pub struct FakeSwitch(Arc<Mutex<Inner>>);

impl FakeSwitch {
    pub fn new() -> FakeSwitch {
        FakeSwitch::default()
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap()
    }

    pub fn add_save(&self, id: SaveId, files: &[(&str, &[u8])]) {
        let files = files
            .iter()
            .map(|(p, d)| (p.to_string(), d.to_vec()))
            .collect();
        self.inner().commit(id, files, Vec::new());
    }

    pub fn name_user(&self, id: [u8; 16], name: &str) {
        let name = name.into();
        self.inner().users.push(User { id, name });
    }

    pub fn name_game(&self, title: u64, name: &str, icon: &[u8]) {
        let game = (name.into(), icon.to_vec());
        self.inner().games.insert(title, game);
    }

    pub fn set_limits(&self, id: SaveId, capacity: u64, journal: u64) {
        self.inner().limits.insert(id, (capacity, journal));
    }

    /// What the PC said that it keeps in sync.
    pub fn active(&self) -> Vec<SaveId> {
        self.inner().active.clone()
    }

    pub fn outdated(&self) -> bool {
        self.inner().outdated
    }

    /// New commit numbers for the same saves, as when the agent restarts.
    pub fn restart(&self) {
        let mut inner = self.inner();
        let mut last = inner.commits;
        for s in inner.saves.values_mut() {
            last += 1;
            s.commit = last;
        }
        inner.commits = last;
    }

    pub fn add_dir(&self, id: &SaveId, path: &str) {
        let mut inner = self.inner();
        inner.saves.get_mut(id).unwrap().dirs.push(path.into());
    }

    pub fn files(&self, id: &SaveId) -> Files {
        self.inner().save(id).unwrap().files.clone()
    }

    pub fn dirs(&self, id: &SaveId) -> Vec<String> {
        self.inner().save(id).unwrap().dirs.clone()
    }

    /// Changes the save as the game would.
    pub fn play(&self, id: &SaveId, path: &str, data: &[u8]) {
        self.inner().play(*id, path, data);
    }

    /// Changes the save while the PC is reading it for the next time.
    pub fn play_on_read(&self, id: &SaveId, path: &str, data: &[u8]) {
        self.inner().play_on_read = Some((*id, path.into(), data.to_vec()));
    }

    /// Runs `action` right after a save is listed, once `skip` listings passed.
    pub fn after_listing(&self, skip: usize, action: impl FnOnce(&FakeSwitch) + Send + 'static) {
        self.inner().on_listing = Some((skip, Box::new(action)));
    }

    pub fn set_open(&self, title: u64, open: bool) {
        let mut inner = self.inner();
        if open {
            inner.open.insert(title);
        } else {
            inner.open.remove(&title);
        }
    }

    pub fn advance_ms(&self, ms: u64) {
        self.inner().now_ms += ms;
    }

    pub fn fail_replace(&self, fault: ReplaceFault) {
        self.inner().replace_fault = Some(fault);
    }

    pub fn fail_stage(&self, fails: bool) {
        self.inner().stage_fails = fails;
    }

    pub fn saved_peer(&self) -> Option<Key> {
        self.inner().peer
    }

    pub fn told(&self, id: &SaveId) -> Option<Told> {
        self.inner().told.get(id).copied()
    }

    /// Bytes received and total, for every step.
    pub fn progress(&self) -> Vec<(u64, u64)> {
        self.inner().progress.clone()
    }

    /// Times a file was read, to check that nothing is read needlessly.
    pub fn reads(&self) -> usize {
        self.inner().reads
    }
}

fn list(files: &Files, dirs: &[String]) -> Listing {
    Listing {
        dirs: dirs.to_vec(),
        files: files.iter().map(|(p, d)| FileMeta::new(p, d)).collect(),
    }
}

impl Console for FakeSwitch {
    fn told(&mut self, id: &SaveId, told: Told) {
        self.inner().told.insert(*id, told);
    }

    fn progress(&mut self, _: &SaveId, done: u64, total: u64) {
        self.inner().progress.push((done, total));
    }

    fn now_ms(&self) -> u64 {
        self.inner().now_ms
    }

    fn save_peer(&mut self, peer: Option<(&Key, &str)>) -> Result<(), Refusal> {
        self.inner().peer = peer.map(|(key, _)| *key);
        Ok(())
    }

    fn active(&mut self, saves: &[SaveId]) {
        self.inner().active = saves.to_vec();
    }

    fn outdated(&mut self, outdated: bool) {
        self.inner().outdated = outdated;
    }

    fn users(&mut self) -> Result<Vec<User>, Refusal> {
        Ok(self.inner().users.clone())
    }

    fn game(&mut self, title: u64) -> Result<(String, Vec<u8>), Refusal> {
        Ok(self.inner().games.get(&title).cloned().unwrap_or_default())
    }

    fn saves(&mut self, titles: Option<&[u64]>) -> Result<Vec<SaveInfo>, Refusal> {
        let inner = self.inner();
        let wanted = inner
            .saves
            .iter()
            .filter(|(id, _)| titles.is_none_or(|t| t.contains(&id.title)));
        let info = |(id, s): (&SaveId, &Save)| {
            let (capacity, journal) = *inner.limits.get(id).unwrap_or(&(64 * MB, 32 * MB));
            SaveInfo {
                id: *id,
                commit: s.commit,
                capacity,
                journal,
                received: s.received,
            }
        };
        Ok(wanted.map(info).collect())
    }

    fn game_open(&mut self, title: u64) -> Result<bool, Refusal> {
        Ok(self.inner().open.contains(&title))
    }

    fn listing(&mut self, id: &SaveId) -> Result<Listing, Refusal> {
        let mut inner = self.inner();
        let save = inner.save(id)?;
        let listing = list(&save.files, &save.dirs);
        let action = match inner.on_listing.take() {
            Some((0, action)) => Some(action),
            Some((skip, action)) => {
                inner.on_listing = Some((skip - 1, action));
                None
            }
            None => None,
        };
        drop(inner);
        if let Some(action) = action {
            action(self);
        }
        Ok(listing)
    }

    fn read(
        &mut self,
        id: &SaveId,
        path: &str,
        offset: u64,
        out: &mut [u8],
    ) -> Result<usize, Refusal> {
        let mut inner = self.inner();
        inner.reads += 1;
        let file = inner.save(id)?.files.get(path);
        let rest = file
            .and_then(|f| f.get(offset as usize..))
            .ok_or(Refusal::Storage(3))?;
        let n = rest.len().min(out.len());
        out[..n].copy_from_slice(&rest[..n]);
        if let Some((id, path, data)) = inner.play_on_read.take() {
            inner.play(id, &path, &data);
        }
        Ok(n)
    }

    fn stage_clear(&mut self) -> Result<(), Refusal> {
        self.inner().staged.clear();
        Ok(())
    }

    fn stage_append(&mut self, path: &str, data: &[u8]) -> Result<(), Refusal> {
        let mut inner = self.inner();
        if inner.stage_fails {
            return Err(Refusal::Storage(1));
        }
        inner
            .staged
            .entry(path.into())
            .or_default()
            .extend_from_slice(data);
        Ok(())
    }

    fn stage_listing(&mut self) -> Result<Listing, Refusal> {
        Ok(list(&self.inner().staged, &[]))
    }

    fn replace(&mut self, id: &SaveId, new: &Listing, token: &Token) -> Result<(), Refusal> {
        let mut inner = self.inner();
        let fault = inner.replace_fault.take();
        if fault == Some(ReplaceFault::BeforeCommit) {
            return Err(Refusal::Storage(2));
        }
        let mut files = std::mem::take(&mut inner.staged);
        let old = inner.save(id)?.files.iter().filter(|(p, _)| is_local(p));
        files.extend(old.map(|(p, d)| (p.clone(), d.clone())));
        inner.commit(*id, files, new.dirs.clone());
        if fault != Some(ReplaceFault::BeforeNoting) {
            inner.saves.get_mut(id).unwrap().received = Some(*token);
        }
        match fault {
            Some(_) => Err(Refusal::Storage(2)),
            None => Ok(()),
        }
    }
}

/// An agent that listens on this computer.
pub struct Served {
    pub addr: SocketAddr,
    agent: Arc<Mutex<Agent<FakeSwitch>>>,
}

impl Served {
    /// Waits for the current connection to end.
    pub fn agent(&self) -> MutexGuard<'_, Agent<FakeSwitch>> {
        self.agent.lock().unwrap()
    }

    pub fn dial(&self) -> TcpStream {
        let s = TcpStream::connect(self.addr).unwrap();
        set_timeouts(&s);
        s
    }
}

fn set_timeouts(s: &TcpStream) {
    let limit = Some(Duration::from_secs(5));
    s.set_read_timeout(limit).unwrap();
    s.set_write_timeout(limit).unwrap();
    s.set_nodelay(true).unwrap();
}

/// Attends one connection at a time, as the console does.
pub fn serve(agent: Agent<FakeSwitch>) -> Served {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let agent = Arc::new(Mutex::new(agent));
    let shared = agent.clone();
    thread::spawn(move || {
        for s in listener.incoming().flatten() {
            set_timeouts(&s);
            // Errors end that connection only.
            let _ = shared.lock().unwrap().serve(s);
        }
    });
    Served { addr, agent }
}
