//! The screens, for the thread that reads the buttons.

use alloc::{
    boxed::Box,
    string::{String, ToString},
    vec::Vec,
};
use core::{
    ffi::{c_char, c_int},
    ptr::null_mut,
    slice,
};

use savebridge_link::Told;
use savebridge_screens::{
    Action, Direction, Game, HEIGHT, Icon, Input, Lang, Model, Moment, Pc, Screens, State, WIDTH,
};
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

use crate::{
    agent::{BOARD, DESK, Order},
    sys::{self, moment, now_ms, text, time},
};

/// The PC comes back every 15 seconds.
const CONNECTED_MS: u64 = 40_000;
/// How long it can take to appear.
const SEARCH_MS: u64 = 60_000;

#[repr(C)]
pub struct SbFont {
    data: *const u8,
    len: usize,
}

pub struct SbApp {
    screens: Screens,
    spanish: bool,
    model: Model,
    /// Games whose name and picture were already asked for.
    looked: Vec<u64>,
    /// When it started to look for the PC.
    since_ms: u64,
}

fn date(time: i64) -> Option<Moment> {
    moment(time).map(|m| Moment {
        year: m.year,
        month: m.month,
        day: m.day,
        hour: m.hour,
        minute: m.minute,
    })
}

fn state(told: Told) -> State {
    match told {
        Told::Unknown => State::Unknown,
        Told::InSync | Told::Received | Told::Sent => State::InSync,
        Told::Ask => State::Ask,
        Told::EmulatorOpen => State::EmulatorOpen,
        Told::GameOpen => State::GameOpen,
        Told::CreateSave => State::CreateSave,
        Told::TooBig => State::TooBig,
        Told::Failed => State::Failed,
    }
}

/// The picture of a game. `None` if it cannot be read.
fn decode(jpeg: &[u8]) -> Option<Icon> {
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(jpeg), options);
    let rgba = decoder.decode().ok()?;
    let (width, height) = decoder.dimensions()?;
    let whole = width == height && rgba.len() == width * height * 4;
    whole.then_some(Icon {
        side: width as u32,
        rgba,
    })
}

impl SbApp {
    /// Leaves one tile for each game, even if several users have a save.
    fn set_games(&mut self, titles: impl Iterator<Item = u64> + Clone) {
        let games = &mut self.model.games;
        games.retain(|g| titles.clone().any(|t| t == g.title));
        self.looked.retain(|l| titles.clone().any(|t| t == *l));
        for title in titles {
            if !games.iter().any(|g| g.title == title) {
                games.push(Game {
                    title,
                    name: "…".into(),
                    icon: None,
                    on: true,
                    state: State::Unknown,
                    checked: None,
                    moved: None,
                    size: 0,
                });
            }
        }
        // One at a time, because each one takes a moment.
        let next = games.iter_mut().find(|g| !self.looked.contains(&g.title));
        if let Some(game) = next {
            self.looked.push(game.title);
            let (name, jpeg) = sys::game(game.title).unwrap_or_default();
            game.name = match name.trim() {
                "" => alloc::format!("{:016X}", game.title),
                name => name.into(),
            };
            game.icon = decode(&jpeg);
            let saves = sys::saves(Some(&[game.title])).unwrap_or_default();
            game.size = saves.iter().map(|s| s.capacity).max().unwrap_or(0);
        }
    }

    fn problem(&self, trouble: Option<u32>, damaged: bool, outdated: bool) -> Option<String> {
        if let Some(code) = trouble {
            let (es, en) = (
                "No se ha podido guardar en la tarjeta SD. Error",
                "Could not write to the SD card. Error",
            );
            let words = if self.spanish { es } else { en };
            return Some(alloc::format!("{words} 0x{code:x}."));
        }
        let (es, en) = match (damaged, outdated) {
            (true, _) => (
                "Los ajustes estaban dañados. Vuelve a vincular el PC.",
                "The settings were damaged. Link the PC again.",
            ),
            (_, true) => (
                "Actualiza SaveBridge en los dos aparatos. El PC tiene otra versión.",
                "Update SaveBridge on both devices. The PC has another version.",
            ),
            _ => return None,
        };
        Some(if self.spanish { es } else { en }.to_string())
    }

