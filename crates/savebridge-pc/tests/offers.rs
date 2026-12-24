//! Which games can be turned on.

mod common;

use std::{fs, sync::Arc, time::Instant};

use common::*;
use savebridge_link::{SaveId, SaveInfo};
use savebridge_pc::{
    config::{Config, Last},
    emulator::Kind,
    library::Library,
    offers::{OfferState, offers},
    worker::{Phase, View},
};
use savebridge_sync::Catalog;

const LIGHTHOUSE: u64 = 0x0100_0000_0001_0000;
const RACES: u64 = 0x0100_0000_0002_0000;
const HUGE: u64 = 0x0100_0000_0003_0000;
const WORKSHOP: u64 = 0x0100_0000_0004_0000;

fn view(t: &Temp, titles: &[(u64, &str)]) -> View {
    let mut library = Library::load(&t.0.join("games"));
    let save = |(title, _): &(u64, &str)| SaveInfo {
        id: SaveId {
            title: *title,
            user: GAME.user,
        },
        commit: 1,
        capacity: 8 << 20,
        journal: 1 << 20,
        received: None,
    };
    let mut saves: Vec<SaveInfo> = titles.iter().map(save).collect();
    // Somebody else's.
    let mut other = save(&(LIGHTHOUSE, ""));
    other.id.user = [9; 16];
    saves.push(other);
    for (title, name) in titles {
        library.add(*title, name, &[]);
    }
    View {
        phase: Phase::Connected,
        config: Config::default(),
        games: Vec::new(),
        catalog: Some(Arc::new(Catalog {
            users: Vec::new(),
            saves,
        })),
        library: Arc::new(library),
        message: None,
        set_aside: false,
    }
}

fn choice(emulator: Kind) -> Last {
    Last {
        user: GAME.user,
        emulator,
        profile: PROFILE.into(),
    }
}

#[test]
fn each_game_says_what_can_be_done() {
    let t = Temp::new();
    let install = eden(&t.0, &[LIGHTHOUSE, HUGE, WORKSHOP]);
    let own = saves(&install).join(PROFILE);
    let huge = own.join(format!("{HUGE:016X}")).join("big");
    fs::write(huge, vec![0; 2 << 20]).unwrap();
    junction(&own.join("0100000000050000"), &t.0);
    let mut view = view(
        &t,
        &[
            (WORKSHOP, "El taller"),
            (HUGE, "Mundo enorme"),
            (RACES, "Carreras de otoño"),
            (LIGHTHOUSE, "La isla de los faros"),
            (0x0100_0000_0005_0000, "Compartido"),
            (0x0100_0000_0006_0000, "Activado"),
        ],
    );
    view.config.games = vec![eden_link(0x0100_0000_0006_0000)];
    let all = offers(&view, &places(&install), &choice(Kind::Eden));
    let seen: Vec<_> = all.iter().map(|o| (&*o.name, o.state, o.on_pc)).collect();
    assert_eq!(
        seen,
        [
            ("El taller", OfferState::Ready, true),
            ("La isla de los faros", OfferState::Ready, true),
            ("Activado", OfferState::On, false),
            ("Carreras de otoño", OfferState::OpenFirst, false),
            ("Compartido", OfferState::Linked, true),
            ("Mundo enorme", OfferState::TooBig, true),
        ]
    );
    assert!(all.iter().all(|o| !o.checked));
}

#[test]
fn a_checked_game_needs_no_save_in_the_emulator() {
    let t = Temp::new();
    let view = view(&t, &[(GAME.title, "")]);
    let install = emulator(&t.0);
    let all = offers(&view, &places(&install), &choice(Kind::Fritchii));
    assert_eq!((all[0].state, all[0].checked), (OfferState::Ready, true));
    assert_eq!((&*all[0].name, all[0].on_pc), ("Pokémon Pokopia", false));
    // With the other emulator nobody has tried it.
    let install = eden(&t.0, &[]);
    let all = offers(&view, &places(&install), &choice(Kind::Eden));
    assert_eq!(all[0].state, OfferState::OpenFirst);
}

#[test]
fn hundreds_of_games_are_listed_soon() {
    let t = Temp::new();
    let titles: Vec<u64> = (0..300).map(|n| LIGHTHOUSE + (n << 16)).collect();
    let install = eden(&t.0, &titles);
    let named: Vec<(u64, &str)> = titles.iter().map(|t| (*t, "Name")).collect();
    let view = view(&t, &named);
    let start = Instant::now();
    let all = offers(&view, &places(&install), &choice(Kind::Eden));
    assert_eq!(all.len(), 300);
    assert!(start.elapsed().as_millis() < 500, "{:?}", start.elapsed());
}
