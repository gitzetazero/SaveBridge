//! Protocol v1 manifest model and validation.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Error, Result, paths};

pub const PROTOCOL_VERSION: u64 = 1;
pub const MANIFEST_NAME: &str = "savebridge-manifest.json";
/// Folder the Switch app adds with the title name; it is not save data.
const TITLE_NAME_DIR: &str = "Title_Name";
/// Files that emulators and JKSV keep beside a save to describe its container.
/// They stay on the device they belong to.
pub(crate) const LOCAL_FILES: [&str; 2] = [".yuzu_save_size", ".nx_save_meta.bin"];

/// True for a path, relative to a save folder, that must not be transferred.
pub(crate) fn is_local(relative: &str) -> bool {
    LOCAL_FILES.iter().any(|f| f.eq_ignore_ascii_case(relative))
}

#[derive(Debug, Clone)]
pub struct Limits {
    pub files: usize,
    pub total: u64,
    pub per_file: u64,
    pub manifest_bytes: u64,
    pub path_length: usize,
    pub depth: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            files: 10_000,
            total: 2 << 30,
            per_file: 512 << 20,
            // 10,000 entries with maximum-length paths fit in this.
            manifest_bytes: 16 << 20,
            path_length: 240,
            depth: 32,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileEntry {
    pub path: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Game {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Title {
    pub title_id: String,
    pub root: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game: Option<Game>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Profile>,
}

impl Title {
    pub fn display_name(&self) -> &str {
        self.game
            .as_ref()
            .and_then(|g| g.name.as_deref())
            .unwrap_or(&self.title_id)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub protocol_version: u64,
    pub transfer_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<String>,
    pub titles: Vec<Title>,
    pub files: Vec<FileEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sender: Option<Value>,
}

/// True for paths (relative to a title root) that are metadata, not save data.
pub(crate) fn is_metadata(relative: &str) -> bool {
    is_local(relative) || paths::strip_root(relative, TITLE_NAME_DIR).is_some()
}

pub fn is_title_id(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn is_sha256(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn check(ok: bool, message: impl Into<String>) -> Result<()> {
    if ok {
        Ok(())
    } else {
        Err(Error::Manifest(message.into()))
    }
}

impl Manifest {
    pub fn parse(bytes: &[u8], limits: &Limits) -> Result<Manifest> {
        let m: Manifest =
            serde_json::from_slice(bytes).map_err(|e| Error::Manifest(e.to_string()))?;
        m.validate(limits)?;
        Ok(m)
    }

    pub fn validate(&self, limits: &Limits) -> Result<()> {
        check(
            self.protocol_version == PROTOCOL_VERSION,
            "unsupported protocol_version",
        )?;
        let id = &self.transfer_id;
        check(
            (1..=128).contains(&id.len())
                && id
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b)),
            "invalid transfer_id",
        )?;

        check(self.files.len() <= limits.files, "too many files")?;
        let mut total = 0u64;
        for f in &self.files {
            check(
                paths::is_safe(&f.path, limits),
                format!("unsafe path {:?}", f.path),
            )?;
            check(
                paths::key(&f.path) != MANIFEST_NAME,
                "manifest cannot list itself",
            )?;
            check(
                f.size <= limits.per_file,
                format!("{:?} is too large", f.path),
            )?;
            check(
                is_sha256(&f.sha256),
                format!("invalid sha256 for {:?}", f.path),
            )?;
            total = total.saturating_add(f.size);
        }
        check(total <= limits.total, "total size limit exceeded")?;
        if let Some(problem) = paths::find_collision(self.files.iter().map(|f| f.path.as_str())) {
            return Err(Error::Manifest(problem));
        }

        check(
            (1..=1024).contains(&self.titles.len()),
            "invalid number of titles",
        )?;
        for (i, t) in self.titles.iter().enumerate() {
            check(is_title_id(&t.title_id), "invalid title_id")?;
            check(paths::is_safe(&t.root, limits), "invalid title root")?;
            if let Some(g) = &t.game {
                if let Some(id) = &g.title_id {
                    check(
                        id.eq_ignore_ascii_case(&t.title_id),
                        "game title_id mismatch",
                    )?;
                }
                check_text(g.name.as_deref(), 512, "game name")?;
            }
            if let Some(p) = &t.profile {
                check_text(p.name.as_deref(), 256, "profile name")?;
                check_text(p.user_id.as_deref(), 128, "profile user_id")?;
            }
            let root = paths::key(&t.root);
            for other in &self.titles[..i] {
                check(
                    !other.title_id.eq_ignore_ascii_case(&t.title_id),
                    "duplicate title_id",
                )?;
                let o = paths::key(&other.root);
                check(
                    o != root
                        && !o.starts_with(&format!("{root}/"))
                        && !root.starts_with(&format!("{o}/")),
                    "overlapping title roots",
                )?;
            }
            // Restoring a title without data would replace a save with nothing.
            check(
                self.files
                    .iter()
                    .filter_map(|f| paths::strip_root(&f.path, &t.root))
                    .any(|rel| !is_metadata(rel)),
                format!("title {} contains no save files", t.title_id),
            )?;
        }
        for f in &self.files {
            check(
                self.titles
                    .iter()
                    .any(|t| paths::strip_root(&f.path, &t.root).is_some()),
                format!("{:?} does not belong to a title", f.path),
            )?;
        }
        Ok(())
    }
}

fn check_text(s: Option<&str>, max: usize, what: &str) -> Result<()> {
    check(
        s.is_none_or(|s| s.chars().count() <= max && !s.chars().any(char::is_control)),
        format!("invalid {what}"),
    )
}
