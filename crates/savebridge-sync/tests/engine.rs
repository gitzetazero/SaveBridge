mod common;

use std::{
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use common::*;
use savebridge_core::history::{Version, VersionKind};
use savebridge_link::{Refusal, SaveId, Told, fake::ReplaceFault};
use savebridge_sync::{
    Choice, EmulatorOpen, Engine, Link, Outcome, Restored, Side, SyncError, Wait,
};

struct Setup {
    t: Temp,
    console: Console,
    /// Checks of the emulator that still say it is closed.
    closed_for: Arc<AtomicUsize>,
}

fn setup() -> Setup {
    let t = Temp::new();
    fs::create_dir(t.0.join("emulator")).unwrap();
    fs::create_dir(t.0.join("second")).unwrap();
    Setup {
        t,
        console: console(),
        closed_for: Arc::new(AtomicUsize::new(usize::MAX)),
    }
}

const MOVED_TO_SWITCH: Outcome = Outcome::Moved { to: Side::Switch };
const MOVED_TO_PC: Outcome = Outcome::Moved { to: Side::Pc };

impl Setup {
    /// Starts SaveBridge, as after a restart.
    fn engine(&self) -> Engine {
        self.engine_with("emulator/pc", GAME.user)
    }

    fn engine_if(&self, open: EmulatorOpen) -> Engine {
        Engine::new(
            self.t.0.join("data"),
            self.links("emulator/pc", GAME.user),
            open,
        )
        .unwrap()
    }

    fn links(&self, folder: &str, user: [u8; 16]) -> Vec<Link> {
        let link = |title, user, folder| Link {
            title,
            user,
            pc_folder: self.t.0.join(folder),
        };
        vec![
            link(GAME.title, user, folder),
            link(OTHER.title, OTHER.user, "second/pc"),
        ]
    }

    fn engine_with(&self, folder: &str, user: [u8; 16]) -> Engine {
        let left = self.closed_for.clone();
        let closed = move |_: &Path| {
            left.try_update(Ordering::Relaxed, Ordering::Relaxed, |n| n.checked_sub(1))
                .is_err()
        };
        Engine::new(
            self.t.0.join("data"),
            self.links(folder, user),
            Box::new(closed),
        )
        .unwrap()
    }

    fn sync_both(&self) -> Vec<(SaveId, Outcome)> {
        let report = self.engine().sync(&mut self.console.connect());
        assert!(report.error.is_none(), "{:?}", report.error);
        report.outcomes
    }

    /// Synchronizes with a new engine and returns what happened to the game.
    fn sync(&self) -> Outcome {
        self.sync_both().remove(0).1
    }

    fn pc(&self) -> PathBuf {
        self.t.0.join("emulator/pc")
    }

    fn play_pc(&self, data: &[u8]) {
        write_tree(&self.pc(), &[("save", data)]);
    }

    fn play_switch(&self, data: &[u8]) {
        self.console.switch.play(&GAME, "save", data);
    }

    fn assert_saves(&self, pc: &[u8], switch: &[u8]) {
        assert_eq!(read_tree(&self.pc()), tree(&[("save", pc)]));
        let files = self.console.switch.files(&GAME);
        assert_eq!(files, tree(&[("save", switch)]));
    }

    /// Both sides have "0" and SaveBridge knows it.
    fn shared(self) -> Setup {
        self.play_pc(b"0");
        self.play_switch(b"0");
        assert_eq!(self.sync(), Outcome::InSync);
        self
    }

    fn versions(&self, side: Side, kind: VersionKind) -> Vec<Vec<u8>> {
        let all: Vec<Version> = self.engine().versions(&GAME, side).unwrap();
        all.iter()
            .filter(|v| v.kind == kind)
            .map(|v| read_tree(&v.path)["save"].clone())
            .collect()
    }

    fn choose(&self, keep: Side) {
        let Outcome::Ask { pc, switch } = self.sync() else {
            panic!("there is nothing to choose")
        };
        let choice = Choice { keep, pc, switch };
        self.engine().choose(&GAME, choice).unwrap();
    }
}

#[test]
fn pc_progress_reaches_the_switch() {
    let s = setup().shared();
    s.play_pc(b"1");
    assert_eq!(s.sync(), MOVED_TO_SWITCH);
    s.assert_saves(b"1", b"1");
    assert_eq!(s.versions(Side::Switch, VersionKind::Previous), [b"0"]);

    // Doing it again reads and writes nothing.
    let (reads, saves) = (s.console.switch.reads(), s.console.saves());
    assert_eq!(s.sync(), Outcome::InSync);
    assert_eq!(s.console.switch.reads(), reads);
    assert_eq!(s.console.saves(), saves);
}

#[test]
fn switch_progress_reaches_the_pc() {
    let s = setup().shared();
    s.play_switch(b"1");
    assert_eq!(s.sync(), MOVED_TO_PC);
    s.assert_saves(b"1", b"1");
    assert_eq!(s.versions(Side::Pc, VersionKind::Previous), [b"0"]);
    let reads = s.console.switch.reads();
    assert_eq!(s.sync(), Outcome::InSync);
    assert_eq!(s.console.switch.reads(), reads);
}

#[test]
fn playing_twice_on_the_pc_is_not_a_conflict() {
    let s = setup().shared();
    for data in [b"1", b"2", b"3"] {
        s.play_pc(data);
        assert_eq!(s.sync(), MOVED_TO_SWITCH);
        s.assert_saves(data, data);
    }
}

#[test]
fn both_changed_asks_and_touches_nothing() {
    let s = setup().shared();
    s.play_pc(b"pc");
    s.play_switch(b"switch");
    for _ in 0..2 {
        assert!(matches!(s.sync(), Outcome::Ask { .. }));
        s.assert_saves(b"pc", b"switch");
    }
}

#[test]
fn same_progress_on_both_sides_is_in_sync() {
    let s = setup().shared();
    s.play_pc(b"1");
    s.play_switch(b"1");
    assert_eq!(s.sync(), Outcome::InSync);
    s.play_pc(b"2");
    assert_eq!(s.sync(), MOVED_TO_SWITCH);
}

#[test]
fn first_time_different_asks() {
    let s = setup();
    s.play_pc(b"pc");
    s.play_switch(b"switch");
    assert!(matches!(s.sync(), Outcome::Ask { .. }));
    s.assert_saves(b"pc", b"switch");
}

#[test]
fn lost_state_asks() {
    for damage in [false, true] {
        let s = setup().shared();
        s.play_pc(b"1");
        let state = s.t.0.join("data/state.json");
        if damage {
            fs::write(&state, b"{").unwrap();
        } else {
            fs::remove_file(&state).unwrap();
        }
        assert!(matches!(s.sync(), Outcome::Ask { .. }));
        s.assert_saves(b"1", b"0");
    }
}

#[test]
fn choosing_keeps_the_other_save() {
    let s = setup().shared();
    s.play_pc(b"pc");
    s.play_switch(b"switch");
    s.choose(Side::Pc);
    assert_eq!(s.sync(), MOVED_TO_SWITCH);
    s.assert_saves(b"pc", b"pc");
    assert_eq!(s.versions(Side::Switch, VersionKind::Conflict), [b"switch"]);
    assert_eq!(s.sync(), Outcome::InSync);

    let s = setup().shared();
    s.play_pc(b"pc");
    s.play_switch(b"switch");
    s.choose(Side::Switch);
    assert_eq!(s.sync(), MOVED_TO_PC);
    s.assert_saves(b"switch", b"switch");
    assert_eq!(s.versions(Side::Pc, VersionKind::Conflict), [b"pc"]);
    assert_eq!(s.sync(), Outcome::InSync);
}

#[test]
fn discarded_save_is_kept_even_if_the_console_stops() {
    let s = setup().shared();
    s.play_pc(b"pc");
    s.play_switch(b"switch");
    s.choose(Side::Pc);
    s.console.switch.fail_replace(ReplaceFault::AfterCommit);
    assert!(matches!(s.sync(), Outcome::Failed(_)));
    assert_eq!(s.sync(), Outcome::InSync);
    s.assert_saves(b"pc", b"pc");
    assert_eq!(s.versions(Side::Switch, VersionKind::Conflict), [b"switch"]);
}

#[test]
fn old_choice_is_ignored() {
    for on_pc in [true, false] {
        let s = setup().shared();
        s.play_pc(b"pc");
        s.play_switch(b"switch");
        s.choose(Side::Pc);
        if on_pc {
            s.play_pc(b"later");
        } else {
            s.play_switch(b"later");
        }
        assert!(matches!(s.sync(), Outcome::Ask { .. }));
        assert_eq!(read_tree(&s.pc())["save"] == b"later", on_pc);
        let console = &s.console.switch.files(&GAME)["save"];
        assert_eq!(console == b"later", !on_pc);
    }
}

#[test]
fn choosing_for_an_unknown_game_fails() {
    let s = setup().shared();
    let print = savebridge_link::Fingerprint([1; 32]);
    let choice = Choice {
        keep: Side::Pc,
        pc: print,
        switch: print,
    };
    let unknown = SaveId {
        user: [9; 16],
        ..GAME
    };
    let mut e = s.engine();
    assert!(e.choose(&unknown, choice).is_err());
    assert!(e.versions(&unknown, Side::Pc).is_err());
}

#[test]
fn missing_save_is_filled_in() {
    let s = setup();
    s.play_switch(b"1");
    assert_eq!(s.sync(), MOVED_TO_PC);
    s.assert_saves(b"1", b"1");

    let s = setup();
    s.play_pc(b"1");
    s.console.switch.add_save(GAME, &[]);
    assert_eq!(s.sync(), MOVED_TO_SWITCH);
    s.assert_saves(b"1", b"1");
}

#[test]
fn deleted_save_comes_back() {
    let s = setup().shared();
    fs::remove_dir_all(s.pc()).unwrap();
    assert_eq!(s.sync(), MOVED_TO_PC);
    s.console.switch.add_save(GAME, &[]);
    assert_eq!(s.sync(), MOVED_TO_SWITCH);
    s.assert_saves(b"0", b"0");
}

#[test]
fn missing_console_space_is_reported() {
    let s = setup();
    assert_eq!(s.sync(), Outcome::Nothing);
    s.play_pc(b"1");
    assert_eq!(s.sync(), Outcome::CreateOnConsole);
    s.console.switch.add_save(GAME, &[]);
    assert_eq!(s.sync(), MOVED_TO_SWITCH);
}

#[test]
fn emulator_open_waits() {
    let s = setup().shared();
    s.play_switch(b"1");
    s.closed_for.store(0, Ordering::Relaxed);
    assert_eq!(s.sync(), Outcome::Waiting(Wait::EmulatorOpen));
    s.assert_saves(b"0", b"1");
}

#[test]
fn emulator_opened_meanwhile_waits() {
    let s = setup().shared();
    s.play_switch(b"1");
    s.closed_for.store(1, Ordering::Relaxed);
    assert_eq!(s.sync(), Outcome::Waiting(Wait::EmulatorOpen));
    s.assert_saves(b"0", b"1");
}

#[test]
fn emulator_opened_while_installing_waits() {
    let s = setup().shared();
    s.play_switch(b"1");
    s.closed_for.store(2, Ordering::Relaxed);
    assert_eq!(s.sync(), Outcome::Waiting(Wait::EmulatorOpen));
    s.assert_saves(b"0", b"1");
    s.closed_for.store(usize::MAX, Ordering::Relaxed);
    assert_eq!(s.sync(), MOVED_TO_PC);
}

#[test]
fn progress_saved_while_installing_is_kept() {
    let s = setup().shared();
    s.play_switch(b"1");
    let link = Link {
        title: GAME.title,
        user: GAME.user,
        pc_folder: s.pc(),
    };
    // The second check is the last one before the install begins.
    let (pc, checks) = (s.pc(), AtomicUsize::new(0));
    let closed = move |_: &Path| {
        if checks.fetch_add(1, Ordering::Relaxed) == 1 {
            write_tree(&pc, &[("save", b"played")]);
        }
        false
    };
    let mut e = Engine::new(s.t.0.join("data"), vec![link], Box::new(closed)).unwrap();
    let report = e.sync(&mut s.console.connect());
    drop(e);
    assert_eq!(report.outcomes, [(GAME, Outcome::Waiting(Wait::Changed))]);
    s.assert_saves(b"played", b"1");
    assert!(matches!(s.sync(), Outcome::Ask { .. }));
}

#[test]
fn recovery_waits_for_the_emulator_and_reports_what_it_kept() {
    let s = setup().shared();
    // SaveBridge stopped with the save set aside, and the emulator made another.
    let id = "0".repeat(32);
    let aside = s.t.0.join("emulator/.savebridge");
    fs::create_dir_all(&aside).unwrap();
    fs::rename(s.pc(), aside.join(format!("{id}.0.backup"))).unwrap();
    s.play_pc(b"played");
    let journal = serde_json::json!({
        "schema": 2, "id": id, "created_at": "", "state": "preimage_saved",
        "transfer_id": "t", "manifest_sha256": "",
        "placements": [{
            "destination": std::path::absolute(s.pc()).unwrap(), "title_id": "0",
            "had_destination": true,
            "files": [{"path": "save", "size": 1, "sha256": "0".repeat(64)}],
        }],
    });
    let folder = s.t.0.join("data/transactions");
    fs::write(folder.join(format!("{id}.json")), journal.to_string()).unwrap();

    s.closed_for.store(0, Ordering::Relaxed);
    let mut engine = s.engine();
    let report = engine.sync(&mut s.console.connect());
    assert_eq!(report.outcomes[0].1, Outcome::Waiting(Wait::EmulatorOpen));
    assert!(engine.take_set_aside().is_empty());
    drop(engine);
    s.assert_saves(b"played", b"0");

    s.closed_for.store(usize::MAX, Ordering::Relaxed);
    let mut engine = s.engine();
    let report = engine.sync(&mut s.console.connect());
    assert_eq!(report.outcomes[0].1, Outcome::InSync);
    let aside = engine.take_set_aside();
    assert_eq!(aside.len(), 1);
    assert_eq!(read_tree(&aside[0])["save"], b"played");
    drop(engine);
    s.assert_saves(b"0", b"0");
}

#[test]
fn emulator_opened_before_sending_waits() {
    let s = setup().shared();
    s.play_pc(b"1");
    s.closed_for.store(1, Ordering::Relaxed);
    assert_eq!(s.sync(), Outcome::Waiting(Wait::EmulatorOpen));
    s.assert_saves(b"1", b"0");
}

#[test]
fn game_open_waits() {
    let s = setup().shared();
    s.play_pc(b"1");
    s.console.switch.set_open(GAME.title, true);
    assert_eq!(s.sync(), Outcome::Waiting(Wait::GameOpen));
    s.play_switch(b"2");
    assert_eq!(s.sync(), Outcome::Waiting(Wait::GameOpen));
    s.assert_saves(b"1", b"2");
}

#[test]
fn playing_meanwhile_waits() {
    let s = setup().shared();
    s.play_switch(b"1");
    s.console.switch.play_on_read(&GAME, "save", b"2");
    assert_eq!(s.sync(), Outcome::Waiting(Wait::Changed));
    s.assert_saves(b"0", b"2");
    assert_eq!(s.sync(), MOVED_TO_PC);
    s.assert_saves(b"2", b"2");
}

#[test]
fn bad_names_only_fail_that_game() {
    let s = setup();
    s.console.switch.add_save(GAME, &[("CON", b"1")]);
    s.console.switch.add_save(OTHER, &[("save", b"1")]);
    let r = s.sync_both();
    assert!(matches!(r[0], (GAME, Outcome::Failed(_))), "{r:?}");
    assert_eq!(r[1], (OTHER, MOVED_TO_PC));
    assert!(!s.pc().exists());
}

#[test]
fn too_big_is_reported() {
    let s = setup().shared();
    // More than the 32 MB journal of the simulated console.
    s.play_pc(&vec![1; 33 << 20]);
    assert_eq!(s.sync(), Outcome::TooBig);
    assert_eq!(s.console.switch.files(&GAME)["save"], b"0");
}

#[test]
fn console_save_is_backed_up_before_replacing() {
    let s = setup();
    s.play_pc(b"pc");
    s.play_switch(b"switch");
    s.choose(Side::Pc);
    s.console.switch.fail_replace(ReplaceFault::BeforeCommit);
    let r = s.sync();
    assert_eq!(r, Outcome::Failed(Refusal::Storage(2).to_string()));
    s.assert_saves(b"pc", b"switch");
    let copy = s.t.0.join(format!(
        "data/switch/{:016x}-{}/save",
        GAME.title,
        "01".repeat(16)
    ));
    assert_eq!(read_tree(&copy), tree(&[("save", b"switch")]));
    assert_eq!(s.sync(), MOVED_TO_SWITCH);
}

#[test]
fn keeps_five_versions_of_each_side() {
    let s = setup().shared();
    for i in 1..=7 {
        s.play_pc(&[i]);
        assert_eq!(s.sync(), MOVED_TO_SWITCH);
    }
    let kept = s.versions(Side::Switch, VersionKind::Previous);
    assert_eq!(kept, [[2], [3], [4], [5], [6]]);
    for i in 11..=17 {
        s.play_switch(&[i]);
        assert_eq!(s.sync(), MOVED_TO_PC);
    }
    let kept = s.versions(Side::Pc, VersionKind::Previous);
    assert_eq!(kept, [[12], [13], [14], [15], [16]]);
}

#[test]
fn lost_connection_is_reported() {
    let s = setup();
    s.play_switch(b"1");
    s.console.switch.add_save(OTHER, &[("save", b"2")]);
    // Handshake, greeting, list of saves and the whole first game.
    let cutter = Cutter::new(s.console.served.addr, 2 + 2 + 2 + 4);
    let mut client = s.console.connect_through(&cutter).unwrap();
    let report = s.engine().sync(&mut client);
    assert_eq!(report.outcomes, [(GAME, MOVED_TO_PC)]);
    assert!(report.error.is_some());
    s.assert_saves(b"1", b"1");
    assert!(!s.t.0.join("second/pc").exists());
}

#[test]
fn unrepaired_restore_blocks_only_its_game() {
    let s = setup();
    s.play_switch(b"1");
    s.console.switch.add_save(OTHER, &[("save", b"2")]);
    // An interrupted restore of the second game, whose drive is missing.
    let second = std::path::absolute(s.t.0.join("second/pc")).unwrap();
    let id = "0".repeat(32);
    let journal = serde_json::json!({
        "schema": 2, "id": id, "created_at": "", "state": "committing",
        "transfer_id": "t", "manifest_sha256": "",
        "placements": [{
            "destination": second, "title_id": "0", "had_destination": true,
            "files": [{"path": "save", "size": 1, "sha256": "0".repeat(64)}],
        }],
    });
    let folder = s.t.0.join("data/transactions");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(format!("{id}.json")), journal.to_string()).unwrap();
    fs::remove_dir(s.t.0.join("second")).unwrap();
    let r = s.sync_both();
    assert_eq!(r[0], (GAME, MOVED_TO_PC));
    assert!(matches!(r[1], (OTHER, Outcome::Failed(_))), "{r:?}");

    // A journal that cannot be read could belong to any game.
    fs::write(folder.join(format!("{id}.json")), "{").unwrap();
    s.play_switch(b"3");
    let r = s.sync_both();
    assert!(r.iter().all(|(_, o)| matches!(o, Outcome::Failed(_))));
    s.assert_saves(b"1", b"3");
}

