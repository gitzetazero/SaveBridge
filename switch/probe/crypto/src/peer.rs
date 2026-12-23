//! PC side: finds the console, sends the payload and checks what comes back.

use std::error::Error;
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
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

/// Every IPv4 address of this PC. A broadcast leaves through one adapter only,
/// and virtual adapters often win over the real one.
fn local_addresses() -> Vec<IpAddr> {
    let name = std::env::var("COMPUTERNAME").unwrap_or_default();
    let mut found: Vec<IpAddr> = (name.as_str(), 0)
        .to_socket_addrs()
        .map(|all| all.map(|a| a.ip()).filter(IpAddr::is_ipv4).collect())
        .unwrap_or_default();
    if found.is_empty() {
        found.push(Ipv4Addr::UNSPECIFIED.into());
    }
    found
}

/// Asks from each local address and returns the first console that answers.
pub fn search(local: &[IpAddr], to: (&str, u16), rounds: u32) -> Option<IpAddr> {
    let sockets: Vec<UdpSocket> = local
        .iter()
        .filter_map(|a| {
            let s = UdpSocket::bind((*a, 0)).ok()?;
            s.set_broadcast(true).ok()?;
            s.set_read_timeout(Some(Duration::from_millis(200))).ok()?;
            Some(s)
        })
        .collect();
    let mut buf = [0; 16];
    for _ in 0..rounds {
        for s in &sockets {
            let _ = s.send_to(b"SBP?", to);
        }
        for s in &sockets {
            while let Ok((n, from)) = s.recv_from(&mut buf) {
                if &buf[..n] == b"SBP!" {
                    return Some(from.ip());
                }
            }
        }
    }
    None
}

/// Asks the local network for the console. An answer grants no trust.
pub fn find() -> Result<SocketAddr, Box<dyn Error>> {
    search(&local_addresses(), ("255.255.255.255", UDP_PORT), 15)
        .map(|ip| SocketAddr::new(ip, TCP_PORT))
        .ok_or_else(|| "no console answered; pass its address after the code".into())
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
