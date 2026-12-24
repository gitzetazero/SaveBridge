//! The PC's real engine against the console's real code.

mod common;

use std::{net::TcpStream, path::PathBuf, time::Duration};

use common::*;
use savebridge_console::{Known, Salts};
use savebridge_link::{
    Channel, Identity, Key, Mode, Request, Response, SaveId, Session, Told, VERSION,
};
use savebridge_sync::{Client, Engine, Link, Outcome, Side, Wait, pair, random};

struct Setup {
    sim: Sim,
    t: Temp,
    pc: Identity,
    key: Key,
}

/// Linked, and both with the save "0".
fn setup() -> Setup {
    let sim = Sim::default();
    sim.set_save(&[("a/b/big", &save(0)), ("small", b"0")]);
    let (running, _) = start(&sim, "Switch");
    let code = running.agent.lock().unwrap().begin_pairing();
    let pc = Identity::generate(random).unwrap();
    let key = pair(running.addr, &pc, &code, "Mi PC").unwrap().key;
    let s = Setup {
        sim,
        t: Temp::new(),
        pc,
        key,
    };
    s.play_pc(0);
    assert_eq!(s.sync(), Outcome::InSync);
    s
}

fn save(seed: u8) -> Vec<u8> {
    vec![seed; 150_000]
}

impl Setup {
    fn pc_folder(&self) -> PathBuf {
        self.t.0.join("pc")
    }

    fn play_pc(&self, seed: u8) {
        let small = [b'0' + seed];
        write_files(
            &self.pc_folder(),
            &[("a/b/big", &save(seed)), ("small", &small)],
        );
    }

    fn play_switch(&self, seed: u8) {
        let small = [b'0' + seed];
        self.sim
            .set_save(&[("a/b/big", &save(seed)), ("small", &small)]);
    }

    /// Both start again. `None` if the console stopped working.
    fn try_sync(&self) -> Option<Outcome> {
        let (running, _) = start(&self.sim, "Switch");
        let link = Link {
            title: GAME.title,
            user: GAME.user,
            pc_folder: self.pc_folder(),
        };
        let data = self.t.0.join("data");
        let mut engine = Engine::new(data, vec![link], Box::new(|_| false)).unwrap();
        let mut client = Client::connect(running.addr, &self.pc, &self.key, "PC").ok()?;
        let mut report = engine.sync(&mut client);
        drop(client);
        drop(running.agent.lock().unwrap());
        assert!(!self.sim.is_mounted(), "a save was left open");
        (!report.outcomes.is_empty()).then(|| report.outcomes.remove(0).1)
    }

    fn sync(&self) -> Outcome {
        self.try_sync().unwrap()
    }

    fn switch_has(&self, seed: u8) -> bool {
        let save_now = self.sim.save();
        save_now["/a/b/big"] == Some(save(seed)) && save_now["/small"] == Some(vec![b'0' + seed])
    }

    fn pc_has(&self, seed: u8) -> bool {
        std::fs::read(self.pc_folder().join("a/b/big")).unwrap() == save(seed)
    }
}

#[test]
fn saves_travel_both_ways() {
    let s = setup();
    s.play_pc(1);
    assert_eq!(s.sync(), Outcome::Moved { to: Side::Switch });
    assert!(s.switch_has(1));
    assert_eq!(s.sim.inner().commits, 2, "one commit for the whole save");
    s.play_switch(2);
    assert_eq!(s.sync(), Outcome::Moved { to: Side::Pc });
    assert!(s.pc_has(2));
    assert_eq!(s.sync(), Outcome::InSync);
}

#[test]
fn files_of_the_console_stay_there() {
    let s = setup();
    s.sim.set_save(&[
        ("small", b"0"),
        ("old/x", b"x"),
        (".nx_save_meta.bin", b"m"),
    ]);
    s.sync();
    s.play_pc(1);
    std::fs::create_dir(s.pc_folder().join("empty")).unwrap();
    assert_eq!(s.sync(), Outcome::Moved { to: Side::Switch });
    let now = s.sim.save();
    let names: Vec<_> = now.keys().map(String::as_str).collect();
    let all = [
        "/.nx_save_meta.bin",
        "/a",
        "/a/b",
        "/a/b/big",
        "/empty",
        "/small",
    ];
    assert_eq!(names, all);
    assert_eq!(now["/.nx_save_meta.bin"], Some(b"m".to_vec()));
}