#[test]
fn missing_drive_creates_nothing() {
    let s = setup();
    s.play_switch(b"1");
    fs::remove_dir(s.t.0.join("emulator")).unwrap();
    assert!(matches!(s.sync(), Outcome::Failed(_)));
    assert!(!s.t.0.join("emulator").exists());
}

#[test]
fn only_one_engine_at_a_time() {
    let s = setup();
    let first = s.engine();
    let second = Engine::new(s.t.0.join("data"), Vec::new(), Box::new(|_| false));
    assert!(matches!(second, Err(SyncError::State(_))));
    drop(first);
    s.engine();
}

impl Setup {
    /// Path of the only version of `side`.
    fn version(&self, side: Side) -> PathBuf {
        let all = self.engine().versions(&GAME, side).unwrap();
        assert_eq!(all.len(), 1);
        all[0].path.clone()
    }
}

#[test]
fn a_restored_version_reaches_both_sides() {
    for side in [Side::Pc, Side::Switch] {
        let s = setup().shared();
        match side {
            Side::Pc => s.play_switch(b"1"),
            Side::Switch => s.play_pc(b"1"),
        }
        s.sync();
        fs::write(s.pc().join(".yuzu_save_size"), b"mine").unwrap();
        let version = s.version(side);
        let done = s.engine().restore(&GAME, &version).unwrap();
        assert_eq!(done, Restored::Done);
        assert_eq!(fs::read(s.pc().join("save")).unwrap(), b"0");
        assert_eq!(fs::read(s.pc().join(".yuzu_save_size")).unwrap(), b"mine");
        // The save it replaced is kept, and so is the version.
        let kept = s.versions(Side::Pc, VersionKind::Previous);
        assert_eq!(kept.last().unwrap(), b"1");
        assert!(version.exists());

        assert_eq!(s.sync(), MOVED_TO_SWITCH);
        assert_eq!(s.console.switch.files(&GAME), tree(&[("save", b"0")]));
    }
}

