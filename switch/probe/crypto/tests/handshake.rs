use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;

use sbp::{MAX_PLAIN, PAYLOAD_LEN, Session, new_code, peer};

const CODE: &str = "ABCD-EFGH-JKMN-PQRS";

/// Predictable, so only fit for tests.
fn rng(out: &mut [u8]) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static STATE: AtomicU64 = AtomicU64::new(1);
    for b in out {
        let x = STATE.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
        *b = ((x ^ (x >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 56) as u8;
    }
}

fn pass(from: &mut Session, to: &mut Session) -> Result<(), sbp::Error> {
    let (mut msg, mut plain) = ([0; 1024], [0; 1024]);
    let n = from.write(&[], &mut msg)?;
    to.read(&msg[..n], &mut plain).map(|_| ())
}

fn connected() -> (Session, Session) {
    let mut a = Session::initiator(CODE, rng).unwrap();
    let mut b = Session::responder(CODE, rng).unwrap();
    pass(&mut a, &mut b).unwrap();
    pass(&mut b, &mut a).unwrap();
    pass(&mut a, &mut b).unwrap();
    assert!(a.is_ready() && b.is_ready());
    (a, b)
}

#[test]
fn same_code_exchanges_8_mb() {
    let (mut a, mut b) = connected();
    let sent: Vec<u8> = (0..PAYLOAD_LEN).map(|i| (i * 7 + i / 251) as u8).collect();
    assert_eq!(sent.len(), 8_314_915);
    let (mut msg, mut plain) = (vec![0; 65535], vec![0; 65535]);
    let mut received = Vec::new();
    for chunk in sent.chunks(MAX_PLAIN) {
        let n = a.write(chunk, &mut msg).unwrap();
        assert!(!msg[..n].windows(32).any(|w| w == &chunk[..32]));
        let m = b.read(&msg[..n], &mut plain).unwrap();
        received.extend_from_slice(&plain[..m]);
    }
    assert!(received == sent);
}

#[test]
fn different_code_is_rejected() {
    let mut a = Session::initiator("0000-0000-0000-0000", rng).unwrap();
    let mut b = Session::responder(CODE, rng).unwrap();
    assert!(pass(&mut a, &mut b).is_err());
    assert!(!a.is_ready() && !b.is_ready());
}

#[test]
fn altered_message_is_rejected() {
    let (mut a, mut b) = connected();
    let (mut msg, mut plain) = ([0; 256], [0; 256]);
    let n = a.write(b"save", &mut msg).unwrap();
    msg[2] ^= 1;
    assert!(b.read(&msg[..n], &mut plain).is_err());
}

#[test]
fn repeated_message_is_rejected() {
    let (mut a, mut b) = connected();
    let (mut msg, mut plain) = ([0; 256], [0; 256]);
    let n = a.write(b"save", &mut msg).unwrap();
    assert_eq!(b.read(&msg[..n], &mut plain).unwrap(), 4);
    assert!(b.read(&msg[..n], &mut plain).is_err());
}

#[test]
fn truncated_handshake_is_an_error() {
    for cut in 0..48 {
        let mut a = Session::initiator(CODE, rng).unwrap();
        let mut b = Session::responder(CODE, rng).unwrap();
        let (mut msg, mut plain) = ([0; 1024], [0; 1024]);
        let n = a.write(&[], &mut msg).unwrap();
        assert_eq!(n, 48);
        assert!(b.read(&msg[..cut], &mut plain).is_err());
        assert!(!b.is_ready());
    }
}

#[test]
fn codes_ignore_case_and_dashes() {
    let mut a = Session::initiator("abcdefghjkmnpqrs", rng).unwrap();
    let mut b = Session::responder(CODE, rng).unwrap();
    assert!(pass(&mut a, &mut b).is_ok());
}

#[test]
fn malformed_codes_are_rejected() {
    for code in [
        "",
        "ABCD",
        "ABCD-EFGH-JKMN-PQRSX",
        "ABCD-EFGH-IKMN-PQRS",
        "ñBCD-EFGH-JKMN-PQR",
    ] {
        assert!(Session::initiator(code, rng).is_err(), "{code}");
    }
}

#[test]
fn new_codes_are_valid_and_differ() {
    let (a, b) = (new_code(rng), new_code(rng));
    assert_ne!(a, b);
    assert!(Session::responder(core::str::from_utf8(&a).unwrap(), rng).is_ok());
}

/// Stands in for the console: one handshake, then an echo of the payload.
fn fake_console(l: TcpListener, code: &'static str, cut: bool) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let (mut s, _): (TcpStream, _) = l.accept().unwrap();
        let mut session = Session::responder(code, rng).unwrap();
        let mut plain = vec![0; 65535];
        let read = |s: &mut TcpStream| -> Option<Vec<u8>> {
            let mut len = [0; 2];
            s.read_exact(&mut len).ok()?;
            let mut msg = vec![0; u16::from_be_bytes(len) as usize];
            s.read_exact(&mut msg).ok()?;
            Some(msg)
        };
        let send = |s: &mut TcpStream, session: &mut Session, data: &[u8]| {
            let mut msg = vec![0; 65535];
            let n = session.write(data, &mut msg).unwrap();
            s.write_all(&(n as u16).to_be_bytes()).unwrap();
            s.write_all(&msg[..n]).unwrap();
        };
        let first = read(&mut s).unwrap();
        if session.read(&first, &mut plain).is_err() || cut {
            return;
        }
        send(&mut s, &mut session, &[]);
        session.read(&read(&mut s).unwrap(), &mut plain).unwrap();
        let mut data = Vec::new();
        while data.len() < PAYLOAD_LEN {
            let n = session.read(&read(&mut s).unwrap(), &mut plain).unwrap();
            data.extend_from_slice(&plain[..n]);
        }
        for chunk in data.chunks(MAX_PLAIN) {
            send(&mut s, &mut session, chunk);
        }
    })
}

fn run_peer(code: &'static str, cut: bool) -> Result<peer::Report, Box<dyn std::error::Error>> {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = l.local_addr().unwrap();
    let console = fake_console(l, code, cut);
    let result = peer::run(CODE, addr, rng);
    console.join().unwrap();
    result
}

#[test]
fn peer_gets_the_same_data_back() {
    assert!(run_peer(CODE, false).unwrap().bytes == PAYLOAD_LEN);
}

#[test]
fn peer_reports_a_wrong_code_and_a_cut_connection() {
    assert!(run_peer("0000000000000000", false).is_err());
    assert!(run_peer(CODE, true).is_err());
}

/// A PC with virtual adapters has several addresses, and only one reaches the
/// console. One that cannot be used must not end the search.
#[test]
fn search_uses_every_address() {
    let console = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = console.local_addr().unwrap().port();
    let answer = thread::spawn(move || {
        let mut buf = [0; 16];
        let (n, from) = console.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"SBP?");
        console.send_to(b"SBP!", from).unwrap();
    });
    let local = ["192.0.2.1", "127.0.0.1"].map(|a| a.parse().unwrap());
    let found = peer::search(&local, ("127.0.0.1", port), 3);
    assert_eq!(found, Some("127.0.0.1".parse().unwrap()));
    answer.join().unwrap();
}

#[test]
fn search_ends_without_an_answer() {
    let local = ["127.0.0.1".parse().unwrap()];
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let port = silent.local_addr().unwrap().port();
    assert_eq!(peer::search(&local, ("127.0.0.1", port), 1), None);
}
