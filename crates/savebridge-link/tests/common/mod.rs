#![allow(dead_code)]

use savebridge_link::Identity;

/// Predictable, so only fit for tests.
pub fn rng(out: &mut [u8]) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static STATE: AtomicU64 = AtomicU64::new(1);
    for b in out {
        let x = STATE.fetch_add(0x9E37_79B9_7F4A_7C15, Ordering::Relaxed);
        *b = ((x ^ (x >> 29)).wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 56) as u8;
    }
}

pub fn identity() -> Identity {
    Identity::generate(rng).unwrap()
}
