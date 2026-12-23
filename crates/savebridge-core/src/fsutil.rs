//! Small filesystem helpers with the durability and link rules used here.

use std::{
    collections::HashMap,
    fs::{self, File},
    hash::{BuildHasher, Hasher, RandomState},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::manifest::{self, FileEntry};

/// A unique 32-digit hex identifier. Unique, not secret.
pub fn new_id() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let half = || {
        // Each RandomState is keyed from operating system randomness.
        let mut h = RandomState::new().build_hasher();
        h.write_u128(now);
        h.write_u64(n);
        h.write_u32(std::process::id());
        h.finish()
    };
    format!("{:016x}{:016x}", half(), half())
}

pub fn exists(path: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

pub fn is_link(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    meta.file_type().is_symlink()
}

/// True if `path` is a real directory rather than a link to one.
pub fn is_real_dir(path: &Path) -> io::Result<bool> {
    let meta = fs::symlink_metadata(path)?;
    Ok(meta.is_dir() && !is_link(&meta))
}

pub fn ensure_dir(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    if is_real_dir(path)? {
        Ok(())
    } else {
        Err(io::Error::other("path is a link"))
    }
}

/// Renames within a volume. On Windows, antivirus and indexers hold files open
/// briefly, so access errors are retried for a short, bounded time.
pub fn rename(from: &Path, to: &Path) -> io::Result<()> {
    let mut attempts = 0;
    loop {
        match fs::rename(from, to) {
            Err(e)
                if cfg!(windows)
                    && attempts < 8
                    && (e.kind() == io::ErrorKind::PermissionDenied
                        || e.raw_os_error() == Some(32)) =>
            {
                attempts += 1;
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(e) => return Err(e),
            Ok(()) => {
                sync_dir(to.parent());
                return Ok(());
            }
        }
    }
}

/// Best effort: Windows has no directory sync.
fn sync_dir(dir: Option<&Path>) {
    if cfg!(unix)
        && let Some(f) = dir.and_then(|d| File::open(d).ok())
    {
        let _ = f.sync_all();
    }
}

pub fn remove_tree(path: &Path) -> io::Result<()> {
    if !exists(path)? {
        return Ok(());
    }
    if !is_real_dir(path)? {
        return Err(io::Error::other(
            "refusing to remove something that is not a folder",
        ));
    }
    fs::remove_dir_all(path)
}

/// Writes a file whole or not at all.
pub fn write_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let tmp = path.with_extension("json.tmp");
    let mut f = File::create(&tmp)?;
    f.write_all(&serde_json::to_vec(value)?)?;
    f.sync_all()?;
    drop(f);
    rename(&tmp, path)
}

/// Copies at most `limit` bytes and returns the size and SHA-256. Reading past
/// `limit` is an error, so a lying size field cannot fill the disk.
pub fn copy_hashed(r: &mut impl Read, w: &mut impl Write, limit: u64) -> io::Result<(u64, String)> {
    let mut hash = Sha256::new();
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        total += n as u64;
        if total > limit {
            return Err(io::Error::other("more data than declared"));
        }
        hash.update(&buf[..n]);
        w.write_all(&buf[..n])?;
    }
    Ok((total, hex(&hash.finalize())))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub struct Walked {
    /// Path relative to the walked root, with forward slashes.
    pub relative: String,
    pub path: PathBuf,
    pub meta: fs::Metadata,
}

/// Lists a tree in name order. Fails on links and special files.
pub fn walk(root: &Path) -> io::Result<Vec<Walked>> {
    fn visit(dir: &Path, prefix: &str, out: &mut Vec<Walked>) -> io::Result<()> {
        let mut entries = fs::read_dir(dir)?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let name = e.file_name();
            let name = name
                .to_str()
                .ok_or_else(|| io::Error::other("file name is not Unicode"))?;
            let path = e.path();
            let meta = fs::symlink_metadata(&path)?;
            if is_link(&meta) || !(meta.is_dir() || meta.is_file()) {
                return Err(io::Error::other(format!(
                    "{name:?} is a link or special file"
                )));
            }
            let relative = format!("{prefix}{name}");
            let children = meta
                .is_dir()
                .then(|| (path.clone(), format!("{relative}/")));
            out.push(Walked {
                relative,
                path,
                meta,
            });
            if let Some((path, prefix)) = children {
                visit(&path, &prefix, out)?;
            }
        }
        Ok(())
    }
    if !is_real_dir(root)? {
        return Err(io::Error::other("not a folder"));
    }
    let mut out = Vec::new();
    visit(root, "", &mut out)?;
    Ok(out)
}

/// True if `root` holds exactly `files`, byte for byte, apart from the
/// emulator's own files.
pub fn matches_inventory(root: &Path, files: &[FileEntry]) -> io::Result<bool> {
    let expected: HashMap<&str, &FileEntry> = files.iter().map(|f| (f.path.as_str(), f)).collect();
    let found: Vec<Walked> = walk(root)?
        .into_iter()
        .filter(|w| w.meta.is_file() && !manifest::is_local(&w.relative))
        .collect();
    if found.len() != expected.len() {
        return Ok(false);
    }
    for w in found {
        let Some(e) = expected.get(w.relative.as_str()) else {
            return Ok(false);
        };
        if w.meta.len() != e.size {
            return Ok(false);
        }
        let (size, hash) = copy_hashed(&mut File::open(&w.path)?, &mut io::sink(), u64::MAX)?;
        if size != e.size || hash != e.sha256 {
            return Ok(false);
        }
    }
    Ok(true)
}
