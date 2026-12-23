//! Reading every save again each few seconds would keep the disk busy, so what
//! was read is remembered while the files look the same.

use std::{
    cell::RefCell,
    collections::HashMap,
    fs, io,
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use savebridge_link::Listing;

use crate::{SyncError, folder_listing};

/// A file that changed less than this ago could change again without looking
/// different, because some disks only count every two seconds.
const RECENT: Duration = Duration::from_secs(3);
/// After this, everything is read again just in case.
const EXPIRES: Duration = Duration::from_secs(600);

/// Files with size and date, and folders without them.
type Look = Vec<(PathBuf, Option<(u64, SystemTime)>)>;

struct Seen {
    look: Look,
    listing: Listing,
    at: Instant,
}

#[derive(Default)]
pub struct Listings(RefCell<HashMap<PathBuf, Seen>>);

impl Listings {
    /// Like [`folder_listing`]. Only for deciding: what is copied is always
    /// read again.
    pub fn get(&self, folder: &Path) -> Result<Listing, SyncError> {
        let before = look(folder).ok();
        if let Some(seen) = self.0.borrow().get(folder)
            && before.as_ref() == Some(&seen.look)
            && seen.at.elapsed() < EXPIRES
        {
            return Ok(seen.listing.clone());
        }
        self.forget(folder);
        let listing = folder_listing(folder)?;
        if let Some(look) =
            before.filter(|l| is_settled(l) && look(folder).ok().as_ref() == Some(l))
        {
            let seen = Seen {
                look,
                listing: listing.clone(),
                at: Instant::now(),
            };
            self.0.borrow_mut().insert(folder.into(), seen);
        }
        Ok(listing)
    }

    pub fn forget(&self, folder: &Path) {
        self.0.borrow_mut().remove(folder);
    }
}

fn is_settled(look: &Look) -> bool {
    let now = SystemTime::now();
    look.iter().filter_map(|(_, file)| *file).all(|(_, date)| {
        let age = now.duration_since(date);
        age.is_ok_and(|age| age > RECENT)
    })
}

/// Fails if there is something else than files and folders.
fn look(folder: &Path) -> io::Result<Look> {
    fn visit(folder: &Path, out: &mut Look) -> io::Result<()> {
        for entry in fs::read_dir(folder)? {
            let path = entry?.path();
            // The folder has old sizes and dates of files that are open.
            let data = fs::symlink_metadata(&path)?;
            if data.is_dir() {
                visit(&path, out)?;
                out.push((path, None));
            } else if data.is_file() {
                out.push((path, Some((data.len(), data.modified()?))));
            } else {
                return Err(io::ErrorKind::Unsupported.into());
            }
        }
        Ok(())
    }
    let mut out = Look::new();
    visit(folder, &mut out)?;
    out.sort();
    Ok(out)
}
