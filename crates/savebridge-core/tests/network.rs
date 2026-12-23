mod common;

use std::{
    fs,
    io::{Read, Write},
    net::TcpListener,
    path::Path,
    thread,
    time::Duration,
};

use common::*;
use savebridge_core::{
    ArchiveServer, Error, Limits, Receipt, ReceiveOptions, Result, SourceTitle, build_archive,
    receive_from_host,
};

fn receive(root: &Path, port: u16) -> Result<Receipt> {
    let options = ReceiveOptions {
        timeout: Duration::from_millis(500),
        limits: Limits::default(),
    };
    let dest = root.join("dest");
    let state = root.join("state");
    let mut resolve = |_: &savebridge_core::Title| Some(dest.clone());
    receive_from_host(
        "127.0.0.1",
        port,
        &state,
        &options,
        &mut resolve,
        &mut |_, _| {},
    )
}

/// Answers one request with fixed bytes, then closes or stalls.
fn reply(response: Vec<u8>, stall: Duration) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    thread::spawn(move || {
        let (mut s, _) = l.accept().unwrap();
        let _ = s.read(&mut [0; 1024]);
        let _ = s.write_all(&response);
        thread::sleep(stall);
    });
    port
}

#[test]
fn sends_and_receives_a_large_save() {
    let t = Temp::new();
    let mut x = 1u32;
    let large: Vec<u8> = (0..10 << 20)
        .map(|_| {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (x >> 24) as u8
        })
        .collect();
    let files = tree(&[("large.bin", &large), ("sub/small.bin", b"small")]);
    write_tree(&t.0.join("src"), &files);
    write_tree(&t.0.join("dest"), &tree(&[("old", b"old")]));
    let zip = t.0.join("out.zip");
    let source = SourceTitle {
        title_id: TID.into(),
        folder: t.0.join("src"),
        name: None,
        profile: None,
    };
    build_archive(&zip, &[source], &Limits::default()).unwrap();

    let server = ArchiveServer::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let port = server.local_addr().unwrap().port();
    thread::scope(|s| {
        // The server only returns once the receiver tells it to stop.
        let running = s.spawn(|| server.run(&zip));
        let result = receive(&t.0, port);
        server.stop();
        running.join().unwrap().unwrap();
        result.unwrap();
    });
    assert_eq!(read_tree(&t.0.join("dest")), files);
    assert_eq!(
        fs::read_dir(t.0.join("state/downloads")).unwrap().count(),
        0
    );
}

#[test]
fn a_rejected_archive_leaves_the_sender_running() {
    let t = Temp::new();
    write_tree(&t.0.join("dest"), &tree(&[("old", b"old")]));
    let zip = t.0.join("bad.zip");
    fs::write(&zip, b"not a zip").unwrap();
    let server = ArchiveServer::bind("127.0.0.1:0".parse().unwrap()).unwrap();
    let port = server.local_addr().unwrap().port();
    thread::scope(|s| {
        let running = s.spawn(|| server.run(&zip));
        let first = receive(&t.0, port);
        let second = receive(&t.0, port);
        server.stop();
        running.join().unwrap().unwrap();
        assert!(matches!(first, Err(Error::Archive(_))), "{first:?}");
        assert!(matches!(second, Err(Error::Archive(_))), "{second:?}");
    });
    assert_eq!(read_tree(&t.0.join("dest")), tree(&[("old", b"old")]));
}

#[test]
fn bad_responses_are_rejected() {
    let body = simple_archive(&[("a", b"a")]);
    let response = |head: &str| {
        let mut r = head.replace('\n', "\r\n").into_bytes();
        r.extend(&body);
        r
    };
    let n = body.len();
    let ok = "HTTP/1.1 200 OK\n";
    let cases = [
        (
            "status",
            response(&format!("HTTP/1.1 404 No\nContent-Length: {n}\n\n")),
            0,
        ),
        ("no length", response(&format!("{ok}\n")), 0),
        (
            "signed length",
            response(&format!("{ok}Content-Length: +{n}\n\n")),
            0,
        ),
        (
            "two lengths",
            response(&format!("{ok}Content-Length: {n}\nContent-Length: 1\n\n")),
            0,
        ),
        (
            "truncated",
            response(&format!("{ok}Content-Length: {}\n\n", n + 9)),
            0,
        ),
        (
            "stalled",
            response(&format!("{ok}Content-Length: {}\n\n", n + 9)),
            2000,
        ),
        (
            "oversized",
            response(&format!("{ok}Content-Length: 1000000000000\n\n")),
            0,
        ),
        ("excess", response(&format!("{ok}Content-Length: 5\n\n")), 0),
        ("endless header", vec![b'x'; 200_000], 0),
    ];
    thread::scope(|s| {
        for (name, bytes, stall) in cases {
            s.spawn(move || {
                let t = Temp::new();
                write_tree(&t.0.join("dest"), &tree(&[("old", b"old")]));
                let r = receive(&t.0, reply(bytes, Duration::from_millis(stall)));
                assert!(matches!(r, Err(Error::Transport(_))), "{name}: {r:?}");
                assert_eq!(
                    read_tree(&t.0.join("dest")),
                    tree(&[("old", b"old")]),
                    "{name}"
                );
                assert_eq!(
                    fs::read_dir(t.0.join("state/downloads")).unwrap().count(),
                    0
                );
            });
        }
    });
}

#[test]
fn a_title_without_a_folder_is_reported() {
    let t = Temp::new();
    let body = simple_archive(&[("a", b"a")]);
    let mut r = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
    r.extend(&body);
    let port = reply(r, Duration::ZERO);
    let result = receive_from_host(
        "127.0.0.1",
        port,
        &t.0.join("state"),
        &ReceiveOptions::default(),
        &mut |_| None,
        &mut |_, _| {},
    );
    assert!(matches!(result, Err(Error::MissingMapping(id)) if id == TID));
}
