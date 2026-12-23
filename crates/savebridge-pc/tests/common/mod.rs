#![allow(dead_code)]

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

use savebridge_link::SaveId;
use savebridge_pc::config::GameLink;

pub const GAME: SaveId = SaveId {
    title: 0x0100_2895_8464_8000,
    user: [1; 16],
};
pub const EMULATOR_TITLE: u64 = 0x0400_A3A0_1EE4_C000;
pub const PROFILE: &str = "0123456789ABCDEF0123456789ABCDEF";

/// A folder of its own for each test, deleted at the end.
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new() -> Temp {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("savebridge-pc-{}-{n}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Temp(p)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// An emulator that was never used to play. Repeating it is harmless.
pub fn emulator(root: &Path) -> PathBuf {
    let install = root.join("emulator");
    let profile = install.join("user/nand/user/save/0000000000000000");
    fs::create_dir_all(profile.join(PROFILE)).unwrap();
    fs::write(install.join("fritchii.exe"), b"").unwrap();
    install
}

pub fn game_link() -> GameLink {
    GameLink {
        title: GAME.title,
        user: GAME.user,
        profile: PROFILE.into(),
    }
}