    fn refresh(&mut self, address: Option<String>, problem: Option<String>) {
        let now = now_ms();
        let board = BOARD.with(|b| b.clone());
        let (code, disabled, notices, open, damaged, trouble) = DESK.with(|d| {
            (
                d.code.clone(),
                d.disabled.clone(),
                d.notices,
                d.open,
                d.damaged,
                d.trouble,
            )
        });
        let seen = board.seen_ms.map(|at| now.saturating_sub(at));
        self.model.pc = if board.peer.is_none() {
            Pc::Unlinked
        } else if board.progress.is_some() || seen.is_some_and(|ago| ago < CONNECTED_MS) {
            Pc::Connected
        } else if now.saturating_sub(self.since_ms) < SEARCH_MS {
            Pc::Searching
        } else {
            Pc::Absent
        };
        self.model.pc_name = board.peer;
        let ended = |(code, end): (String, u64)| Some((code, end.checked_sub(now)?));
        self.model.code = code.and_then(ended);
        self.model.notices = notices;
        self.model.now = date(time());
        self.model.address = address;
        self.model.problem = problem.or_else(|| self.problem(trouble, damaged, board.outdated));
        self.set_games(board.games.iter().map(|k| k.id.title));

        for game in &mut self.model.games {
            // Several users can have a save. The most urgent state is shown.
            let known = board.games.iter().filter(|k| k.id.title == game.title);
            let urgent = known.clone().max_by_key(|k| match k.told {
                Told::Ask => 3,
                Told::Failed | Told::TooBig | Told::CreateSave => 2,
                Told::InSync | Told::Received | Told::Sent => 0,
                _ => 1,
            });
            game.on = !disabled.contains(&game.title);
            game.state = match (board.progress, urgent) {
                (Some((id, done, total)), _) if id.title == game.title => {
                    State::Receiving(done, total)
                }
                _ if open == Some(game.title) => State::GameOpen,
                // While the PC is there, only what it says now counts.
                (_, Some(known))
                    if known.told != Told::GameOpen
                        && (known.current || self.model.pc != Pc::Connected) =>
                {
                    state(known.told)
                }
                _ => State::Unknown,
            };
            game.checked = urgent.and_then(|k| date(k.at));
            let moved = known.filter_map(|k| k.moved).max_by_key(|m| m.1);
            game.moved = moved.and_then(|(told, at)| {
                let direction = match told {
                    Told::Received => Direction::FromPc,
                    _ => Direction::ToPc,
                };
                Some((direction, date(at)?))
            });
        }
    }

    /// Returns true to leave.
    fn act(&mut self, action: Action) -> bool {
        let order = match action {
            Action::Quit => return true,
            Action::Check => {
                // The PC always starts the connection, so this only shows
                // that it is being waited for.
                self.since_ms = now_ms();
                return false;
            }
            Action::Pair => Order::Pair,
            Action::CancelPairing => Order::CancelPairing,
            Action::Forget => Order::Forget,
            Action::SetGame { title, on } => Order::SetGame { title, on },
            Action::SetNotices(on) => Order::SetNotices(on),
        };
        DESK.with(|d| {
            d.trouble = None;
            d.orders.push(order);
        });
        false
    }
}

/// # Safety
/// `fonts` has `count` elements, and each one `len` bytes. `version` ends in
/// zero.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_app_new(
    spanish: bool,
    dark: bool,
    fonts: *const SbFont,
    count: u32,
    version: *const c_char,
) -> *mut SbApp {
    // SAFETY: promised by the caller.
    let (fonts, version) = unsafe {
        let fonts = slice::from_raw_parts(fonts, count as usize).iter();
        let fonts = fonts.map(|f| slice::from_raw_parts(f.data, f.len).to_vec());
        (fonts.collect::<Vec<_>>(), text(version))
    };
    let lang = if spanish { Lang::Es } else { Lang::En };
    let Ok(screens) = Screens::new(lang, dark, fonts) else {
        return null_mut();
    };
    Box::into_raw(Box::new(SbApp {
        screens,
        spanish,
        model: Model {
            version: version.unwrap_or_default(),
            ..Model::default()
        },
        looked: Vec::new(),
        since_ms: now_ms(),
    }))
}

/// # Safety
/// `a` comes from `sb_app_new` and is not used again.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_app_free(a: *mut SbApp) {
    if !a.is_null() {
        // SAFETY: promised by the caller.
        drop(unsafe { Box::from_raw(a) });
    }
}

/// # Safety
/// `a` comes from `sb_app_new`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_app_input(a: *mut SbApp, input: c_int, x: c_int, y: c_int) -> bool {
    // SAFETY: promised by the caller.
    let a = unsafe { &mut *a };
    let input = match input {
        0 => Input::Left,
        1 => Input::Right,
        2 => Input::Up,
        3 => Input::Down,
        4 => Input::A,
        5 => Input::B,
        6 => Input::X,
        7 => Input::Plus,
        8 => Input::Tap(x, y),
        _ => return false,
    };
    match a.screens.input(&a.model, input) {
        Some(action) => a.act(action),
        None => false,
    }
}

/// # Safety
/// `a` comes from `sb_app_new`, the texts are null or end in zero, and `rgba`
/// has room for the picture.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn sb_app_draw(
    a: *mut SbApp,
    address: *const c_char,
    problem: *const c_char,
    rgba: *mut u8,
) -> bool {
    // SAFETY: promised by the caller.
    let (a, address, problem, out) = unsafe {
        (
            &mut *a,
            text(address),
            text(problem),
            slice::from_raw_parts_mut(rgba, WIDTH * HEIGHT * 4),
        )
    };
    a.refresh(address, problem);
    a.screens.draw(&a.model, out)
}
