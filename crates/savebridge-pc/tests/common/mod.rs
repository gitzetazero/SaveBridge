#![allow(dead_code)]

use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

use savebridge_link::SaveId;
use savebridge_pc::{
    config::GameLink,
    emulator::{Emulator, Kind, Places},
};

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
        emulator: Kind::Fritchii,
        profile: PROFILE.into(),
        emulator_title: EMULATOR_TITLE,
    }
}

/// A game with the same title on both sides.
pub fn eden_link(title: u64) -> GameLink {
    GameLink {
        title,
        user: GAME.user,
        emulator: Kind::Eden,
        profile: PROFILE.into(),
        emulator_title: title,
    }
}

/// Another emulator, with one save for each of `titles`.
pub fn eden(root: &Path, titles: &[u64]) -> PathBuf {
    let install = root.join("eden");
    let saves = saves(&install);
    fs::create_dir_all(saves.join(PROFILE)).unwrap();
    fs::write(install.join("eden.exe"), b"").unwrap();
    for title in titles {
        let save = saves.join(PROFILE).join(format!("{title:016X}"));
        fs::create_dir_all(&save).unwrap();
        fs::write(save.join("save"), b"pc").unwrap();
    }
    install
}

pub fn saves(install: &Path) -> PathBuf {
    install.join("user/nand/user/save/0000000000000000")
}

pub fn portable(kind: Kind, install: &Path) -> Emulator {
    Emulator {
        kind,
        program: Some(install.into()),
        data: None,
    }
}

pub fn places(install: &Path) -> Places {
    let nand = install.join("user/nand");
    Places {
        saves: nand.clone(),
        nand,
        linked: Vec::new(),
    }
}

/// A link between folders that needs no permission.
pub fn junction(link: &Path, to: &Path) {
    let done = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        // It takes a slash for an option.
        .args([link, to].map(|p| p.to_str().unwrap().replace('/', "\\")))
        .stdout(std::process::Stdio::null())
        .status();
    assert!(done.unwrap().success());
}
