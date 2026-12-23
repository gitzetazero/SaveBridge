//! Journaled restore of one archive into one or more save folders.
//!
//! Everything lives beside the destination so each step is a rename:
//!
//! ```text
//! <parent>/<save>                        destination
//! <parent>/.savebridge/<tx>.<n>.stage    incoming data, verified
//! <parent>/.savebridge/<tx>.<n>.backup   replaced save, until committed
//! <parent>/.savebridge/history/<save>/   replaced saves, after commit
//! ```
//!
//! The only trees deleted are ones known to equal the incoming archive, staging
//! data and versions beyond the retention limit. Anything else found at a
//! destination may be newer progress and is moved to the history instead.

use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    Archive, Error, FileEntry, Result, Title,
    error::Context,
    fsutil,
    history::{self, VersionKind},
    manifest, paths,
};

const SCHEMA: u32 = 2;
const STATE_DIR: &str = ".savebridge";

/// Points at which a test can make a restore fail or stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    FileStaged,
    Verified,
    PreimageSaved,
    BeforeCommit,
    Swapped(usize),
    BeforeCommitRecord,
    Committed,
}

pub type Hook<'a> = &'a mut dyn FnMut(Event) -> io::Result<()>;

/// Last word on a restore, given the replaced save, already moved aside, or
/// `None` if there was none. After an error it is put back.
pub type Check<'a> = &'a mut dyn FnMut(Option<&Path>) -> Result<()>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum State {
    /// Destinations may only have been moved to their backups.
    Staging,
    PreimageSaved,
    /// Stages are being renamed into place.
    Committing,
    /// Every destination was verified; only cleanup is left.
    Committed,
    RollingBack,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Placement {
    destination: PathBuf,
    title_id: String,
    had_destination: bool,
    files: Vec<FileEntry>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Journal {
    schema: u32,
    id: String,
    created_at: String,
    state: State,
    transfer_id: String,
    manifest_sha256: String,
    placements: Vec<Placement>,
    /// How the replaced saves are kept.
    #[serde(default)]
    keep: VersionKind,
    #[serde(default)]
    error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Receipt {
    pub transaction_id: String,
    /// The restore succeeded but cleanup did not; recovery will finish it.
    pub cleanup_pending: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryOutcome {
    /// The interrupted restore was undone.
    RolledBack,
    /// The interrupted restore was finished.
    Completed,
    /// Nothing was lost, but the problem must be solved before retrying.
    Pending(String),
    /// The caller did not allow it now. Nothing was touched.
    Postponed,
}

#[derive(Debug, Clone)]
pub struct Recovery {
    pub transaction_id: String,
    pub outcome: RecoveryOutcome,
    /// Save folders of the restore; empty if its journal cannot be read.
    pub destinations: Vec<PathBuf>,
    /// Versions set aside because they were not part of the transfer.
    pub conflicts: Vec<PathBuf>,
}

impl Placement {
    fn beside(&self, tx: &str, index: usize, suffix: &str) -> PathBuf {
        let parent = self.destination.parent().unwrap_or(&self.destination);
        parent
            .join(STATE_DIR)
            .join(format!("{tx}.{index}.{suffix}"))
    }
}

/// Exclusive across processes; released when dropped, even after a crash.
fn lock(dir: &Path) -> Result<File> {
    fsutil::ensure_dir(dir).transaction("state folder")?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(dir.join("lock"))
        .transaction("open lock")?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => {
            Err(Error::Transaction("another transfer is in progress".into()))
        }
        Err(TryLockError::Error(e)) => Err(e).transaction("lock"),
    }
}

fn lock_destinations(placements: &[Placement]) -> Result<Vec<File>> {
    let mut dirs: Vec<PathBuf> = placements
        .iter()
        .filter_map(|p| p.destination.parent())
        .map(|p| p.join(STATE_DIR))
        .collect();
    dirs.sort();
    dirs.dedup_by_key(|d| paths::key(&d.to_string_lossy()));
    dirs.iter().map(|d| lock(d)).collect()
}

/// Returns the absolute path and whether a save is already there.
fn check_destination(path: &Path) -> Result<(PathBuf, bool)> {
    let fail = |m: &str| Err(Error::Transaction(format!("{}: {m}", path.display())));
    let dest = std::path::absolute(path).transaction("resolve destination")?;
    let (Some(parent), Some(_)) = (dest.parent(), dest.file_name()) else {
        return fail("cannot restore into a drive root");
    };
    if dest
        .components()
        .any(|c| c.as_os_str().eq_ignore_ascii_case(STATE_DIR))
    {
        return fail("is reserved for SaveBridge");
    }
    if !fsutil::is_real_dir(parent).unwrap_or(false) {
        return fail("the parent folder does not exist or is a link");
    }
    if !fsutil::exists(&dest).transaction("check destination")? {
        return Ok((dest, false));
    }
    if !fsutil::is_real_dir(&dest).transaction("check destination")? {
        return fail("is not a folder, or is a link");
    }
    Ok((dest, true))
}

fn check_disjoint(placements: &[Placement]) -> Result<()> {
    let keys: Vec<PathBuf> = placements
        .iter()
        .map(|p| PathBuf::from(paths::key(&p.destination.to_string_lossy())))
        .collect();
    for (i, a) in keys.iter().enumerate() {
        if keys[..i]
            .iter()
            .any(|b| a.starts_with(b) || b.starts_with(a))
        {
            return Err(Error::Transaction(
                "two titles use the same or nested folders".into(),
            ));
        }
    }
    Ok(())
}

struct Transaction<'a> {
    journal: Journal,
    path: &'a Path,
    conflicts: Vec<PathBuf>,
}

impl Transaction<'_> {
    fn record(&mut self, state: State) -> io::Result<()> {
        self.journal.state = state;
        fsutil::write_json(self.path, &self.journal)
    }

    fn paths(&self, index: usize) -> (PathBuf, PathBuf, PathBuf) {
        let (p, id) = (&self.journal.placements[index], &self.journal.id);
        (
            p.destination.clone(),
            p.beside(id, index, "stage"),
            p.beside(id, index, "backup"),
        )
    }

    fn each(&self) -> std::ops::Range<usize> {
        0..self.journal.placements.len()
    }

    fn matches(&self, index: usize, tree: &Path) -> io::Result<bool> {
        fsutil::matches_inventory(tree, &self.journal.placements[index].files)
    }

    fn run(
        &mut self,
        archive: &mut Archive,
        titles: &[Title],
        check: Check,
        hook: Hook,
    ) -> Result<()> {
        for i in self.each() {
            self.stage(archive, i, &titles[i], hook)?;
        }
        for i in self.each() {
            let (dest, stage, _) = self.paths(i);
            for name in manifest::LOCAL_FILES {
                if fsutil::exists(&dest.join(name)).transaction("read current save")? {
                    fs::copy(dest.join(name), stage.join(name))
                        .transaction("keep the emulator's own files")?;
                }
            }
        }
        for i in self.each() {
            if !self
                .matches(i, &self.paths(i).1)
                .transaction("verify staged data")?
            {
                return Err(Error::Transaction("staged data failed verification".into()));
            }
        }
        hook(Event::Verified).transaction("verify")?;

        for i in self.each() {
            let (dest, _, backup) = self.paths(i);
            let (_, exists) = check_destination(&dest)?;
            if exists != self.journal.placements[i].had_destination {
                return Err(Error::Transaction(
                    "the save folder changed during transfer".into(),
                ));
            }
            if exists {
                fsutil::rename(&dest, &backup)
                    .transaction("set the current save aside (is the game still open?)")?;
            }
        }
        self.record(State::PreimageSaved)
            .transaction("write journal")?;
        hook(Event::PreimageSaved).transaction("save previous version")?;
        for i in self.each() {
            let backup = self.paths(i).2;
            check(
                self.journal.placements[i]
                    .had_destination
                    .then_some(&*backup),
            )?;
        }

        self.record(State::Committing)
            .transaction("write journal")?;
        hook(Event::BeforeCommit).transaction("commit")?;
        for i in self.each() {
            let (dest, stage, _) = self.paths(i);
            if fsutil::exists(&dest).transaction("commit")? {
                return Err(Error::Transaction(
                    "the save folder reappeared during commit".into(),
                ));
            }
            fsutil::rename(&stage, &dest).transaction("commit")?;
            hook(Event::Swapped(i)).transaction("commit")?;
        }
        for i in self.each() {
            if !self
                .matches(i, &self.paths(i).0)
                .transaction("verify restored save")?
            {
                return Err(Error::Transaction(
                    "the restored save failed verification".into(),
                ));
            }
        }
        hook(Event::BeforeCommitRecord).transaction("commit")?;
        self.record(State::Committed).transaction("write journal")
    }

    fn stage(&self, archive: &mut Archive, i: usize, title: &Title, hook: Hook) -> Result<()> {
        let stage = self.paths(i).1;
        fs::create_dir(&stage).transaction("create staging folder")?;
        for dir in archive.directories() {
            if let Some(rel) = paths::strip_root(dir, &title.root)
                && !manifest::is_metadata(&format!("{rel}/"))
            {
                fs::create_dir_all(stage.join(rel)).transaction("create staging folder")?;
            }
        }
        for entry in archive.manifest().files.clone() {
            let Some(rel) = paths::strip_root(&entry.path, &title.root) else {
                continue;
            };
            if manifest::is_metadata(rel) {
                archive.copy_verified(&entry, &mut io::sink())?;
                continue;
            }
            let target = stage.join(rel);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).transaction("create staging folder")?;
            }
            let mut out = File::create_new(&target).transaction("create staged file")?;
            archive.copy_verified(&entry, &mut out)?;
            out.sync_all().transaction("write staged file")?;
            hook(Event::FileStaged).transaction("write staged file")?;
        }
        Ok(())
    }

    /// Clears a destination: incoming data is parked for deletion, anything
    /// else is kept as a conflict.
    fn vacate(&mut self, i: usize) -> io::Result<()> {
        let dest = self.paths(i).0;
        if self.matches(i, &dest).unwrap_or(false) {
            let discard = self.journal.placements[i].beside(&self.journal.id, i, "discard");
            fsutil::remove_tree(&discard)?;
            fsutil::rename(&dest, &discard)
        } else {
            let kept = history::keep(&dest, &dest, VersionKind::Conflict, &self.journal.id)?;
            self.conflicts.push(kept);
            Ok(())
        }
    }

    /// Puts every previous save back. Safe to repeat until it succeeds.
    fn roll_back(&mut self) -> std::result::Result<(), String> {
        let may_have_swapped = matches!(self.journal.state, State::Committing | State::RollingBack);
        // If this cannot be written, restoring the save still matters more.
        let _ = self.record(State::RollingBack);
        let mut problems = Vec::new();
        for i in self.each() {
            if let Err(e) = self.roll_back_one(i, may_have_swapped) {
                let (dest, _, backup) = self.paths(i);
                problems.push(format!(
                    "{e} (save folder: {}, previous save: {})",
                    dest.display(),
                    backup.display()
                ));
            }
        }
        if problems.is_empty() {
            return fs::remove_file(self.path).map_err(|e| format!("remove journal: {e}"));
        }
        let message = problems.join("; ");
        self.journal.error = Some(message.clone());
        let _ = self.record(State::RollingBack);
        Err(message)
    }

    fn roll_back_one(&mut self, i: usize, may_have_swapped: bool) -> io::Result<()> {
        let (dest, stage, backup) = self.paths(i);
        let had = self.journal.placements[i].had_destination;
        let dest_exists = fsutil::exists(&dest)?;
        if fsutil::exists(&backup)? {
            if dest_exists {
                self.vacate(i)?;
            }
            fsutil::rename(&backup, &dest)?;
        } else if had && !dest_exists {
            return Err(io::Error::other("the save and its backup are both missing"));
        } else if !had
            && dest_exists
            && may_have_swapped
            && !fsutil::exists(&stage)?
            && self.matches(i, &dest).unwrap_or(false)
        {
            // Only untouched incoming data is removed; later progress stays.
            self.vacate(i)?;
        }
        self.remove_temporary(i)
    }

    fn remove_temporary(&self, i: usize) -> io::Result<()> {
        fsutil::remove_tree(&self.paths(i).1)?;
        fsutil::remove_tree(&self.journal.placements[i].beside(&self.journal.id, i, "discard"))
    }

    /// Moves replaced saves into the history and removes the journal.
    fn finish(&mut self) -> io::Result<()> {
        for i in self.each() {
            let (dest, _, backup) = self.paths(i);
            if fsutil::exists(&backup)? {
                history::keep(&dest, &backup, self.journal.keep, &self.journal.id)?;
            }
            self.remove_temporary(i)?;
            history::prune(&dest)?;
        }
        fs::remove_file(self.path)
    }

    /// Completes a commit that was interrupted after at least one swap.
    /// Returns false, having changed nothing, if it must be rolled back.
    fn roll_forward(&mut self) -> io::Result<bool> {
        let mut waiting = Vec::new();
        for i in self.each() {
            let (dest, stage, _) = self.paths(i);
            if fsutil::exists(&stage)? {
                if !self.matches(i, &stage).unwrap_or(false) {
                    return Ok(false);
                }
                waiting.push(i);
            } else if !fsutil::exists(&dest)? {
                return Ok(false);
            }
        }
        if waiting.len() == self.journal.placements.len() {
            return Ok(false);
        }
        for i in waiting {
            let (dest, stage, _) = self.paths(i);
            if fsutil::exists(&dest)? {
                self.vacate(i)?;
            }
            fsutil::rename(&stage, &dest)?;
        }
        self.record(State::Committed)?;
        Ok(true)
    }

    fn recover(&mut self) -> RecoveryOutcome {
        let pending = |e: io::Error| RecoveryOutcome::Pending(e.to_string());
        if self.journal.state == State::Committing {
            match self.roll_forward() {
                Ok(true) => {}
                Ok(false) => return self.recover_by_rollback(),
                Err(e) => return pending(e),
            }
        }
        if self.journal.state == State::Committed {
            return self
                .finish()
                .map_or_else(pending, |()| RecoveryOutcome::Completed);
        }
        self.recover_by_rollback()
    }

    fn recover_by_rollback(&mut self) -> RecoveryOutcome {
        self.roll_back()
            .map_or_else(RecoveryOutcome::Pending, |()| RecoveryOutcome::RolledBack)
    }
}

