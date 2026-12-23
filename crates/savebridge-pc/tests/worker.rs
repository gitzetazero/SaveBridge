mod common;

use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use common::*;
use savebridge_link::{
    Agent, Identity,
    fake::{self, FakeSwitch, Served},
};
use savebridge_pc::{
    fritchii,
    worker::{Command, Event, Message, Notice, Options, Phase, Status, View, Worker},
};
use savebridge_sync::{Side, random};

struct Setup {
    t: Temp,
    switch: FakeSwitch,
    served: Served,
    on: Arc<AtomicBool>,
    emulator_open: Arc<AtomicBool>,
    notices: Arc<Mutex<Vec<Notice>>>,
}

fn setup() -> Setup {
    let switch = FakeSwitch::new();
    let own = Identity::generate(random).unwrap();
    let agent = Agent::new(
        switch.clone(),
        own,
        "Switch".into(),
        None,
        vec![GAME.title],
        random,
    );
    Setup {
        t: Temp::new(),
        switch,
        served: fake::serve(agent),
        on: Arc::new(AtomicBool::new(true)),
        emulator_open: Arc::default(),
        notices: Arc::default(),
    }
}

impl Setup {
    fn start(&self) -> Worker {
        let addr = self.served.addr;
        let (on, on_too) = (self.on.clone(), self.on.clone());
        let open = self.emulator_open.clone();
        let notices = self.notices.clone();
        let options = Options {
            data: self.t.0.join("data"),
            find: Box::new(move |_| on.load(Ordering::SeqCst).then_some(addr)),
            discover: Box::new(move || {
                on_too
                    .load(Ordering::SeqCst)
                    .then_some(addr)
                    .into_iter()
                    .collect()
            }),
            emulator_open: Arc::new(move |_| open.load(Ordering::SeqCst)),
            detect: Box::new(|| None),
            every: Duration::from_millis(30),
            every_absent: Duration::from_millis(30),
        };
        let on_event = move |e| {
            if let Event::Notice(n) = e {
                notices.lock().unwrap().push(n);
            }
        };
        Worker::start(options, Box::new(on_event)).unwrap()
    }

    fn pair(&self, w: &Worker) {
        let code = self.served.agent().begin_pairing();
        w.send(Command::Pair {
            code,
            address: None,
        });
        wait(w, |v| v.phase == Phase::Connected);
    }

    /// Paired, with the game on.
    fn ready(&self) -> Worker {
        let w = self.start();
        w.send(Command::SetEmulator(emulator(&self.t.0)));
        self.pair(&w);
        w.send(Command::SetGames(vec![game_link()]));
        wait(&w, |v| !v.games.is_empty());
        w
    }

    fn pc(&self) -> PathBuf {
        fritchii::save_folder(&emulator(&self.t.0), PROFILE, EMULATOR_TITLE).unwrap()
    }

    fn play_pc(&self, data: &[u8]) {
        fs::create_dir_all(self.pc()).unwrap();
        fs::write(self.pc().join("save"), data).unwrap();
    }

    fn on_pc(&self) -> Vec<u8> {
        fs::read(self.pc().join("save")).unwrap()
    }

    fn on_switch(&self) -> Vec<u8> {
        self.switch.files(&GAME)["save"].clone()
    }
}

fn wait(w: &Worker, done: impl Fn(&View) -> bool) -> View {
    let end = Instant::now() + Duration::from_secs(10);
    loop {
        let view = w.view();
        if done(&view) {
            return view;
        }
        assert!(Instant::now() < end, "{view:#?}");
        thread::sleep(Duration::from_millis(5));
    }
}

fn status(w: &Worker, wanted: Status) -> View {
    wait(w, |v| v.games[0].status == wanted)
}

fn asks(v: &View) -> bool {
    matches!(v.games[0].status, Status::Ask { .. })
}

