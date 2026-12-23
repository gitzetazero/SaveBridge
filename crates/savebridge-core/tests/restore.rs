mod common;

use std::{
    fs, io,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
};

use common::*;
use savebridge_core::{
    Error, Event, Limits, Receipt, RecoveryOutcome, Result, SourceTitle, build_archive,
    history::{KEEP_VERSIONS, VersionKind, list_versions},
    recover,
    transaction::receive_titles_with_hook,
};

struct Setup {
    t: Temp,
    dest: PathBuf,
    state: PathBuf,
    keep: VersionKind,
}

fn old() -> Tree {
    tree(&[("existing.sav", b"ORIGINAL"), ("nested/old.dat", b"OLD")])
}

fn new() -> Tree {
    tree(&[("save.dat", b"NEW"), ("sub/x.bin", b"xyz")])
}

fn new_archive() -> Vec<u8> {
    simple_archive(&[("save.dat", b"NEW"), ("sub/x.bin", b"xyz")])
}

fn setup() -> Setup {
    let t = Temp::new();
    let s = Setup {
        dest: t.0.join("dest"),
        state: t.0.join("state"),
        keep: VersionKind::Previous,
        t,
    };
    write_tree(&s.dest, &old());
    s
}

impl Setup {
    fn receive(
        &self,
        bytes: &[u8],
        hook: &mut dyn FnMut(Event) -> io::Result<()>,
    ) -> Result<Receipt> {
        let mut a = open(&self.t.0, bytes)?;
        let root = self.t.0.clone();
        let mut resolve = |t: &savebridge_core::Title| {
            Some(if t.title_id == TID {
                self.dest.clone()
            } else {
                root.join("dest2")
            })
        };
        receive_titles_with_hook(&mut a, &mut resolve, &self.state, self.keep, hook)
    }

    fn fail_at(&self, bytes: &[u8], at: Event) -> Error {
        self.receive(bytes, &mut |e| {
            if e == at {
                Err(io::Error::other("injected"))
            } else {
                Ok(())
            }
        })
        .unwrap_err()
    }

    /// Stops without running any rollback, like a killed process.
    fn crash_at(&self, bytes: &[u8], at: Event) {
        let r = catch_unwind(AssertUnwindSafe(|| {
            self.receive(bytes, &mut |e| {
                if e == at {
                    panic!("simulated crash")
                } else {
                    Ok(())
                }
            })
        }));
        assert!(r.is_err(), "expected a crash at {at:?}");
    }

    fn recover_one(&self) -> savebridge_core::Recovery {
        let mut r = recover(&self.state).unwrap();
        assert_eq!(r.len(), 1);
        r.remove(0)
    }

    /// No journal, staging data or backup may be left.
    fn assert_clean(&self) {
        assert_eq!(names(&self.state), ["lock"]);
        let left = names(&self.t.0.join(".savebridge"));
        assert!(
            left.iter().all(|n| n == "lock" || n == "history"),
            "{left:?}"
        );
        assert!(
            recover(&self.state).unwrap().is_empty(),
            "recovery must be repeatable"
        );
    }

    fn versions(&self, kind: VersionKind) -> Vec<Tree> {
        let all = list_versions(&self.dest).unwrap();
        all.iter()
            .filter(|v| v.kind == kind)
            .map(|v| read_tree(&v.path))
            .collect()
    }
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    v.sort();
    v
}

const ALL_BEFORE_COMMIT: [Event; 6] = [
    Event::FileStaged,
    Event::Verified,
    Event::PreimageSaved,
    Event::BeforeCommit,
    Event::Swapped(0),
    Event::BeforeCommitRecord,
];

#[test]
fn replaces_the_save_and_keeps_the_old_one() {
    let s = setup();
    let r = s.receive(&new_archive(), &mut |_| Ok(())).unwrap();
    assert_eq!(r.cleanup_pending, None);
    assert_eq!(read_tree(&s.dest), new());
    assert_eq!(s.versions(VersionKind::Previous), [old()]);
    s.assert_clean();
}

#[test]
fn restores_where_no_save_existed() {
    let s = setup();
    fs::remove_dir_all(&s.dest).unwrap();
    s.receive(&new_archive(), &mut |_| Ok(())).unwrap();
    assert_eq!(read_tree(&s.dest), new());
    assert!(list_versions(&s.dest).unwrap().is_empty());
}