fn journals(state_root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for e in fs::read_dir(state_root)? {
        let path = e?.path();
        if path.extension().is_some_and(|x| x == "json") {
            out.push(path);
        }
    }
    out.sort();
    Ok(out)
}

fn read_journal(path: &Path) -> std::result::Result<Journal, String> {
    let raw = fs::read(path).map_err(|e| format!("unreadable journal: {e}"))?;
    let j: Journal = serde_json::from_slice(&raw).map_err(|e| format!("damaged journal: {e}"))?;
    let valid = j.schema == SCHEMA
        && path.file_stem().is_some_and(|s| s == j.id.as_str())
        && j.id.len() == 32
        && j.id.bytes().all(|b| b.is_ascii_hexdigit())
        && !j.placements.is_empty()
        && j.placements.iter().all(|p| {
            p.destination.is_absolute()
                && p.destination.parent().is_some()
                && !p.files.is_empty()
                && p.files.iter().all(|f| manifest::is_sha256(&f.sha256))
        });
    if valid {
        Ok(j)
    } else {
        Err("unsupported or inconsistent journal".into())
    }
}

/// Restores every title of `archive`, all or nothing. `resolve` returns the
/// save folder for a title. `state_root` holds the journals.
pub fn receive_titles(
    archive: &mut Archive,
    resolve: &mut dyn FnMut(&Title) -> Option<PathBuf>,
    state_root: &Path,
) -> Result<Receipt> {
    let keep = VersionKind::Previous;
    receive_titles_checked(archive, resolve, state_root, keep, &mut |_| Ok(()))
}

