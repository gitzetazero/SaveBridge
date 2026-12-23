mod common;

use std::{net::TcpStream, thread};

use common::{identity, rng, sockets};
use savebridge_link::{
    Channel, FileMeta, Fingerprint, Io, LinkError, Listing, MAX_DATA, MAX_MESSAGE, Mode, Refusal,
    Request, Response, SaveId, SaveInfo, Session, User,
};
use serde::{Serialize, de::DeserializeOwned};

/// PC and console ends of a finished connection.
fn channels() -> (Channel<TcpStream>, Channel<TcpStream>) {
    let (pc, switch) = (identity(), identity());
    let (a, mut b) = sockets();
    let sa = Session::sync(true, &pc, switch.public(), rng).unwrap();
    let sb = Session::sync(false, &switch, pc.public(), rng).unwrap();
    let t = thread::spawn(move || {
        let mut mode = [0];
        b.read_exact(&mut mode).unwrap();
        assert_eq!(Mode::from_byte(mode[0]), Some(Mode::Sync));
        Channel::accept(b, sb).unwrap()
    });
    let a = Channel::connect(a, Mode::Sync, sa).unwrap();
    let b = t.join().unwrap();
    assert_eq!(a.peer(), *switch.public());
    assert_eq!(b.peer(), *pc.public());
    (a, b)
}

fn file(path: &str, data: &[u8]) -> FileMeta {
    FileMeta::new(path, data)
}

fn listing(files: &[(&str, &[u8])]) -> Listing {
    Listing {
        dirs: vec!["sub".into()],
        files: files.iter().map(|(p, d)| file(p, d)).collect(),
    }
}

fn round_trip<M>(m: M)
where
    M: Serialize + DeserializeOwned + PartialEq + std::fmt::Debug + Send + 'static,
{
    let (mut a, mut b) = channels();
    // Read elsewhere: a long message does not fit in the socket buffers.
    let t = thread::spawn(move || b.recv::<M>());
    a.send(&m).unwrap();
    assert_eq!(t.join().unwrap().unwrap(), m);
}

#[test]
fn message_round_trip() {
    let id = SaveId {
        title: 0x0100_2895_8464_8000,
        user: [7; 16],
    };
    let l = listing(&[("a", b"1"), ("sub/ñ", b"2")]);
    let fingerprint = l.fingerprint().unwrap();
    for m in [
        Request::Hello {
            version: 1,
            name: "PC".into(),
        },
        Request::List { active: vec![id] },
        Request::Stands(id),
        Request::Catalog,
        Request::Game(id.title),
        Request::Read(id),
        Request::Replace {
            id,
            expected: Some(fingerprint),
            new: l.clone(),
            token: [9; 16],
        },
        Request::Commit,
    ] {
        round_trip(m);
    }
    let info = SaveInfo {
        id,
        commit: 3,
        capacity: 4,
        journal: 5,
        received: Some([8; 16]),
    };
    for m in [
        Response::Hello {
            version: 1,
            name: "Switch".into(),
        },
        Response::Saves {
            saves: vec![info.clone()],
            off: vec![id.title],
        },
        Response::Catalog {
            users: vec![User {
                id: id.user,
                name: "Ñu".into(),
            }],
            saves: vec![info],
        },
        Response::Stands {
            commit: 3,
            fingerprint: Some(fingerprint),
        },
        Response::Game {
            name: "Juego".into(),
            icon: 7,
        },
        Response::Listing {
            commit: 3,
            listing: l,
        },
        Response::ReadDone { commit: 3 },
        Response::Ready,
        Response::Replaced {
            commit: 4,
            fingerprint,
        },
        Response::Refused(Refusal::Storage(0xe02)),
    ] {
        round_trip(m);
    }
}

/// Every version must understand it, to be able to say that it is another one.
#[test]
fn hello_is_encoded_as_in_version_1() {
    let (mut a, mut b) = channels();
    let bytes = [0, 1, 2, b'P', b'C'];
    let name = || "PC".into();
    a.send_raw(1, &bytes).unwrap();
    assert_eq!(
        b.recv::<Request>().unwrap(),
        Request::Hello {
            version: 1,
            name: name()
        }
    );
    a.send_raw(1, &bytes).unwrap();
    assert_eq!(
        b.recv::<Response>().unwrap(),
        Response::Hello {
            version: 1,
            name: name()
        }
    );
    let sent = |m: &dyn Fn(&mut Channel<TcpStream>)| {
        let (mut a, mut b) = channels();
        m(&mut a);
        // The same bytes as a structure with those two fields after a number.
        b.recv::<(u8, u16, String)>().unwrap()
    };
    let hello = (0, 1, name());
    let q = Request::Hello {
        version: 1,
        name: name(),
    };
    assert_eq!(sent(&|a| a.send(&q).unwrap()), hello);
    let r = Response::Hello {
        version: 1,
        name: name(),
    };
    assert_eq!(sent(&|a| a.send(&r).unwrap()), hello);
}

#[test]
fn long_message_uses_several_records() {
    round_trip("x".repeat(200 * 1024));
}

#[test]
fn message_over_limit_is_rejected() {
    let (mut a, _b) = channels();
    let e = a.send(&vec![1u8; MAX_MESSAGE + 1]).unwrap_err();
    assert_eq!(e, LinkError::TooLong);

    // A sender that ignores the limit is stopped by the receiver.
    let (mut a, mut b) = channels();
    let t = thread::spawn(move || b.recv::<Vec<u8>>());
    for _ in 0..=MAX_MESSAGE / MAX_DATA {
        if a.send_raw(0, &[0; MAX_DATA]).is_err() {
            break;
        }
    }
    assert_eq!(t.join().unwrap().unwrap_err(), LinkError::TooLong);
}

