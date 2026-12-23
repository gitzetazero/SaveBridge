//! Where the emulators keep their saves, and whether they are open.
//!
//! Both come from the same program, so they share almost everything.

use std::{
    collections::BTreeMap,
    fs, io,
    path::{Path, PathBuf},
};

use savebridge_link::{FileMeta, Listing};
use serde::{Deserialize, Serialize};

use crate::system::{self, Process};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Fritchii,
    Eden,
}

impl Kind {
    pub const ALL: [Kind; 2] = [Kind::Fritchii, Kind::Eden];

    pub fn name(self) -> &'static str {
        match self {
            Kind::Fritchii => "Fritchii",
            Kind::Eden => "Eden",
        }
    }

    /// The usual name of its program.
    pub fn program(self) -> &'static str {
        match self {
            Kind::Fritchii => "fritchii.exe",
            Kind::Eden => "eden.exe",
        }
    }

    /// True for its programs, also with something added: `eden-cli.exe`.
    pub fn is_program(self, name: &str) -> bool {
        let names: &[&str] = match self {
            Kind::Fritchii => &["fritchii", "lichii"],
            Kind::Eden => &["eden"],
        };
        let name = name.to_ascii_lowercase();
        let Some(name) = name.strip_suffix(".exe") else {
            return false;
        };
        names.iter().any(|n| {
            let rest = name.strip_prefix(n);
            rest.is_some_and(|r| !r.starts_with(|c: char| c.is_ascii_alphabetic()))
        })
    }

    /// Its folder in `%APPDATA%`, if it is known.
    fn roaming(self) -> Option<&'static str> {
        match self {
            Kind::Fritchii => None,
            Kind::Eden => Some("eden"),
        }
    }
}

/// An emulator on this PC. At least one of the two folders is known.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Emulator {
    pub kind: Kind,
    /// Folder of the program.
    pub program: Option<PathBuf>,
    /// Folder with its data, only if the user chose it.
    pub data: Option<PathBuf>,
}

/// Why the saves cannot be found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Problem {
    /// It was never opened, or its data is in an unknown place.
    NoData,
    /// Its settings cannot be understood, or name a folder that is not there.
    Settings,
    NotThisEmulator,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// System data, with the names of the profiles.
    pub nand: PathBuf,
    /// The folder that has `user/save`.
    pub saves: PathBuf,
    /// Games that share their save with Ryujinx, whichever has the real folder.
    pub linked: Vec<u64>,
}

impl Places {
    /// True if `folder` is inside, however it is written.
    pub fn hold(&self, folder: &Path) -> bool {
        real(folder).starts_with(real(&self.saves))
    }
}

/// The path without links. The end of it may not exist yet.
fn real(path: &Path) -> PathBuf {
    if let Ok(real) = fs::canonicalize(path) {
        return real;
    }
    match (path.parent(), path.file_name()) {
        (Some(parent), Some(name)) => real(parent).join(name),
        _ => path.into(),
    }
}

fn has_program(kind: Kind, folder: &Path) -> bool {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter(|e| e.path().is_file())
        .any(|e| kind.is_program(&e.file_name().to_string_lossy()))
}

fn has_data(folder: &Path) -> bool {
    folder.join("nand").is_dir() || folder.join("config/qt-config.ini").is_file()
}

impl Emulator {
    /// What the user means by `folder`: where the program or its data is.
    pub fn choose(kind: Kind, folder: &Path) -> Result<Emulator, Problem> {
        let with = |program: Option<&Path>, data: Option<&Path>| Emulator {
            kind,
            program: program.map(Into::into),
            data: data.map(Into::into),
        };
        if has_program(kind, folder) {
            return Ok(with(Some(folder), None));
        }
        let parent = folder.parent();
        for other in Kind::ALL.into_iter().filter(|k| *k != kind) {
            let inside = parent.filter(|p| is_user(folder) && has_program(other, p));
            if has_program(other, folder) || inside.is_some() {
                return Err(Problem::NotThisEmulator);
            }
        }
        if !has_data(folder) {
            return Err(Problem::NotThisEmulator);
        }
        match parent.filter(|p| is_user(folder) && has_program(kind, p)) {
            Some(program) => Ok(with(Some(program), None)),
            None => Ok(with(None, Some(folder))),
        }
    }

    /// `appdata` is `%APPDATA%`.
    pub fn places(&self, appdata: Option<&Path>) -> Result<Places, Problem> {
        let portable = self.program.as_ref().map(|p| p.join("user"));
        let roaming = appdata.and_then(|a| Some(a.join(self.kind.roaming()?)));
        let data = match &self.data {
            Some(chosen) => Some(chosen.clone()).filter(|d| d.is_dir()),
            None => portable
                .filter(|d| d.is_dir())
                .or_else(|| roaming.filter(|d| self.program.is_some() && d.is_dir())),
        };
        let data = data.ok_or(Problem::NoData)?;
        let settings = Settings::read(&data.join("config/qt-config.ini"))?;
        let default = data.join("nand");
        let place = |key| match settings.get(key) {
            None => Ok(None),
            Some((text, usual)) => match self.folder(text, &default) {
                // Written when everything was somewhere else.
                Err(_) if usual => Ok(None),
                found => found.map(Some),
            },
        };
        let nand = place("nand_directory")?.unwrap_or_else(|| default.clone());
        let saves = place("save_directory")?.unwrap_or_else(|| nand.clone());
        if !nand.is_dir() || !saves.is_dir() {
            return Err(Problem::NoData);
        }
        let linked = settings.linked;
        Ok(Places {
            nand,
            saves,
            linked,
        })
    }

