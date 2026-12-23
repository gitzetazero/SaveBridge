//! Previous versions of each save, kept beside it in `.savebridge/history`.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::fsutil;

/// Replaced saves kept per destination.
pub const KEEP_VERSIONS: usize = 5;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VersionKind {
    /// The save that a transfer replaced.
    #[default]
    Previous,
    /// Data that appeared or changed while a transfer was interrupted, or a
    /// save the user chose not to use. Never deleted automatically.
    Conflict,
}

#[derive(Debug, Clone)]
pub struct Version {
    pub kind: VersionKind,
    pub path: PathBuf,
}

fn folder(dest: &Path) -> io::Result<PathBuf> {
    match (dest.parent(), dest.file_name()) {
        (Some(p), Some(n)) => Ok(p.join(".savebridge").join("history").join(n)),
        _ => Err(io::Error::other("destination has no parent folder")),
    }
}

/// Versions of `dest`, oldest first.
pub fn list_versions(dest: &Path) -> io::Result<Vec<Version>> {
    let dir = folder(&std::path::absolute(dest)?)?;
    if !fsutil::exists(&dir)? {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for e in fs::read_dir(dir)? {
        let path = e?.path();
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        let kind = if name.ends_with("-previous") {
            VersionKind::Previous
        } else if name.ends_with("-conflict") {
            VersionKind::Conflict
        } else {
            continue;
        };
        out.push(Version { kind, path });
    }
    // Names start with a UTC timestamp, so this is chronological.
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// Moves `tree` into the history of `dest`.
pub(crate) fn keep(dest: &Path, tree: &Path, kind: VersionKind, tx: &str) -> io::Result<PathBuf> {
    let dir = folder(dest)?;
    fsutil::ensure_dir(&dir)?;
    let t = OffsetDateTime::now_utc();
    let suffix = match kind {
        VersionKind::Previous => "previous",
        VersionKind::Conflict => "conflict",
    };
    let target = dir.join(format!(
        "{:04}{:02}{:02}T{:02}{:02}{:02}.{:09}Z-{tx}-{suffix}",
        t.year(),
        u8::from(t.month()),
        t.day(),
        t.hour(),
        t.minute(),
        t.second(),
        t.nanosecond()
    ));
    fsutil::rename(tree, &target)?;
    Ok(target)
}

/// Deletes the oldest replaced saves beyond [`KEEP_VERSIONS`].
pub(crate) fn prune(dest: &Path) -> io::Result<()> {
    let mut previous = list_versions(dest)?;
    previous.retain(|v| v.kind == VersionKind::Previous);
    let excess = previous.len().saturating_sub(KEEP_VERSIONS);
    previous[..excess]
        .iter()
        .try_for_each(|v| fsutil::remove_tree(&v.path))
}