#[test]
fn restoring_waits_for_the_emulator() {
    let s = setup().shared();
    s.play_switch(b"1");
    s.sync();
    let version = s.version(Side::Pc);
    // Open from the start, or opened while the version is being prepared.
    for checks in [0, 1] {
        let mut engine = s.engine();
        s.closed_for.store(checks, Ordering::Relaxed);
        let done = engine.restore(&GAME, &version).unwrap();
        assert_eq!(done, Restored::EmulatorOpen);
        s.closed_for.store(usize::MAX, Ordering::Relaxed);
        s.assert_saves(b"1", b"1");
    }
}

#[test]
fn restores_only_versions_of_that_game() {
    let s = setup().shared();
    let stranger = s.t.0.join("stranger");
    write_tree(&stranger, &[("save", b"x")]);
    assert!(s.engine().restore(&GAME, &stranger).is_err());
    s.assert_saves(b"0", b"0");
}

/// Taking the console's newer save here would undo what the user just did.
#[test]
fn restoring_the_shared_save_asks_if_the_console_went_on() {
    let s = setup().shared();
    s.play_pc(b"1");
    s.sync();
    s.play_pc(b"0");
    s.sync();
    s.play_pc(b"2");
    let version = s.engine().versions(&GAME, Side::Switch).unwrap()[0]
        .path
        .clone();
    s.play_switch(b"3");
    assert_eq!(s.engine().restore(&GAME, &version).unwrap(), Restored::Done);
    assert!(matches!(s.sync(), Outcome::Ask { .. }));
    s.assert_saves(b"0", b"3");
}

