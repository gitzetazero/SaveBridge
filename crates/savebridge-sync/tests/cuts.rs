//! Cuts the connection at every possible point.

mod common;

use std::path::PathBuf;

use common::*;
use savebridge_core::history::VersionKind;
use savebridge_link::{Identity, fake::ReplaceFault};
use savebridge_sync::{Choice, Engine, Link, Outcome, Side, pair, random};

struct Setup {
    t: Temp,
    console: Console,
}

/// Three files, 200 KiB in all, different in every save.
fn save(seed: u8) -> Tree {
    let big = vec![seed; 180 * 1024];
    let middle = vec![seed ^ 0xff; 20 * 1024 - 1];
    tree(&[
        ("big", &big),
        ("deep/er/middle", &middle),
        ("small", &[seed]),
    ])
}

fn pairs(t: &Tree) -> Vec<(&str, &[u8])> {
    t.iter().map(|(p, d)| (p.as_str(), &d[..])).collect()
}

impl Setup {
    /// Both sides have save 0 and SaveBridge knows it.
    fn new() -> Setup {
        let s = Setup {
            t: Temp::new(),
            console: console(),
        };
        s.play_pc(0);
        s.play_switch(0);
        assert_eq!(s.sync(), Outcome::InSync);
        s
    }

    fn pc_folder(&self) -> PathBuf {
        self.t.0.join("pc")
    }

    fn play_pc(&self, seed: u8) {
        write_tree(&self.pc_folder(), &pairs(&save(seed)));
    }

    fn play_switch(&self, seed: u8) {
        self.console.switch.add_save(GAME, &pairs(&save(seed)));
    }

    fn engine(&self) -> Engine {
        let link = Link {
            title: GAME.title,
            user: GAME.user,
            pc_folder: self.pc_folder(),
        };
        Engine::new(self.t.0.join("data"), vec![link], Box::new(|_| false)).unwrap()
    }

    /// Synchronizes without cuts.
    fn sync(&self) -> Outcome {
        let mut report = self.engine().sync(&mut self.console.connect());
        assert!(report.error.is_none(), "{:?}", report.error);
        report.outcomes.remove(0).1
    }

    /// Returns false if the connection ended before it could be cut.
    fn sync_with_cut(&self, records: usize) -> bool {
        let cutter = Cutter::new(self.console.served.addr, records);
        if let Ok(mut client) = self.console.connect_through(&cutter) {
            let report = self.engine().sync(&mut client);
            let failed = report.error.is_some();
            assert_eq!(failed, cutter.was_cut(), "{report:?}");
        }
        // Until the agent has ended with this connection.
        drop(self.console.served.agent());
        cutter.was_cut()
    }

    fn choose(&self, keep: Side) {
        let Outcome::Ask { pc, switch } = self.sync() else {
            panic!("there is nothing to choose")
        };
        let choice = Choice { keep, pc, switch };
        self.engine().choose(&GAME, choice).unwrap();
    }

    fn pc(&self) -> Tree {
        read_tree(&self.pc_folder())
    }

    fn switch(&self) -> Tree {
        self.console.switch.files(&GAME)
    }

    fn has_version(&self, side: Side, kind: VersionKind, seed: u8) -> bool {
        let all = self.engine().versions(&GAME, side).unwrap();
        all.iter()
            .any(|v| v.kind == kind && read_tree(&v.path) == save(seed))
    }
}

/// What a synchronization has to do.
struct Case {
    name: &'static str,
    prepare: fn(&Setup),
    pc: u8,
    switch: u8,
    /// The save that must win, and the side that loses its own.
    wins: u8,
    replaced: Side,
    kind: VersionKind,
    /// Least records in the connection. Handshake, greeting and list are 6.
    records: usize,
}

