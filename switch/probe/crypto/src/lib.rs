//! Disposable probe: Noise sessions shared by the console and the PC.
#![cfg_attr(not(feature = "std"), no_std)]

extern crate alloc;

use alloc::boxed::Box;

use sha2::{Digest, Sha256};
use snow::params::{CipherChoice, DHChoice, HashChoice};
use snow::resolvers::{BoxedCryptoResolver, CryptoResolver, DefaultResolver};
use snow::types::{Cipher, Dh, Hash, Random};
use snow::{Builder, HandshakeState, TransportState};

#[cfg(not(feature = "std"))]
mod console;
#[cfg(feature = "std")]
pub mod peer;

const PATTERN: &str = "Noise_XXpsk0_25519_ChaChaPoly_SHA256";
/// 32 symbols without I, L, O or U, so 16 of them carry 80 bits.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
pub const CODE_LEN: usize = 16;
/// Largest plaintext in one message.
pub const MAX_PLAIN: usize = 65535 - 16;
/// Size of the save seen in Fritchii.
pub const PAYLOAD_LEN: usize = 8_314_915;

pub type Rng = fn(&mut [u8]);

#[derive(Debug)]
pub enum Error {
    /// The code is not 16 valid characters.
    Code,
    /// The session failed earlier and cannot be used again.
    Closed,
    Noise(snow::Error),
}

impl core::fmt::Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Error::Code => f.write_str("the code must have 16 valid characters"),
            Error::Closed => f.write_str("the session is closed"),
            Error::Noise(e) => write!(f, "encryption: {e}"),
        }
    }
}

impl core::error::Error for Error {}

impl From<snow::Error> for Error {
    fn from(e: snow::Error) -> Self {
        Error::Noise(e)
    }
}

struct RngResolver(Rng);

impl Random for RngResolver {
    fn try_fill_bytes(&mut self, out: &mut [u8]) -> Result<(), snow::Error> {
        (self.0)(out);
        Ok(())
    }
}

impl CryptoResolver for RngResolver {
    fn resolve_rng(&self) -> Option<Box<dyn Random>> {
        Some(Box::new(RngResolver(self.0)))
    }
    fn resolve_dh(&self, c: &DHChoice) -> Option<Box<dyn Dh>> {
        DefaultResolver.resolve_dh(c)
    }
    fn resolve_hash(&self, c: &HashChoice) -> Option<Box<dyn Hash>> {
        DefaultResolver.resolve_hash(c)
    }
    fn resolve_cipher(&self, c: &CipherChoice) -> Option<Box<dyn Cipher>> {
        DefaultResolver.resolve_cipher(c)
    }
}

enum State {
    Handshake(Box<HandshakeState>),
    Ready(Box<TransportState>),
    Closed,
}

pub struct Session(State);

impl Session {
    pub fn initiator(code: &str, rng: Rng) -> Result<Session, Error> {
        Session::new(code, rng, true)
    }

    pub fn responder(code: &str, rng: Rng) -> Result<Session, Error> {
        Session::new(code, rng, false)
    }

    fn new(code: &str, rng: Rng, initiator: bool) -> Result<Session, Error> {
        let psk = code_key(code)?;
        let builder = || {
            let resolver: BoxedCryptoResolver = Box::new(RngResolver(rng));
            Ok::<_, Error>(Builder::with_resolver(PATTERN.parse()?, resolver))
        };
        let key = builder()?.generate_keypair()?.private;
        let builder = builder()?.local_private_key(&key)?.psk(0, &psk)?;
        let state = if initiator {
            builder.build_initiator()?
        } else {
            builder.build_responder()?
        };
        Ok(Session(State::Handshake(Box::new(state))))
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.0, State::Ready(_))
    }

    /// Encrypts `plain`, or makes the next handshake message.
    pub fn write(&mut self, plain: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        let result = match &mut self.0 {
            State::Handshake(s) => s.write_message(plain, out),
            State::Ready(s) => s.write_message(plain, out),
            State::Closed => return Err(Error::Closed),
        };
        self.advance(result)
    }

    /// Decrypts `msg`, or takes the next handshake message.
    pub fn read(&mut self, msg: &[u8], out: &mut [u8]) -> Result<usize, Error> {
        let result = match &mut self.0 {
            State::Handshake(s) => s.read_message(msg, out),
            State::Ready(s) => s.read_message(msg, out),
            State::Closed => return Err(Error::Closed),
        };
        self.advance(result)
    }

    /// Any failure closes the session for good.
    fn advance(&mut self, result: Result<usize, snow::Error>) -> Result<usize, Error> {
        let old = core::mem::replace(&mut self.0, State::Closed);
        let n = result?;
        self.0 = match old {
            State::Handshake(s) if s.is_handshake_finished() => {
                State::Ready(Box::new(s.into_transport_mode()?))
            }
            other => other,
        };
        Ok(n)
    }
}

fn code_key(code: &str) -> Result<[u8; 32], Error> {
    let mut clean = [0; CODE_LEN];
    let mut len = 0;
    for b in code.bytes().filter(|b| *b != b'-' && *b != b' ') {
        let b = b.to_ascii_uppercase();
        if len == CODE_LEN || !ALPHABET.contains(&b) {
            return Err(Error::Code);
        }
        clean[len] = b;
        len += 1;
    }
    if len != CODE_LEN {
        return Err(Error::Code);
    }
    Ok(Sha256::digest(clean).into())
}

pub fn new_code(rng: Rng) -> [u8; CODE_LEN] {
    let mut code = [0; CODE_LEN];
    rng(&mut code);
    code.map(|b| ALPHABET[usize::from(b % 32)])
}
