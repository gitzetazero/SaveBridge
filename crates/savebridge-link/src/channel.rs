//! Encrypted records over a connection.
//!
//! A record is a 2-byte big-endian length and that many encrypted bytes. The
//! first decrypted byte says what it carries.

use alloc::{vec, vec::Vec};

use serde::{Serialize, de::DeserializeOwned};

use crate::{Key, LinkError, Mode, Session};

const MAX_RECORD: usize = 65_535;
/// Handshake messages carry only keys.
const MAX_HANDSHAKE: usize = 256;
/// Most data in one record, after the authentication tag and the kind.
pub const MAX_DATA: usize = MAX_RECORD - 16 - 1;
/// Largest encoded message. Keeps a peer from filling the console's memory.
pub const MAX_MESSAGE: usize = 256 * 1024;

const MORE: u8 = 0;
const LAST: u8 = 1;
const DATA: u8 = 2;

/// A connection. Every call must end in a bounded time.
pub trait Io {
    fn read_exact(&mut self, out: &mut [u8]) -> Result<(), LinkError>;
    fn write_all(&mut self, data: &[u8]) -> Result<(), LinkError>;
}

/// The caller sets the timeouts.
#[cfg(feature = "std")]
impl Io for std::net::TcpStream {
    fn read_exact(&mut self, out: &mut [u8]) -> Result<(), LinkError> {
        std::io::Read::read_exact(self, out).map_err(|_| LinkError::Io)
    }
    fn write_all(&mut self, data: &[u8]) -> Result<(), LinkError> {
        std::io::Write::write_all(self, data).map_err(|_| LinkError::Io)
    }
}

pub struct Channel<T> {
    io: T,
    session: Session,
    peer: Key,
    plain: Vec<u8>,
    wire: Vec<u8>,
}

impl<T: Io> Channel<T> {
    /// PC side: says what the connection is for and completes the handshake.
    pub fn connect(mut io: T, mode: Mode, session: Session) -> Result<Channel<T>, LinkError> {
        io.write_all(&[mode.byte()])?;
        Channel::handshake(io, session, true)
    }

    /// Console side, once the caller has read the mode byte.
    pub fn accept(io: T, session: Session) -> Result<Channel<T>, LinkError> {
        Channel::handshake(io, session, false)
    }

    fn handshake(io: T, session: Session, mut sending: bool) -> Result<Channel<T>, LinkError> {
        let mut c = Channel {
            io,
            session,
            peer: [0; 32],
            plain: vec![0; MAX_RECORD],
            wire: vec![0; 2 + MAX_RECORD],
        };
        while !c.session.is_ready() {
            if sending {
                c.write_record(0)?;
            } else {
                c.read_record(MAX_HANDSHAKE)?;
            }
            sending = !sending;
        }
        c.peer = c.session.peer().ok_or(LinkError::Crypto)?;
        Ok(c)
    }

    /// Public key of the other device, already verified.
    pub fn peer(&self) -> Key {
        self.peer
    }

    /// Sends the first `len` bytes of `plain`.
    fn write_record(&mut self, len: usize) -> Result<(), LinkError> {
        let n = self
            .session
            .write(&self.plain[..len], &mut self.wire[2..])?;
        let size = u16::try_from(n).map_err(|_| LinkError::TooLong)?;
        self.wire[..2].copy_from_slice(&size.to_be_bytes());
        self.io.write_all(&self.wire[..2 + n])
    }

    /// Reads one record into `plain` and returns its length.
    fn read_record(&mut self, limit: usize) -> Result<usize, LinkError> {
        let mut size = [0; 2];
        self.io.read_exact(&mut size)?;
        let n = usize::from(u16::from_be_bytes(size));
        if n > limit {
            return Err(LinkError::Protocol);
        }
        self.io.read_exact(&mut self.wire[..n])?;
        self.session.read(&self.wire[..n], &mut self.plain)
    }

    #[doc(hidden)]
    pub fn send_raw(&mut self, kind: u8, body: &[u8]) -> Result<(), LinkError> {
        if body.len() > MAX_DATA {
            return Err(LinkError::TooLong);
        }
        self.plain[0] = kind;
        self.plain[1..=body.len()].copy_from_slice(body);
        self.write_record(1 + body.len())
    }

    /// Kind and length of the next record. Its content starts at `plain[1]`.
    fn next(&mut self) -> Result<(u8, usize), LinkError> {
        // Only a complete one-byte message may be empty.
        match self.read_record(MAX_RECORD)? {
            0 => Err(LinkError::Protocol),
            1 if self.plain[0] != LAST => Err(LinkError::Protocol),
            n => Ok((self.plain[0], n - 1)),
        }
    }

    pub fn send(&mut self, message: &impl Serialize) -> Result<(), LinkError> {
        let bytes = postcard::to_allocvec(message).map_err(|_| LinkError::Protocol)?;
        if bytes.len() > MAX_MESSAGE {
            return Err(LinkError::TooLong);
        }
        let mut rest = &bytes[..];
        while rest.len() > MAX_DATA {
            let (now, later) = rest.split_at(MAX_DATA);
            self.send_raw(MORE, now)?;
            rest = later;
        }
        self.send_raw(LAST, rest)
    }

    pub fn recv<M: DeserializeOwned>(&mut self) -> Result<M, LinkError> {
        let mut bytes = Vec::new();
        loop {
            let (kind, n) = self.next()?;
            if kind != MORE && kind != LAST {
                return Err(LinkError::Protocol);
            }
            if bytes.len() + n > MAX_MESSAGE {
                return Err(LinkError::TooLong);
            }
            bytes.extend_from_slice(&self.plain[1..=n]);
            if kind == LAST {
                break;
            }
        }
        match postcard::take_from_bytes(&bytes) {
            Ok((message, [])) => Ok(message),
            _ => Err(LinkError::Protocol),
        }
    }

    pub fn send_data(&mut self, data: &[u8]) -> Result<(), LinkError> {
        data.chunks(MAX_DATA)
            .try_for_each(|c| self.send_raw(DATA, c))
    }

    /// Receives exactly `len` bytes of data, in pieces.
    pub fn recv_data(
        &mut self,
        len: u64,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), LinkError>,
    ) -> Result<(), LinkError> {
        let mut left = len;
        while left > 0 {
            let (kind, n) = self.next()?;
            if kind != DATA || n as u64 > left {
                return Err(LinkError::Protocol);
            }
            sink(&self.plain[1..=n])?;
            left -= n as u64;
        }
        Ok(())
    }
}
