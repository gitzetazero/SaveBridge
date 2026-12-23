mod common;

use std::fs;

use common::*;
use savebridge_link::Fingerprint;
use savebridge_sync::{Choice, GameState, Side, State, SyncError};

const A: Fingerprint = Fingerprint([1; 32]);
const B: Fingerprint = Fingerprint([2; 32]);

fn full() -> GameState {
    GameState {
        pair: Some([4; 32]),
        shared: Some(A),
        switch: Some((u64::MAX, B)),
        choice: Some(Choice {
            keep: Side::Pc,
            pc: A,
            switch: B,
        }),
    }
}

#[test]
fn remembers_after_restart() {
    let t = Temp::new();
    let path = t.0.join("state.json");
    let mut s = State::load(&path).unwrap();
    s.set(&GAME, full()).unwrap();
    assert_eq!(s.get(&GAME), full());
    let s = State::load(&path).unwrap();
    assert_eq!(s.get(&GAME), full());
    assert_eq!(s.get(&OTHER), GameState::default());
}

#[test]
fn missing_file_is_empty() {
    let t = Temp::new();
    let s = State::load(&t.0.join("state.json")).unwrap();
    assert_eq!(s.get(&GAME), GameState::default());
    assert_eq!(fs::read_dir(&t.0).unwrap().count(), 0);
}

#[test]
fn damaged_file_is_set_aside() {
    for damaged in [
        "",
        "{",
        "[]",
        r#"{"version":1,"games":3}"#,
        r#"{"games":{}}"#,
    ] {
        let t = Temp::new();
        let path = t.0.join("state.json");
        fs::write(&path, damaged).unwrap();
        let mut s = State::load(&path).unwrap();
        assert_eq!(s.get(&GAME), GameState::default());
        let aside = fs::read_to_string(t.0.join("state.json.damaged")).unwrap();
        assert_eq!(aside, damaged);
        s.set(&GAME, full()).unwrap();
        assert_eq!(State::load(&path).unwrap().get(&GAME), full());
    }
}

#[test]
fn newer_format_is_an_error() {
    let t = Temp::new();
    let path = t.0.join("state.json");
    let newer = r#"{"version":2,"other":true}"#;
    fs::write(&path, newer).unwrap();
    assert!(matches!(State::load(&path), Err(SyncError::State(_))));
    assert_eq!(fs::read_to_string(&path).unwrap(), newer);
}

#[test]
fn unreadable_file_is_an_error_and_not_forgotten() {
    let t = Temp::new();
    let path = t.0.join("state.json");
    fs::create_dir(&path).unwrap();
    assert!(State::load(&path).is_err());
    assert!(path.is_dir());
}

#[test]
fn failed_write_keeps_the_old_state() {
    let t = Temp::new();
    let dir = t.0.join("data");
    fs::create_dir(&dir).unwrap();
    let mut s = State::load(&dir.join("state.json")).unwrap();
    s.set(&GAME, full()).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert!(s.set(&GAME, GameState::default()).is_err());
    assert_eq!(s.get(&GAME), full());
}