#[test]
fn forged_length_does_not_allocate() {
    let (mut a, mut b) = channels();
    a.send_raw(1, &[0xff, 0xff, 0xff, 0xff, 0x0f, 1]).unwrap();
    assert_eq!(b.recv::<Vec<u64>>().unwrap_err(), LinkError::Protocol);
}

#[test]
fn data_round_trip() {
    let sent: Vec<u8> = (0..200_000).map(|i| (i * 7 + i / 251) as u8).collect();
    let (mut a, mut b) = channels();
    let copy = sent.clone();
    let t = thread::spawn(move || {
        a.send_data(&copy).unwrap();
        a.send_data(&[]).unwrap();
        a.send(&1u8).unwrap();
    });
    let mut got = Vec::new();
    let mut sink = |d: &[u8]| {
        got.extend_from_slice(d);
        Ok(())
    };
    b.recv_data(sent.len() as u64, &mut sink).unwrap();
    b.recv_data(0, &mut sink).unwrap();
    assert_eq!(b.recv::<u8>().unwrap(), 1);
    assert!(got == sent);
    t.join().unwrap();
}

#[test]
fn data_must_match_declared_length() {
    let (mut a, mut b) = channels();
    a.send_data(b"12345").unwrap();
    assert_eq!(b.recv_data(4, &mut |_| Ok(())), Err(LinkError::Protocol));

    let (mut a, mut b) = channels();
    a.send_data(b"123").unwrap();
    a.send(&1u8).unwrap();
    assert_eq!(b.recv_data(4, &mut |_| Ok(())), Err(LinkError::Protocol));
}

#[test]
fn data_where_message_expected_fails() {
    let (mut a, mut b) = channels();
    a.send_data(b"1").unwrap();
    assert_eq!(b.recv::<u8>().unwrap_err(), LinkError::Protocol);
}

#[test]
fn extra_bytes_after_message_fail() {
    let (mut a, mut b) = channels();
    a.send_raw(1, &[1, 2]).unwrap();
    assert_eq!(b.recv::<u8>().unwrap_err(), LinkError::Protocol);
}

#[test]
fn unknown_or_empty_records_fail() {
    for (kind, body) in [(9, &b"x"[..]), (0, b""), (2, b"")] {
        let (mut a, mut b) = channels();
        a.send_raw(kind, body).unwrap();
        a.send(&1u8).unwrap();
        let r = if kind == 2 {
            b.recv_data(1, &mut |_| Ok(()))
        } else {
            b.recv::<u8>().map(|_| ())
        };
        assert_eq!(r, Err(LinkError::Protocol), "{kind}");
    }
}

#[test]
fn closed_connection_is_an_error() {
    let (a, mut b) = channels();
    drop(a);
    assert_eq!(b.recv::<u8>().unwrap_err(), LinkError::Io);
}

#[test]
fn garbage_during_handshake_is_an_error() {
    let (mut a, b) = sockets();
    let s = Session::sync(false, &identity(), identity().public(), rng).unwrap();
    Io::write_all(&mut a, &[0xff; 64]).unwrap();
    assert_eq!(Channel::accept(b, s).err(), Some(LinkError::Protocol));
}

#[test]
fn fingerprint_ignores_order_and_folders() {
    let a = listing(&[("a", b"1"), ("b", b"2")]);
    let mut b = listing(&[("b", b"2"), ("a", b"1")]);
    b.dirs.clear();
    assert_eq!(a.fingerprint(), b.fingerprint());
}

#[test]
fn fingerprint_changes_with_name_size_or_content() {
    let base = listing(&[("a", b"1")]).fingerprint();
    assert_ne!(base, listing(&[("b", b"1")]).fingerprint());
    assert_ne!(base, listing(&[("a", b"2")]).fingerprint());
    assert_ne!(base, listing(&[("a", b"1"), ("b", b"")]).fingerprint());
    let mut size = listing(&[("a", b"1")]);
    size.files[0].size = 2;
    assert_ne!(base, size.fingerprint());
}

#[test]
fn fingerprint_format_is_fixed() {
    // sha256(u32le(1) "a" u64le(1) sha256("1")), so both sides always agree.
    let expected = Fingerprint([
        0x25, 0xdf, 0xe3, 0x8f, 0x60, 0xa2, 0xa4, 0x64, 0x63, 0xbc, 0xd8, 0xb0, 0x12, 0xe5, 0x00,
        0x48, 0x15, 0x2b, 0xaa, 0x1d, 0x65, 0x08, 0x94, 0x7d, 0x87, 0x01, 0x9a, 0xab, 0xeb, 0x33,
        0xd7, 0x13,
    ]);
    assert_eq!(listing(&[("a", b"1")]).fingerprint(), Some(expected));
}

#[test]
fn local_files_do_not_count() {
    let all = listing(&[
        ("a", b"1"),
        (".yuzu_save_size", b"x"),
        (".NX_SAVE_META.bin", b"y"),
        ("sub/.yuzu_save_size", b"z"),
    ])
    .without_local_files();
    let names: Vec<_> = all.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(names, ["a", "sub/.yuzu_save_size"]);
}

#[test]
fn empty_save_has_no_fingerprint() {
    assert_eq!(listing(&[]).fingerprint(), None);
}