#[test]
fn pairs_and_remembers_the_console() {
    let s = setup();
    let mut w = s.start();
    assert_eq!(w.view().phase, Phase::Unpaired);
    let code = s.served.agent().begin_pairing().to_lowercase();
    let code = format!(" {}-{} {}", &code[..4], &code[4..9], &code[9..]);
    w.send(Command::Pair {
        code,
        address: None,
    });
    let v = wait(&w, |v| v.phase == Phase::Connected);
    assert_eq!(v.message, Some(Message::Paired("Switch".into())));
    w.stop(Duration::from_secs(5));
    let w = s.start();
    let v = wait(&w, |v| v.phase == Phase::Connected);
    assert_eq!(v.config.console.unwrap().name, "Switch");
}

#[test]
fn a_wrong_code_pairs_nothing() {
    let s = setup();
    let w = s.start();
    let pair = |code: &str| {
        w.send(Command::Pair {
            code: code.into(),
            address: None,
        });
    };
    pair("short");
    wait(&w, |v| v.message == Some(Message::BadCode));
    s.served.agent().begin_pairing();
    pair("0000000000000000");
    wait(&w, |v| v.message == Some(Message::WrongCode));
    s.on.store(false, Ordering::SeqCst);
    pair("0000000000000000");
    let v = wait(&w, |v| v.message == Some(Message::NoConsole));
    assert_eq!(v.phase, Phase::Unpaired);
    assert_eq!(v.config.console, None);
    assert_eq!(s.served.agent().peer(), None);
}

#[test]
fn progress_travels_both_ways() {
    let s = setup();
    s.switch.add_save(GAME, &[("save", b"0")]);
    let w = s.ready();
    let v = status(&w, Status::InSync);
    assert_eq!(v.available, [GAME]);
    assert_eq!(v.games[0].moved.unwrap().0, Side::Pc);
    assert_eq!(s.on_pc(), b"0");
    s.play_pc(b"1");
    wait(&w, |v| {
        v.games[0].moved.is_some_and(|m| m.0 == Side::Switch)
    });
    assert_eq!(s.on_switch(), b"1");
    let game = "Pokémon Pokopia";
    let expected = [Side::Pc, Side::Switch].map(|to| Notice::Moved { game, to });
    assert_eq!(*s.notices.lock().unwrap(), expected);
}

#[test]
fn asks_once_and_obeys() {
    for keep in [Side::Pc, Side::Switch] {
        let s = setup();
        s.switch.add_save(GAME, &[("save", b"switch")]);
        s.play_pc(b"pc");
        let w = s.ready();
        let v = wait(&w, asks);
        // Several more checks do not repeat the notice or touch a save.
        thread::sleep(Duration::from_millis(300));
        let notices = s.notices.lock().unwrap().clone();
        let game = "Pokémon Pokopia";
        assert_eq!(notices, [Notice::Ask { game }]);
        assert_eq!((s.on_pc(), s.on_switch()), (b"pc".into(), b"switch".into()));
        let Status::Ask {
            choice_for: (switch, pc),
            pc_at,
            switch_at,
        } = v.games[0].status.clone()
        else {
            unreachable!()
        };
        assert!(pc_at.is_some() && switch_at.is_some());
        let choice = if keep == Side::Pc { pc } else { switch };
        assert_eq!(choice.keep, keep);
        w.send(Command::Choose { id: GAME, choice });
        let v = status(&w, Status::InSync);
        let kept: &[u8] = if keep == Side::Pc { b"pc" } else { b"switch" };
        assert_eq!((s.on_pc(), s.on_switch()), (kept.into(), kept.into()));
        let discarded: Vec<_> = v.games[0].versions.iter().filter(|v| v.discarded).collect();
        assert_eq!(discarded.len(), 1);
        assert_ne!(discarded[0].side, keep);
    }
}

