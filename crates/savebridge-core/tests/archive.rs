mod common;

use std::fs;

use common::*;
use savebridge_core::{Archive, Error, Limits, SourceTitle, build_archive, inventory};
use serde_json::{Value, json};

fn assert_rejected(name: &str, bytes: &[u8]) {
    let t = Temp::new();
    assert!(open(&t.0, bytes).is_err(), "{name} must be rejected");
}

#[test]
fn accepts_a_valid_archive() {
    let t = Temp::new();
    let a = open(&t.0, &simple_archive(&[("save.dat", b"x")])).unwrap();
    assert_eq!(a.manifest().titles[0].display_name(), "Test Game");
}

#[test]
fn rejects_malformed_archives() {
    let good = simple_archive(&[("save.dat", b"data")]);
    assert_rejected("garbage", b"PK\x03\x04 not a zip");
    assert_rejected("empty", b"");
    assert_rejected("truncated", &good[..good.len() / 2]);
    assert_rejected("missing last byte", &good[..good.len() - 1]);
    let mut prefixed = b"junk".to_vec();
    prefixed.extend(&good);
    assert_rejected("prefixed data", &prefixed);
}

#[test]
fn rejects_missing_manifest() {
    let t = Temp::new();
    let r = open(&t.0, &zip_bytes(&title_entries(TID, &[("a", b"a")])));
    assert!(matches!(r, Err(Error::Manifest(_))));
}

#[test]
fn rejects_unsafe_entries() {
    let with = |change: &dyn Fn(&mut Raw)| {
        let mut e = title_entries(TID, &[("save.dat", b"data")]);
        change(&mut e[0]);
        with_manifest(&e, &manifest(&e, &[TID]))
    };
    for name in [
        "../../escape",
        "..\\x",
        "CON",
        "sub/aux.txt",
        "a:b",
        "trailing.",
        "/abs",
    ] {
        assert_rejected(name, &with(&|e| e.name = format!("temp/{TID}/{name}")));
    }
    assert_rejected("absolute", &with(&|e| e.name = "C:/x".into()));
    assert_rejected("encrypted", &with(&|e| e.flags |= 1));
    assert_rejected("symlink", &with(&|e| e.mode = 0o120777));
    assert_rejected("stored size lie", &with(&|e| e.claimed_size = Some(400)));
    assert_rejected(
        "impossible ratio",
        &with(&|e| {
            e.deflate = true;
            e.claimed_size = Some(1 << 20);
        }),
    );
}

#[test]
fn rejects_duplicates_and_conflicts() {
    for (a, b) in [
        ("save", "save"),
        ("save", "SAVE"),
        ("a", "a/b"),
        ("é", "e\u{301}"),
    ] {
        let e = title_entries(TID, &[(a, b"1"), (b, b"2")]);
        assert_rejected(
            &format!("{a}+{b}"),
            &with_manifest(&e, &manifest(&e, &[TID])),
        );
        // Also when the manifest itself lists only one of them.
        assert_rejected(
            &format!("hidden {a}+{b}"),
            &with_manifest(&e, &manifest(&e[1..], &[TID])),
        );
    }
}

#[test]
fn enforces_limits() {
    let t = Temp::new();
    let p = t.0.join("in.zip");
    fs::write(&p, simple_archive(&[("a", &[1; 1024]), ("b", &[2; 1024])])).unwrap();
    for limits in [
        Limits {
            total: 1500,
            ..Limits::default()
        },
        Limits {
            files: 1,
            ..Limits::default()
        },
        Limits {
            per_file: 1000,
            ..Limits::default()
        },
        Limits {
            manifest_bytes: 10,
            ..Limits::default()
        },
    ] {
        assert!(Archive::open(&p, &limits).is_err(), "{limits:?}");
    }
    assert!(Archive::open(&p, &Limits::default()).is_ok());
}

