use std::net::{IpAddr, SocketAddr};
use std::process::ExitCode;

use sbp::peer;

#[cfg(windows)]
fn rng(out: &mut [u8]) {
    #[link(name = "bcrypt")]
    unsafe extern "system" {
        fn BCryptGenRandom(alg: *mut u8, buf: *mut u8, len: u32, flags: u32) -> i32;
    }
    const USE_SYSTEM_PREFERRED_RNG: u32 = 2;
    let len = u32::try_from(out.len()).unwrap();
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
fn rng(out: &mut [u8]) {
    use std::io::Read;
    let mut f = std::fs::File::open("/dev/urandom").unwrap();
    f.read_exact(out).unwrap();
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (code, address) = match args.as_slice() {
        [code] => (code, None),
        [code, ip] => match ip.parse::<IpAddr>() {
            Ok(ip) => (code, Some(SocketAddr::new(ip, peer::TCP_PORT))),
            Err(_) => return usage(),
        },
        _ => return usage(),
    };
    let result = address
        .map_or_else(peer::find, Ok)
        .and_then(|a| peer::run(code, a, rng));
    match result {
        Ok(r) => {
            let speed = |t: std::time::Duration| r.bytes as f64 / 1e6 / t.as_secs_f64();
            println!(
                "OK\nhandshake {} ms\nsend {} ms ({:.1} MB/s)\nreceive {} ms ({:.1} MB/s)",
                r.handshake.as_millis(),
                r.send.as_millis(),
                speed(r.send),
                r.receive.as_millis(),
                speed(r.receive)
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("FAILED: {e}");
            ExitCode::FAILURE
        }
    }
}

fn usage() -> ExitCode {
    eprintln!("Usage: peer CODE [CONSOLE_IP]");
    ExitCode::FAILURE
}