#[test]
fn restores_a_version_on_both_sides() {
    let s = setup();
    s.switch.add_save(GAME, &[("save", b"0")]);
    let w = s.ready();
    status(&w, Status::InSync);
    s.play_pc(b"1");
    let v = wait(&w, |v| !v.games[0].versions.is_empty());
    let version = v.games[0].versions[0].clone();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap();
    let age = now.as_secs() as i64 - version.at.unwrap();
    assert!((0..60).contains(&age), "{age}");
    let restore = || {
        w.send(Command::Restore {
            id: GAME,
            version: version.path.clone(),
        });
    };
    s.emulator_open.store(true, Ordering::SeqCst);
    restore();
    wait(&w, |v| v.message == Some(Message::EmulatorOpen));
    status(&w, Status::EmulatorOpen);
    assert_eq!(s.on_pc(), b"1");
    s.emulator_open.store(false, Ordering::SeqCst);
    restore();
    wait(&w, |v| v.message == Some(Message::Restored));
    status(&w, Status::InSync);
    assert_eq!((s.on_pc(), s.on_switch()), (b"0".into(), b"0".into()));
}

#[test]
fn an_absent_console_keeps_the_last_result() {
    let s = setup();
    s.switch.add_save(GAME, &[("save", b"0")]);
    let w = s.ready();
    status(&w, Status::InSync);
    s.on.store(false, Ordering::SeqCst);
    let v = wait(&w, |v| v.phase == Phase::Absent);
    assert_eq!(v.games[0].status, Status::InSync);
    assert!(v.games[0].checked.is_some());
    s.on.store(true, Ordering::SeqCst);
    wait(&w, |v| v.phase == Phase::Connected);
}

#[test]
fn a_console_paired_elsewhere_is_reported() {
    let s = setup();
    let w = s.ready();
    s.served.agent().forget_peer().unwrap();
    wait(&w, |v| v.phase == Phase::NoAnswer);
}

#[test]
fn forgetting_the_console_keeps_the_saves() {
    let s = setup();
    s.switch.add_save(GAME, &[("save", b"0")]);
    let w = s.ready();
    status(&w, Status::InSync);
    w.send(Command::Forget);
    let v = wait(&w, |v| v.phase == Phase::Unpaired);
    assert_eq!(v.config.console, None);
    assert_eq!(s.on_pc(), b"0");
    // Pairing it again needs no question.
    s.play_pc(b"1");
    s.pair(&w);
    wait(&w, |v| {
        v.games[0].moved.is_some_and(|m| m.0 == Side::Switch)
    });
    assert_eq!(s.on_switch(), b"1");
}

#[test]
fn bad_settings_change_nothing() {
    let s = setup();
    let w = s.ready();
    let before = w.view().config;
    w.send(Command::SetEmulator(s.t.0.clone()));
    wait(&w, |v| v.message == Some(Message::NotAnEmulator));
    let mut other = game_link();
    other.user = [2; 16];
    w.send(Command::SetGames(vec![game_link(), other]));
    wait(&w, |v| matches!(v.message, Some(Message::Error(_))));
    assert_eq!(w.view().config, before);
    w.send(Command::Dismiss);
    wait(&w, |v| v.message.is_none());
}

#[test]
fn a_damaged_file_is_told() {
    let s = setup();
    let mut w = s.ready();
    w.stop(Duration::from_secs(5));
    fs::write(s.t.0.join("data/identity.json"), b"x").unwrap();
    let mut w = s.start();
    let v = w.view();
    assert_eq!(
        (v.phase, v.message),
        (Phase::Unpaired, Some(Message::KeyLost))
    );
    assert_eq!(v.config.games, [game_link()]);
    w.stop(Duration::from_secs(5));
    fs::write(s.t.0.join("data/config.json"), b"x").unwrap();
    assert_eq!(s.start().view().message, Some(Message::ConfigDamaged));
}