#[test]
fn rejects_invalid_manifests() {
    let e = title_entries(TID, &[("a", b"a")]);
    let base = manifest(&e, &[TID]);
    let cases: Vec<(&str, Value)> = vec![
        ("/protocol_version", json!(true)),
        ("/protocol_version", json!(2)),
        ("/transfer_id", json!("")),
        ("/transfer_id", json!("a b")),
        ("/files/0/size", json!(true)),
        ("/files/0/size", json!(-1)),
        ("/files/0/size", json!(5)),
        ("/files/0/sha256", json!("A".repeat(64))),
        ("/files/0/path", json!(format!("temp/{TID}/other"))),
        ("/titles", json!([])),
        ("/titles/0/title_id", json!("bad")),
        ("/titles/0/root", json!("temp/other")),
        ("/titles/0/root", json!("../x")),
        ("/titles/0/game/title_id", json!(TID2)),
        ("/titles/0/game/name", json!("line\nbreak")),
    ];
    for (pointer, value) in cases {
        let mut m = base.clone();
        *m.pointer_mut(pointer).unwrap() = value.clone();
        assert_rejected(&format!("{pointer}={value}"), &with_manifest(&e, &m));
    }
    let mut m = base.clone();
    let first = m["files"][0].clone();
    m["files"].as_array_mut().unwrap().push(first);
    assert_rejected("duplicate manifest path", &with_manifest(&e, &m));
}

#[test]
fn rejects_titles_without_save_files() {
    let mut e = title_entries(TID, &[("a", b"a")]);
    e.extend(title_entries(TID2, &[]));
    assert_rejected(
        "metadata only",
        &with_manifest(&e, &manifest(&e, &[TID, TID2])),
    );
}

fn source(folder: std::path::PathBuf) -> SourceTitle {
    SourceTitle {
        title_id: TID.into(),
        folder,
        name: Some("My Game".into()),
        profile: None,
    }
}

#[test]
fn builds_archives_with_metadata_and_layout() {
    let t = Temp::new();
    let files = tree(&[("save.bin", b"content"), ("sub/other.bin", b"other")]);
    write_tree(&t.0.join("save"), &files);
    let out = t.0.join("out.zip");
    let m = build_archive(&out, &[source(t.0.join("save"))], &Limits::default()).unwrap();
    assert_eq!(m.files.len(), 2);
    assert_eq!(m.files[0].path, format!("temp/{TID}/save.bin"));
    assert_eq!(m.files[0].sha256, sha(b"content"));
    assert_eq!(m.titles[0].display_name(), "My Game");
    let json = serde_json::to_value(&m).unwrap();
    assert!(
        json["titles"][0].get("profile").is_none(),
        "profile must not be invented"
    );
}

#[test]
fn sends_saves_made_of_zeros() {
    let t = Temp::new();
    let mut data = b"HEAD".to_vec();
    data.resize(4 << 20, 0);
    write_tree(&t.0.join("save"), &tree(&[("save.bin", &data)]));
    build_archive(
        &t.0.join("out.zip"),
        &[source(t.0.join("save"))],
        &Limits::default(),
    )
    .unwrap();
}

#[test]
fn refuses_to_send_an_empty_save() {
    let t = Temp::new();
    fs::create_dir_all(t.0.join("save/sub")).unwrap();
    let out = t.0.join("out.zip");
    assert!(build_archive(&out, &[source(t.0.join("save"))], &Limits::default()).is_err());
    assert!(build_archive(&out, &[source(t.0.join("missing"))], &Limits::default()).is_err());
    assert_eq!(
        fs::read_dir(&t.0).unwrap().count(),
        1,
        "no partial archive may remain"
    );
}

#[test]
fn inventory_lists_what_would_be_sent() {
    let t = Temp::new();
    let limits = Limits::default();
    let dir = t.0.join("save");
    assert!(inventory(&dir, &limits).unwrap().is_none());
    std::fs::create_dir_all(dir.join("empty")).unwrap();
    std::fs::write(dir.join(".yuzu_save_size"), b"x").unwrap();
    assert!(inventory(&dir, &limits).unwrap().is_none());
    write_tree(&dir, &tree(&[("sub/a", b"abc"), (".savebridge/h", b"no")]));
    let i = inventory(&dir, &limits).unwrap().unwrap();
    assert_eq!(i.dirs, ["empty", "sub"]);
    assert_eq!(i.files.len(), 1);
    assert_eq!((i.files[0].path.as_str(), i.files[0].size), ("sub/a", 3));
    assert_eq!(i.files[0].sha256, sha(b"abc"));
    std::fs::write(t.0.join("file"), b"x").unwrap();
    assert!(inventory(&t.0.join("file"), &limits).is_err());
}
