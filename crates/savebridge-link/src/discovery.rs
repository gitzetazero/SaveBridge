//! Contents of the search messages. They find a console but prove nothing: only
//! the encrypted connection does.

use alloc::vec::Vec;

use sha2::{Digest, Sha256};

use crate::Key;

pub const UDP_PORT: u16 = 28_745;
pub const TCP_PORT: u16 = 28_746;

const QUERY: &[u8] = b"SBQ1";
const ANSWER: &[u8] = b"SBA1";

pub fn query(nonce: [u8; 8]) -> Vec<u8> {
    [QUERY, &nonce].concat()
}

/// The console's answer, or `None` if `query` is something else.
pub fn answer(query: &[u8], own: &Key) -> Option<Vec<u8>> {
    let nonce: [u8; 8] = query.strip_prefix(QUERY)?.try_into().ok()?;
    Some([ANSWER, &nonce, &Sha256::digest(own)[..8]].concat())
}

/// An answer to our query from any console.
pub fn is_answer(message: &[u8], nonce: [u8; 8]) -> bool {
    message.len() == ANSWER.len() + 16
        && message
            .strip_prefix(ANSWER)
            .is_some_and(|rest| rest.starts_with(&nonce))
}

pub fn matches(message: &[u8], nonce: [u8; 8], console: &Key) -> bool {
    answer(&query(nonce), console).is_some_and(|expected| expected == message)
}
