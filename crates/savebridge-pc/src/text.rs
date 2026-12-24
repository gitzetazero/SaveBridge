//! What SaveBridge says, in Spanish and English.

use savebridge_sync::Side;
use time::{OffsetDateTime, UtcOffset};

use crate::{
    config::LinkProblem,
    emulator::{Kind, Problem},
    offers::{Offer, OfferState},
    worker::{GameView, Message, Notice, Phase, Status},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Es,
    En,
}

const MONTHS: [(&str, &str); 12] = [
    ("enero", "January"),
    ("febrero", "February"),
    ("marzo", "March"),
    ("abril", "April"),
    ("mayo", "May"),
    ("junio", "June"),
    ("julio", "July"),
    ("agosto", "August"),
    ("septiembre", "September"),
    ("octubre", "October"),
    ("noviembre", "November"),
    ("diciembre", "December"),
];

fn local(unix: i64) -> OffsetDateTime {
    let utc = OffsetDateTime::from_unix_timestamp(unix).unwrap_or(OffsetDateTime::UNIX_EPOCH);
    utc.to_offset(UtcOffset::local_offset_at(utc).unwrap_or(UtcOffset::UTC))
}

impl Lang {
    pub fn pick<'a>(self, es: &'a str, en: &'a str) -> &'a str {
        match self {
            Lang::Es => es,
            Lang::En => en,
        }
    }

    /// A moment in the clock of this PC, as in "Today, 18:42".
    pub fn date(self, at: i64) -> String {
        self.date_between(local(at), local(OffsetDateTime::now_utc().unix_timestamp()))
    }

    pub fn date_between(self, at: OffsetDateTime, now: OffsetDateTime) -> String {
        let (hour, minute) = (at.hour(), at.minute());
        let days = now.date().to_julian_day() - at.date().to_julian_day();
        let (es, en) = MONTHS[usize::from(u8::from(at.month())) - 1];
        let mut day = match (days, self) {
            (0, _) => self.pick("Hoy", "Today").to_string(),
            (1, _) => self.pick("Ayer", "Yesterday").to_string(),
            (_, Lang::Es) => format!("{} de {es}", at.day()),
            (_, Lang::En) => format!("{en} {}", at.day()),
        };
        if at.year() != now.year() && !(0..=1).contains(&days) {
            day += &match self {
                Lang::Es => format!(" de {}", at.year()),
                Lang::En => format!(", {}", at.year()),
            };
        }
        format!("{day}, {hour}:{minute:02}")
    }

    /// For the middle of a sentence.
    pub fn date_inside(self, at: i64) -> String {
        let date = self.date(at);
        match date.split_once(',') {
            Some((day @ ("Hoy" | "Ayer" | "Today" | "Yesterday"), rest)) => {
                format!("{},{rest}", day.to_lowercase())
            }
            _ => date,
        }
    }