/// Like [`receive_titles`], but keeps the replaced saves as `keep`, and only
/// replaces them if `check` accepts each one.
pub fn receive_titles_checked(
    archive: &mut Archive,
    resolve: &mut dyn FnMut(&Title) -> Option<PathBuf>,
    state_root: &Path,
    keep: VersionKind,
    check: Check,
) -> Result<Receipt> {
    receive(archive, resolve, state_root, keep, check, &mut |_| Ok(()))
}

#[doc(hidden)]
pub fn receive_titles_with_hook(
    archive: &mut Archive,
    resolve: &mut dyn FnMut(&Title) -> Option<PathBuf>,
    state_root: &Path,
    keep: VersionKind,
    hook: Hook,
) -> Result<Receipt> {
    receive(archive, resolve, state_root, keep, &mut |_| Ok(()), hook)
}

fn receive(
    archive: &mut Archive,
    resolve: &mut dyn FnMut(&Title) -> Option<PathBuf>,
    state_root: &Path,
    keep: VersionKind,
    check: Check,
    hook: Hook,
) -> Result<Receipt> {
    let titles = archive.manifest().titles.clone();
    let mut placements = Vec::new();
    for t in &titles {
        let dest = resolve(t)
            .filter(|p| !p.as_os_str().is_empty())
            .ok_or_else(|| Error::MissingMapping(t.title_id.clone()))?;
        let (destination, had_destination) = check_destination(&dest)?;
        let files = archive.manifest().files.iter().filter_map(|f| {
            let rel = paths::strip_root(&f.path, &t.root)?;
            (!manifest::is_metadata(rel)).then(|| FileEntry {
                path: rel.into(),
                ..f.clone()
            })
        });
        placements.push(Placement {
            destination,
            title_id: t.title_id.clone(),
            had_destination,
            files: files.collect(),
        });
    }
    check_disjoint(&placements)?;

    let _state_lock = lock(state_root)?;
    let _destination_locks = lock_destinations(&placements)?;
    // A save still waiting for recovery must not be buried under a new one.
    for path in journals(state_root).transaction("read state folder")? {
        let clear = read_journal(&path).is_ok_and(|j| {
            let mut all = placements.clone();
            all.extend(j.placements);
            check_disjoint(&all).is_ok()
        });
        if !clear {
            return Err(Error::Transaction(format!(
                "an earlier transfer must be recovered first ({})",
                path.display()
            )));
        }
    }
    for p in &mut placements {
        p.had_destination = check_destination(&p.destination)?.1;
    }

    let id = fsutil::new_id();
    let path = state_root.join(format!("{id}.json"));
    let mut tx = Transaction {
        journal: Journal {
            schema: SCHEMA,
            id: id.clone(),
            created_at: OffsetDateTime::now_utc()
                .format(&Rfc3339)
                .unwrap_or_default(),
            state: State::Staging,
            transfer_id: archive.manifest().transfer_id.clone(),
            manifest_sha256: archive.manifest_sha256().to_owned(),
            placements,
            keep,
            error: None,
        },
        path: &path,
        conflicts: Vec::new(),
    };
    tx.record(State::Staging).transaction("write journal")?;
    if let Err(e) = tx.run(archive, &titles, check, hook) {
        return Err(match tx.roll_back() {
            Ok(()) => e,
            Err(rollback) => Error::RollbackPending(format!("{e}; {rollback}")),
        });
    }
    let cleanup = hook(Event::Committed).and_then(|()| tx.finish());
    Ok(Receipt {
        transaction_id: id,
        cleanup_pending: cleanup.err().map(|e| e.to_string()),
    })
}