#[test]
fn keeps_only_the_last_versions() {
    let s = setup();
    let total = KEEP_VERSIONS as u8 + 3;
    for i in 0..total {
        s.receive(&simple_archive(&[("save.dat", &[i])]), &mut |_| Ok(()))
            .unwrap();
    }
    let expected: Vec<Tree> = (total - 1 - KEEP_VERSIONS as u8..total - 1)
        .map(|i| tree(&[("save.dat", &[i])]))
        .collect();
    assert_eq!(s.versions(VersionKind::Previous), expected);
}

#[test]
fn corrupt_contents_never_reach_the_save() {
    let e = title_entries(TID, &[("save.dat", b"UNIQUE-PAYLOAD")]);
    let mut m = manifest(&e, &[TID]);
    m["files"][0]["sha256"] = "0".repeat(64).into();
    let wrong_hash = with_manifest(&e, &m);
    let mut flipped = simple_archive(&[("save.dat", b"UNIQUE-PAYLOAD")]);
    let at = flipped.windows(6).position(|w| w == b"UNIQUE").unwrap();
    flipped[at] ^= 0xFF;
    // Expands to more than it claims.
    let mut bomb = title_entries(TID, &[("save.dat", &[0; 1 << 20])]);
    bomb[0].deflate = true;
    bomb[0].claimed_size = Some(100);
    let mut m = manifest(&bomb, &[TID]);
    m["files"][0]["size"] = 100.into();
    for bytes in [wrong_hash, flipped, with_manifest(&bomb, &m)] {
        let s = setup();
        assert!(matches!(
            s.receive(&bytes, &mut |_| Ok(())),
            Err(Error::Archive(_))
        ));
        assert_eq!(read_tree(&s.dest), old());
        s.assert_clean();
    }
}

#[test]
fn any_failure_restores_the_old_save() {
    for at in ALL_BEFORE_COMMIT {
        let s = setup();
        assert!(matches!(
            s.fail_at(&new_archive(), at),
            Error::Transaction(_)
        ));
        assert_eq!(read_tree(&s.dest), old(), "{at:?}");
        assert!(list_versions(&s.dest).unwrap().is_empty(), "{at:?}");
        s.assert_clean();

        fs::remove_dir_all(&s.dest).unwrap();
        s.fail_at(&new_archive(), at);
        assert!(!s.dest.exists(), "{at:?}");
        s.assert_clean();
    }
}

#[test]
fn any_crash_is_recovered() {
    for at in ALL_BEFORE_COMMIT.into_iter().chain([Event::Committed]) {
        for had_save in [true, false] {
            let s = setup();
            if !had_save {
                fs::remove_dir_all(&s.dest).unwrap();
            }
            s.crash_at(&new_archive(), at);
            let r = s.recover_one();
            let swapped = matches!(
                at,
                Event::Swapped(_) | Event::BeforeCommitRecord | Event::Committed
            );
            let (outcome, save) = match (swapped, had_save) {
                (true, _) => (RecoveryOutcome::Completed, new()),
                (false, true) => (RecoveryOutcome::RolledBack, old()),
                (false, false) => (RecoveryOutcome::RolledBack, Tree::new()),
            };
            assert_eq!(r.outcome, outcome, "{at:?}");
            assert_eq!(read_tree(&s.dest), save, "{at:?}");
            let kept = s.versions(VersionKind::Previous);
            assert_eq!(kept.len(), (swapped && had_save) as usize, "{at:?}");
            assert!(r.conflicts.is_empty());
            s.assert_clean();
        }
    }
}

#[test]
fn progress_made_after_a_crash_is_kept() {
    for at in [
        Event::Swapped(0),
        Event::BeforeCommitRecord,
        Event::Committed,
    ] {
        let s = setup();
        s.crash_at(&new_archive(), at);
        fs::write(s.dest.join("save.dat"), b"PLAYED").unwrap();
        assert_eq!(s.recover_one().outcome, RecoveryOutcome::Completed);
        assert_eq!(read_tree(&s.dest)["save.dat"], b"PLAYED", "{at:?}");
        assert_eq!(s.versions(VersionKind::Previous), [old()]);
        s.assert_clean();
    }
}

#[test]
fn a_save_created_while_the_old_one_was_aside_is_kept() {
    let s = setup();
    s.crash_at(&new_archive(), Event::PreimageSaved);
    let fresh = tree(&[("save.dat", b"STARTED-OVER")]);
    write_tree(&s.dest, &fresh);
    let r = s.recover_one();
    assert_eq!(r.outcome, RecoveryOutcome::RolledBack);
    assert_eq!(read_tree(&s.dest), old());
    assert_eq!(r.conflicts.len(), 1);
    assert_eq!(s.versions(VersionKind::Conflict), [fresh]);
    s.assert_clean();
}

