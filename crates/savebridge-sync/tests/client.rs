mod common;

use std::{fs, net::TcpListener, thread};

use common::*;
use savebridge_link::{
    Channel, Identity, Io, LinkError, Refusal, Request, Response, SaveId, Session, VERSION,
};
use savebridge_sync::{Client, SyncError, folder_listing, pair, random};

fn link_error<T>(r: Result<T, SyncError>) -> LinkError {
    match r {
        Err(SyncError::Link(e)) => e,
        Err(e) => panic!("{e}"),
        Ok(_) => panic!("it worked"),
    }
}

#[test]
fn pairs_and_reconnects() {
    let c = console();
    let pc = Identity::generate(random).unwrap();
    let code = c.served.agent().begin_pairing();
    let paired = pair(c.served.addr, &pc, &code, "PC").unwrap();
    assert_eq!(paired.key, c.key);
    assert_eq!(paired.name, "Switch");
    Client::connect(c.served.addr, &pc, &paired.key, "PC").unwrap();
    let old = Client::connect(c.served.addr, &c.pc, &c.key, "PC");
    assert!(old.is_err());
}

#[test]
fn download_matches_the_console() {
    let (c, t) = (console(), Temp::new());
    let big = vec![7; 150_000];
    let files: &[(&str, &[u8])] = &[("a", b"1"), ("deep/er/b", b""), ("big", &big)];
    c.switch.add_save(GAME, files);
    let into = t.0.join("in");
    let mut client = c.connect();
    let (commit, fingerprint) = client.download(&GAME, &into).unwrap();
    assert_eq!(read_tree(&into), tree(files));
    assert_eq!(fingerprint, folder_listing(&into).unwrap().fingerprint());
    assert_eq!(client.saves(&[GAME]).unwrap().saves[0].commit, commit);
}

#[test]
fn the_catalog_comes_with_names_and_pictures() {
    let c = console();
    for n in 0..300 {
        let id = SaveId {
            title: 0x0100_0000_0000_0000 + (n << 16),
            user: [1; 16],
        };
        c.switch.add_save(id, &[("a", b"1")]);
    }
    c.switch.name_user([1; 16], "Ana");
    let icon = vec![3; 100_000];
    c.switch.name_game(GAME.title, "Pokopia", &icon);
    let mut client = c.connect();
    let catalog = client.catalog().unwrap();
    assert_eq!((catalog.saves.len(), catalog.users.len()), (300, 1));
    assert_eq!(client.game(GAME.title).unwrap(), ("Pokopia".into(), icon));
    assert_eq!(client.game(1).unwrap(), (String::new(), Vec::new()));
}

#[test]
fn download_needs_an_empty_folder() {
    let (c, t) = (console(), Temp::new());
    c.switch.add_save(GAME, &[("a", b"1")]);
    write_tree(&t.0, &[("mine", b"x")]);
    assert!(c.connect().download(&GAME, &t.0).is_err());
    assert_eq!(read_tree(&t.0), tree(&[("mine", b"x")]));
}

#[test]
fn replace_matches_the_folder() {
    let (c, t) = (console(), Temp::new());
    c.switch.add_save(GAME, &[("old", b"1")]);
    let big = vec![7; 150_000];
    let files: &[(&str, &[u8])] = &[("a", b"2"), ("deep/b", b""), ("big", &big)];
    write_tree(&t.0.join("pc"), files);
    let mut client = c.connect();
    let (_, before) = client.download(&GAME, &t.0.join("in")).unwrap();
    let from = t.0.join("pc");
    let (commit, after) = client.replace(&GAME, before, &from, [1; 16]).unwrap();
    assert_eq!(c.switch.files(&GAME), tree(files));
    assert_eq!(Some(after), folder_listing(&from).unwrap().fingerprint());
    assert_eq!(client.saves(&[GAME]).unwrap().saves[0].commit, commit);
}

#[test]
fn empty_folders_are_copied() {
    let (c, t) = (console(), Temp::new());
    c.switch.add_save(GAME, &[("a", b"1")]);
    c.switch.add_dir(&GAME, "hollow/deep");
    let into = t.0.join("in");
    let mut client = c.connect();
    let (_, before) = client.download(&GAME, &into).unwrap();
    assert!(into.join("hollow/deep").is_dir());
    fs::create_dir(into.join("second")).unwrap();
    client.replace(&GAME, before, &into, [1; 16]).unwrap();
    let mut dirs = c.switch.dirs(&GAME);
    dirs.sort();
    assert_eq!(dirs, ["hollow", "hollow/deep", "second"]);
}