#[test]
fn another_folder_starts_from_nothing() {
    let s = setup().shared();
    write_tree(&s.t.0.join("emulator/old"), &[("save", b"old")]);
    let mut engine = s.engine_with("emulator/old", GAME.user);
    let report = engine.sync(&mut s.console.connect());
    assert!(
        matches!(report.outcomes[0].1, Outcome::Ask { .. }),
        "{report:?}"
    );
    s.assert_saves(b"0", b"0");
}

#[test]
fn another_console_starts_from_nothing() {
    let mut s = setup().shared();
    // A copy of the same console, with an older save.
    s.console = console();
    s.play_switch(b"old");
    assert!(matches!(s.sync(), Outcome::Ask { .. }));
    s.assert_saves(b"0", b"old");
}

/// Both sides have "0" again, after "1".
fn with_history() -> Setup {
    let s = setup().shared();
    for data in [b"1", b"0"] {
        s.play_pc(data);
        assert_eq!(s.sync(), MOVED_TO_SWITCH);
    }
    s
}

fn find(s: &Setup, data: &[u8]) -> PathBuf {
    let engine = s.engine();
    let mut all = engine.versions(&GAME, Side::Pc).unwrap();
    all.extend(engine.versions(&GAME, Side::Switch).unwrap());
    let found = all.iter().find(|v| read_tree(&v.path)["save"] == data);
    found.unwrap().path.clone()
}

