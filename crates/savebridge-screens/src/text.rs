//! What the console says, in Spanish and English.

use alloc::{format, string::String};

use crate::{Direction, Game, Lang, Model, Moment, Pc, State};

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

/// How a game is, in two lines.
pub struct Status {
    pub first: String,
    pub second: String,
    pub tone: Tone,
    /// Bytes received and in all, while a save arrives.
    pub progress: Option<(u64, u64)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    /// Only for what needs a decision.
    Decide,
    Plain,
}

fn say(tone: Tone, first: &str, second: &str) -> Status {
    Status {
        first: first.into(),
        second: second.into(),
        tone,
        progress: None,
    }
}

/// Days since a fixed date, to compare two of them.
fn days(at: Moment) -> i64 {
    // The year starts in March, so that February goes last.
    let month = i64::from(at.month);
    let year = i64::from(at.year) - i64::from(month <= 2);
    let month = (month + 9) % 12;
    year * 365 + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + i64::from(at.day)
}

pub fn clock(at: Moment) -> String {
    format!("{}:{:02}", at.hour, at.minute)
}

impl Lang {
    pub(crate) fn pick<'a>(self, es: &'a str, en: &'a str) -> &'a str {
        match self {
            Lang::Es => es,
            Lang::En => en,
        }
    }

    /// As in "Today, 18:42".
    pub(crate) fn date(self, at: Moment, now: Option<Moment>) -> String {
        let day = match now.map(|now| days(now) - days(at)) {
            Some(0) => self.pick("Hoy", "Today").into(),
            Some(1) => self.pick("Ayer", "Yesterday").into(),
            _ => {
                let month = usize::from(at.month).checked_sub(1);
                let mut day = match (month.and_then(|m| MONTHS.get(m)), self) {
                    (Some((es, _)), Lang::Es) => format!("{} de {es}", at.day),
                    (Some((_, en)), Lang::En) => format!("{en} {}", at.day),
                    (None, _) => format!("{}/{}", at.day, at.month),
                };
                if now.is_none_or(|now| now.year != at.year) {
                    day += &match self {
                        Lang::Es => format!(" de {}", at.year),
                        Lang::En => format!(", {}", at.year),
                    };
                }
                day
            }
        };
        format!("{day}, {}", clock(at))
    }

    /// For the middle of a sentence.
    pub(crate) fn date_inside(self, at: Moment, now: Option<Moment>) -> String {
        let date = self.date(at, now);
        for day in ["Hoy", "Ayer", "Today", "Yesterday"] {
            if let Some(rest) = date.strip_prefix(day) {
                return day.to_lowercase() + rest;
            }
        }
        date
    }

    pub(crate) fn size(self, bytes: u64) -> String {
        let (unit, name) = match bytes {
            0..0x400 => return format!("{bytes} B"),
            0x400..0x10_0000 => (0x400, "KB"),
            0x10_0000..0x4000_0000 => (0x10_0000, "MB"),
            _ => (0x4000_0000, "GB"),
        };
        let (whole, tenth) = (bytes / unit, bytes % unit * 10 / unit);
        match tenth {
            0 => format!("{whole} {name}"),
            _ => format!("{whole}{}{tenth} {name}", self.pick(",", ".")),
        }
    }

