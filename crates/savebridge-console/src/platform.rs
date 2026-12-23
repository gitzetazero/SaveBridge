use alloc::{string::String, vec::Vec};

use savebridge_link::{SaveId, SaveInfo, User};

use crate::Board;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Root {
    /// The save that is mounted.
    Save,
    /// The SD card.
    Card,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub dir: bool,
    pub size: u64,
}

/// What only a console can do. Paths are absolute, with forward slashes.
/// Errors are the console's own codes.
pub trait Platform {
    /// Milliseconds that never go backwards.
    fn now_ms(&self) -> u64;
    /// Seconds since 1970, as shown by the console's clock.
    fn time(&self) -> i64;
    /// The saves of these games, or all of them. `received` is not used.
    fn saves(&mut self, titles: Option<&[u64]>) -> Result<Vec<SaveInfo>, u32>;
    fn users(&mut self) -> Result<Vec<User>, u32>;
    /// Name and picture (JPEG) of a game. Both can be empty.
    fn game(&mut self, title: u64) -> Result<(String, Vec<u8>), u32>;
    /// The game that is open or suspended.
    fn open_title(&mut self) -> Result<Option<u64>, u32>;

    /// Opens a save. There is only one at a time.
    fn mount(&mut self, id: &SaveId, write: bool) -> Result<(), u32>;
    /// Closes it. What was not committed is lost.
    fn unmount(&mut self);
    /// Makes every change since `mount` permanent, all or nothing.
    fn commit(&mut self) -> Result<(), u32>;

    fn list(&mut self, root: Root, path: &str) -> Result<Vec<Entry>, u32>;
    fn exists(&mut self, root: Root, path: &str) -> Result<bool, u32>;
    /// Returns 0 at the end of the file.
    fn read(&mut self, root: Root, path: &str, offset: u64, out: &mut [u8]) -> Result<usize, u32>;
    /// Creates a file that does not exist, full of zeros or of anything.
    fn create(&mut self, root: Root, path: &str, size: u64) -> Result<(), u32>;
    /// Writes inside a file and makes sure that it is stored.
    fn write(&mut self, root: Root, path: &str, offset: u64, data: &[u8]) -> Result<(), u32>;
    fn create_dir(&mut self, root: Root, path: &str) -> Result<(), u32>;
    fn remove_file(&mut self, root: Root, path: &str) -> Result<(), u32>;
    fn remove_dir_all(&mut self, root: Root, path: &str) -> Result<(), u32>;
    /// `to` must not exist.
    fn rename(&mut self, root: Root, from: &str, to: &str) -> Result<(), u32>;

    /// There is something new for the screen.
    fn publish(&mut self, board: &Board);
}