#[test]
fn a_restore_that_did_nothing_is_forgotten() {
    let s = with_history();
    s.play_pc(b"2");
    let version = find(&s, b"0");
    let mut engine = s.engine();
    s.closed_for.store(1, Ordering::Relaxed);
    assert_eq!(
        engine.restore(&GAME, &version).unwrap(),
        Restored::EmulatorOpen
    );
    drop(engine);
    s.closed_for.store(usize::MAX, Ordering::Relaxed);
    assert_eq!(s.sync(), MOVED_TO_SWITCH);
    s.assert_saves(b"2", b"2");
}

#[test]
fn restoring_cancels_an_earlier_answer() {
    let s = with_history();
    s.play_pc(b"2");
    s.play_switch(b"3");
    s.choose(Side::Switch);
    for data in [b"1", b"2"] {
        let version = find(&s, data);
        assert_eq!(s.engine().restore(&GAME, &version).unwrap(), Restored::Done);
    }
    assert!(matches!(s.sync(), Outcome::Ask { .. }));
    s.assert_saves(b"2", b"3");
}

#[test]
fn a_save_of_another_user_is_told_apart() {
    let s = setup().shared();
    let mut engine = s.engine_with("emulator/pc", [9; 16]);
    let report = engine.sync(&mut s.console.connect());
    assert_eq!(format!("{:?}", report.outcomes[0].1), "OtherUser");
}