/// Finishes or undoes interrupted restores. Run it when the application starts
/// and before each transfer. Repeating it is harmless.
pub fn recover(state_root: &Path) -> Result<Vec<Recovery>> {
    recover_if(state_root, &mut |_| true)
}

/// Like [`recover`], but only for the restores whose save folders `allowed`
/// accepts.
pub fn recover_if(
    state_root: &Path,
    allowed: &mut dyn FnMut(&[PathBuf]) -> bool,
) -> Result<Vec<Recovery>> {
    if !fsutil::exists(state_root).transaction("read state folder")? {
        return Ok(Vec::new());
    }
    let _state_lock = lock(state_root)?;
    let mut out = Vec::new();
    for path in journals(state_root).transaction("read state folder")? {
        let transaction_id = path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut conflicts = Vec::new();
        let mut destinations = Vec::new();
        let outcome = match read_journal(&path) {
            Err(e) => RecoveryOutcome::Pending(e),
            Ok(journal) => {
                destinations.extend(journal.placements.iter().map(|p| p.destination.clone()));
                let missing = journal
                    .placements
                    .iter()
                    .filter_map(|p| p.destination.parent())
                    .find(|p| !fsutil::is_real_dir(p).unwrap_or(false));
                if !allowed(&destinations) {
                    RecoveryOutcome::Postponed
                } else if let Some(p) = missing {
                    RecoveryOutcome::Pending(format!("{} is not available", p.display()))
                } else {
                    match lock_destinations(&journal.placements) {
                        Err(e) => RecoveryOutcome::Pending(e.to_string()),
                        Ok(_locks) => {
                            let mut tx = Transaction {
                                journal,
                                path: &path,
                                conflicts: Vec::new(),
                            };
                            let outcome = tx.recover();
                            conflicts = tx.conflicts;
                            outcome
                        }
                    }
                }
            }
        };
        out.push(Recovery {
            transaction_id,
            outcome,
            destinations,
            conflicts,
        });
    }
    Ok(out)
}
