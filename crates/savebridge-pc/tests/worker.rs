mod common;

use std::{
    fs,
    io::Read,
    net::{SocketAddr, TcpListener},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use common::*;
use savebridge_link::{
    Agent, Channel, Identity, Request, Response, SaveId, Session,
    fake::{self, FakeSwitch, Served},
};
use savebridge_pc::{
    config::LinkProblem,
    emulator::{Emulator, Kind},
    worker::{Command, Event, GameView, Message, Notice, Options, Phase, Status, View, Worker},
};
use savebridge_sync::{Side, random};

struct Setup {
    t: Temp,
    switch: FakeSwitch,
    served: Served,
    on: Arc<AtomicBool>,
    emulator_open: Arc<AtomicBool>,
    notices: Arc<Mutex<Vec<Notice>>>,
    own: Identity,
    /// Another console that answers instead.
    other: Arc<Mutex<Option<SocketAddr>>>,
    every: Duration,
}

fn setup() -> Setup {
    let switch = FakeSwitch::new();
    let own = Identity::generate(random).unwrap();
    let agent = Agent::new(
        switch.clone(),
        Identity::from_private(*own.private()).unwrap(),
        "Switch".into(),
        None,
        Vec::new(),
        random,
    );
    Setup {
        t: Temp::new(),
        switch,
        served: fake::serve(agent),
        on: Arc::new(AtomicBool::new(true)),
        emulator_open: Arc::default(),
        notices: Arc::default(),
        own,
        other: Arc::default(),
        every: Duration::from_millis(30),
    }
}

impl Setup {
    fn start(&self) -> Worker {
        let addr = self.served.addr;
        let (on, on_too) = (self.on.clone(), self.on.clone());
        let open = self.emulator_open.clone();
        let notices = self.notices.clone();
        let (other, other_too) = (self.other.clone(), self.other.clone());
        let now = move |other: &Mutex<Option<SocketAddr>>| other.lock().unwrap().unwrap_or(addr);
        let options = Options {
            data: self.t.0.join("data"),
            appdata: Some(self.t.0.join("appdata")),
            find: Box::new(move |_| on.load(Ordering::SeqCst).then(|| now(&other))),
            discover: Box::new(move || {
                on_too
                    .load(Ordering::SeqCst)
                    .then(|| now(&other_too))
                    .into_iter()
                    .collect()
            }),
            emulator_open: Arc::new(move |e: &Emulator| {
                e.kind == Kind::Fritchii && open.load(Ordering::SeqCst)
            }),
            detect: Box::new(|_| None),
            every: self.every,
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
        set_emulator(&w, Kind::Fritchii, &emulator(&self.t.0));
        self.pair(&w);
        w.send(Command::SetGames(vec![game_link()]));
        wait(&w, |v| !v.games.is_empty());
        w
    }

    fn pc(&self) -> PathBuf {
        let saves = saves(&emulator(&self.t.0)).join(PROFILE);
        saves.join(format!("{EMULATOR_TITLE:016X}"))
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

fn set_emulator(w: &Worker, kind: Kind, folder: &Path) {
    let folder = folder.into();
    w.send(Command::SetEmulator { kind, folder });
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
    assert_eq!(v.games[0].moved.unwrap().0, Side::Pc);
    assert_eq!(s.on_pc(), b"0");
    s.play_pc(b"1");
    wait(&w, |v| {
        v.games[0].moved.is_some_and(|m| m.0 == Side::Switch)
    });
    assert_eq!(s.on_switch(), b"1");
    let game = || "Pokémon Pokopia".to_string();
    let expected = [Side::Pc, Side::Switch].map(|to| Notice::Moved { game: game(), to });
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
        let game = "Pokémon Pokopia".into();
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
    wait(&w, |v| {
        v.message == Some(Message::EmulatorOpen(Kind::Fritchii))
    });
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
    for kind in Kind::ALL {
        set_emulator(&w, kind, &s.t.0);
        wait(&w, |v| v.message == Some(Message::NotAnEmulator(kind)));
    }
    let mut other = game_link();
    other.user = [2; 16];
    w.send(Command::SetGames(vec![game_link(), other]));
    wait(&w, |v| v.message == Some(Message::Repeated));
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
    let v = wait(&w, |v| {
        v.message == Some(Message::EmulatorOpen(Kind::Fritchii))
    });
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

fn title(n: u64) -> u64 {
    0x0100_0000_0000_0000 + (n << 16)
}

fn id(n: u64) -> SaveId {
    SaveId {
        title: title(n),
        ..GAME
    }
}

fn game(v: &View, title: u64) -> &GameView {
    v.games.iter().find(|g| g.id.title == title).unwrap()
}

#[test]
fn each_game_waits_only_for_its_emulator() {
    let s = setup();
    s.switch.add_save(GAME, &[("save", b"0")]);
    s.switch.add_save(id(1), &[("save", b"pc")]);
    s.emulator_open.store(true, Ordering::SeqCst);
    let w = s.ready();
    set_emulator(&w, Kind::Eden, &eden(&s.t.0, &[title(1)]));
    w.send(Command::SetGames(vec![game_link(), eden_link(title(1))]));
    let v = wait(&w, |v| {
        v.games.len() == 2 && v.games[1].status == Status::InSync
    });
    assert_eq!(v.games[0].status, Status::EmulatorOpen);
    assert_eq!(v.config.last.unwrap().emulator, Kind::Eden);
}

/// Someone who moves to another emulator can keep the folder of the first.
#[test]
fn a_folder_of_two_emulators_waits_for_both() {
    let s = setup();
    s.switch.add_save(GAME, &[("save", b"0")]);
    let first = emulator(&s.t.0);
    let second = eden(&s.t.0, &[]);
    let nand = first.join("user/nand").to_str().unwrap().replace('\\', "/");
    fs::create_dir_all(second.join("user/config")).unwrap();
    let ini = format!("[Data%20Storage]\nsave_directory\\default=false\nsave_directory={nand}\n");
    fs::write(second.join("user/config/qt-config.ini"), ini).unwrap();
    s.emulator_open.store(true, Ordering::SeqCst);
    let w = s.ready();
    set_emulator(&w, Kind::Eden, &second);
    w.send(Command::SetGames(vec![eden_link(GAME.title)]));
    let v = wait(&w, |v| {
        v.games.len() == 1
            && v.games[0].emulator == Kind::Eden
            && !matches!(v.games[0].status, Status::Unknown)
    });
    assert_eq!(v.games[0].status, Status::EmulatorOpen);
    let save = saves(&first)
        .join(PROFILE)
        .join(format!("{:016X}", GAME.title));
    assert!(!save.exists());
    s.emulator_open.store(false, Ordering::SeqCst);
    status(&w, Status::InSync);
    assert_eq!(fs::read(save.join("save")).unwrap(), b"0");
}

/// Answers as version 0.1 does, to one connection.
fn old_console(s: &Setup, session: impl FnOnce(&Identity) -> Session + Send + 'static) {
    let own = Identity::from_private(*s.own.private()).unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    *s.other.lock().unwrap() = Some(listener.local_addr().unwrap());
    thread::spawn(move || {
        let mut io = listener.accept().unwrap().0;
        io.read_exact(&mut [0]).unwrap();
        let mut channel = Channel::accept(io, session(&own)).unwrap();
        channel.recv::<Request>().unwrap();
        let name = "Switch".into();
        channel.send(&Response::Hello { version: 1, name }).unwrap();
        let _ = channel.recv::<Request>();
    });
}

#[test]
fn an_old_console_asks_to_update() {
    const CODE: &str = "ABCDEFGHJKMNPQRS";
    let s = setup();
    let w = s.start();
    old_console(&s, |own| Session::pair(false, own, CODE, random).unwrap());
    w.send(Command::Pair {
        code: CODE.into(),
        address: None,
    });
    let v = wait(&w, |v| v.message.is_some());
    assert_eq!(v.message, Some(Message::Outdated));
    assert_eq!((v.phase, v.config.console), (Phase::Unpaired, None));

    *s.other.lock().unwrap() = None;
    s.pair(&w);
    let pc = s.served.agent().peer().unwrap();
    old_console(&s, move |own| {
        Session::sync(false, own, &pc, random).unwrap()
    });
    let v = wait(&w, |v| v.phase == Phase::Outdated);
    assert!(v.config.console.is_some(), "it is still linked");
    // As soon as it is updated, everything goes on.
    *s.other.lock().unwrap() = None;
    wait(&w, |v| v.phase == Phase::Connected);
}

#[test]
fn names_arrive_little_by_little() {
    let mut s = setup();
    s.every = Duration::from_secs(60);
    for n in 0..30 {
        s.switch.add_save(id(n), &[("save", b"0")]);
        if n > 0 {
            let icon = [&[0xff, 0xd8, 0xff][..], &[n as u8; 50_000]].concat();
            s.switch.name_game(title(n), &format!("Game {n}"), &icon);
        }
    }
    s.switch.name_user(GAME.user, "Ana");
    let mut w = s.start();
    s.pair(&w);
    assert_eq!(w.view().catalog, None, "nobody wants to see it yet");
    w.send(Command::Browse);
    w.send(Command::SetNotify(false));
    let v = wait(&w, |v| (1..30).all(|n| v.library.has(title(n))));
    assert!(!v.config.notify, "the order did not wait");
    let catalog = v.catalog.unwrap();
    assert_eq!((catalog.saves.len(), &*catalog.users[0].name), (30, "Ana"));
    assert_eq!(v.library.name(title(7)), "Game 7");
    let icon = fs::read(v.library.icon(title(7)).unwrap()).unwrap();
    assert_eq!((icon.len(), icon[3]), (50_003, 7));
    // One that was deleted has no name, and shows its number.
    assert_eq!(v.library.name(title(0)), format!("{:016X}", title(0)));
    assert_eq!(v.library.icon(title(0)), None);
    w.stop(Duration::from_secs(5));
    s.on.store(false, Ordering::SeqCst);
    let v = s.start().view();
    assert_eq!(v.library.name(title(29)), "Game 29");
    assert!(v.library.icon(title(29)).is_some());
}

/// Closing the window does not wait for hundreds of names, and keeps the ones
/// that arrived.
#[test]
fn names_do_not_hold_the_program() {
    let mut s = setup();
    s.every = Duration::from_secs(60);
    for n in 0..300 {
        s.switch.add_save(id(n), &[("save", b"0")]);
        s.switch.name_game(title(n), "Name", &vec![1; 100_000]);
    }
    let mut w = s.start();
    s.pair(&w);
    w.send(Command::Browse);
    let some = |v: &View| (0..300).filter(|n| v.library.has(title(*n))).count();
    wait(&w, |v| some(v) > 0);
    let start = Instant::now();
    w.stop(Duration::from_secs(10));
    assert!(start.elapsed() < Duration::from_secs(5));
    let before = some(&w.view());
    s.on.store(false, Ordering::SeqCst);
    assert_eq!(some(&s.start().view()), before);
}

#[test]
fn the_save_moves_to_the_new_path() {
    let s = setup();
    s.switch.add_save(id(1), &[("save", b"pc")]);
    let install = eden(&s.t.0, &[title(1)]);
    let w = s.start();
    set_emulator(&w, Kind::Eden, &install);
    s.pair(&w);
    w.send(Command::SetGames(vec![eden_link(title(1))]));
    wait(&w, |v| !v.games.is_empty());
    status(&w, Status::InSync);
    let reversed = "EFCDAB8967452301".repeat(2);
    let new = install.join("user/nand/user/save/account").join(reversed);
    let new = new.join(format!("{:016X}", title(1))).join("0");
    fs::create_dir_all(&new).unwrap();
    fs::write(new.join("save"), b"new").unwrap();
    // The old copy does not decide anything any more.
    wait(&w, asks);
    let old = saves(&install).join(PROFILE);
    let old = old.join(format!("{:016X}", title(1)));
    assert_eq!(fs::read(old.join("save")).unwrap(), b"pc");
    assert_eq!(s.switch.files(&id(1))["save"], b"pc");
}

#[test]
fn a_shared_save_stops_only_its_game() {
    let s = setup();
    s.switch.add_save(GAME, &[("save", b"0")]);
    s.switch.add_save(id(1), &[("save", b"1")]);
    let install = eden(&s.t.0, &[]);
    let real = s.t.0.join("ryujinx");
    fs::create_dir(&real).unwrap();
    let link = saves(&install).join(PROFILE);
    junction(&link.join(format!("{:016X}", title(1))), &real);
    let w = s.ready();
    set_emulator(&w, Kind::Eden, &install);
    w.send(Command::SetGames(vec![eden_link(title(1)), game_link()]));
    let v = wait(&w, |v| {
        v.games.len() == 2 && game(v, GAME.title).status == Status::InSync
    });
    let blocked = Status::Blocked(LinkProblem::Linked);
    assert_eq!(game(&v, title(1)).status, blocked);
    assert_eq!(fs::read_dir(&real).unwrap().count(), 0);
}

#[test]
fn an_error_of_the_pc_is_not_the_switch() {
    let s = setup();
    s.switch.add_save(GAME, &[("save", b"0")]);
    let w = s.ready();
    status(&w, Status::InSync);
    let folder = s.t.0.join("data/sync/transactions");
    fs::remove_dir_all(&folder).unwrap();
    fs::write(&folder, b"").unwrap();
    let v = wait(&w, |v| matches!(v.games[0].status, Status::Failed(_)));
    assert!(v.phase.is_live(), "{:?}", v.phase);
}

#[test]
fn the_set_aside_notice_waits_until_closed() {
    let s = setup();
    let mut w = s.ready();
    w.stop(Duration::from_secs(5));
    fs::write(s.t.0.join("data/set-aside"), b"").unwrap();
    let mut w = s.start();
    assert!(w.view().set_aside);
    w.send(Command::Pair {
        code: "short".into(),
        address: None,
    });
    wait(&w, |v| v.message == Some(Message::BadCode));
    w.send(Command::Dismiss);
    let v = wait(&w, |v| v.message.is_none());
    assert!(v.set_aside);
    w.stop(Duration::from_secs(5));
    let mut w = s.start();
    w.send(Command::DismissSetAside);
    wait(&w, |v| !v.set_aside);
    w.stop(Duration::from_secs(5));
    assert!(!s.start().view().set_aside);
}

#[test]
fn another_folder_keeps_the_games_that_are_there() {
    let s = setup();
    let w = s.start();
    let first = eden(&s.t.0, &[title(1), title(2)]);
    set_emulator(&w, Kind::Eden, &first);
    set_emulator(&w, Kind::Fritchii, &emulator(&s.t.0));
    let games = vec![game_link(), eden_link(title(1)), eden_link(title(2))];
    w.send(Command::SetGames(games));
    wait(&w, |v| v.games.len() == 3);
    let second = eden(&s.t.0.join("second"), &[title(2)]);
    set_emulator(&w, Kind::Eden, &second);
    let v = wait(&w, |v| v.games.len() == 2);
    assert_eq!(v.config.games, [game_link(), eden_link(title(2))]);
}

/// The program is somewhere, and its data in a place that nobody knows.
#[test]
fn the_missing_data_can_be_chosen() {
    let s = setup();
    let w = s.start();
    let program = s.t.0.join("program");
    fs::create_dir(&program).unwrap();
    fs::write(program.join("fritchii.exe"), b"").unwrap();
    set_emulator(&w, Kind::Fritchii, &program);
    let needs = Some(Message::NeedsData(Kind::Fritchii));
    wait(&w, |v| v.message == needs);
    let data = s.t.0.join("data of the emulator");
    fs::create_dir_all(data.join("nand")).unwrap();
    set_emulator(&w, Kind::Fritchii, &data);
    let wanted = Emulator {
        kind: Kind::Fritchii,
        program: Some(program),
        data: Some(data),
    };
    wait(&w, |v| v.config.emulators == [wanted.clone()]);
}

#[test]
fn a_game_turned_off_on_the_console_is_told() {
    let s = setup();
    s.switch.add_save(GAME, &[("save", b"0")]);
    let w = s.ready();
    status(&w, Status::InSync);
    s.served.agent().set_disabled(vec![GAME.title]);
    status(&w, Status::TurnedOff);
}
