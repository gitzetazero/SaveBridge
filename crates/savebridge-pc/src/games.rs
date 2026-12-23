//! What is known about particular games. Any other game works too.

use crate::emulator::Kind;

struct Known {
    title: u64,
    name: &'static str,
    /// Emulators where somebody checked it, with the title that they use.
    checked: &'static [(Kind, u64)],
}

const KNOWN: &[Known] = &[Known {
    title: 0x0100_2895_8464_8000,
    name: "Pokémon Pokopia",
    checked: &[(Kind::Fritchii, 0x0400_A3A0_1EE4_C000)],
}];

fn known(title: u64) -> Option<&'static Known> {
    KNOWN.iter().find(|k| k.title == title)
}

/// The title that an emulator uses for a console game. It is nearly always
/// the same.
pub fn emulator_title(kind: Kind, title: u64) -> u64 {
    let checked = known(title).and_then(|k| k.checked.iter().find(|c| c.0 == kind));
    checked.map_or(title, |c| c.1)
}

/// True if somebody copied its save both ways with this emulator.
pub fn is_checked(kind: Kind, title: u64) -> bool {
    known(title).is_some_and(|k| k.checked.iter().any(|c| c.0 == kind))
}

/// For when the console has not said its name.
pub fn known_name(title: u64) -> Option<&'static str> {
    known(title).map(|k| k.name)
}