const CASES: [Case; 4] = [
    Case {
        name: "PC to console",
        prepare: |s| s.play_pc(1),
        pc: 1,
        switch: 0,
        wins: 1,
        replaced: Side::Switch,
        kind: VersionKind::Previous,
        records: 15,
    },
    Case {
        name: "console to PC",
        prepare: |s| s.play_switch(1),
        pc: 0,
        switch: 1,
        wins: 1,
        replaced: Side::Pc,
        kind: VersionKind::Previous,
        records: 14,
    },
    Case {
        name: "the user keeps the PC save",
        prepare: |s| {
            s.play_pc(1);
            s.play_switch(2);
            s.choose(Side::Pc);
        },
        pc: 1,
        switch: 2,
        wins: 1,
        replaced: Side::Switch,
        kind: VersionKind::Conflict,
        records: 15,
    },
    Case {
        name: "the user keeps the console save",
        prepare: |s| {
            s.play_pc(1);
            s.play_switch(2);
            s.choose(Side::Switch);
        },
        pc: 1,
        switch: 2,
        wins: 2,
        replaced: Side::Pc,
        kind: VersionKind::Conflict,
        records: 6,
    },
];

impl Case {
    fn lost(&self) -> u8 {
        match self.replaced {
            Side::Pc => self.pc,
            Side::Switch => self.switch,
        }
    }

    /// Each side has its old save or the winner, whole.
    fn assert_whole(&self, s: &Setup, at: &str) {
        for (side, now, old) in [
            ("PC", s.pc(), self.pc),
            ("console", s.switch(), self.switch),
        ] {
            let whole = now == save(old) || now == save(self.wins);
            assert!(whole, "{}, {at}: the {side} save is damaged", self.name);
        }
    }

    fn assert_finished(&self, s: &Setup, at: &str) {
        let name = self.name;
        assert!(s.pc() == save(self.wins), "{name}, {at}: wrong PC save");
        assert!(
            s.switch() == save(self.wins),
            "{name}, {at}: wrong console save"
        );
        assert!(
            s.has_version(self.replaced, self.kind, self.lost()),
            "{name}, {at}: the replaced save is not kept"
        );
    }
}

fn cut_after_every_record(case: &Case) {
    let mut n = 0;
    loop {
        let s = Setup::new();
        (case.prepare)(&s);
        let at = format!("cut after {n} records");
        let was_cut = s.sync_with_cut(n);
        case.assert_whole(&s, &at);
        let next = s.sync();
        assert!(
            matches!(next, Outcome::InSync | Outcome::Moved { .. }),
            "{}, {at}: {next:?}",
            case.name
        );
        case.assert_finished(&s, &at);
        if !was_cut {
            break;
        }
        n += 1;
    }
    assert!(n >= case.records, "{}: only {n} cuts", case.name);
}

// One test each, so that they run at the same time.
#[test]
fn cut_after_every_record_to_the_console() {
    cut_after_every_record(&CASES[0]);
}

#[test]
fn cut_after_every_record_to_the_pc() {
    cut_after_every_record(&CASES[1]);
}

#[test]
fn cut_after_every_record_keeping_the_pc_save() {
    cut_after_every_record(&CASES[2]);
}

#[test]
fn cut_after_every_record_keeping_the_console_save() {
    cut_after_every_record(&CASES[3]);
}

#[test]
fn console_stops_before_and_after_commit() {
    for case in CASES.iter().filter(|c| c.replaced == Side::Switch) {
        for fault in [
            ReplaceFault::BeforeCommit,
            ReplaceFault::AfterCommit,
            ReplaceFault::BeforeNoting,
        ] {
            let s = Setup::new();
            (case.prepare)(&s);
            s.console.switch.fail_replace(fault);
            let at = format!("{fault:?}");
            assert!(matches!(s.sync(), Outcome::Failed(_)));
            case.assert_whole(&s, &at);
            s.sync();
            case.assert_finished(&s, &at);
        }
    }
}

#[test]
fn cut_while_pairing_can_be_repeated() {
    let mut n = 0;
    loop {
        let c = console();
        let pc = Identity::generate(random).unwrap();
        let code = c.served.agent().begin_pairing();
        let cutter = Cutter::new(c.served.addr, n);
        let first = pair(cutter.addr, &pc, &code, "PC");
        assert_eq!(first.is_err(), cutter.was_cut(), "cut after {n} records");

        let code = c.served.agent().begin_pairing();
        let paired = pair(c.served.addr, &pc, &code, "PC").unwrap();
        assert_eq!(paired.key, c.key);
        assert_eq!(c.served.agent().peer(), Some(*pc.public()));
        if first.is_ok() {
            break;
        }
        n += 1;
    }
    // Three handshake records and two greetings.
    assert_eq!(n, 5);
}
