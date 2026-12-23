use std::{
    net::{IpAddr, UdpSocket},
    thread,
};

use savebridge_link::{Key, discovery};
use savebridge_sync::{random, search, search_any};

const CONSOLE: Key = [3; 32];
const OTHER: Key = [4; 32];

fn local(addrs: &[&str]) -> Vec<IpAddr> {
    addrs.iter().map(|a| a.parse().unwrap()).collect()
}

/// Answers one query with whatever `reply` makes of it.
fn console(reply: impl FnOnce(&[u8]) -> Vec<Vec<u8>> + Send + 'static) -> u16 {
    let s = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = s.local_addr().unwrap().port();
    thread::spawn(move || {
        let mut buf = [0; 64];
        let (n, from) = s.recv_from(&mut buf).unwrap();
        for r in reply(&buf[..n]) {
            s.send_to(&r, from).unwrap();
        }
    });
    port
}

#[test]
fn uses_every_address() {
    let port = console(|q| vec![discovery::answer(q, &CONSOLE).unwrap()]);
    let addrs = local(&["192.0.2.1", "127.0.0.1"]);
    let found = search(&addrs, ("127.0.0.1", port), &CONSOLE, 3);
    assert_eq!(found, Some("127.0.0.1".parse().unwrap()));
}

#[test]
fn ignores_answers_from_other_consoles() {
    let port = console(|q| vec![discovery::answer(q, &OTHER).unwrap(), b"SBA1".to_vec()]);
    let addrs = local(&["127.0.0.1"]);
    assert_eq!(search(&addrs, ("127.0.0.1", port), &CONSOLE, 1), None);
}

#[test]
fn ignores_old_nonce() {
    let port = console(|_| vec![discovery::answer(&discovery::query([9; 8]), &CONSOLE).unwrap()]);
    let addrs = local(&["127.0.0.1"]);
    assert_eq!(search(&addrs, ("127.0.0.1", port), &CONSOLE, 1), None);
}

#[test]
fn ends_without_an_answer() {
    let port = console(|_| Vec::new());
    let addrs = local(&["127.0.0.1"]);
    assert_eq!(search(&addrs, ("127.0.0.1", port), &CONSOLE, 2), None);
    assert_eq!(search(&[], ("127.0.0.1", port), &CONSOLE, 2), None);
}

#[test]
fn console_answers_only_queries() {
    for bad in [
        &b""[..],
        b"SBQ1",
        b"SBQ1short",
        b"SBQ1123456789",
        b"XXXX12345678",
    ] {
        assert_eq!(discovery::answer(bad, &CONSOLE), None);
    }
}

#[test]
fn random_is_not_constant() {
    let (mut a, mut b) = ([0; 32], [0; 32]);
    random(&mut a);
    random(&mut b);
    assert_ne!(a, b);
    assert_ne!(a, [0; 32]);
}

#[test]
fn finds_every_console_once() {
    let port = console(|q| vec![discovery::answer(q, &CONSOLE).unwrap(); 2]);
    let found = search_any(&local(&["127.0.0.1"]), ("127.0.0.1", port), 2);
    assert_eq!(found, local(&["127.0.0.1"]));
}

#[test]
fn search_for_any_console_ignores_other_messages() {
    let port = console(|q| {
        let old = discovery::answer(&discovery::query([9; 8]), &CONSOLE).unwrap();
        let mut long = discovery::answer(q, &CONSOLE).unwrap();
        long.push(0);
        vec![old, long, b"SBA1".to_vec(), q.to_vec()]
    });
    let found = search_any(&local(&["127.0.0.1"]), ("127.0.0.1", port), 1);
    assert!(found.is_empty());
}