#[test]
fn a_power_cut_while_receiving_leaves_a_whole_save() {
    in_parts(|first| cut_at_every_moment(true, first));
}

#[test]
fn a_power_cut_while_sending_leaves_a_whole_save() {
    in_parts(|first| cut_at_every_moment(false, first));
}

/// One of every `PARTS` moments, from `first`.
fn cut_at_every_moment(to_switch: bool, first: usize) {
    {
        let mut cuts = 0;
        for n in (first..).step_by(PARTS) {
            let s = setup();
            if to_switch {
                s.play_pc(1)
            } else {
                s.play_switch(1)
            }
            s.sim.restart();
            // The agent has started when the cut comes.
            s.sim.inner().cut_at = Some(n);
            let started = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.try_sync()));
            let cut = s.sim.inner().operations > n;
            assert!(s.switch_has(0) || s.switch_has(1), "cut {n}");
            assert!(s.pc_has(0) || s.pc_has(1), "cut {n}");
            if !cut {
                assert!(started.is_ok());
                break;
            }
            cuts += 1;
            s.sim.restart();
            let end = s.sync();
            assert!(
                matches!(end, Outcome::Moved { .. } | Outcome::InSync),
                "cut {n}: {end:?}"
            );
            assert!(s.switch_has(1) && s.pc_has(1), "cut {n}");
        }
        assert!(cuts > 7, "{cuts}");
    }
}

#[test]
fn a_game_that_opens_while_receiving_soon_gets_its_save() {
    in_parts(|first| opens_at_every_moment(true, first));
}

#[test]
fn a_game_that_opens_while_sending_soon_gets_its_save() {
    in_parts(|first| opens_at_every_moment(false, first));
}

/// Runs the parts of a long test at the same time.
fn in_parts(part: fn(usize)) {
    std::thread::scope(|s| {
        for first in 0..PARTS {
            s.spawn(move || part(first));
        }
    });
}

const PARTS: usize = 3;

/// One of every `PARTS` moments, from `first`.
fn opens_at_every_moment(to_switch: bool, first: usize) {
    {
        for n in (first..).step_by(PARTS) {
            let s = setup();
            if to_switch {
                s.play_pc(1);
            } else {
                s.play_switch(1);
            }
            s.sim.restart();
            s.sim.inner().play_at = Some(n);
            // In the middle of a file, the connection ends and the PC tries again.
            s.try_sync();
            let i = s.sim.inner();
            assert!(i.held <= 3, "moment {n}: {} operations", i.held);
            if i.operations <= n {
                break;
            }
        }
    }
}

#[test]
fn a_game_that_opens_meanwhile_keeps_its_save() {
    in_parts(keeps_at_every_moment);
}

fn keeps_at_every_moment(first: usize) {
    for n in (first..).step_by(PARTS) {
        let s = setup();
        s.play_pc(1);
        s.sim.restart();
        s.sim.inner().play_at = Some(n);
        let end = s.sync();
        assert!(!s.sim.inner().unsafe_commit, "moment {n}");
        if s.sim.inner().operations <= n {
            break;
        }
        if s.switch_has(0) {
            assert_eq!(end, Outcome::Waiting(Wait::GameOpen), "moment {n}");
        } else {
            assert!(s.switch_has(1), "moment {n}");
        }
    }
}

#[test]
fn a_lost_connection_leaves_no_save_open() {
    let s = setup();
    // More than what the network holds by itself.
    s.sim.set_save(&[("big", &vec![1; 40 << 20])]);
    let (running, _) = start(&s.sim, "Switch");
    let io = TcpStream::connect(running.addr).unwrap();
    let session = Session::sync(true, &s.pc, &s.key, random).unwrap();
    let mut c = Channel::connect(io, Mode::Sync, session).unwrap();
    let name = "PC".into();
    let version = VERSION;
    c.send(&Request::Hello { version, name }).unwrap();
    c.recv::<Response>().unwrap();
    c.send(&Request::Read(GAME)).unwrap();
    c.recv::<Response>().unwrap();
    // The network takes no more, so the console waits in the middle of the
    // file. The game must be able to open its save during that time.
    let mut before = 0;
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let now = s.sim.inner().operations;
        if now == before {
            break;
        }
        before = now;
    }
    assert!(!s.sim.is_mounted(), "open while the network waits");
    drop(c);
    drop(running.agent.lock().unwrap());
    assert!(!s.sim.is_mounted());
}