#[test]
fn the_console_learns_how_it_ended() {
    let s = setup().shared();
    let told = || s.console.switch.told(&GAME);
    assert_eq!(told(), Some(Told::InSync));
    s.play_pc(b"1");
    s.sync();
    assert_eq!(told(), Some(Told::Received));
    s.play_switch(b"2");
    s.sync();
    assert_eq!(told(), Some(Told::Sent));
    s.closed_for.store(0, Ordering::Relaxed);
    s.sync();
    assert_eq!(told(), Some(Told::EmulatorOpen));
    s.closed_for.store(usize::MAX, Ordering::Relaxed);
    s.play_pc(b"3");
    s.play_switch(b"4");
    s.sync();
    assert_eq!(told(), Some(Told::Ask));
}

#[test]
fn the_console_follows_a_copy() {
    let s = setup().shared();
    let whole = vec![7; 200_000];
    s.play_pc(&whole);
    s.sync();
    let seen = s.console.switch.progress();
    assert_eq!(seen.last(), Some(&(200_000, 200_000)));
    assert!(seen.len() > 2 && seen.is_sorted(), "{seen:?}");
}

#[test]
fn each_save_waits_only_for_its_emulator() {
    let s = setup();
    s.play_switch(b"1");
    s.console.switch.add_save(OTHER, &[("save", b"2")]);
    let open = Box::new(|folder: &Path| !folder.ends_with("second/pc"));
    let report = s.engine_if(open).sync(&mut s.console.connect());
    let wait = Outcome::Waiting(Wait::EmulatorOpen);
    assert_eq!(report.outcomes, [(GAME, wait), (OTHER, MOVED_TO_PC)]);
    assert!(!s.pc().exists());
}