    pub fn side(self, side: Side) -> &'static str {
        match side {
            Side::Pc => "PC",
            Side::Switch => "Switch",
        }
    }

    pub fn phase(self, phase: Phase) -> &'static str {
        match phase {
            Phase::Unpaired => self.pick("Sin vincular", "Not linked"),
            Phase::Searching => self.pick("Buscando la Switch", "Looking for the Switch"),
            Phase::Absent => self.pick("Switch no conectada", "Switch not connected"),
            Phase::Outdated => self.pick("Actualiza SaveBridge", "Update SaveBridge"),
            Phase::NoAnswer => self.pick("La Switch no responde", "The Switch does not answer"),
            Phase::Comparing | Phase::Working => {
                self.pick("Comprobando las partidas", "Checking the saves")
            }
            Phase::Connected => self.pick("Switch conectada", "Switch connected"),
        }
    }

    /// One or two words for the list of games.
    pub fn short_status(self, status: &Status, live: bool) -> &'static str {
        match status {
            Status::Ask { .. } => self.pick("Tienes que elegir", "You need to choose"),
            _ if !live => self.pick("Sin comprobar ahora", "Not checked now"),
            Status::Unknown | Status::Changed => self.pick("Sin comprobar", "Not checked"),
            Status::Nothing => self.pick("Sin partida", "No save"),
            Status::InSync => self.pick("Al día", "Up to date"),
            Status::EmulatorOpen | Status::GameOpen => self.pick("En espera", "Waiting"),
            Status::CreateOnConsole => self.pick("Abre el juego", "Open the game"),
            Status::OtherUser => self.pick("Elige el usuario", "Choose the user"),
            Status::TurnedOff => self.pick("Desactivado en la Switch", "Off on the Switch"),
            Status::Blocked(_) | Status::TooBig | Status::Failed(_) => {
                self.pick("No se ha podido", "Not possible")
            }
        }
    }

    /// `live` is false while there is no connection: then the status is only
    /// what was seen the last time.
    pub fn status(self, game: &GameView, live: bool) -> String {
        let last = match (live, game.checked) {
            (false, Some(at)) => {
                let at = self.date_inside(at);
                match self {
                    Lang::Es => format!("Última comprobación: {at}. "),
                    Lang::En => format!("Last checked: {at}. "),
                }
            }
            _ => String::new(),
        };
        let now = match &game.status {
            Status::Unknown => self.pick(
                "Todavía no se han comparado las partidas.",
                "The saves have not been compared yet.",
            ),
            Status::Nothing => self.pick(
                "No hay partida en el PC ni en la Switch.",
                "There is no save on the PC or the Switch.",
            ),
            Status::InSync if live => self.pick(
                "La misma partida está en el PC y en la Switch.",
                "The same save is on the PC and the Switch.",
            ),
            Status::InSync => self.pick(
                "Entonces la partida era la misma en los dos.",
                "The save was the same on both then.",
            ),
            Status::Ask { .. } => self.pick(
                "Has avanzado en los dos aparatos. Elige con cuál sigues; la otra se guarda y podrás recuperarla.",
                "You made progress on both devices. Choose which one to continue; the other is kept and you can restore it.",
            ),
            Status::EmulatorOpen => {
                let name = game.emulator.name();
                return match self {
                    Lang::Es => format!("{last}Esperando a que cierres {name}."),
                    Lang::En => format!("{last}Waiting for you to close {name}."),
                };
            }
            Status::TurnedOff => self.pick(
                "Está desactivado en la Switch. Actívalo allí en SaveBridge, en «Añadir juego», para volver a sincronizarlo.",
                "It is turned off on the Switch. Turn it on there in SaveBridge, in “Add game”, to sync it again.",
            ),
            Status::Blocked(problem) => return last + &self.blocked(game.emulator, *problem),
            Status::GameOpen => self.pick(
                "Esperando a que cierres el juego en la Switch.",
                "Waiting for you to close the game on the Switch.",
            ),
            Status::Changed => self.pick(
                "La partida ha cambiado mientras se comprobaba. Se volverá a intentar.",
                "The save changed during the check. It will be tried again.",
            ),
            Status::CreateOnConsole => self.pick(
                "Abre el juego una vez en la Switch para crear su partida.",
                "Open the game once on the Switch to create its save.",
            ),
            Status::OtherUser => self.pick(
                "Esta Switch no tiene partida del usuario que elegiste, pero sí de otro. En Ajustes, desactiva el juego y añádelo de nuevo para elegirlo.",
                "This Switch has no save of the user you chose, but it has another user's. In Settings, turn the game off and add it again to choose.",
            ),
            Status::TooBig => self.pick(
                "La partida del PC no cabe en el espacio que la Switch reserva para este juego. No se ha cambiado nada.",
                "The PC save does not fit in the space the Switch keeps for this game. Nothing was changed.",
            ),
            Status::Failed(why) => {
                return match self {
                    Lang::Es => format!("{last}No se ha podido sincronizar. Se volverá a intentar. Detalle: {why}"),
                    Lang::En => format!("{last}Could not sync. It will be tried again. Detail: {why}"),
                };
            }
        };
        last + now
    }

    pub fn moved(self, to: Side, at: i64) -> String {
        let at = self.date_inside(at);
        match (self, to) {
            (Lang::Es, Side::Pc) => format!("Última copia: de la Switch al PC, {at}."),
            (Lang::Es, Side::Switch) => format!("Última copia: del PC a la Switch, {at}."),
            (Lang::En, Side::Pc) => format!("Last copy: from the Switch to the PC, {at}."),
            (Lang::En, Side::Switch) => format!("Last copy: from the PC to the Switch, {at}."),
        }
    }

    pub fn message(self, message: &Message) -> String {
        let text = match message {
            Message::Paired(name) => {
                return match self {
                    Lang::Es => format!("Vinculada con «{name}»."),
                    Lang::En => format!("Linked to “{name}”."),
                };
            }
            Message::Error(why) => {
                return match self {
                    Lang::Es => format!("Algo no ha funcionado. Detalle: {why}"),
                    Lang::En => format!("Something did not work. Detail: {why}"),
                };
            }
            Message::BadCode => self.pick(
                "El código tiene 16 letras y números. Revísalo.",
                "The code has 16 letters and numbers. Check it.",
            ),
            Message::WrongCode => self.pick(
                "El código no vale o ha caducado. Pide uno nuevo en la Switch: cada código sirve para un intento.",
                "The code is wrong or has expired. Get a new one on the Switch: each code works for one attempt.",
            ),
            Message::NoConsole => self.pick(
                "No encuentro la Switch. Comprueba que tiene SaveBridge abierto y que usa la misma red que este PC.",
                "The Switch was not found. Check that SaveBridge is open there and that it uses the same network as this PC.",
            ),
            Message::KeyLost => self.pick(
                "No se ha podido leer la clave de este PC. Vincula la Switch otra vez; tus partidas no se han tocado.",
                "This PC's key could not be read. Link the Switch again; your saves were not touched.",
            ),
            Message::ConfigDamaged => self.pick(
                "La configuración estaba dañada y hay que hacerla de nuevo. Tus partidas no se han tocado.",
                "The settings were damaged and must be made again. Your saves were not touched.",
            ),
            Message::NotAnEmulator(kind) => {
                return self.problem(*kind, Problem::NotThisEmulator);
            }
            Message::NeedsData(kind) => return self.problem(*kind, Problem::NoData),
            Message::BadSettings(kind) => return self.problem(*kind, Problem::Settings),
            Message::Outdated => self.outdated(),
            Message::Repeated => self.pick(
                "Ese juego o esa partida del emulador ya están activados. No se ha cambiado nada.",
                "That game or that emulator save is already turned on. Nothing was changed.",
            ),
            Message::Restored => self.pick(
                "Versión recuperada en el PC. Pasará a la Switch cuando se conecte; si allí has avanzado, te preguntará antes.",
                "Version restored on the PC. It will go to the Switch when it connects; if you made progress there, you will be asked first.",
            ),
            Message::EmulatorOpen(kind) => {
                let name = kind.name();
                return match self {
                    Lang::Es => format!(
                        "Cierra {name} y vuelve a intentarlo. No se ha cambiado nada."
                    ),
                    Lang::En => format!("Close {name} and try again. Nothing was changed."),
                };
            }
            Message::SaveChanged => self.pick(
                "La partida ha cambiado mientras tanto. No se ha recuperado nada; vuelve a intentarlo.",
                "The save changed meanwhile. Nothing was restored; try again.",
            ),
        };
        text.into()
    }

    pub fn set_aside(self) -> &'static str {
        self.pick(
            "Una copia anterior se interrumpió. Se ha arreglado y hay una partida guardada como descartada: mira las versiones guardadas.",
            "An earlier copy was interrupted. It was repaired and a save was kept as discarded: see the saved versions.",
        )
    }

    pub fn outdated(self) -> &'static str {
        self.pick(
            "Actualiza SaveBridge en los dos aparatos. La Switch tiene otra versión. Tus partidas y la vinculación siguen igual.",
            "Update SaveBridge on both devices. The Switch has another version. Your saves and the link stay the same.",
        )
    }

    pub fn choose_folder(self, kind: Kind) -> String {
        let name = kind.name();
        match self {
            Lang::Es => format!("Elegir carpeta de {name}"),
            Lang::En => format!("Choose {name} folder"),
        }
    }

    /// Why the saves of an emulator cannot be found.
    pub fn problem(self, kind: Kind, problem: Problem) -> String {
        let (name, program) = (kind.name(), kind.program());
        match (problem, self) {
            (Problem::NoData, Lang::Es) => format!(
                "No encuentro los datos de {name}. Ábrelo una vez, o elige su carpeta de datos: la que contiene «nand»."
            ),
            (Problem::NoData, Lang::En) => format!(
                "The data of {name} was not found. Open it once, or choose its data folder: the one with “nand”."
            ),
            (Problem::Settings, Lang::Es) => format!(
                "Los ajustes de {name} guardan las partidas en una carpeta que no se puede abrir. Si está en otro disco, conéctalo."
            ),
            (Problem::Settings, Lang::En) => format!(
                "The settings of {name} keep the saves in a folder that cannot be opened. If it is on another drive, connect it."
            ),
            (Problem::NotThisEmulator, Lang::Es) => {
                format!("En esa carpeta no está {name}. Elige la que contiene {program}.")
            }
            (Problem::NotThisEmulator, Lang::En) => {
                format!("{name} is not in that folder. Choose the one with {program}.")
            }
        }
    }

    fn blocked(self, kind: Kind, problem: LinkProblem) -> String {
        let name = kind.name();
        match (problem, self) {
            (LinkProblem::Folder(problem), _) => self.problem(kind, problem),
            (LinkProblem::NoEmulator, Lang::Es) => {
                format!("Falta elegir la carpeta de {name} en Ajustes.")
            }
            (LinkProblem::NoEmulator, Lang::En) => {
                format!("Choose the {name} folder in Settings.")
            }
            (LinkProblem::Linked, Lang::Es) => format!(
                "{name} comparte esta partida con otro emulador, que podría estar usándola. SaveBridge no la toca."
            ),
            (LinkProblem::Linked, Lang::En) => format!(
                "{name} shares this save with another emulator, which could be using it. SaveBridge leaves it alone."
            ),
            (LinkProblem::Repeated | LinkProblem::Profile, Lang::Es) => {
                "Otro juego usa la misma partida. En Ajustes, desactívalo y añádelo de nuevo."
                    .into()
            }
            (LinkProblem::Repeated | LinkProblem::Profile, Lang::En) => {
                "Another game uses the same save. In Settings, turn it off and add it again.".into()
            }
        }
    }

    /// What to know before turning a game on.
    pub fn offer(self, offer: &Offer, kind: Kind) -> String {
        let name = kind.name();
        let state = match (offer.state, self) {
            (OfferState::On, _) => return self.pick("Ya activado", "Already on").into(),
            (OfferState::OpenFirst, Lang::Es) => {
                return format!("Ábrelo una vez en {name} para poder activarlo");
            }
            (OfferState::OpenFirst, Lang::En) => {
                return format!("Open it once in {name} to turn it on");
            }
            (OfferState::TooBig, _) => {
                return self
                    .pick(
                        "No cabe: SaveBridge no puede llevar a la Switch la partida del PC",
                        "Too big: SaveBridge cannot take the PC save to the Switch",
                    )
                    .into();
            }
            (OfferState::Linked, Lang::Es) => {
                return format!("{name} comparte esta partida con otro emulador");
            }
            (OfferState::Linked, Lang::En) => {
                return format!("{name} shares this save with another emulator");
            }
            (OfferState::Ready, _) if offer.on_pc => {
                self.pick("Con partida en los dos", "With a save on both")
            }
            (OfferState::Ready, _) => {
                self.pick("Con partida en la Switch", "With a save on the Switch")
            }
        };
        match offer.checked {
            true => state.into(),
            false => format!("{} · {state}", self.pick("Sin comprobar", "Not checked")),
        }
    }

    pub fn notice(self, notice: &Notice) -> String {
        match (self, notice) {
            (
                Lang::Es,
                Notice::Moved {
                    game,
                    to: Side::Switch,
                },
            ) => {
                format!("{game} ya está en tu Switch. Puedes apagar el PC.")
            }
            (Lang::Es, Notice::Moved { game, to: Side::Pc }) => {
                format!("{game} ya está en tu PC. Puedes apagar la Switch.")
            }
            (Lang::Es, Notice::Ask { game }) => {
                format!("Has avanzado en {game} en los dos aparatos. Abre SaveBridge para elegir.")
            }
            (
                Lang::En,
                Notice::Moved {
                    game,
                    to: Side::Switch,
                },
            ) => {
                format!("{game} is on your Switch now. You can turn off the PC.")
            }
            (Lang::En, Notice::Moved { game, to: Side::Pc }) => {
                format!("{game} is on your PC now. You can turn off the Switch.")
            }
            (Lang::En, Notice::Ask { game }) => {
                format!("You made progress in {game} on both devices. Open SaveBridge to choose.")
            }
        }
    }
}