#[test]
fn a_full_card_changes_nothing() {
    let s = setup();
    s.play_pc(1);
    s.sim.inner().room = Some(100_000);
    let end = s.sync();
    assert!(matches!(end, Outcome::Failed(_)), "{end:?}");
    assert!(s.switch_has(0) && s.pc_has(1));
    s.sim.inner().room = None;
    assert_eq!(s.sync(), Outcome::Moved { to: Side::Switch });
}

/// When the estimate of what fits was too good.
#[test]
fn a_save_that_does_not_fit_after_all_changes_nothing() {
    let s = setup();
    s.play_pc(1);
    s.sim.inner().journal = Some(100_000);
    let end = s.sync();
    assert!(matches!(end, Outcome::Failed(_)), "{end:?}");
    assert!(s.switch_has(0) && s.pc_has(1));
    assert!(!s.sim.is_mounted());
    s.sim.inner().journal = None;
    assert_eq!(s.sync(), Outcome::Moved { to: Side::Switch });
}

#[test]
fn the_screen_learns_what_happened() {
    let s = setup();
    assert_eq!(s.sim.board().peer.as_deref(), Some("Mi PC"));
    s.play_pc(1);
    s.sync();
    let board = s.sim.board();
    assert_eq!(board.progress, None, "it ended");
    assert_eq!(board.games[0].told, Told::Received);
    let steps = s.sim.inner().boards.clone();
    let steps: Vec<_> = steps.iter().filter_map(|b| b.progress).collect();
    assert_eq!(steps.last().unwrap().1, 150_001);

    // It is remembered after a restart, and the copy also after more checks.
    s.sync();
    let _again = start(&s.sim, "Switch");
    let board = s.sim.board();
    assert_eq!(board.games[0].told, Told::InSync);
    assert_eq!(board.games[0].moved.unwrap().0, Told::Received);
}

#[test]
fn only_what_the_pc_just_said_is_current() {
    let s = setup();
    assert!(s.sim.board().games[0].current);
    // What the card remembers is only history.
    let (running, _) = start(&s.sim, "Switch");
    assert!(!s.sim.board().games[0].current);
    s.sync();
    assert!(s.sim.board().games[0].current);

    // The same agent, and the save changes. The PC looks but says nothing.
    let mut client = Client::connect(running.addr, &s.pc, &s.key, "PC").unwrap();
    client.saves(&[GAME]).unwrap();
    client.tell(&GAME, Told::InSync).unwrap();
    assert!(s.sim.board().games[0].current);
    s.play_switch(3);
    client.saves(&[GAME]).unwrap();
    assert!(!s.sim.board().games[0].current, "the save is another one");
    client.tell(&GAME, Told::InSync).unwrap();
    client.saves(&[GAME]).unwrap();
    drop(client);
    drop(running.agent.lock().unwrap());
    assert!(!s.sim.board().games[0].current, "it left without an answer");
}

#[test]
fn an_unfinished_save_does_not_stay_on_the_card() {
    let s = setup();
    s.play_pc(1);
    s.sim.restart();
    s.sim.inner().cut_at = Some(60);
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.try_sync()));
    s.sim.restart();
    let staged = |s: &Setup| {
        let i = s.sim.inner();
        i.card.keys().filter(|p| p.contains("/incoming/")).count()
    };
    assert!(staged(&s) > 0, "the cut came at another moment");
    let _running = start(&s.sim, "Switch");
    assert_eq!(staged(&s), 0);
}

#[test]
fn received_saves_are_counted() {
    let s = setup();
    let (running, _) = start(&s.sim, "Switch");
    let received = || running.agent.lock().unwrap().console().take_received();
    let mut client = Client::connect(running.addr, &s.pc, &s.key, "PC").unwrap();
    client.saves(&[GAME]).unwrap();
    for told in [Told::Received, Told::InSync, Told::Sent, Told::Received] {
        client.tell(&GAME, told).unwrap();
    }
    drop(client);
    // The clock of the simulated console never moves.
    assert_eq!((received(), received()), (2, 0));
}