#[test]
fn a_game_turned_off_on_the_console_says_so() {
    let s = setup().shared();
    s.console.served.agent().set_disabled(vec![GAME.title]);
    s.play_pc(b"1");
    let report = s.sync_both();
    assert_eq!(report[0], (GAME, Outcome::TurnedOff));
    s.assert_saves(b"1", b"0");
    s.console.served.agent().set_disabled(Vec::new());
    assert_eq!(s.sync(), MOVED_TO_SWITCH);
}

#[test]
fn an_unchanged_save_is_not_sent_again() {
    let s = setup().shared();
    s.console.switch.restart();
    let reads = s.console.switch.reads();
    assert_eq!(s.sync(), Outcome::InSync);
    assert_eq!(s.console.switch.reads(), reads);
    s.play_switch(b"1");
    assert_eq!(s.sync(), MOVED_TO_PC);
}

#[test]
fn a_lost_answer_does_not_ask() {
    let s = setup().shared();
    s.play_pc(b"1");
    s.console.switch.fail_replace(ReplaceFault::AfterCommit);
    assert!(matches!(s.sync(), Outcome::Failed(_)));
    // The game went on from the save that did arrive.
    s.play_switch(b"2");
    assert_eq!(s.sync(), MOVED_TO_PC);
    s.assert_saves(b"2", b"2");
}

/// Every try writes the whole save on the console.
#[test]
fn a_write_that_fails_is_not_repeated_without_end() {
    let s = setup().shared();
    let mut engine = s.engine();
    let mut sync = || engine.sync(&mut s.console.connect()).outcomes.remove(0).1;
    s.play_pc(b"1");
    s.console.switch.fail_replace(ReplaceFault::BeforeCommit);
    let failed = sync();
    assert!(matches!(failed, Outcome::Failed(_)));
    // It would work now, but nothing says so.
    assert_eq!(sync(), failed);
    s.assert_saves(b"1", b"0");
    // Something else is worth another try.
    s.play_pc(b"2");
    assert_eq!(sync(), Outcome::Moved { to: Side::Switch });
    s.play_pc(b"3");
    s.console.switch.fail_replace(ReplaceFault::BeforeCommit);
    assert!(matches!(sync(), Outcome::Failed(_)));
    engine.try_again();
    let end = engine.sync(&mut s.console.connect()).outcomes.remove(0).1;
    assert_eq!(end, Outcome::Moved { to: Side::Switch });
}

