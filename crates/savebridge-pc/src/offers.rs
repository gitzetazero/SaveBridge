//! Which of the console's games can be turned on, and why the others cannot.

use savebridge_link::{SaveId, fits};

use crate::{
    config::Last,
    emulator::{Folder, Places, save_folder, sizes},
    games::{emulator_title, is_checked},
    worker::View,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum OfferState {
    Ready,
    /// It has no save in the emulator, so its title there is not certain.
    OpenFirst,
    /// The console cannot store the save of the PC in one go.
    TooBig,
    /// The emulator shares its save with another one.
    Linked,
    /// Already turned on.
    On,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub title: u64,
    pub name: String,
    pub state: OfferState,
    /// There is a save in the emulator too.
    pub on_pc: bool,
    /// Somebody tried this game with this emulator.
    pub checked: bool,
}

/// The games of one console user, for one profile of an emulator.
pub fn offers(view: &View, places: &Places, choice: &Last) -> Vec<Offer> {
    let Some(catalog) = &view.catalog else {
        return Vec::new();
    };
    let mine = catalog.saves.iter().filter(|s| s.id.user == choice.user);
    let mut all: Vec<Offer> = mine
        .filter_map(|save| {
            let SaveId { title, .. } = save.id;
            let there = emulator_title(choice.emulator, title);
            let checked = is_checked(choice.emulator, title);
            let folder = save_folder(places, &choice.profile, there)?;
            let on_pc = match &folder {
                Folder::Own(folder) => folder.is_dir(),
                Folder::Linked => true,
            };
            let too_big = |folder| {
                let listing = sizes(folder).unwrap_or_default();
                !listing.files.is_empty() && !fits(&listing, save)
            };
            let state = match &folder {
                _ if view.config.games.iter().any(|g| g.title == title) => OfferState::On,
                Folder::Linked => OfferState::Linked,
                Folder::Own(_) if !on_pc && !checked => OfferState::OpenFirst,
                Folder::Own(folder) if on_pc && too_big(folder) => OfferState::TooBig,
                Folder::Own(_) => OfferState::Ready,
            };
            Some(Offer {
                title,
                name: view.library.name(title),
                state,
                on_pc,
                checked,
            })
        })
        .collect();
    all.sort_by_cached_key(|o| (o.state != OfferState::Ready, o.name.to_lowercase(), o.title));
    all
}
