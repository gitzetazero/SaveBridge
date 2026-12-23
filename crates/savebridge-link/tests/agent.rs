mod common;

use std::net::TcpStream;

use common::{identity, rng};
use savebridge_link::{
    Agent, Channel, FileMeta, Fingerprint, Identity, Key, LinkError, Listing, MAX_FILES, MAX_ICON,
    Mode, Refusal, Request, Response, SaveId, SaveInfo, Session, Told, VERSION, fake,
    fake::{FakeSwitch, ReplaceFault, Served},
    fits,
};

const GAME: SaveId = SaveId {
    title: 0x0100_0000_0000_1000,
    user: [1; 16],
};
const OTHER: SaveId = SaveId {
    title: 0x0100_0000_0000_2000,
    user: [1; 16],
};

const TOKEN: [u8; 16] = [5; 16];

struct Setup {
    pc: Identity,
    switch: FakeSwitch,
    served: Served,
    key: Key,
}

/// A console paired with `pc` that has two games and shares one of them.
fn setup() -> Setup {
    let (pc, own) = (identity(), identity());
    let key = *own.public();
    let switch = FakeSwitch::new();
    switch.add_save(GAME, &[("a", b"old"), ("sub/b", b"")]);
    switch.add_save(OTHER, &[("x", b"x")]);
    let agent = Agent::new(
        switch.clone(),
        own,
        "Switch".into(),
        Some(*pc.public()),
        vec![OTHER.title],
        rng,
    );
    Setup {
        pc,
        switch,
        served: fake::serve(agent),
        key,
    }
}

fn hello(c: &mut Channel<TcpStream>) -> Result<(), LinkError> {
    c.send(&Request::Hello {
        version: VERSION,
        name: "PC".into(),
    })?;
    match c.recv()? {
        Response::Hello { version, name } => {
            assert_eq!((version, name.as_str()), (VERSION, "Switch"));
            Ok(())
        }
        other => panic!("{other:?}"),
    }
}

impl Setup {
    fn pair(&self, pc: &Identity, code: &str) -> Result<Key, LinkError> {
        let session = Session::pair(true, pc, code, rng)?;
        let mut c = Channel::connect(self.served.dial(), Mode::Pair, session)?;
        hello(&mut c)?;
        Ok(c.peer())
    }

    fn connect_as(&self, pc: &Identity) -> Result<Channel<TcpStream>, LinkError> {
        let session = Session::sync(true, pc, &self.key, rng)?;
        let mut c = Channel::connect(self.served.dial(), Mode::Sync, session)?;
        hello(&mut c)?;
        Ok(c)
    }

    fn connect(&self) -> Channel<TcpStream> {
        self.connect_as(&self.pc).unwrap()
    }

    fn known_peer(&self) -> Option<Key> {
        self.served.agent().peer()
    }

    fn fingerprint(&self) -> Option<Fingerprint> {
        let files = self.switch.files(&GAME);
        listing(
            &files
                .iter()
                .map(|(p, d)| (p.as_str(), &d[..]))
                .collect::<Vec<_>>(),
        )
        .fingerprint()
    }
}

fn listing(files: &[(&str, &[u8])]) -> Listing {
    Listing {
        dirs: Vec::new(),
        files: files.iter().map(|(p, d)| FileMeta::new(p, d)).collect(),
    }
}

fn ask(c: &mut Channel<TcpStream>, r: Request) -> Response {
    c.send(&r).unwrap();
    c.recv().unwrap()
}

fn begin(
    c: &mut Channel<TcpStream>,
    id: SaveId,
    expected: Option<Fingerprint>,
    new: Listing,
) -> Response {
    let token = TOKEN;
    ask(
        c,
        Request::Replace {
            id,
            expected,
            new,
            token,
        },
    )
}