#[test]
fn a_save_that_did_not_arrive_is_not_taken_as_shared() {
    for fault in [ReplaceFault::BeforeCommit, ReplaceFault::BeforeNoting] {
        let s = setup().shared();
        s.play_pc(b"1");
        s.console.switch.fail_replace(fault);
        assert!(matches!(s.sync(), Outcome::Failed(_)));
        s.play_switch(b"2");
        assert!(matches!(s.sync(), Outcome::Ask { .. }), "{fault:?}");
        s.assert_saves(b"1", b"2");
    }
}

/// Otherwise the console's save would undo what the user just did.
#[test]
fn a_restore_after_a_lost_answer_still_asks() {
    let s = setup().shared();
    s.play_pc(b"1");
    s.sync();
    s.play_pc(b"0");
    s.sync();
    s.play_pc(b"1");
    s.console.switch.fail_replace(ReplaceFault::AfterCommit);
    assert!(matches!(s.sync(), Outcome::Failed(_)));
    s.play_pc(b"3");
    s.play_switch(b"2");
    let version = find(&s, b"1");
    assert_eq!(s.engine().restore(&GAME, &version).unwrap(), Restored::Done);
    assert!(matches!(s.sync(), Outcome::Ask { .. }));
    s.assert_saves(b"1", b"2");
}

#[test]
fn a_problem_of_this_pc_is_not_the_connection() {
    let s = setup().shared();
    let mut engine = s.engine();
    let folder = s.t.0.join("data/transactions");
    fs::remove_dir_all(&folder).unwrap();
    fs::write(&folder, b"").unwrap();
    let report = engine.sync(&mut s.console.connect());
    assert!(report.error.is_none(), "{report:?}");
    let failed = |o: &(SaveId, Outcome)| matches!(o.1, Outcome::Failed(_));
    assert!(report.outcomes.len() == 2 && report.outcomes.iter().all(failed));
}

/// The same engine, as when the program stays open.
#[test]
fn a_changed_file_is_seen_although_it_was_read_before() {
    let s = setup();
    write_tree(&s.pc(), &[("save", b"0")]);
    s.console.switch.add_save(GAME, &[("save", b"0")]);
    let file = fs::File::options()
        .write(true)
        .open(s.pc().join("save"))
        .unwrap();
    let date = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    file.set_modified(date).unwrap();
    drop(file);
    let mut engine = s.engine();
    let mut sync = || engine.sync(&mut s.console.connect()).outcomes[0].1.clone();
    assert_eq!((sync(), sync()), (Outcome::InSync, Outcome::InSync));
    // The same size, and other content.
    s.play_pc(b"1");
    assert_eq!(sync(), MOVED_TO_SWITCH);
    s.assert_saves(b"1", b"1");
    s.play_switch(b"2");
    assert_eq!((sync(), sync()), (MOVED_TO_PC, Outcome::InSync));
}

#[test]
fn many_games_go_in_one_connection() {
    let s = setup();
    let id = |n: u64| SaveId {
        title: 0x0100_0000_0001_0000 + (n << 16),
        user: [n as u8; 16],
    };
    let mut links = Vec::new();
    for n in 0..60 {
        s.console.switch.add_save(id(n), &[("save", &[n as u8])]);
        links.push(Link {
            title: id(n).title,
            user: id(n).user,
            pc_folder: s.t.0.join(format!("emulator/{n}")),
        });
    }
    let mut engine = Engine::new(s.t.0.join("data"), links, Box::new(|_| false)).unwrap();
    engine.set_stuck(vec![GAME]);
    engine.prepare();
    let report = engine.sync(&mut s.console.connect());
    assert!(report.error.is_none());
    assert_eq!(report.outcomes.len(), 60);
    assert!(report.outcomes.iter().all(|o| o.1 == MOVED_TO_PC));
    assert_eq!(s.console.switch.active().len(), 61);
    assert_eq!(s.console.switch.told(&GAME), Some(Told::Failed));
    assert_eq!(s.console.switch.told(&id(59)), Some(Told::Sent));
}
