//! Where the Fritchii emulator keeps its saves, and whether it is open.

use std::{
    fs,
    path::{Path, PathBuf},
};

use savebridge_sync::GAMES;

use crate::system;

const PROGRAM: &str = "fritchii.exe";
/// The emulator's two programs: with and without a window of its own.
const PROGRAMS: [&str; 2] = [PROGRAM, "lichii.exe"];
const SAVES: &str = "user/nand/user/save/0000000000000000";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Profile {
    pub id: String,
    /// Supported games with a save in this profile, by console title ID.
    pub games: Vec<u64>,
}

/// True if `folder` has the emulator and its data.
pub fn is_install(folder: &Path) -> bool {
    folder.join(PROGRAM).is_file() && folder.join(SAVES).is_dir()
}

fn is_profile(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Profiles that have ever saved a game.
pub fn profiles(install: &Path) -> Vec<Profile> {
    let Ok(entries) = fs::read_dir(install.join(SAVES)) else {
        return Vec::new();
    };
    let mut found: Vec<Profile> = entries
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|id| is_profile(id))
        .map(|id| {
            let has = |title| save_folder(install, &id, title).is_some_and(|f| f.is_dir());
            let games = GAMES.iter().filter(|g| has(g.emulator_title));
            Profile {
                games: games.map(|g| g.switch_title).collect(),
                id,
            }
        })
        .collect();
    // The one in use first.
    found.sort_by(|a, b| (b.games.len(), &a.id).cmp(&(a.games.len(), &b.id)));
    found
}

/// Folder of a save, or `None` if `profile` is not a profile name.
pub fn save_folder(install: &Path, profile: &str, title: u64) -> Option<PathBuf> {
    let folder = install.join(SAVES).join(profile);
    is_profile(profile).then(|| folder.join(format!("{title:016X}")))
}

/// True if the emulator is running, or if there is no way to know.
pub fn is_running(install: Option<&Path>) -> bool {
    let Some(processes) = system::processes() else {
        return true;
    };
    processes
        .iter()
        .any(|p| belongs(&p.name, p.path.as_deref(), install))
}

/// The programs could have been renamed, so anything that runs from the
/// emulator's folder counts.
pub fn belongs(name: &str, path: Option<&Path>, install: Option<&Path>) -> bool {
    let lower = |p: &Path| PathBuf::from(p.to_string_lossy().to_lowercase());
    PROGRAMS.iter().any(|p| p.eq_ignore_ascii_case(name))
        || matches!((path, install), (Some(p), Some(i)) if lower(p).starts_with(lower(i)))
}

/// Looks where Windows says that programs are, and in the running emulator.
pub fn detect() -> Option<PathBuf> {
    let running = system::processes().unwrap_or_default();
    let running = running
        .into_iter()
        .filter(|p| PROGRAM.eq_ignore_ascii_case(&p.name))
        .filter_map(|p| Some(p.path?.parent()?.to_path_buf()));
    running
        .chain(system::installed_programs())
        .find(|folder| is_install(folder))
}