    pub(crate) fn pc(self, pc: Pc) -> &'static str {
        match pc {
            Pc::Unlinked => self.pick("Sin vincular", "Not linked"),
            Pc::Searching => self.pick("Buscando el PC", "Looking for the PC"),
            Pc::Absent => self.pick("PC no encontrado", "PC not found"),
            Pc::Connected => self.pick("PC conectado", "PC connected"),
        }
    }

    pub(crate) fn moved(self, direction: Direction) -> &'static str {
        match direction {
            Direction::FromPc => self.pick("recibida del PC", "received from the PC"),
            Direction::ToPc => self.pick("enviada al PC", "sent to the PC"),
        }
    }

    pub(crate) fn status(self, game: &Game, model: &Model) -> Status {
        if model.pc == Pc::Unlinked {
            return say(
                Tone::Plain,
                self.pick("Vincula tu PC para empezar", "Link your PC to begin"),
                self.pick(
                    "Elige el botón PC y sigue los pasos.",
                    "Choose the PC button and follow the steps.",
                ),
            );
        }
        if !game.on {
            return say(
                Tone::Plain,
                self.pick("Este juego está desactivado", "This game is turned off"),
                self.pick(
                    "Su partida no se copia ni se cambia. Actívalo para mantenerla al día.",
                    "Its save is not copied or changed. Turn it on to keep it up to date.",
                ),
            );
        }
        if model.pc != Pc::Connected {
            let first = match model.pc {
                Pc::Searching => self.pick("Buscando el PC", "Looking for the PC"),
                _ => self.pick(
                    "No encuentro el PC. Puede haber una partida más nueva allí",
                    "The PC was not found. It may have a newer save",
                ),
            };
            return say(Tone::Plain, first, &self.earlier(game, model.now));
        }
        self.live(game, model.now)
    }

    /// What was known the last time. It says nothing about now.
    fn earlier(self, game: &Game, now: Option<Moment>) -> String {
        let then = match game.state {
            State::Unknown => {
                let text = self.pick(
                    "Esta partida todavía no se ha comprobado.",
                    "This save has not been checked yet.",
                );
                return text.into();
            }
            State::InSync => self.pick(
                "Entonces era la misma partida en los dos.",
                "The save was the same on both then.",
            ),
            State::Ask => self.pick(
                "Habías avanzado en los dos aparatos: elige en el PC.",
                "You had made progress on both devices: choose on the PC.",
            ),
            State::EmulatorOpen => self.pick(
                "El emulador estaba abierto en el PC.",
                "The emulator was open on the PC.",
            ),
            State::GameOpen => self.pick(
                "El juego estaba abierto en esta consola.",
                "The game was open on this console.",
            ),
            State::CreateSave => self.pick(
                "Faltaba abrir el juego una vez para crear su partida.",
                "The game had to be opened once to create its save.",
            ),
            State::TooBig => self.pick(
                "La partida del PC no cabía en esta consola.",
                "The PC save did not fit on this console.",
            ),
            State::Failed => self.pick(
                "No se pudo copiar y la partida anterior seguía aquí.",
                "It could not be copied and the earlier save was still here.",
            ),
            State::Receiving(..) => self.pick(
                "Se estaba recibiendo la partida del PC.",
                "The save was arriving from the PC.",
            ),
        };
        let last = self.pick("Última comprobación:", "Last checked:");
        let at = match game.checked {
            Some(at) => self.date_inside(at, now),
            None => self.pick("sin fecha", "no date").into(),
        };
        format!("{last} {at}. {then}")
    }

    fn live(self, game: &Game, now: Option<Moment>) -> Status {
        let mut tone = Tone::Plain;
        let (first, second) = match game.state {
            State::InSync => {
                let second = match (game.moved, game.checked) {
                    (Some((direction, at)), _) => {
                        format!("{}, {}", self.date(at, now), self.moved(direction))
                    }
                    (None, Some(at)) => {
                        let at = self.date_inside(at, now);
                        format!("{} {at}", self.pick("Comprobada:", "Checked:"))
                    }
                    (None, None) => self
                        .pick(
                            "La misma partida está en el PC y en la Switch.",
                            "The same save is on the PC and the Switch.",
                        )
                        .into(),
                };
                return say(Tone::Good, self.pick("Al día", "Up to date"), &second);
            }
            State::Receiving(got, all) => {
                let got = got.min(all);
                let of = self.pick("de", "of");
                let second = match all {
                    0 => self.pick("Empezando…", "Starting…").into(),
                    _ => format!("{} {of} {}", self.size(got), self.size(all)),
                };
                let first = self.pick(
                    "Recibiendo la partida. No abras el juego",
                    "Receiving the save. Do not open the game",
                );
                return Status {
                    progress: Some((got, all)),
                    ..say(Tone::Plain, first, &second)
                };
            }
            State::Unknown => (
                self.pick("Todavía sin comprobar", "Not checked yet"),
                self.pick(
                    "El PC aún no ha dicho cómo está esta partida.",
                    "The PC has not said how this save is yet.",
                ),
            ),
            State::Ask => {
                tone = Tone::Decide;
                (
                    self.pick(
                        "Has avanzado en los dos aparatos",
                        "You made progress on both devices",
                    ),
                    self.pick(
                        "Elige en el PC qué partida quieres usar.",
                        "Choose on the PC which save you want to use.",
                    ),
                )
            }
            State::EmulatorOpen => (
                self.pick(
                    "Cierra el emulador del PC para actualizar la partida",
                    "Close the emulator on the PC to update the save",
                ),
                self.pick(
                    "Al cerrarlo se comprobará sola.",
                    "It will be checked by itself after that.",
                ),
            ),
            State::GameOpen => (
                self.pick(
                    "Cierra el juego para actualizar la partida",
                    "Close the game to update the save",
                ),
                self.pick(
                    "Si está en pausa, ciérralo del todo desde el menú HOME.",
                    "If it is paused, close it completely from the HOME Menu.",
                ),
            ),
            State::CreateSave => (
                self.pick(
                    "Abre el juego una vez para crear su partida",
                    "Open the game once to create its save",
                ),
                self.pick(
                    "Después, ciérralo y vuelve aquí.",
                    "Then close it and come back here.",
                ),
            ),
            State::TooBig => (
                self.pick(
                    "La partida del PC no cabe en esta consola",
                    "The PC save does not fit on this console",
                ),
                self.pick(
                    "Ocupa más de lo que la consola reserva para el juego. No se ha cambiado nada.",
                    "It is bigger than the space kept for the game. Nothing was changed.",
                ),
            ),
            State::Failed => (
                self.pick(
                    "No se ha podido copiar la partida",
                    "The save could not be copied",
                ),
                self.pick(
                    "La partida anterior sigue aquí. Comprueba de nuevo para intentarlo otra vez.",
                    "The earlier save is still here. Check again to have another try.",
                ),
            ),
        };
        say(tone, first, second)
    }

    /// Time left of a pairing code.
    pub(crate) fn left(self, ms: u64) -> String {
        let seconds = ms.div_ceil(1000).min(5999);
        let time = format!("{}:{:02}", seconds / 60, seconds % 60);
        format!("{} {time}", self.pick("Caduca en", "Expires in"))
    }
}