#[test]
fn local_files_stay_here() {
    let (c, t) = (console(), Temp::new());
    c.switch
        .add_save(GAME, &[("a", b"1"), (".nx_save_meta.bin", b"m")]);
    let into = t.0.join("in");
    let mut client = c.connect();
    let (_, before) = client.download(&GAME, &into).unwrap();
    assert_eq!(read_tree(&into), tree(&[("a", b"1")]));
    fs::write(into.join(".yuzu_save_size"), b"s").unwrap();
    client.replace(&GAME, before, &into, [1; 16]).unwrap();
    let kept = tree(&[("a", b"1"), (".nx_save_meta.bin", b"m")]);
    assert_eq!(c.switch.files(&GAME), kept);
}

#[test]
fn unsafe_names_write_nothing() {
    let (c, t) = (console(), Temp::new());
    c.switch.add_save(OTHER, &[("fine", b"1")]);
    let mut client = c.connect();
    let into = t.0.join("in");
    let one: &[u8] = b"1";
    for names in [
        vec!["../x"],
        vec!["CON"],
        vec!["a:b"],
        vec!["/x"],
        vec!["A", "a"],
        vec!["a", "A/b"],
        vec![".savebridge/history/x"],
        vec!["Title_Name/x"],
    ] {
        let files: Vec<_> = names.iter().map(|n| (*n, one)).collect();
        c.switch.add_save(GAME, &files);
        let e = client.download(&GAME, &into).unwrap_err();
        assert!(matches!(e, SyncError::Core(_)), "{names:?}: {e}");
        assert_eq!(read_tree(&t.0), tree(&[]), "{names:?}");
    }
    c.switch.add_save(GAME, &[("a", b"1")]);
    c.switch.add_dir(&GAME, "../out");
    assert!(client.download(&GAME, &into).is_err());
    assert!(!t.0.join("out").exists());
    // The connection is still good for the next game.
    client.download(&OTHER, &into).unwrap();
}

#[test]
fn download_fails_if_the_save_changes() {
    let (c, t) = (console(), Temp::new());
    c.switch.add_save(GAME, &[("a", b"1"), ("b", b"2")]);
    c.switch.play_on_read(&GAME, "c", b"3");
    let mut client = c.connect();
    let r = client.download(&GAME, &t.0.join("in"));
    assert_eq!(link_error(r), LinkError::Refused(Refusal::Changed));
    client.download(&GAME, &t.0.join("again")).unwrap();
}

#[test]
fn refusals_keep_the_connection() {
    let (c, t) = (console(), Temp::new());
    c.switch.add_save(GAME, &[("a", b"1")]);
    c.switch.set_open(GAME.title, true);
    write_tree(&t.0.join("pc"), &[("a", b"2")]);
    let mut client = c.connect();
    let r = client.replace(&GAME, None, &t.0.join("pc"), [1; 16]);
    assert_eq!(link_error(r), LinkError::Refused(Refusal::GameOpen));
    assert_eq!(client.saves(&[GAME]).unwrap().saves.len(), 1);
}

#[test]
fn different_version_is_reported() {
    let pc = Identity::generate(random).unwrap();
    let own = Identity::generate(random).unwrap();
    let (key, pc_key) = (*own.public(), *pc.public());
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let t = thread::spawn(move || {
        let mut s = l.accept().unwrap().0;
        s.read_exact(&mut [0]).unwrap();
        let session = Session::sync(false, &own, &pc_key, random).unwrap();
        let mut c = Channel::accept(s, session).unwrap();
        assert!(matches!(c.recv().unwrap(), Request::Hello { .. }));
        c.send(&Response::Hello {
            version: VERSION + 1,
            name: "New".into(),
        })
        .unwrap();
        // The PC must not ask for anything.
        assert_eq!(c.recv::<Request>().unwrap_err(), LinkError::Io);
    });
    let r = Client::connect(addr, &pc, &key, "PC");
    assert_eq!(link_error(r), LinkError::Version(VERSION + 1));
    t.join().unwrap();
}