#[test]
fn a_game_that_is_off_is_not_shared() {
    let s = setup();
    let (running, _) = start(&s.sim, "Switch");
    let mut agent = running.agent.lock().unwrap();
    agent
        .console()
        .configure(|c| c.disabled.push(GAME.title))
        .unwrap();
    drop(agent);
    let (running, _) = start(&s.sim, "Switch");
    let mut client = Client::connect(running.addr, &s.pc, &s.key, "PC").unwrap();
    let saves = client.saves(&[GAME]).unwrap();
    assert_eq!((saves.saves, saves.off), (vec![], vec![GAME.title]));
}

const OTHER: SaveId = SaveId {
    title: 0x0100_0000_0000_2000,
    user: [2; 16],
};

fn games(s: &Setup) -> Vec<(SaveId, Told)> {
    let known = s.sim.board().games;
    known.iter().map(|k| (k.id, k.told)).collect()
}

#[test]
fn the_home_has_the_games_that_the_pc_keeps_in_sync() {
    let s = setup();
    let (running, _) = start(&s.sim, "Switch");
    let mut client = Client::connect(running.addr, &s.pc, &s.key, "PC").unwrap();
    client.saves(&[GAME, OTHER]).unwrap();
    let both = [(OTHER, Told::Unknown), (GAME, Told::InSync)];
    assert_eq!(games(&s), both);
    // The PC says it every few seconds, and the card does not have to know.
    let card = |s: &Setup| s.sim.inner().card["/config/SaveBridge/games"].clone();
    let before = (card(&s), s.sim.inner().operations);
    client.saves(&[GAME, OTHER]).unwrap();
    assert_eq!(
        (card(&s), s.sim.inner().operations - before.1),
        (before.0, 1)
    );
    drop(client);
    drop(running.agent.lock().unwrap());

    let (running, _) = start(&s.sim, "Switch");
    assert_eq!(games(&s), both);
    let mut client = Client::connect(running.addr, &s.pc, &s.key, "PC").unwrap();
    client.saves(&[OTHER]).unwrap();
    assert_eq!(games(&s), both[..1]);
}

#[test]
fn only_the_closed_game_is_outdated() {
    let s = setup();
    s.sim.set_save_of(OTHER, &[("x", b"x")]);
    let (running, _) = start(&s.sim, "Switch");
    let mut client = Client::connect(running.addr, &s.pc, &s.key, "PC").unwrap();
    client.saves(&[GAME, OTHER]).unwrap();
    for id in [GAME, OTHER] {
        client.tell(&id, Told::InSync).unwrap();
    }
    // Looking at one of them says nothing about the other one.
    client.stands(&OTHER).unwrap();
    drop(client);
    let mut agent = running.agent.lock().unwrap();
    let current = |s: &Setup| {
        let known = s.sim.board().games;
        known.iter().map(|k: &Known| k.current).collect::<Vec<_>>()
    };
    assert_eq!(current(&s), [true, true]);
    agent.console().outdate(GAME.title);
    assert_eq!(current(&s), [true, false]);
}

#[test]
fn only_the_closed_game_gets_another_number() {
    let mut salts = Salts::new(100);
    assert_eq!((salts.mix(1, 5), salts.mix(2, 5)), (105, 105));
    salts.renew(1, 200);
    salts.renew(1, u64::MAX);
    assert_eq!((salts.mix(1, 5), salts.mix(2, 5)), (4, 105));
}

/// What the console says that it received last.
fn token(s: &Setup) -> Option<[u8; 16]> {
    let (running, _) = start(&s.sim, "Switch");
    let mut client = Client::connect(running.addr, &s.pc, &s.key, "PC").unwrap();
    client.saves(&[GAME]).unwrap().saves[0].received
}

#[test]
fn a_received_save_is_remembered_after_a_restart() {
    let s = setup();
    assert_eq!(token(&s), None);
    s.play_pc(1);
    s.sync();
    let first = token(&s).unwrap();
    s.play_pc(2);
    s.sim.inner().room = Some(100_000);
    s.sync();
    s.sim.inner().room = None;
    assert_eq!(token(&s), Some(first), "nothing arrived");
    s.sync();
    assert_ne!(token(&s), Some(first));

    let (running, _) = start(&s.sim, "Switch");
    running.agent.lock().unwrap().forget_peer().unwrap();
    let mut agent = running.agent.lock().unwrap();
    let saves = savebridge_link::Console::saves(agent.console(), None).unwrap();
    assert_eq!(saves[0].received, None, "another PC did not send it");
}