fn replace(
    c: &mut Channel<TcpStream>,
    expected: Option<Fingerprint>,
    files: &[(&str, &[u8])],
) -> Response {
    match begin(c, GAME, expected, listing(files)) {
        Response::Ready => {}
        other => return other,
    }
    for (_, data) in files {
        c.send_data(data).unwrap();
    }
    ask(c, Request::Commit)
}

#[test]
fn pairs_once() {
    let s = setup();
    let (first, second) = (identity(), identity());
    let code = s.served.agent().begin_pairing();
    assert_eq!(s.pair(&first, &code).unwrap(), s.key);
    assert_eq!(s.known_peer(), Some(*first.public()));
    assert_eq!(s.switch.saved_peer(), Some(*first.public()));
    assert!(s.pair(&second, &code).is_err());
    assert_eq!(s.known_peer(), Some(*first.public()));
}

#[test]
fn wrong_code_uses_up_the_attempt() {
    let s = setup();
    let code = s.served.agent().begin_pairing();
    let wrong = if code.starts_with('0') { "1" } else { "0" }.to_owned() + &code[1..];
    assert!(s.pair(&identity(), &wrong).is_err());
    assert!(s.pair(&identity(), &code).is_err());
    assert_eq!(s.known_peer(), Some(*s.pc.public()));
}

#[test]
fn code_expires() {
    let s = setup();
    let code = s.served.agent().begin_pairing();
    assert_eq!(s.served.agent().pairing_left_ms(), Some(120_000));
    s.switch.advance_ms(119_999);
    assert_eq!(s.served.agent().pairing_left_ms(), Some(1));
    s.pair(&identity(), &code).unwrap();

    let code = s.served.agent().begin_pairing();
    s.switch.advance_ms(120_000);
    assert_eq!(s.served.agent().pairing_left_ms(), None);
    assert!(s.pair(&identity(), &code).is_err());
}

#[test]
fn pairing_needs_begin_pairing() {
    let s = setup();
    assert!(s.pair(&identity(), "0000000000000000").is_err());
}

#[test]
fn new_pairing_replaces_the_old_pc() {
    let s = setup();
    let new = identity();
    let code = s.served.agent().begin_pairing();
    s.pair(&new, &code).unwrap();
    assert!(s.connect_as(&s.pc).is_err());
    assert!(s.connect_as(&new).is_ok());
    s.served.agent().forget_peer().unwrap();
    assert!(s.connect_as(&new).is_err());
    assert_eq!(s.switch.saved_peer(), None);
}

#[test]
fn unknown_pc_is_rejected_and_the_known_one_still_connects() {
    let s = setup();
    assert!(s.connect_as(&identity()).is_err());
    assert_eq!(
        ask(&mut s.connect(), Request::Commit),
        refused(Refusal::BadData)
    );
}

fn refused(r: Refusal) -> Response {
    Response::Refused(r)
}

#[test]
fn garbage_does_not_stop_the_agent() {
    let s = setup();
    for first in [0xff, b'S', b'P'] {
        let mut data = [0xff; 64];
        data[0] = first;
        std::io::Write::write_all(&mut s.served.dial(), &data).unwrap();
        drop(s.connect());
    }
}

fn no_game() -> Response {
    let name = String::new();
    Response::Game { name, icon: 0 }
}

fn ids(saves: &[SaveInfo]) -> Vec<SaveId> {
    saves.iter().map(|s| s.id).collect()
}

/// Turned off by nobody, but the PC does not use it.
const THIRD: SaveId = SaveId {
    title: 0x0100_0000_0000_3000,
    user: [1; 16],
};

#[test]
fn lists_the_active_games_and_says_which_are_off() {
    let s = setup();
    let second = SaveId {
        user: [2; 16],
        ..GAME
    };
    s.switch.add_save(THIRD, &[("x", b"x")]);
    s.switch.add_save(second, &[("x", b"x")]);
    let active = vec![OTHER, GAME];
    let list = Request::List {
        active: active.clone(),
    };
    let Response::Saves { saves, off } = ask(&mut s.connect(), list) else {
        panic!()
    };
    // Another user's save tells apart a game without saves.
    assert_eq!(ids(&saves), [GAME, second]);
    assert_eq!(off, [OTHER.title]);
    assert_eq!(s.switch.active(), active);
}

