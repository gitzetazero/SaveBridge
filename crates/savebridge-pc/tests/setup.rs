//! Configuration, identity and the emulator's folders.

mod common;

use std::fs;

use common::*;
use savebridge_pc::{
    config::{Config, Console, GameLink, Last, LinkProblem, load_identity},
    emulator::{Kind, Problem},
    system,
};

const ONE: u64 = 0x0100_0000_0001_0000;
const TWO: u64 = 0x0100_0000_0002_0000;

fn sample(t: &Temp) -> Config {
    let mut config = Config::default();
    config.console = Some(Console {
        key: [7; 32],
        name: "Switch".into(),
    });
    config.set_emulator(portable(Kind::Eden, &eden(&t.0, &[])));
    config.set_emulator(portable(Kind::Fritchii, &emulator(&t.0)));
    config.games = vec![game_link(), eden_link(ONE), eden_link(TWO)];
    config.notify = false;
    config.last = Some(Last {
        user: [3; 16],
        emulator: Kind::Eden,
        profile: PROFILE.into(),
    });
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
    for (n, content) in ["{", "[]", r#"{"version":1}"#, r#"{"version":2,"games":[]}"#]
        .iter()
        .enumerate()
    {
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
    let newer = text.replacen("\"version\":2", "\"version\":3", 1);
    let newer = newer.replacen("\"version\": 2", "\"version\": 3", 1);
    assert_ne!(text, newer);
    fs::write(&path, &newer).unwrap();
    assert!(Config::load(&path).is_err());
    assert_eq!(fs::read_to_string(&path).unwrap(), newer);
}

/// The bytes that the published 0.1.0 wrote, with another folder.
#[test]
fn settings_of_version_0_1_are_converted() {
    let t = Temp::new();
    let install = emulator(&t.0);
    let path = t.0.join("config.json");
    let key = format!("{:?}", [7; 32]);
    let user = format!("{:?}", GAME.user);
    let old = format!(
        r#"{{"version":1,"console":{{"key":{key},"name":"Switch"}},"emulator":{},"games":[{{"title":{},"user":{user},"profile":"{PROFILE}"}}],"notify":false}}"#,
        serde_json::to_string(&install).unwrap(),
        GAME.title
    );
    fs::write(&path, &old).unwrap();
    let (config, damaged) = Config::load(&path).unwrap();
    assert!(!damaged);
    assert_eq!(config.console, sample(&t).console);
    assert_eq!(config.emulators, [portable(Kind::Fritchii, &install)]);
    assert_eq!(config.games, [game_link()]);
    assert!(!config.notify);
    // What was remembered about the save depends on this text.
    let links = config.links(None);
    let link = links[0].1.as_ref().unwrap();
    let before = install.join("user/nand/user/save/0000000000000000");
    let before = before.join(PROFILE).join("0400A3A01EE4C000");
    let text = |p| std::path::absolute(p).unwrap().into_os_string();
    assert_eq!(text(&link.pc_folder), text(&before));
    assert_eq!(link.id(), GAME);
    config.save(&path).unwrap();
    assert_eq!(Config::load(&path).unwrap(), (config, false));
}

#[test]
fn settings_of_version_0_1_without_anything_are_converted() {
    let t = Temp::new();
    let path = t.0.join("config.json");
    let old = r#"{"version":1,"console":null,"emulator":null,"games":[],"notify":true}"#;
    fs::write(&path, old).unwrap();
    assert_eq!(Config::load(&path).unwrap(), (Config::default(), false));
}

fn problems(config: &Config) -> Vec<Option<LinkProblem>> {
    let links = config.links(None).into_iter();
    links.map(|(_, link)| link.err()).collect()
}

#[test]
fn one_bad_game_does_not_stop_the_rest() {
    let t = Temp::new();
    let mut config = sample(&t);
    assert_eq!(problems(&config), [None; 3]);
    let eden = saves(&t.0.join("eden")).join(PROFILE);
    fs::create_dir(t.0.join("shared")).unwrap();
    junction(&eden.join(format!("{ONE:016X}")), &t.0.join("shared"));
    assert_eq!(problems(&config), [None, Some(LinkProblem::Linked), None]);
    config.games[2].profile = "..".into();
    let bad = Some(LinkProblem::Profile);
    assert_eq!(problems(&config), [None, Some(LinkProblem::Linked), bad]);
    fs::remove_dir_all(t.0.join("emulator/user")).unwrap();
    let missing = Some(LinkProblem::Folder(Problem::NoData));
    assert_eq!(problems(&config)[0], missing);
    config.emulators.clear();
    assert_eq!(problems(&config), [Some(LinkProblem::NoEmulator); 3]);
}

#[test]
fn the_same_folder_is_never_used_twice() {
    let t = Temp::new();
    let repeated = Some(LinkProblem::Repeated);
    let check = |config: &Config, other: GameLink| {
        let mut config = config.clone();
        config.games = vec![eden_link(ONE), other];
        assert_eq!(problems(&config), [None, repeated]);
    };
    let mut config = sample(&t);
    // Two people with one game, and two games with one save.
    let user = [2; 16];
    check(
        &config,
        GameLink {
            user,
            ..eden_link(ONE)
        },
    );
    let emulator_title = ONE;
    check(
        &config,
        GameLink {
            emulator_title,
            ..eden_link(TWO)
        },
    );
    let profile = PROFILE.to_lowercase();
    let lower = GameLink {
        profile,
        emulator_title,
        ..eden_link(TWO)
    };
    check(&config, lower);
    // Two emulators with one folder.
    let other = t.0.join("other");
    fs::create_dir(&other).unwrap();
    junction(&other.join("user"), &t.0.join("eden/user"));
    config.set_emulator(portable(Kind::Fritchii, &other));
    let emulator = Kind::Fritchii;
    check(
        &config,
        GameLink {
            emulator,
            emulator_title,
            ..eden_link(TWO)
        },
    );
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
