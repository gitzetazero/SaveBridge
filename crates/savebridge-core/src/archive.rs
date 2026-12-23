//! Reading and writing manifest-bearing archives.

use std::{
    collections::HashMap,
    fs::File,
    io::Write,
    path::{Path, PathBuf},
};

use sha2::{Digest, Sha256};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

use crate::{
    Error, FileEntry, Game, Limits, MANIFEST_NAME, Manifest, Profile, Result, Title,
    error::Context, fsutil, manifest, zipfile,
};

/// Archive layout shared with NX-Save-Sync: `temp/<title id>/...`.
const PREFIX: &str = "temp";

/// An archive whose structure and manifest have been validated. File contents
/// are verified as they are read.
pub struct Archive {
    file: File,
    entries: HashMap<String, zipfile::Entry>,
    directories: Vec<String>,
    manifest: Manifest,
    manifest_sha256: String,
}

impl Archive {
    pub fn open(path: &Path, limits: &Limits) -> Result<Archive> {
        let mut file = File::open(path).archive("open")?;
        let (dirs, files): (Vec<_>, Vec<_>) = zipfile::read_entries(&mut file, limits)?
            .into_iter()
            .partition(|e| e.is_dir);
        let mut entries: HashMap<_, _> = files.into_iter().map(|e| (e.name.clone(), e)).collect();
        let Some(entry) = entries.remove(MANIFEST_NAME) else {
            return Err(Error::Manifest(
                "missing; the sender needs a newer version".into(),
            ));
        };
        let mut raw = Vec::new();
        zipfile::extract(&mut file, &entry, &mut raw)?;
        let manifest = Manifest::parse(&raw, limits)?;
        if manifest.files.len() != entries.len() {
            return Err(Error::Manifest(
                "file list does not match the archive".into(),
            ));
        }
        for f in &manifest.files {
            if entries.get(&f.path).is_none_or(|e| e.size != f.size) {
                return Err(Error::Manifest(format!(
                    "{:?} does not match the archive",
                    f.path
                )));
            }
        }
        Ok(Archive {
            file,
            entries,
            directories: dirs.into_iter().map(|e| e.name).collect(),
            manifest,
            manifest_sha256: fsutil::hex(&Sha256::digest(&raw)),
        })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn manifest_sha256(&self) -> &str {
        &self.manifest_sha256
    }

    pub(crate) fn directories(&self) -> &[String] {
        &self.directories
    }

    /// Writes one file's contents to `out`, checking CRC, size and SHA-256.
    pub(crate) fn copy_verified(&mut self, f: &FileEntry, out: &mut impl Write) -> Result<()> {
        if zipfile::extract(&mut self.file, &self.entries[&f.path], out)? != f.sha256 {
            return Err(Error::Archive(format!("{:?} failed verification", f.path)));
        }
        Ok(())
    }
}

/// A save folder to send.
pub struct SourceTitle {
    pub title_id: String,
    pub folder: PathBuf,
    pub name: Option<String>,
    pub profile: Option<Profile>,
}

/// Packs save folders into `out`, reading them in place. Fails if a save is
/// empty or changes while it is being read, for example by a running emulator.
pub fn build_archive(out: &Path, sources: &[SourceTitle], limits: &Limits) -> Result<Manifest> {
    let partial = out.with_extension("partial");
    let result = write_archive(&partial, sources, limits).and_then(|()| {
        // The receiver's own checks must accept it before it is published.
        let manifest = Archive::open(&partial, limits)?.manifest;
        fsutil::rename(&partial, out).archive("save archive")?;
        Ok(manifest)
    });
    if result.is_err() {
        let _ = std::fs::remove_file(&partial);
    }
    result
}

fn scan(folder: &Path) -> Result<Vec<fsutil::Walked>> {
    let mut found =
        fsutil::walk(folder).archive(&format!("read save folder {}", folder.display()))?;
    // SaveBridge's own state is never part of a save.
    found.retain(|w| {
        w.relative.split('/').next() != Some(".savebridge") && !manifest::is_local(&w.relative)
    });
    Ok(found)
}

/// Fails if `folder` is no longer as `before` found it.
fn check_unchanged(before: &[fsutil::Walked], folder: &Path) -> Result<()> {
    let stamp = |v: &[fsutil::Walked]| -> Vec<_> {
        v.iter()
            .map(|w| {
                let file = w
                    .meta
                    .is_file()
                    .then(|| (w.meta.len(), w.meta.modified().ok()));
                (w.relative.clone(), file)
            })
            .collect()
    };
    if stamp(before) != stamp(&scan(folder)?) {
        return Err(Error::Archive(
            "the save changed while it was being read; close the game and retry".into(),
        ));
    }
    Ok(())
}

/// The content of a save folder, without files that belong to one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inventory {
    pub dirs: Vec<String>,
    pub files: Vec<FileEntry>,
}

/// Lists and hashes a save folder. `None` if it does not exist or has no files.
pub fn inventory(folder: &Path, limits: &Limits) -> Result<Option<Inventory>> {
    if !fsutil::exists(folder).archive("read save folder")? {
        return Ok(None);
    }
    let before = scan(folder)?;
    let mut out = Inventory {
        dirs: Vec::new(),
        files: Vec::new(),
    };
    for w in &before {
        if w.meta.is_dir() {
            out.dirs.push(w.relative.clone());
            continue;
        }
        let mut src = File::open(&w.path).archive(&format!("open {:?}", w.relative))?;
        let (size, sha256) = fsutil::copy_hashed(&mut src, &mut std::io::sink(), limits.per_file)
            .archive(&format!("read {:?}", w.relative))?;
        out.files.push(FileEntry {
            path: w.relative.clone(),
            size,
            sha256,
        });
    }
    check_unchanged(&before, folder)?;
    Ok((!out.files.is_empty()).then_some(out))
}

fn write_archive(path: &Path, sources: &[SourceTitle], limits: &Limits) -> Result<()> {
    let mut zip = zipfile::Writer::create(path).archive("create archive")?;
    let mut files = Vec::new();
    let mut titles = Vec::new();
    for s in sources {
        let root = format!("{PREFIX}/{}", s.title_id);
        let before = scan(&s.folder)?;
        for w in &before {
            let name = format!("{root}/{}", w.relative);
            if w.meta.is_dir() {
                zip.add_dir(&name).archive("write archive")?;
                continue;
            }
            let mut src = File::open(&w.path).archive(&format!("open {:?}", w.relative))?;
            let (size, sha256) = zip
                .add_file(&name, &mut src, limits.per_file)
                .archive(&format!("pack {:?}", w.relative))?;
            files.push(FileEntry {
                path: name,
                size,
                sha256,
            });
        }
        check_unchanged(&before, &s.folder)?;
        titles.push(Title {
            title_id: s.title_id.clone(),
            root,
            game: Some(Game {
                title_id: Some(s.title_id.clone()),
                name: s.name.clone(),
            }),
            profile: s.profile.clone(),
        });
    }
    let manifest = Manifest {
        protocol_version: manifest::PROTOCOL_VERSION,
        transfer_id: fsutil::new_id(),
        created_at: OffsetDateTime::now_utc().format(&Rfc3339).ok(),
        titles,
        files,
        sender: Some(serde_json::json!({ "application": "SaveBridge" })),
    };
    manifest.validate(limits)?;
    let json = serde_json::to_vec_pretty(&manifest).map_err(|e| Error::Manifest(e.to_string()))?;
    zip.add_file(MANIFEST_NAME, &mut &json[..], limits.manifest_bytes)
        .archive("write manifest")?;
    zip.finish().archive("write archive")
}
