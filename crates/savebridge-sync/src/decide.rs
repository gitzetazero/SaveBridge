use savebridge_link::Fingerprint;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    Pc,
    Switch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Neither side has a save.
    Nothing,
    InSync,
    Copy {
        from: Side,
    },
    /// Both sides have progress. Only the user can choose.
    Ask,
}

/// Compares both saves with the last one they shared. Dates are not used,
/// because clocks can be wrong. A missing save never replaces another.
pub fn decide(
    pc: Option<Fingerprint>,
    switch: Option<Fingerprint>,
    shared: Option<Fingerprint>,
) -> Decision {
    match (pc, switch) {
        (None, None) => Decision::Nothing,
        (Some(_), None) => Decision::Copy { from: Side::Pc },
        (None, Some(_)) => Decision::Copy { from: Side::Switch },
        _ if pc == switch => Decision::InSync,
        _ if switch == shared => Decision::Copy { from: Side::Pc },
        _ if pc == shared => Decision::Copy { from: Side::Switch },
        _ => Decision::Ask,
    }
}
