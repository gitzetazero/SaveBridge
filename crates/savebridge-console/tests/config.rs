mod common;

use common::*;
use savebridge_console::{Config, Loaded, Peer, Store};
use savebridge_link::Told;

fn load(sim: &Sim) -> (Config, Loaded) {
    Config::load(&mut sim.clone(), [9; 32]).unwrap()
}

/// A saved configuration with a PC.
fn saved() -> (Sim, Config) {
    let sim = Sim::default();
    let (mut config, _) = Config::load(&mut sim.clone(), [5; 32]).unwrap();
    config.peer = Some(Peer {
        key: [7; 32],
        name: "Mi PC".into(),
    });
    config.save(&mut sim.clone()).unwrap();
    (sim, config)
}

#[test]
fn it_is_remembered() {
    let sim = Sim::default();
    let (first, state) = Config::load(&mut sim.clone(), [5; 32]).unwrap();
    assert_eq!(state, Loaded::New);
    assert!(first.notices && first.identity == [5; 32]);
    let (sim, config) = saved();
    let (again, state) = load(&sim);
    assert_eq!(state, Loaded::Ok);
    assert!(again == config);
}

#[test]
fn a_damaged_file_is_kept_and_told() {
    let (sim, _) = saved();
    let file = "/config/SaveBridge/config";
    let good = sim.inner().card[file].clone().unwrap();
    for at in [0, 10, good.len() - 1] {
        let mut bad = good.clone();
        bad[at] ^= 1;
        sim.inner().card.insert(file.into(), Some(bad.clone()));
        let (config, state) = load(&sim);
        assert_eq!(state, Loaded::Damaged);
        assert!(config.peer.is_none() && config.identity == [9; 32]);
        let kept = sim.inner().card["/config/SaveBridge/config.damaged"].clone();
        assert_eq!(kept, Some(bad));
        assert_eq!(load(&sim).1, Loaded::Ok);
    }
}

#[test]
fn a_cut_while_saving_leaves_the_old_or_the_new() {
    for n in 0.. {
        let (sim, old) = saved();
        let mut new = old.clone();
        new.disabled = vec![1, 2, 3];
        sim.restart();
        sim.inner().cut_at = Some(n);
        let done = new.save(&mut sim.clone());
        sim.restart();
        let (now, state) = load(&sim);
        assert_eq!(state, Loaded::Ok, "cut {n}");
        assert!(now == old || now == new, "cut {n}");
        // And it can be saved again.
        new.save(&mut sim.clone()).unwrap();
        assert!(load(&sim).0 == new);
        if done.is_ok() {
            assert!(n > 5);
            break;
        }
    }
}

/// Made by the published version 0.1.0.
const OLD_CONFIG: &str = "53424631cb016c2b969f0e1940f1683bd146ef25d40fd7139e2bff58aeb763fe71d0937205050505\
    05050505050505050505050505050505050505050505050505050505010707070707070707070707\
    070707070707070707070707070707070707070707054d6920504301808092a3d8928a800100";
const OLD_GAMES: &str = "53424631fffef657bb36cd5e8265aaae5bc412f6aaab0ed0f4f39154140fbf68b4d50f5401808092\
    a3d8928a8001010101010101010101010101010101010280c49fd50c010280c49fd50c";

fn bytes(hex: &str) -> Vec<u8> {
    let byte = |i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap();
    (0..hex.len()).step_by(2).map(byte).collect()
}

#[test]
fn files_of_version_0_1_are_read() {
    let sim = Sim::default();
    for (name, hex) in [("config", OLD_CONFIG), ("games", OLD_GAMES)] {
        let file = format!("/config/SaveBridge/{name}");
        sim.inner().card.insert(file, Some(bytes(hex)));
    }
    let (config, state) = load(&sim);
    assert_eq!(state, Loaded::Ok);
    let peer = config.peer.clone().unwrap();
    assert_eq!((peer.key, peer.name.as_str()), ([7; 32], "Mi PC"));
    assert_eq!((config.identity, config.notices), ([5; 32], false));
    assert_eq!(config.disabled, [GAME.title]);
    Store::new(sim.clone(), config);
    let games = sim.board().games;
    assert_eq!((games[0].id, games[0].told), (GAME, Told::Received));
}

#[test]
fn a_card_that_cannot_be_read_is_not_damage() {
    let (sim, config) = saved();
    sim.restart();
    sim.inner().cut_at = Some(0);
    assert_eq!(Config::load(&mut sim.clone(), [9; 32]).err(), Some(OFF));
    sim.restart();
    assert!(load(&sim).0 == config);
}
