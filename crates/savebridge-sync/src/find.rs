//! Looks for the paired console on the local network.

use std::{
    net::{IpAddr, Ipv4Addr, ToSocketAddrs, UdpSocket},
    time::{Duration, Instant},
};

use savebridge_link::{Key, discovery};

const WAIT: Duration = Duration::from_millis(200);

/// Fills `out` from the operating system's secure generator.
#[cfg(windows)]
pub fn random(out: &mut [u8]) {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(alg: *mut u8, buf: *mut u8, len: u32, flags: u32) -> i32;
    }
    const USE_SYSTEM_PREFERRED_RNG: u32 = 2;
    let len = u32::try_from(out.len()).expect("a small buffer");
    // SAFETY: the pointer and length describe `out`, and a null algorithm is
    // allowed with this flag.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            out.as_mut_ptr(),
            len,
            USE_SYSTEM_PREFERRED_RNG,
        )
    };
    assert_eq!(status, 0, "the system has no random numbers");
}

#[cfg(unix)]
pub fn random(out: &mut [u8]) {
    use std::io::Read;
    std::fs::File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(out))
        .expect("the system has no random numbers");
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

/// Asks from each local address. Calls `seen` with every answer to this search
/// until it returns `true`. Addresses that cannot be used are skipped.
fn ask(
    local: &[IpAddr],
    to: (&str, u16),
    rounds: u32,
    mut seen: impl FnMut(&[u8], [u8; 8], IpAddr) -> bool,
) {
    let mut nonce = [0; 8];
    random(&mut nonce);
    let query = discovery::query(nonce);
    let sockets: Vec<UdpSocket> = local
        .iter()
        .filter_map(|a| {
            let s = UdpSocket::bind((*a, 0)).ok()?;
            s.set_broadcast(true).ok()?;
            Some(s)
        })
        .collect();
    let mut buf = [0; 64];
    for _ in 0..rounds {
        for s in &sockets {
            let _ = s.send_to(&query, to);
        }
        for s in &sockets {
            // Other traffic must not extend the wait.
            let end = Instant::now() + WAIT;
            loop {
                let left = end.saturating_duration_since(Instant::now());
                if left.is_zero() || s.set_read_timeout(Some(left)).is_err() {
                    break;
                }
                if let Ok((n, from)) = s.recv_from(&mut buf)
                    && seen(&buf[..n], nonce, from.ip())
                {
                    return;
                }
            }
        }
    }
}

/// Returns where `console` answers from.
pub fn search(local: &[IpAddr], to: (&str, u16), console: &Key, rounds: u32) -> Option<IpAddr> {
    let mut found = None;
    ask(local, to, rounds, |message, nonce, from| {
        if discovery::matches(message, nonce, console) {
            found = Some(from);
        }
        found.is_some()
    });
    found
}

/// Returns where any console answers from. It always takes every round.
pub fn search_any(local: &[IpAddr], to: (&str, u16), rounds: u32) -> Vec<IpAddr> {
    let mut found = Vec::new();
    ask(local, to, rounds, |message, nonce, from| {
        if discovery::is_answer(message, nonce) && !found.contains(&from) {
            found.push(from);
        }
        false
    });
    found
}

/// Looks for consoles to pair with. An answer proves nothing: only the code
/// does.
pub fn discover() -> Vec<IpAddr> {
    let everyone = ("255.255.255.255", discovery::UDP_PORT);
    search_any(&local_addresses(), everyone, 3)
}

/// Looks for the paired console through every network adapter.
pub fn find(console: &Key) -> Option<IpAddr> {
    let everyone = ("255.255.255.255", discovery::UDP_PORT);
    search(&local_addresses(), everyone, console, 5)
}