#[test]
fn a_save_created_before_anything_was_swapped_is_untouched() {
    let s = setup();
    fs::remove_dir_all(&s.dest).unwrap();
    s.crash_at(&new_archive(), Event::FileStaged);
    write_tree(&s.dest, &old());
    assert_eq!(s.recover_one().outcome, RecoveryOutcome::RolledBack);
    assert_eq!(read_tree(&s.dest), old());
    s.assert_clean();
}

fn two_titles() -> Vec<u8> {
    let mut e = title_entries(TID, &[("save.dat", b"NEW"), ("sub/x.bin", b"xyz")]);
    e.extend(title_entries(TID2, &[("two.dat", b"TWO")]));
    with_manifest(&e, &manifest(&e, &[TID, TID2]))
}

#[test]
fn several_titles_are_all_or_nothing() {
    for at in [Event::Swapped(0), Event::Swapped(1)] {
        let s = setup();
        let dest2 = s.t.0.join("dest2");
        write_tree(&dest2, &old());
        s.fail_at(&two_titles(), at);
        assert_eq!(
            (read_tree(&s.dest), read_tree(&dest2)),
            (old(), old()),
            "{at:?}"
        );
        s.assert_clean();

        s.crash_at(&two_titles(), at);
        assert_eq!(s.recover_one().outcome, RecoveryOutcome::Completed);
        let two = tree(&[("two.dat", b"TWO")]);
        assert_eq!(
            (read_tree(&s.dest), read_tree(&dest2)),
            (new(), two),
            "{at:?}"
        );
        s.assert_clean();
    }
}

#[test]
fn nested_or_shared_destinations_are_rejected() {
    for second in ["dest", "DEST", "dest/inner"] {
        let s = setup();
        fs::create_dir_all(s.dest.join("inner")).unwrap();
        let mut a = open(&s.t.0, &two_titles()).unwrap();
        let mut resolve = |t: &savebridge_core::Title| {
            Some(if t.title_id == TID {
                s.dest.clone()
            } else {
                s.t.0.join(second)
            })
        };
        let r = receive_titles_with_hook(&mut a, &mut resolve, &s.state, s.keep, &mut |_| Ok(()));
        assert!(r.is_err(), "{second}");
        assert_eq!(read_tree(&s.dest), old());
    }
}

/// A file held open without delete sharing blocks the rename, as a running
/// emulator would.
#[cfg(windows)]
fn hold_open(path: &Path) -> fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(path)
        .unwrap()
}

#[cfg(windows)]
#[test]
fn a_save_in_use_is_left_alone() {
    let s = setup();
    let held = hold_open(&s.dest.join("existing.sav"));
    assert!(matches!(
        s.receive(&new_archive(), &mut |_| Ok(())),
        Err(Error::Transaction(_))
    ));
    assert_eq!(read_tree(&s.dest), old());
    drop(held);
    s.assert_clean();
}

#[cfg(windows)]
#[test]
fn a_blocked_rollback_is_reported_and_retried() {
    let s = setup();
    let mut held = None;
    let r = s.receive(&new_archive(), &mut |e| {
        if e != Event::PreimageSaved {
            return Ok(());
        }
        let dir = s.t.0.join(".savebridge");
        let backup = names(&dir)
            .into_iter()
            .find(|n| n.ends_with(".backup"))
            .unwrap();
        held = Some(hold_open(&dir.join(backup).join("existing.sav")));
        Err(io::Error::other("injected"))
    });
    assert!(matches!(r, Err(Error::RollbackPending(_))), "{r:?}");
    assert!(!s.dest.exists());
    // Still blocked: reported, nothing lost, and no new transfer may start.
    assert!(matches!(
        s.recover_one().outcome,
        RecoveryOutcome::Pending(_)
    ));
    assert!(matches!(
        s.receive(&new_archive(), &mut |_| Ok(())),
        Err(Error::Transaction(_))
    ));
    drop(held);
    assert_eq!(s.recover_one().outcome, RecoveryOutcome::RolledBack);
    assert_eq!(read_tree(&s.dest), old());
    s.assert_clean();
}

#[test]
fn a_running_transfer_cannot_be_disturbed() {
    let s = setup();
    let mut checked = false;
    s.receive(&new_archive(), &mut |e| {
        if e == Event::PreimageSaved {
            assert!(
                recover(&s.state).is_err(),
                "recovery must not touch a live transfer"
            );
            checked = true;
        }
        Ok(())
    })
    .unwrap();
    assert!(checked);
    assert_eq!(read_tree(&s.dest), new());
}

