#![allow(dead_code)]

use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    net::{Shutdown, SocketAddr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
    },
    thread,
};

use savebridge_link::{
    Agent, Identity, Key, SaveId, SaveInfo,
    fake::{self, FakeSwitch, Served},
};
use savebridge_sync::{Client, SyncError, random};

pub const GAME: SaveId = SaveId {
    title: 0x0100_2895_8464_8000,
    user: [1; 16],
};
pub const OTHER: SaveId = SaveId {
    title: 0x0100_0000_0000_2000,
    user: [1; 16],
};

/// A folder of its own for each test, deleted at the end.
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new() -> Temp {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("savebridge-sync-{}-{n}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Temp(p)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub type Tree = BTreeMap<String, Vec<u8>>;

pub fn tree(files: &[(&str, &[u8])]) -> Tree {
    files
        .iter()
        .map(|(p, d)| (p.to_string(), d.to_vec()))
        .collect()
}

pub fn write_tree(root: &Path, files: &[(&str, &[u8])]) {
    fs::create_dir_all(root).unwrap();
    for (p, d) in files {
        let p = root.join(p);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, d).unwrap();
    }
}

/// All files below `root`; empty if it does not exist.
pub fn read_tree(root: &Path) -> Tree {
    fn visit(dir: &Path, prefix: &str, out: &mut Tree) {
        for e in fs::read_dir(dir).unwrap() {
            let e = e.unwrap();
            let name = format!("{prefix}{}", e.file_name().to_str().unwrap());
            if e.path().is_dir() {
                visit(&e.path(), &format!("{name}/"), out);
            } else {
                out.insert(name, fs::read(e.path()).unwrap());
            }
        }
    }
    let mut out = Tree::new();
    if root.exists() {
        visit(root, "", &mut out);
    }
    out
}

pub struct Console {
    pub pc: Identity,
    pub switch: FakeSwitch,
    pub served: Served,
    pub key: Key,
}

/// A paired console without saves.
pub fn console() -> Console {
    let pc = Identity::generate(random).unwrap();
    let own = Identity::generate(random).unwrap();
    let key = *own.public();
    let switch = FakeSwitch::new();
    let agent = Agent::new(
        switch.clone(),
        own,
        "Switch".into(),
        Some(*pc.public()),
        Vec::new(),
        random,
    );
    Console {
        pc,
        switch,
        served: fake::serve(agent),
        key,
    }
}

impl Console {
    /// What the console has of both games.
    pub fn saves(&self) -> Vec<SaveInfo> {
        self.connect().saves(&[GAME, OTHER]).unwrap().saves
    }

    pub fn connect(&self) -> Client {
        Client::connect(self.served.addr, &self.pc, &self.key, "PC").unwrap()
    }

    pub fn connect_through(&self, cutter: &Cutter) -> Result<Client, SyncError> {
        Client::connect(cutter.addr, &self.pc, &self.key, "PC")
    }
}

/// Passes on one connection and cuts it after a number of records, counting
/// both directions.
pub struct Cutter {
    pub addr: SocketAddr,
    cut: Arc<AtomicBool>,
}

impl Cutter {
    pub fn new(target: SocketAddr, records: usize) -> Cutter {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let cut = Arc::new(AtomicBool::new(false));
        let was_cut = cut.clone();
        thread::spawn(move || {
            let mut pc = listener.accept().unwrap().0;
            let mut console = TcpStream::connect(target).unwrap();
            pc.set_nodelay(true).unwrap();
            console.set_nodelay(true).unwrap();
            let mut mode = [0];
            pc.read_exact(&mut mode).unwrap();
            console.write_all(&mode).unwrap();
            let left = Arc::new(AtomicUsize::new(records));
            for (from, to) in [(&pc, &console), (&console, &pc)] {
                let (from, to) = (from.try_clone().unwrap(), to.try_clone().unwrap());
                let (left, cut) = (left.clone(), was_cut.clone());
                thread::spawn(move || {
                    if pass_records(&from, &to, &left).is_none() {
                        cut.store(true, Ordering::SeqCst);
                    }
                    let _ = from.shutdown(Shutdown::Both);
                    let _ = to.shutdown(Shutdown::Both);
                });
            }
        });
        Cutter { addr, cut }
    }

    pub fn was_cut(&self) -> bool {
        self.cut.load(Ordering::SeqCst)
    }
}

/// Returns `None` if a record was held back.
fn pass_records(mut from: &TcpStream, mut to: &TcpStream, left: &AtomicUsize) -> Option<()> {
    loop {
        let mut record = vec![0; 2];
        if from.read_exact(&mut record).is_err() {
            return Some(());
        }
        let n = usize::from(u16::from_be_bytes([record[0], record[1]]));
        record.resize(2 + n, 0);
        if from.read_exact(&mut record[2..]).is_err() {
            return Some(());
        }
        left.try_update(Ordering::SeqCst, Ordering::SeqCst, |n| n.checked_sub(1))
            .ok()?;
        if to.write_all(&record).is_err() {
            return Some(());
        }
    }
}
