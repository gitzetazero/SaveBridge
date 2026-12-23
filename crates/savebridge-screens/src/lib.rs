//! The screens of the console app. They receive what is known and which button
//! was pressed, and give back an image and what the user wants. They decide
//! nothing about saves, and run the same on a PC.
#![no_std]

extern crate alloc;

mod font;
mod paint;
mod screens;
mod text;

pub use paint::Rect;
pub use screens::Screens;

use alloc::{string::String, vec::Vec};

pub const WIDTH: usize = 1280;
pub const HEIGHT: usize = 720;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lang {
    Es,
    En,
}

/// The connection with the PC.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Pc {
    /// No PC was ever linked.
    #[default]
    Unlinked,
    /// Waiting for it since a moment ago.
    Searching,
    /// It did not appear in a while.
    Absent,
    Connected,
}

/// How a game is. Only the PC knows it, so it can be old.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Unknown,
    InSync,
    /// Both sides have progress. The PC asks which one to use.
    Ask,
    /// The emulator is open on the PC.
    EmulatorOpen,
    /// The game is open or suspended on this console.
    GameOpen,
    /// The game has to be opened once to create its save.
    CreateSave,
    TooBig,
    /// It failed, and the earlier save is still there.
    Failed,
    /// Bytes received, and in all.
    Receiving(u64, u64),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    FromPc,
    ToPc,
}

/// Date and time on the console's clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Moment {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
}

/// A square image, four bytes (RGBA) for each pixel.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Icon {
    pub side: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    pub title: u64,
    pub name: String,
    pub icon: Option<Icon>,
    /// False if the user turned it off.
    pub on: bool,
    pub state: State,
    /// When the PC last said `state`.
    pub checked: Option<Moment>,
    /// The last copy.
    pub moved: Option<(Direction, Moment)>,
    /// Space that the console reserves for the save, in bytes.
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Model {
    pub pc: Pc,
    pub pc_name: Option<String>,
    /// Every supported game that has a save on this console.
    pub games: Vec<Game>,
    /// Pairing code (16 characters) and milliseconds left.
    pub code: Option<(String, u64)>,
    pub notices: bool,
    pub now: Option<Moment>,
    /// The console's address, for a PC that does not find it by itself.
    pub address: Option<String>,
    /// Another problem, already in the user's words.
    pub problem: Option<String>,
    pub version: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Left,
    Right,
    Up,
    Down,
    A,
    B,
    X,
    Plus,
    /// A finger that was lifted here, without having moved.
    Tap(i32, i32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// Listen again right now.
    Check,
    /// Show a new pairing code.
    Pair,
    CancelPairing,
    Forget,
    SetGame {
        title: u64,
        on: bool,
    },
    SetNotices(bool),
    Quit,
}