#[test]
fn damaged_journals_are_kept_and_block_transfers() {
    let s = setup();
    fs::create_dir_all(&s.state).unwrap();
    let j = s.state.join(format!("{}.json", "a".repeat(32)));
    fs::write(&j, b"{").unwrap();
    assert!(matches!(
        s.recover_one().outcome,
        RecoveryOutcome::Pending(_)
    ));
    assert!(j.exists());
    assert!(s.receive(&new_archive(), &mut |_| Ok(())).is_err());
    assert_eq!(read_tree(&s.dest), old());
}

#[test]
fn empty_folders_survive_a_transfer() {
    let s = setup();
    let src = s.t.0.join("src");
    write_tree(&src, &new());
    fs::create_dir_all(src.join("empty/inner")).unwrap();
    let source = SourceTitle {
        title_id: TID.into(),
        folder: src,
        name: None,
        profile: None,
    };
    let zip = s.t.0.join("out.zip");
    build_archive(&zip, &[source], &Limits::default()).unwrap();
    s.receive(&fs::read(zip).unwrap(), &mut |_| Ok(())).unwrap();
    assert_eq!(read_tree(&s.dest), new());
    assert!(s.dest.join("empty/inner").is_dir());
}

#[test]
fn emulator_files_stay_on_their_own_device() {
    const LOCAL: &str = ".yuzu_save_size";
    let s = setup();
    let src = s.t.0.join("src");
    write_tree(&src, &new());
    fs::write(src.join(LOCAL), b"SENDER").unwrap();
    fs::write(src.join(".nx_save_meta.bin"), b"JKSV").unwrap();
    let source = SourceTitle {
        title_id: TID.into(),
        folder: src,
        name: None,
        profile: None,
    };
    let zip = s.t.0.join("out.zip");
    let m = build_archive(&zip, &[source], &Limits::default()).unwrap();
    assert_eq!(m.files.len(), 2, "local files must not be sent");

    fs::write(s.dest.join(LOCAL), b"RECEIVER").unwrap();
    let mut expected = new();
    expected.insert(LOCAL.into(), b"RECEIVER".to_vec());
    s.receive(&fs::read(&zip).unwrap(), &mut |_| Ok(()))
        .unwrap();
    assert_eq!(read_tree(&s.dest), expected);

    // An archive from elsewhere cannot replace it either.
    let foreign = simple_archive(&[
        ("save.dat", b"NEW"),
        ("sub/x.bin", b"xyz"),
        (LOCAL, b"FOREIGN"),
    ]);
    s.receive(&foreign, &mut |_| Ok(())).unwrap();
    assert_eq!(read_tree(&s.dest), expected);
    s.crash_at(&foreign, Event::Swapped(0));
    assert_eq!(s.recover_one().outcome, RecoveryOutcome::Completed);
    assert_eq!(read_tree(&s.dest), expected);
    s.assert_clean();
}

#[test]
fn kept_as_conflict_is_not_pruned() {
    let mut s = setup();
    s.keep = VersionKind::Conflict;
    s.receive(&new_archive(), &mut |_| Ok(())).unwrap();
    s.keep = VersionKind::Previous;
    for i in 0..7u8 {
        let bytes = simple_archive(&[("save.dat", &[i])]);
        s.receive(&bytes, &mut |_| Ok(())).unwrap();
    }
    assert_eq!(s.versions(VersionKind::Conflict), [old()]);
    assert_eq!(s.versions(VersionKind::Previous).len(), 5);
}

#[test]
fn conflict_kind_survives_recovery() {
    let mut s = setup();
    s.keep = VersionKind::Conflict;
    s.crash_at(&new_archive(), Event::Committed);
    s.recover_one();
    assert_eq!(s.versions(VersionKind::Conflict), [old()]);
    assert!(s.versions(VersionKind::Previous).is_empty());
    s.assert_clean();
}

#[test]
fn journals_without_a_kind_still_recover() {
    let s = setup();
    s.crash_at(&new_archive(), Event::Committed);
    let path = fs::read_dir(&s.state)
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.extension().is_some_and(|x| x == "json"))
        .unwrap();
    let mut j: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert!(j.as_object_mut().unwrap().remove("keep").is_some());
    fs::write(&path, j.to_string()).unwrap();
    s.recover_one();
    assert_eq!(s.versions(VersionKind::Previous), [old()]);
}

#[test]
fn a_title_without_a_folder_is_reported() {
    let s = setup();
    let mut a = open(&s.t.0, &new_archive()).unwrap();
    let r = savebridge_core::receive_titles(&mut a, &mut |_| None, &s.state);
    assert!(matches!(r, Err(Error::MissingMapping(id)) if id == TID));
    assert_eq!(read_tree(&s.dest), old());
}
