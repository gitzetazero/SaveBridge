//! Device identities, pairing codes and Noise sessions.

use alloc::{boxed::Box, string::String};

use sha2::{Digest, Sha256};
use snow::{
    Builder, HandshakeState, TransportState,
    params::{CipherChoice, DHChoice, HashChoice},
    resolvers::{BoxedCryptoResolver, CryptoResolver, DefaultResolver},
    types::{Cipher, Dh, Hash, Random},
};

use crate::LinkError;

/// Fills a buffer with secure random bytes. It must not return without them.
pub type Rng = fn(&mut [u8]);
pub type Key = [u8; 32];

/// 32 symbols without I, L, O or U, so 16 of them carry 80 bits.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const CODE_LEN: usize = 16;

/// First byte of a connection: what it is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Pair,
    Sync,
}

impl Mode {
    pub fn byte(self) -> u8 {
        match self {
            Mode::Pair => b'P',
            Mode::Sync => b'S',
        }
    }

    pub fn from_byte(b: u8) -> Option<Mode> {
        [Mode::Pair, Mode::Sync].into_iter().find(|m| m.byte() == b)
    }

    fn pattern(self) -> &'static str {
        match self {
            Mode::Pair => "Noise_XXpsk0_25519_ChaChaPoly_SHA256",
            Mode::Sync => "Noise_KK_25519_ChaChaPoly_SHA256",
        }
    }

    fn prologue(self) -> &'static [u8] {
        match self {
            Mode::Pair => b"savebridge/1/pair",
            Mode::Sync => b"savebridge/1/sync",
        }
    }
}

/// The key pair of this device. It has no `Debug` so it cannot be logged.
pub struct Identity {
    private: Key,
    public: Key,
}

impl Identity {
    pub fn generate(rng: Rng) -> Result<Identity, LinkError> {
        let mut private = [0; 32];
        rng(&mut private);
        Identity::from_private(private)
    }

    pub fn from_private(private: Key) -> Result<Identity, LinkError> {
        let mut dh = DefaultResolver
            .resolve_dh(&DHChoice::Curve25519)
            .ok_or(LinkError::Crypto)?;
        dh.set(&private);
        let public = dh.pubkey().try_into().map_err(|_| LinkError::Crypto)?;
        Ok(Identity { private, public })
    }

    pub fn private(&self) -> &Key {
        &self.private
    }

    pub fn public(&self) -> &Key {
        &self.public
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
    /// First contact. Both sides must know the same code.
    pub fn pair(
        initiator: bool,
        own: &Identity,
        code: &str,
        rng: Rng,
    ) -> Result<Session, LinkError> {
        let psk = code_key(code)?;
        Session::new(Mode::Pair, initiator, own, rng, |b| b.psk(0, &psk))
    }

    /// A connection between paired devices. Nobody else can complete it.
    pub fn sync(
        initiator: bool,
        own: &Identity,
        peer: &Key,
        rng: Rng,
    ) -> Result<Session, LinkError> {
        Session::new(Mode::Sync, initiator, own, rng, |b| {
            b.remote_public_key(peer)
        })
    }

    fn new<'a>(
        mode: Mode,
        initiator: bool,
        own: &'a Identity,
        rng: Rng,
        with_peer: impl FnOnce(Builder<'a>) -> Result<Builder<'a>, snow::Error>,
    ) -> Result<Session, LinkError> {
        let build = || {
            let resolver: BoxedCryptoResolver = Box::new(RngResolver(rng));
            let builder = Builder::with_resolver(mode.pattern().parse()?, resolver)
                .local_private_key(&own.private)?
                .prologue(mode.prologue())?;
            let builder = with_peer(builder)?;
            if initiator {
                builder.build_initiator()
            } else {
                builder.build_responder()
            }
        };
        let state = build().map_err(|_: snow::Error| LinkError::Crypto)?;
        Ok(Session(State::Handshake(Box::new(state))))
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.0, State::Ready(_))
    }

    /// The other device's public key, once the session is ready.
    pub fn peer(&self) -> Option<Key> {
        match &self.0 {
            State::Ready(s) => s.get_remote_static()?.try_into().ok(),
            _ => None,
        }
    }

    /// Encrypts `plain`, or makes the next handshake message.
    pub fn write(&mut self, plain: &[u8], out: &mut [u8]) -> Result<usize, LinkError> {
        let result = match &mut self.0 {
            State::Handshake(s) => s.write_message(plain, out),
            State::Ready(s) => s.write_message(plain, out),
            State::Closed => return Err(LinkError::Closed),
        };
        self.advance(result)
    }

    /// Decrypts `msg`, or takes the next handshake message.
    pub fn read(&mut self, msg: &[u8], out: &mut [u8]) -> Result<usize, LinkError> {
        let result = match &mut self.0 {
            State::Handshake(s) => s.read_message(msg, out),
            State::Ready(s) => s.read_message(msg, out),
            State::Closed => return Err(LinkError::Closed),
        };
        self.advance(result)
    }

    /// Any failure closes the session for good.
    fn advance(&mut self, result: Result<usize, snow::Error>) -> Result<usize, LinkError> {
        let old = core::mem::replace(&mut self.0, State::Closed);
        let n = result.map_err(|_| LinkError::Crypto)?;
        self.0 = match old {
            State::Handshake(s) if s.is_handshake_finished() => {
                let ready = s.into_transport_mode().map_err(|_| LinkError::Crypto)?;
                State::Ready(Box::new(ready))
            }
            other => other,
        };
        Ok(n)
    }
}

/// Dashes, spaces and letter case do not matter.
fn code_key(code: &str) -> Result<Key, LinkError> {
    let clean: String = code
        .chars()
        .filter(|c| !matches!(c, '-' | ' '))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    if clean.len() != CODE_LEN || !clean.bytes().all(|b| ALPHABET.contains(&b)) {
        return Err(LinkError::Code);
    }
    Ok(Sha256::digest(clean).into())
}

/// A pairing code, without dashes.
pub fn new_code(rng: Rng) -> String {
    let mut code = [0; CODE_LEN];
    rng(&mut code);
    code.iter()
        .map(|b| char::from(ALPHABET[usize::from(b % 32)]))
        .collect()
}