#[test]
fn a_returning_console_is_not_up_to_date_yet() {
    let s = setup();
    s.play_pc(b"0");
    s.switch.add_save(GAME, &[("save", b"0")]);
    let w = Arc::new(s.ready());
    status(&w, Status::InSync);
    s.on.store(false, Ordering::SeqCst);
    wait(&w, |v| v.phase == Phase::Absent);
    s.switch.play(&GAME, "save", b"1");
    let seen = Arc::new(Mutex::new(None));
    let (worker, view) = (w.clone(), seen.clone());
    s.switch.after_listing(0, move |_| {
        *view.lock().unwrap() = Some(worker.view().phase)
    });
    s.on.store(true, Ordering::SeqCst);
    wait(&w, |v| v.phase == Phase::Connected);
    let seen = seen.lock().unwrap().unwrap();
    assert_eq!(format!("{seen:?}"), "Comparing");
}

#[test]
fn a_locked_state_is_tried_again() {
    let s = setup();
    s.play_pc(b"0");
    s.switch.add_save(GAME, &[("save", b"0")]);
    let state = s.t.0.join("data/sync/state.json");
    fs::create_dir_all(state.parent().unwrap()).unwrap();
    fs::write(&state, br#"{"version":99,"games":{}}"#).unwrap();
    let w = s.ready();
    wait(&w, |v| matches!(v.games[0].status, Status::Failed(_)));
    fs::remove_file(state).unwrap();
    status(&w, Status::InSync);
}

#[test]
fn a_restore_that_did_nothing_keeps_the_question() {
    let s = setup();
    s.play_pc(b"0");
    s.switch.add_save(GAME, &[("save", b"0")]);
    let w = s.ready();
    status(&w, Status::InSync);
    s.play_pc(b"1");
    wait(&w, |v| !v.games[0].versions.is_empty());
    s.on.store(false, Ordering::SeqCst);
    wait(&w, |v| v.phase == Phase::Absent);
    s.play_pc(b"2");
    s.switch.play(&GAME, "save", b"3");
    s.on.store(true, Ordering::SeqCst);
    let v = wait(&w, asks);
    s.on.store(false, Ordering::SeqCst);
    wait(&w, |v| v.phase == Phase::Absent);
    s.emulator_open.store(true, Ordering::SeqCst);
    let version = v.games[0].versions[0].path.clone();
    w.send(Command::Restore { id: GAME, version });
    let v = wait(&w, |v| v.message == Some(Message::EmulatorOpen));
    assert!(asks(&v), "{v:#?}");
}

#[test]
fn a_new_profile_shows_nothing_old() {
    let s = setup();
    s.play_pc(b"0");
    s.switch.add_save(GAME, &[("save", b"0")]);
    let w = s.ready();
    status(&w, Status::InSync);
    s.on.store(false, Ordering::SeqCst);
    wait(&w, |v| v.phase == Phase::Absent);
    let mut game = game_link();
    game.profile = "F".repeat(32);
    w.send(Command::SetGames(vec![game.clone()]));
    let v = wait(&w, |v| v.config.games[0] == game);
    wait(&w, |v| v.games[0].status == Status::Unknown);
    drop(v);
}

#[test]
fn a_console_that_cannot_be_remembered_is_not_searched() {
    let s = setup();
    let w = s.start();
    fs::create_dir(s.t.0.join("data/config.json")).unwrap();
    let code = s.served.agent().begin_pairing();
    w.send(Command::Pair {
        code,
        address: None,
    });
    let v = wait(&w, |v| matches!(v.message, Some(Message::Error(_))));
    assert_eq!(v.phase, Phase::Unpaired);
}

#[test]
fn forgetting_clears_the_message() {
    let s = setup();
    let w = s.start();
    s.pair(&w);
    assert!(matches!(w.view().message, Some(Message::Paired(_))));
    w.send(Command::Forget);
    let v = wait(&w, |v| v.phase == Phase::Unpaired);
    assert_eq!(v.message, None);
}
