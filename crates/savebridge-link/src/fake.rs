//! A simulated console in memory. It runs the real agent.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::{SocketAddr, TcpListener, TcpStream},
    string::{String, ToString},
    sync::{Arc, Mutex, MutexGuard},
    thread,
    time::Duration,
    vec::Vec,
};

use crate::{Agent, Console, FileMeta, Key, Listing, Refusal, SaveId, SaveInfo};

const MB: u64 = 1 << 20;

/// When the next `replace` fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplaceFault {
    BeforeCommit,
    /// The save is replaced, but the console stops before saying so.
    AfterCommit,
}

type Files = BTreeMap<String, Vec<u8>>;

#[derive(Default)]
struct Save {
    files: Files,
    dirs: Vec<String>,
    commit: u64,
}

#[derive(Default)]
struct Inner {
    now_ms: u64,
    peer: Option<Key>,
    saves: BTreeMap<SaveId, Save>,
    open: BTreeSet<u64>,
    staged: Files,
    stage_fails: bool,
    replace_fault: Option<ReplaceFault>,
    play_on_read: Option<(SaveId, String, Vec<u8>)>,
    reads: usize,
    /// Never reused, so a commit number never comes back.
    commits: u64,
}

impl Inner {
    fn commit(&mut self, id: SaveId, files: Files, dirs: Vec<String>) {
        self.commits += 1;
        let commit = self.commits;
        self.saves.insert(
            id,
            Save {
                files,
                dirs,
                commit,
            },
        );
    }

    fn play(&mut self, id: SaveId, path: &str, data: &[u8]) {
        let old = self.saves.remove(&id).unwrap_or_default();
        let mut files = old.files;
        files.insert(path.to_string(), data.to_vec());
        self.commit(id, files, old.dirs);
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
    fn now_ms(&self) -> u64 {
        self.inner().now_ms
    }

    fn save_peer(&mut self, peer: &Key) -> Result<(), Refusal> {
        self.inner().peer = Some(*peer);
        Ok(())
    }

    fn saves(&mut self) -> Result<Vec<SaveInfo>, Refusal> {
        let info = |(id, s): (&SaveId, &Save)| SaveInfo {
            id: *id,
            commit: s.commit,
            capacity: 64 * MB,
            journal: 32 * MB,
        };
        Ok(self.inner().saves.iter().map(info).collect())
    }

    fn game_open(&mut self, title: u64) -> Result<bool, Refusal> {
        Ok(self.inner().open.contains(&title))
    }

    fn listing(&mut self, id: &SaveId) -> Result<Listing, Refusal> {
        let inner = self.inner();
        let save = inner.save(id)?;
        Ok(list(&save.files, &save.dirs))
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

    fn replace(&mut self, id: &SaveId, new: &Listing) -> Result<(), Refusal> {
        let mut inner = self.inner();
        let fault = inner.replace_fault.take();
        if fault == Some(ReplaceFault::BeforeCommit) {
            return Err(Refusal::Storage(2));
        }
        let files = std::mem::take(&mut inner.staged);
        inner.commit(*id, files, new.dirs.clone());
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
