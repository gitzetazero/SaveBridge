//! PC side: finds the console, sends the payload and checks what comes back.

use std::error::Error;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, UdpSocket};
use std::time::{Duration, Instant};

use crate::{MAX_PLAIN, PAYLOAD_LEN, Rng, Session};

pub const UDP_PORT: u16 = 28745;
pub const TCP_PORT: u16 = 28746;
const TIMEOUT: Duration = Duration::from_secs(10);

pub struct Report {
    pub bytes: usize,
    pub handshake: Duration,
    pub send: Duration,
    pub receive: Duration,
}

/// Asks the local network for the console. An answer grants no trust.
pub fn find() -> Result<SocketAddr, Box<dyn Error>> {
    let s = UdpSocket::bind("0.0.0.0:0")?;
    s.set_broadcast(true)?;
    s.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut buf = [0; 16];
    for _ in 0..10 {
        s.send_to(b"SBP?", ("255.255.255.255", UDP_PORT))?;
        while let Ok((n, from)) = s.recv_from(&mut buf) {
            if &buf[..n] == b"SBP!" {
                return Ok(SocketAddr::new(from.ip(), TCP_PORT));
            }
        }
    }
    Err("no console answered; pass its address after the code".into())
}

fn send(s: &mut TcpStream, session: &mut Session, data: &[u8]) -> Result<(), Box<dyn Error>> {
    let mut msg = vec![0; 2 + 65535];
    let n = session.write(data, &mut msg[2..])?;
    msg[..2].copy_from_slice(&u16::try_from(n)?.to_be_bytes());
    Ok(s.write_all(&msg[..2 + n])?)
}

fn receive(s: &mut TcpStream, session: &mut Session) -> Result<Vec<u8>, Box<dyn Error>> {
    let mut len = [0; 2];
    s.read_exact(&mut len)?;
    let mut msg = vec![0; usize::from(u16::from_be_bytes(len))];
    s.read_exact(&mut msg)?;
    let mut plain = vec![0; 65535];
    let n = session.read(&msg, &mut plain)?;
    plain.truncate(n);
    Ok(plain)
}

pub fn run(code: &str, addr: SocketAddr, rng: Rng) -> Result<Report, Box<dyn Error>> {
    let mut session = Session::initiator(code, rng)?;
    let mut s = TcpStream::connect_timeout(&addr, TIMEOUT)?;
    s.set_read_timeout(Some(TIMEOUT))?;
    s.set_write_timeout(Some(TIMEOUT))?;
    s.set_nodelay(true)?;

    let start = Instant::now();
    send(&mut s, &mut session, &[])?;
    receive(&mut s, &mut session)?;
    send(&mut s, &mut session, &[])?;
    let handshake = start.elapsed();

    let payload: Vec<u8> = (0..PAYLOAD_LEN).map(|i| (i * 7 + i / 251) as u8).collect();
    let start = Instant::now();
    for chunk in payload.chunks(MAX_PLAIN) {
        send(&mut s, &mut session, chunk)?;
    }
    let sent = start.elapsed();

    let start = Instant::now();
    let mut back = Vec::with_capacity(PAYLOAD_LEN);
    while back.len() < PAYLOAD_LEN {
        let data = receive(&mut s, &mut session)?;
        if data.is_empty() {
            return Err("the console sent an empty message".into());
        }
        back.extend_from_slice(&data);
    }
    if back != payload {
        return Err("the console sent back different data".into());
    }
    Ok(Report {
        bytes: back.len(),
        handshake,
        send: sent,
        receive: start.elapsed(),
    })
}
