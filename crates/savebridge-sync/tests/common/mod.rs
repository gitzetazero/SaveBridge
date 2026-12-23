#![allow(dead_code)]

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

use savebridge_link::{
    Agent, Identity, Key, SaveId,
    fake::{self, FakeSwitch, Served},
};
use savebridge_sync::{Client, random};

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

/// A paired console without saves that shares both games.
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
        vec![GAME.title, OTHER.title],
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
    pub fn connect(&self) -> Client {
        Client::connect(self.served.addr, &self.pc, &self.key, "PC").unwrap()
    }
}