#[test]
fn the_catalog_has_every_save_and_user() {
    let s = setup();
    s.switch.add_save(THIRD, &[("x", b"x")]);
    s.switch.name_user([1; 16], "Ana");
    s.switch.set_limits(THIRD, 10, 20);
    let Response::Catalog { users, saves } = ask(&mut s.connect(), Request::Catalog) else {
        panic!()
    };
    assert_eq!(ids(&saves), [GAME, OTHER, THIRD]);
    assert_eq!((saves[2].capacity, saves[2].journal), (10, 20));
    assert_eq!(users[0].name, "Ana");
    assert!(s.switch.active().is_empty());
}

fn game(c: &mut Channel<TcpStream>, title: u64) -> (String, Vec<u8>) {
    let Response::Game { name, icon } = ask(c, Request::Game(title)) else {
        panic!()
    };
    let mut got = Vec::new();
    c.recv_data(icon.into(), &mut |d| {
        got.extend_from_slice(d);
        Ok(())
    })
    .unwrap();
    (name, got)
}

#[test]
fn a_game_has_name_and_picture() {
    let s = setup();
    let icon: Vec<u8> = (0..100_000).map(|i| (i % 251) as u8).collect();
    s.switch.name_game(1, "Años", &icon);
    s.switch.name_game(2, "Grande", &vec![1; MAX_ICON + 1]);
    s.switch.name_game(3, "Justo", &vec![1; MAX_ICON]);
    let mut c = s.connect();
    assert_eq!(game(&mut c, 1), ("Años".into(), icon));
    assert_eq!(game(&mut c, 2), ("Grande".into(), Vec::new()));
    assert_eq!(game(&mut c, 3).1.len(), MAX_ICON);
    assert_eq!(game(&mut c, 4), (String::new(), Vec::new()));
}

#[test]
fn tells_which_save_is_there_without_sending_it() {
    let s = setup();
    let mut c = s.connect();
    let Response::Stands { fingerprint, .. } = ask(&mut c, Request::Stands(GAME)) else {
        panic!()
    };
    assert_eq!(fingerprint, s.fingerprint());
    assert_eq!(s.switch.reads(), 0);
    let off = ask(&mut c, Request::Stands(OTHER));
    assert_eq!(off, refused(Refusal::NotEnabled));
    s.switch.set_open(GAME.title, true);
    let open = ask(&mut c, Request::Stands(GAME));
    assert_eq!(open, refused(Refusal::GameOpen));
}

#[test]
fn a_game_that_opens_while_it_is_checked_has_no_answer() {
    let s = setup();
    s.switch.after_listing(0, |s| s.set_open(GAME.title, true));
    let r = ask(&mut s.connect(), Request::Stands(GAME));
    assert_eq!(r, refused(Refusal::GameOpen));
}