    /// A folder written in the settings. If it is the default one, its usual
    /// path, because what SaveBridge remembers depends on the text.
    fn folder(&self, text: &str, default: &Path) -> Result<PathBuf, Problem> {
        let path = PathBuf::from(text);
        let path = match (path.is_absolute(), &self.program) {
            (true, _) => path,
            (false, Some(program)) => program.join(path),
            (false, None) => return Err(Problem::Settings),
        };
        let real = fs::canonicalize(&path).map_err(|_| Problem::Settings)?;
        if !real.is_dir() {
            return Err(Problem::Settings);
        }
        match fs::canonicalize(default) {
            Ok(usual) if usual == real => Ok(default.into()),
            _ => Ok(path),
        }
    }

    /// True if it is running, or if there is no way to know.
    pub fn is_running(&self, processes: Option<&[Process]>) -> bool {
        let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
        let own = self.program.as_deref().map(lower);
        let Some(processes) = processes else {
            return true;
        };
        processes.iter().any(|p| {
            // The program could have been renamed.
            let inside = |own: &PathBuf| p.path.as_ref().is_some_and(|p| lower(p).starts_with(own));
            self.kind.is_program(&p.name) || own.as_ref().is_some_and(inside)
        })
    }
}

fn is_user(folder: &Path) -> bool {
    folder
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("user"))
}

/// The part of `qt-config.ini` about folders.
#[derive(Default)]
struct Settings {
    folders: BTreeMap<String, String>,
    linked: Vec<u64>,
}

impl Settings {
    fn read(path: &Path) -> Result<Settings, Problem> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(_) => return Err(Problem::Settings),
        };
        let text = String::from_utf8(bytes).map_err(|_| Problem::Settings)?;
        let mut folders = BTreeMap::new();
        let (mut linked, mut count) = (Vec::new(), usize::MAX);
        let mut inside = false;
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.trim();
            if line.starts_with('[') {
                inside = matches!(line, "[Data%20Storage]" | "[Data Storage]");
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            if let Some((_, key)) = key.split_once("ryujinx_linked\\") {
                // A list: `size`, and `1\program_id`, `2\program_id`…
                let value = value.trim_matches('"');
                match key.split_once('\\') {
                    None if key == "size" => count = value.parse().unwrap_or(count),
                    Some((n, "program_id")) => {
                        if let (Ok(n), Ok(title)) = (n.parse::<usize>(), value.parse::<u64>()) {
                            linked.push((n, title));
                        }
                    }
                    _ => {}
                }
            } else if inside {
                folders.insert(key.into(), value.into());
            }
        }
        // What is after the end is left from before.
        linked.retain(|(n, _)| *n <= count);
        let linked = linked.into_iter().map(|(_, title)| title).collect();
        Ok(Settings { folders, linked })
    }

    /// The folder, and if it is marked as the default one. The emulator uses it
    /// anyway. `None` if there is nothing written.
    fn get(&self, key: &str) -> Option<(&str, bool)> {
        let mark = self.folders.get(&format!("{key}\\default"));
        let value = self.folders.get(key)?.trim_matches('"').trim();
        (!value.is_empty()).then_some((value, mark.is_some_and(|m| m == "true")))
    }
}

const USUAL: &str = "user/save/0000000000000000";
const ACCOUNT: &str = "user/save/account";
/// Owns the saves of the whole console.
const NOBODY: &str = "00000000000000000000000000000000";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    /// As in the usual path.
    pub id: String,
    pub name: Option<String>,
    /// How many games have a save.
    pub saves: usize,
}

fn is_profile(id: &str) -> bool {
    id.len() == 32 && id != NOBODY && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// The same profile in the other path, where its bytes are in the other order.
fn reversed(id: &str) -> String {
    let pairs = id.as_bytes().chunks(2).rev().flatten();
    pairs.map(|b| char::from(*b)).collect()
}

/// Folders inside `folder` with a name that is valid for `wanted`.
fn folders(folder: &Path, wanted: fn(&str) -> bool) -> Vec<String> {
    let entries = fs::read_dir(folder).into_iter().flatten().flatten();
    entries
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|name| wanted(name))
        .collect()
}

