//! Names and pictures of the console's games, so that each one is asked once.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::{Path, PathBuf},
};

use savebridge_core::write_json;

use crate::games::known_name;

const JPEG: &[u8] = &[0xff, 0xd8, 0xff];

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Library {
    folder: PathBuf,
    names: BTreeMap<u64, String>,
    icons: BTreeSet<u64>,
}

impl Library {
    /// Everything in it can be asked again, so damaged files do not matter.
    pub fn load(folder: &Path) -> Library {
        let names = fs::read(folder.join("names.json")).unwrap_or_default();
        let mut library = Library {
            folder: folder.into(),
            names: serde_json::from_slice(&names).unwrap_or_default(),
            icons: BTreeSet::new(),
        };
        let titles = library.names.keys().copied();
        library.icons = titles.filter(|t| library.path(*t).is_file()).collect();
        library
    }

    fn path(&self, title: u64) -> PathBuf {
        self.folder.join(format!("{title:016X}.jpg"))
    }

    pub fn has(&self, title: u64) -> bool {
        self.names.contains_key(&title)
    }

    /// The best name there is. Without any, its number.
    pub fn name(&self, title: u64) -> String {
        match (self.names.get(&title), known_name(title)) {
            (Some(name), _) => name.clone(),
            (None, Some(name)) => name.into(),
            _ => format!("{title:016X}"),
        }
    }

    /// File with its picture.
    pub fn icon(&self, title: u64) -> Option<PathBuf> {
        self.icons.contains(&title).then(|| self.path(title))
    }

    pub fn add(&mut self, title: u64, name: &str, icon: &[u8]) {
        let name = name.trim();
        if name.is_empty() {
            // The game was deleted, and could come back.
            return;
        }
        self.names.insert(title, name.into());
        let save = || {
            fs::create_dir_all(&self.folder)?;
            fs::write(self.path(title), icon)
        };
        if icon.starts_with(JPEG) && save().is_ok() {
            self.icons.insert(title);
        }
    }

    pub fn save(&self) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        write_json(&self.folder.join("names.json"), &self.names)
    }
}