/// The token of the last replacement, as the PC sees it.
fn received(s: &Setup) -> Option<[u8; 16]> {
    let active = vec![GAME];
    match ask(&mut s.connect(), Request::List { active }) {
        Response::Saves { saves, .. } => saves[0].received,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_replacement_is_remembered_only_if_it_was_made() {
    let s = setup();
    assert_eq!(received(&s), None);
    s.switch.fail_replace(ReplaceFault::BeforeCommit);
    replace(&mut s.connect(), s.fingerprint(), &[("a", b"new")]);
    assert_eq!(received(&s), None);
    s.switch.fail_replace(ReplaceFault::AfterCommit);
    let r = replace(&mut s.connect(), s.fingerprint(), &[("a", b"new")]);
    assert_eq!(r, refused(Refusal::Storage(2)));
    assert_eq!(received(&s), Some(TOKEN));
    s.switch.play(&GAME, "a", b"more");
    assert_eq!(received(&s), Some(TOKEN));
}

#[test]
fn another_version_is_told_apart() {
    let s = setup();
    let new = identity();
    let greet = |mode, session| {
        let mut c = Channel::connect(s.served.dial(), mode, session).unwrap();
        let hello = Request::Hello {
            version: 1,
            name: "PC".into(),
        };
        let Response::Hello { version, .. } = ask(&mut c, hello) else {
            panic!()
        };
        assert_eq!(version, VERSION);
        // Nothing else is attended.
        let _ = c.send(&Request::Catalog);
        assert!(c.recv::<Response>().is_err());
    };
    greet(Mode::Sync, Session::sync(true, &s.pc, &s.key, rng).unwrap());
    assert!(s.switch.outdated());
    drop(s.connect());
    assert!(!s.switch.outdated());
    let code = s.served.agent().begin_pairing();
    greet(Mode::Pair, Session::pair(true, &new, &code, rng).unwrap());
    assert!(s.switch.outdated());
    assert_eq!(s.known_peer(), Some(*s.pc.public()));
}

#[test]
fn a_game_turned_off_cannot_be_read_or_replaced() {
    let s = setup();
    let mut c = s.connect();
    assert_eq!(
        ask(&mut c, Request::Read(OTHER)),
        refused(Refusal::NotEnabled)
    );
    let r = begin(&mut c, OTHER, None, listing(&[("x", b"y")]));
    assert_eq!(r, refused(Refusal::NotEnabled));
    let unknown = SaveId {
        user: [9; 16],
        ..GAME
    };
    let r = ask(&mut c, Request::Read(unknown));
    assert_eq!(r, refused(Refusal::UnknownSave));
}

#[test]
fn reads_a_save() {
    let s = setup();
    let big: Vec<u8> = (0..200_000).map(|i| (i % 251) as u8).collect();
    s.switch.add_save(
        GAME,
        &[("a", b"old"), ("big", &big), (".nx_save_meta.bin", b"m")],
    );
    let mut c = s.connect();
    let Response::Listing { commit, listing } = ask(&mut c, Request::Read(GAME)) else {
        panic!()
    };
    let names: Vec<_> = listing.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(names, ["a", "big"]);
    for f in &listing.files {
        let mut got = Vec::new();
        c.recv_data(f.size, &mut |d| {
            got.extend_from_slice(d);
            Ok(())
        })
        .unwrap();
        assert_eq!(&FileMeta::new(&f.path, &got), f);
    }
    assert_eq!(c.recv::<Response>().unwrap(), Response::ReadDone { commit });
}

#[test]
fn listing_too_long_to_send_is_refused() {
    let s = setup();
    let names: Vec<String> = (0..1_500).map(|i| format!("{i:0>200}")).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
    s.switch.add_save(GAME, &files);
    let mut c = s.connect();
    assert_eq!(ask(&mut c, Request::Read(GAME)), refused(Refusal::TooBig));
    assert_eq!(ask(&mut c, Request::Game(1)), no_game());
}

#[test]
fn too_many_files_are_refused() {
    let s = setup();
    let names: Vec<String> = (0..=MAX_FILES).map(|i| i.to_string()).collect();
    let files: Vec<(&str, &[u8])> = names.iter().map(|n| (n.as_str(), &b""[..])).collect();
    s.switch.add_save(GAME, &files);
    let r = ask(&mut s.connect(), Request::Read(GAME));
    assert_eq!(r, refused(Refusal::TooBig));
}

#[test]
fn replaces_a_save() {
    let s = setup();
    let new: &[(&str, &[u8])] = &[("c", b"new"), ("empty", b""), ("deep/er/d", b"2")];
    let r = replace(&mut s.connect(), s.fingerprint(), new);
    let Response::Replaced { fingerprint, .. } = r else {
        panic!("{r:?}")
    };
    assert_eq!(Some(fingerprint), listing(new).fingerprint());
    assert_eq!(Some(fingerprint), s.fingerprint());
    assert_eq!(s.switch.files(&GAME).len(), 3);
}

#[test]
fn replaces_an_empty_save() {
    let s = setup();
    s.switch.add_save(GAME, &[]);
    let r = replace(&mut s.connect(), None, &[("a", b"1")]);
    assert!(matches!(r, Response::Replaced { .. }), "{r:?}");
}

#[test]
fn empty_save_never_replaces() {
    let s = setup();
    let before = s.fingerprint();
    let r = replace(&mut s.connect(), before, &[]);
    assert_eq!(r, refused(Refusal::BadData));
    assert_eq!(s.fingerprint(), before);
}

#[test]
fn game_open_refuses_read_and_replace() {
    let s = setup();
    let before = s.fingerprint();
    let mut c = s.connect();
    s.switch.set_open(GAME.title, true);
    assert_eq!(ask(&mut c, Request::Read(GAME)), refused(Refusal::GameOpen));
    let r = replace(&mut c, before, &[("a", b"new")]);
    assert_eq!(r, refused(Refusal::GameOpen));
    assert_eq!(s.fingerprint(), before);
    // The connection is still good once the game closes.
    s.switch.set_open(GAME.title, false);
    let r = replace(&mut c, before, &[("a", b"new")]);
    assert!(matches!(r, Response::Replaced { .. }), "{r:?}");
}

#[test]
fn game_opened_while_sending_is_not_replaced() {
    let s = setup();
    let before = s.fingerprint();
    let mut c = s.connect();
    let new = listing(&[("a", b"new")]);
    assert_eq!(begin(&mut c, GAME, before, new), Response::Ready);
    c.send_data(b"new").unwrap();
    s.switch.set_open(GAME.title, true);
    assert_eq!(ask(&mut c, Request::Commit), refused(Refusal::GameOpen));
    assert_eq!(s.fingerprint(), before);
}

#[test]
fn game_opened_while_checking_is_not_replaced() {
    let s = setup();
    let before = s.fingerprint();
    s.switch.after_listing(0, |c| c.set_open(GAME.title, true));
    let r = replace(&mut s.connect(), before, &[("a", b"new")]);
    assert_eq!(r, refused(Refusal::GameOpen));
    assert_eq!(s.fingerprint(), before);
}

#[test]
fn saving_after_the_replace_is_noticed() {
    let s = setup();
    s.switch.after_listing(1, |c| c.play(&GAME, "a", b"later"));
    let mut c = s.connect();
    let Response::Replaced { commit, .. } = replace(&mut c, s.fingerprint(), &[("a", b"new")])
    else {
        panic!()
    };
    let active = vec![GAME];
    let Response::Saves { saves, .. } = ask(&mut c, Request::List { active }) else {
        panic!()
    };
    assert_ne!(saves[0].commit, commit);
}

#[test]
fn local_files_do_not_change_the_result() {
    let s = setup();
    s.switch
        .add_save(GAME, &[("a", b"old"), (".nx_save_meta.bin", b"m")]);
    let before = listing(&[("a", b"old")]).fingerprint();
    let r = replace(&mut s.connect(), before, &[("a", b"new")]);
    let Response::Replaced { fingerprint, .. } = r else {
        panic!("{r:?}")
    };
    assert_eq!(Some(fingerprint), listing(&[("a", b"new")]).fingerprint());
    assert_eq!(s.switch.files(&GAME)[".nx_save_meta.bin"], b"m");
}

#[test]
fn changed_save_is_not_replaced() {
    let s = setup();
    let seen = s.fingerprint();
    s.switch.play(&GAME, "a", b"progress");
    let r = replace(&mut s.connect(), seen, &[("a", b"new")]);
    assert_eq!(r, refused(Refusal::Changed));
    assert_eq!(s.switch.files(&GAME)["a"], b"progress");
}

#[test]
fn altered_file_is_not_written() {
    let s = setup();
    let before = s.fingerprint();
    let mut c = s.connect();
    let r = begin(&mut c, GAME, before, listing(&[("a", b"new")]));
    assert_eq!(r, Response::Ready);
    c.send_data(b"bad").unwrap();
    assert_eq!(ask(&mut c, Request::Commit), refused(Refusal::BadData));
    assert_eq!(s.fingerprint(), before);
}

#[test]
fn bad_paths_are_refused() {
    let s = setup();
    let before = s.fingerprint();
    let mut c = s.connect();
    let long = "x".repeat(300);
    for bad in [
        "", "/a", "a/", "a//b", "../a", "a/./b", "a\\b", "a:b", "a\0", &long,
    ] {
        let r = begin(&mut c, GAME, before, listing(&[(bad, b"1")]));
        assert_eq!(r, refused(Refusal::BadData), "{bad:?}");
    }
    for twice in [["a", "a"], ["a", "a/b"]] {
        let l = listing(&twice.map(|p| (p, &b"1"[..])));
        let r = begin(&mut c, GAME, before, l);
        assert_eq!(r, refused(Refusal::BadData), "{twice:?}");
    }
    let mut l = listing(&[("a", b"1")]);
    l.dirs = vec!["../d".into()];
    assert_eq!(begin(&mut c, GAME, before, l), refused(Refusal::BadData));
}

#[test]
fn too_big_is_refused_before_sending() {
    let s = setup();
    let mut l = listing(&[("a", b"1")]);
    l.files[0].size = u64::MAX;
    let r = begin(&mut s.connect(), GAME, s.fingerprint(), l);
    assert_eq!(r, refused(Refusal::TooBig));
}

#[test]
fn full_card_is_reported_and_the_connection_survives() {
    let s = setup();
    let before = s.fingerprint();
    let mut c = s.connect();
    s.switch.fail_stage(true);
    let r = replace(&mut c, before, &[("a", &[7; 100_000]), ("b", b"2")]);
    assert_eq!(r, refused(Refusal::Storage(1)));
    s.switch.fail_stage(false);
    let r = replace(&mut c, before, &[("a", b"new")]);
    assert!(matches!(r, Response::Replaced { .. }), "{r:?}");
}

#[test]
fn fits_counts_blocks() {
    const BLOCK: u64 = 16 * 1024;
    let info = |capacity, journal| SaveInfo {
        id: GAME,
        commit: 0,
        capacity,
        journal,
        received: None,
    };
    // Two files of one and two blocks plus one each, one folder, 64 in reserve.
    let mut l = listing(&[("a", b"1"), ("b", b"")]);
    l.files[1].size = BLOCK + 1;
    l.dirs = vec!["d".into()];
    let need = (2 + 3 + 1 + 64) * BLOCK;
    assert!(fits(&l, &info(need, need)));
    assert!(!fits(&l, &info(need - 1, need)));
    assert!(!fits(&l, &info(need, need - 1)));
}

#[test]
fn failed_replace_keeps_the_old_save() {
    let s = setup();
    let before = s.fingerprint();
    s.switch.fail_replace(ReplaceFault::BeforeCommit);
    let r = replace(&mut s.connect(), before, &[("a", b"new")]);
    assert_eq!(r, refused(Refusal::Storage(2)));
    assert_eq!(s.fingerprint(), before);
}

#[test]
fn games_turned_off_cannot_be_told_about() {
    let s = setup();
    let mut c = s.connect_as(&s.pc).unwrap();
    let mut tell = |id| {
        let told = Told::InSync;
        c.send(&Request::Tell { id, told }).unwrap();
        c.recv::<Response>().unwrap()
    };
    assert_eq!(tell(OTHER), Response::Refused(Refusal::NotEnabled));
    assert_eq!(tell(GAME), Response::Ready);
    assert_eq!(s.switch.told(&OTHER), None);
    assert_eq!(s.switch.told(&GAME), Some(Told::InSync));
}