/// Everyone who can have saves, those with more first.
pub fn profiles(places: &Places) -> Vec<Profile> {
    let mut found: BTreeMap<String, Option<String>> = BTreeMap::new();
    for (id, name) in names(&places.nand) {
        found.insert(id, name);
    }
    let account = folders(&places.saves.join(ACCOUNT), is_profile);
    let usual = folders(&places.saves.join(USUAL), is_profile);
    for id in account.iter().map(|id| reversed(id)).chain(usual) {
        found.entry(id.to_ascii_uppercase()).or_default();
    }
    let mut found: Vec<Profile> = found
        .into_iter()
        .map(|(id, name)| Profile {
            saves: titles(places, &id).len(),
            id,
            name,
        })
        .collect();
    found.sort_by_key(|p| std::cmp::Reverse(p.saves));
    found
}

/// Profiles that the emulator shows, from the file where it keeps them.
fn names(nand: &Path) -> Vec<(String, Option<String>)> {
    const FILE: &str = "system/save/8000000000000010/su/avators/profiles.dat";
    const HEADER: usize = 0x10;
    const USER: usize = 0xC8;
    const USERS: usize = 8;
    let Ok(bytes) = fs::read(nand.join(FILE)) else {
        return Vec::new();
    };
    let Some(users) = bytes.get(HEADER..HEADER + USERS * USER) else {
        return Vec::new();
    };
    let user = |user: &[u8]| {
        let id: String = user[..16]
            .iter()
            .rev()
            .map(|b| format!("{b:02X}"))
            .collect();
        let name = &user[0x28..0x48];
        let end = name.iter().position(|b| *b == 0).unwrap_or(name.len());
        let name = std::str::from_utf8(&name[..end]).ok().map(str::trim);
        (id, name.filter(|n| !n.is_empty()).map(Into::into))
    };
    let users = users.chunks(USER).map(user);
    users.filter(|(id, _)| is_profile(id)).collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Folder {
    /// It may not exist yet.
    Own(PathBuf),
    /// Another emulator uses the same folder.
    Linked,
}

/// Folder of a save, or `None` if `profile` is not a profile name.
pub fn save_folder(places: &Places, profile: &str, title: u64) -> Option<Folder> {
    if !is_profile(profile) {
        return None;
    }
    if places.linked.contains(&title) {
        return Some(Folder::Linked);
    }
    let title = format!("{title:016X}");
    let account = places.saves.join(ACCOUNT);
    let account = account.join(reversed(profile)).join(&title);
    let first = account.join("0");
    // The emulator prefers it.
    let (outer, folder) = match first.is_dir() {
        true => (account, first),
        false => {
            let usual = places.saves.join(USUAL).join(profile).join(&title);
            (usual.clone(), usual)
        }
    };
    let link = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_symlink());
    Some(match link(&outer) || link(&folder) {
        true => Folder::Linked,
        false => Folder::Own(folder),
    })
}

fn title(name: &str) -> Option<u64> {
    let valid = name.len() == 16 && name.bytes().all(|b| b.is_ascii_hexdigit());
    u64::from_str_radix(name, 16).ok().filter(|_| valid)
}

/// Games that have a save in this profile.
pub fn titles(places: &Places, profile: &str) -> Vec<u64> {
    if !is_profile(profile) {
        return Vec::new();
    }
    let is_title = |n: &str| title(n).is_some();
    let usual = folders(&places.saves.join(USUAL).join(profile), is_title);
    let account = places.saves.join(ACCOUNT).join(reversed(profile));
    let mut found = folders(&account, is_title);
    found.retain(|t| account.join(t).join("0").is_dir());
    found.extend(usual);
    let mut found: Vec<u64> = found.iter().filter_map(|t| title(t)).collect();
    found.sort_unstable();
    found.dedup();
    found
}

/// What a save occupies. It has no hashes, so it is only good for its size.
pub fn sizes(folder: &Path) -> io::Result<Listing> {
    fn visit(folder: &Path, out: &mut Listing) -> io::Result<()> {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let data = entry.metadata()?;
            let path = entry.file_name().to_string_lossy().into_owned();
            if data.is_dir() {
                out.dirs.push(path);
                visit(&entry.path(), out)?;
            } else {
                out.files.push(FileMeta {
                    path,
                    size: data.len(),
                    sha256: [0; 32],
                });
            }
        }
        Ok(())
    }
    let mut out = Listing::default();
    match visit(folder, &mut out) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Listing::default()),
        done => done.map(|()| out),
    }
}

/// Looks where Windows says that programs are, and in the running ones.
pub fn detect(kind: Kind, appdata: Option<&Path>) -> Option<Emulator> {
    let running = system::processes().unwrap_or_default();
    let running = running
        .into_iter()
        .filter(|p| kind.is_program(&p.name))
        .filter_map(|p| Some(p.path?.parent()?.to_path_buf()));
    running
        .chain(system::installed_programs())
        .filter(|folder| has_program(kind, folder))
        .filter_map(|folder| Emulator::choose(kind, &folder).ok())
        .find(|e| e.places(appdata).is_ok())
}
