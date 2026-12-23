mod common;

use common::{identity, rng};
use savebridge_link::{Identity, LinkError, Mode, Session, new_code};

const CODE: &str = "ABCDEFGHJKMNPQRS";

fn pass(from: &mut Session, to: &mut Session) -> Result<(), LinkError> {
    let (mut msg, mut plain) = ([0; 1024], [0; 1024]);
    let n = from.write(&[], &mut msg)?;
    to.read(&msg[..n], &mut plain).map(|_| ())
}

fn finish(a: &mut Session, b: &mut Session) -> Result<(), LinkError> {
    while !(a.is_ready() && b.is_ready()) {
        pass(a, b)?;
        if !(a.is_ready() && b.is_ready()) {
            pass(b, a)?;
        }
    }
    Ok(())
}

fn paired() -> (Session, Session) {
    let (pc, switch) = (identity(), identity());
    let mut a = Session::sync(true, &pc, switch.public(), rng).unwrap();
    let mut b = Session::sync(false, &switch, pc.public(), rng).unwrap();
    finish(&mut a, &mut b).unwrap();
    (a, b)
}

#[test]
fn pairing_exchanges_keys() {
    let (pc, switch) = (identity(), identity());
    let mut a = Session::pair(true, &pc, CODE, rng).unwrap();
    let mut b = Session::pair(false, &switch, CODE, rng).unwrap();
    finish(&mut a, &mut b).unwrap();
    assert_eq!(a.peer(), Some(*switch.public()));
    assert_eq!(b.peer(), Some(*pc.public()));
}

#[test]
fn wrong_code_fails() {
    let mut a = Session::pair(true, &identity(), "ABCDEFGHJKMNPQRT", rng).unwrap();
    let mut b = Session::pair(false, &identity(), CODE, rng).unwrap();
    assert!(matches!(pass(&mut a, &mut b), Err(LinkError::Crypto)));
}

#[test]
fn code_accepts_dashes_and_lowercase() {
    let mut a = Session::pair(true, &identity(), "abcd-efgh jkmn-pqrs", rng).unwrap();
    let mut b = Session::pair(false, &identity(), CODE, rng).unwrap();
    finish(&mut a, &mut b).unwrap();
}

#[test]
fn code_rejects_bad_length_and_symbols() {
    let bad = [
        "",
        "ABCDEFGHJKMNPQR",
        "ABCDEFGHJKMNPQRST",
        "IBCDEFGHJKMNPQRS",
        "LBCDEFGHJKMNPQRS",
        "OBCDEFGHJKMNPQRS",
        "UBCDEFGHJKMNPQRS",
        "ñBCDEFGHJKMNPQRS",
    ];
    for code in bad {
        let r = Session::pair(true, &identity(), code, rng);
        assert!(matches!(r, Err(LinkError::Code)), "{code}");
    }
}

#[test]
fn new_codes_are_valid_and_different() {
    let (a, b) = (new_code(rng), new_code(rng));
    assert_eq!(a.len(), 16);
    assert_ne!(a, b);
    assert!(Session::pair(true, &identity(), &a, rng).is_ok());
}

#[test]
fn paired_devices_connect() {
    let (mut a, mut b) = paired();
    pass(&mut a, &mut b).unwrap();
    pass(&mut b, &mut a).unwrap();
}

#[test]
fn unknown_initiator_is_rejected() {
    let (pc, switch, stranger) = (identity(), identity(), identity());
    let mut a = Session::sync(true, &stranger, switch.public(), rng).unwrap();
    let mut b = Session::sync(false, &switch, pc.public(), rng).unwrap();
    assert!(matches!(finish(&mut a, &mut b), Err(LinkError::Crypto)));
    assert!(!b.is_ready());
}

#[test]
fn unknown_responder_is_rejected() {
    let (pc, switch, stranger) = (identity(), identity(), identity());
    let mut a = Session::sync(true, &pc, switch.public(), rng).unwrap();
    let mut b = Session::sync(false, &stranger, pc.public(), rng).unwrap();
    assert!(matches!(finish(&mut a, &mut b), Err(LinkError::Crypto)));
    assert!(!a.is_ready());
}

#[test]
fn pairing_and_sync_do_not_mix() {
    let (pc, switch) = (identity(), identity());
    let mut a = Session::pair(true, &pc, CODE, rng).unwrap();
    let mut b = Session::sync(false, &switch, pc.public(), rng).unwrap();
    assert!(pass(&mut a, &mut b).is_err());
    assert_eq!(Mode::from_byte(Mode::Pair.byte()), Some(Mode::Pair));
    assert_eq!(Mode::from_byte(Mode::Sync.byte()), Some(Mode::Sync));
    assert_eq!(Mode::from_byte(b'G'), None);
}

#[test]
fn altered_repeated_or_reordered_message_closes() {
    let mut buf = [0; 1024];
    for case in 0..3 {
        let (mut a, mut b) = paired();
        let (mut one, mut two) = ([0; 64], [0; 64]);
        let n = a.write(b"one", &mut one).unwrap();
        let m = a.write(b"two", &mut two).unwrap();
        let bad = match case {
            0 => {
                one[n - 1] ^= 1;
                b.read(&one[..n], &mut buf)
            }
            1 => {
                b.read(&one[..n], &mut buf).unwrap();
                b.read(&one[..n], &mut buf)
            }
            _ => b.read(&two[..m], &mut buf),
        };
        assert!(matches!(bad, Err(LinkError::Crypto)), "case {case}");
        assert!(matches!(
            b.read(&two[..m], &mut buf),
            Err(LinkError::Closed)
        ));
        assert!(matches!(b.write(b"x", &mut buf), Err(LinkError::Closed)));
    }
}

#[test]
fn identity_survives_saving() {
    let a = identity();
    let b = Identity::from_private(*a.private()).unwrap();
    assert_eq!(a.public(), b.public());
    assert_ne!(a.public(), identity().public());
}
