use alloc::vec::Vec;

/// Random numbers that are added to the commit numbers. One is renewed when a
/// game closes, so that the PC looks at its save again even if the game saved
/// without changing that number.
pub struct Salts {
    all: u64,
    each: Vec<(u64, u64)>,
}

impl Salts {
    pub const fn new(all: u64) -> Salts {
        let each = Vec::new();
        Salts { all, each }
    }

    pub fn renew(&mut self, title: u64, salt: u64) {
        self.each.retain(|s| s.0 != title);
        self.each.push((title, salt));
    }

    pub fn mix(&self, title: u64, commit: u64) -> u64 {
        let own = self.each.iter().find(|s| s.0 == title);
        commit.wrapping_add(own.map_or(self.all, |s| s.1))
    }
}
