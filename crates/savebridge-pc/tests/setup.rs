//! Configuration, identity and the emulator's folders.

mod common;

use std::{fs, path::Path};

use common::*;
use savebridge_pc::{
    config::{Config, Console, load_identity},
    fritchii, system,
};

fn sample(t: &Temp) -> Config {
    let mut config = Config::default();
    config.console = Some(Console {
        key: [7; 32],
        name: "Switch".into(),
    });
    config.emulator = Some(emulator(&t.0));
    config.games = vec![game_link()];
    config.notify = false;
    config
}

#[test]
fn configuration_survives_a_restart() {
    let t = Temp::new();
    let path = t.0.join("config.json");
    assert_eq!(Config::load(&path).unwrap(), (Config::default(), false));
    let config = sample(&t);
    config.save(&path).unwrap();
    assert_eq!(Config::load(&path).unwrap(), (config, false));
}

#[test]
fn a_damaged_configuration_is_kept() {
    let t = Temp::new();
    let path = t.0.join("config.json");
    for (n, content) in ["{", "[]"].iter().enumerate() {
        fs::write(&path, content).unwrap();
        assert_eq!(Config::load(&path).unwrap(), (Config::default(), true));
        let kept = t.0.join(format!("config.damaged{}", n + 1));
        assert_eq!(fs::read_to_string(kept).unwrap(), *content);
    }
}

#[test]
fn a_newer_configuration_is_left_alone() {
    let t = Temp::new();
    let path = t.0.join("config.json");
    sample(&t).save(&path).unwrap();
    let text = fs::read_to_string(&path).unwrap();
    let newer = text.replacen("\"version\":1", "\"version\":2", 1);
    let newer = newer.replacen("\"version\": 1", "\"version\": 2", 1);
    assert_ne!(text, newer);
    fs::write(&path, &newer).unwrap();
    assert!(Config::load(&path).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), newer);
}

#[test]
fn links_point_to_the_emulator() {
    let t = Temp::new();
    let links = sample(&t).links().unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].id(), GAME);
    let end = format!("user/nand/user/save/0000000000000000/{PROFILE}/0400A3A01EE4C000");
    assert_eq!(links[0].pc_folder, emulator(&t.0).join(end));
    assert!(Config::default().links().unwrap().is_empty());
}

#[test]
fn two_saves_never_share_a_folder() {
    let t = Temp::new();
    let mut config = sample(&t);
    let mut other_user = game_link();
    other_user.user = [2; 16];
    config.games.push(other_user);
    assert!(config.links().is_err());
}

#[test]
fn profiles_cannot_leave_the_emulator() {
    let t = Temp::new();
    let mut config = sample(&t);
    for bad in ["", "..", "../../../../../../../../other", &"z".repeat(32)] {
        config.games[0].profile = bad.into();
        assert!(config.links().is_err(), "{bad}");
    }
    config.games[0] = game_link();
    config.games[0].title = 1;
    assert!(config.links().is_err());
}

#[test]
fn finds_profiles() {
    let t = Temp::new();
    let install = emulator(&t.0);
    assert!(fritchii::is_install(&install));
    assert!(!fritchii::is_install(&t.0));
    let root = install.join("user/nand/user/save/0000000000000000");
    fs::create_dir(root.join("0".repeat(32))).unwrap();
    fs::create_dir(root.join(".savebridge")).unwrap();
    fs::write(root.join("a".repeat(32)), b"").unwrap();
    let before: Vec<_> = fritchii::profiles(&install);
    assert_eq!(before.len(), 2);
    assert!(before.iter().all(|p| p.games.is_empty()));
    fs::create_dir(fritchii::save_folder(&install, PROFILE, EMULATOR_TITLE).unwrap()).unwrap();
    let after = fritchii::profiles(&install);
    assert_eq!(after[0].id, PROFILE);
    assert_eq!(after[0].games, [GAME.title]);
    assert!(fritchii::profiles(&t.0.join("missing")).is_empty());
}

#[test]
fn recognizes_the_running_emulator() {
    let install = Path::new(r"C:\Emulator");
    let run =
        |name, path: Option<&str>| fritchii::belongs(name, path.map(Path::new), Some(install));
    assert!(run("Fritchii.exe", None));
    assert!(run("lichii.exe", Some(r"D:\other\lichii.exe")));
    assert!(run("renamed.exe", Some(r"c:\emulator\renamed.exe")));
    assert!(!run("game.exe", Some(r"C:\Emulators\game.exe")));
    assert!(!run("explorer.exe", None));
}

#[test]
fn sees_running_programs() {
    let mut child = std::process::Command::new("ping")
        .args(["-n", "30", "127.0.0.1"])
        .stdout(std::process::Stdio::null())
        .spawn()
        .unwrap();
    let all = system::processes().unwrap();
    child.kill().unwrap();
    child.wait().unwrap();
    let ping = |p: &system::Process| p.name.eq_ignore_ascii_case("ping.exe") && p.path.is_some();
    assert!(all.iter().any(ping));
}

#[test]
fn the_key_is_stored_encrypted() {
    let t = Temp::new();
    let path = t.0.join("identity.json");
    let (first, lost) = load_identity(&path).unwrap();
    assert!(!lost);
    let stored: Vec<u8> = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(!stored.windows(32).any(|w| w == first.private()));
    let (again, lost) = load_identity(&path).unwrap();
    assert!(!lost);
    assert_eq!(again.private(), first.private());
}

#[test]
fn an_unreadable_key_is_kept_and_reported() {
    let t = Temp::new();
    let path = t.0.join("identity.json");
    for (n, content) in ["[1,2,3]", "x"].iter().enumerate() {
        fs::write(&path, content).unwrap();
        assert!(load_identity(&path).unwrap().1);
        let kept = t.0.join(format!("identity.damaged{}", n + 1));
        assert_eq!(fs::read_to_string(kept).unwrap(), *content);
        assert!(!load_identity(&path).unwrap().1);
    }
}

#[test]
fn this_program_is_not_the_emulator() {
    let own = std::env::current_exe().unwrap();
    let all = system::processes().unwrap();
    assert!(!all.iter().any(|p| p.path.as_ref() == Some(&own)));
}
