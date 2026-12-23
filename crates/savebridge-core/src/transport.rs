//! The NX-Save-Sync compatible transport: one HTTP-like GET returns the
//! archive, and a separate `SHUTDOWN` message ends the sender.
//!
//! It is neither authenticated nor encrypted. Use it on trusted networks only.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, AtomicUsize, Ordering},
    thread,
    time::Duration,
};

use crate::{Archive, Error, Limits, Receipt, Result, Title, error::Context, fsutil, transaction};

pub const DEFAULT_PORT: u16 = 8080;
const MAX_HEADER: usize = 64 * 1024;
const MAX_CLIENTS: usize = 8;

fn fail<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Transport(message.into()))
}

fn connect(host: &str, port: u16, timeout: Duration) -> Result<TcpStream> {
    let addresses = (host.trim(), port)
        .to_socket_addrs()
        .transport("find the other device")?;
    let mut last = io::Error::other("address not found");
    for a in addresses {
        match TcpStream::connect_timeout(&a, timeout) {
            Ok(s) => {
                s.set_read_timeout(Some(timeout)).transport("connect")?;
                s.set_write_timeout(Some(timeout)).transport("connect")?;
                return Ok(s);
            }
            Err(e) => last = e,
        }
    }
    Err(last).transport("connect")
}

/// Asks the sender to stop. Best effort.
pub fn send_shutdown(host: &str, port: u16) {
    if let Ok(mut s) = connect(host, port, Duration::from_secs(2)) {
        let _ = s.write_all(b"SHUTDOWN");
        let _ = s.read(&mut [0; 128]);
    }
}

/// Reads the response head. Returns the body length and any body bytes read.
fn read_head(s: &mut TcpStream) -> Result<(u64, Vec<u8>)> {
    let mut data = Vec::new();
    let mut buf = [0u8; 8192];
    let end = loop {
        if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break i;
        }
        if data.len() > MAX_HEADER {
            return fail("response header is too large");
        }
        match s.read(&mut buf).transport("read response")? {
            0 => return fail("connection closed early"),
            n => data.extend_from_slice(&buf[..n]),
        }
    };
    let body = data.split_off(end + 4);
    let head = String::from_utf8_lossy(&data);
    let mut lines = head.split("\r\n");
    let status = lines.next().unwrap_or("");
    let mut words = status.split_whitespace();
    if !words.next().is_some_and(|w| w.starts_with("HTTP/")) || words.next() != Some("200") {
        return fail(format!("unexpected response {status:?}"));
    }
    let mut lengths = lines
        .filter_map(|l| l.split_once(':'))
        .filter(|(k, _)| k.trim().eq_ignore_ascii_case("content-length"))
        .map(|(_, v)| v.trim());
    match (lengths.next(), lengths.next()) {
        (Some(v), None) if !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit()) => {
            match v.parse() {
                Ok(n) => Ok((n, body)),
                Err(_) => fail("invalid Content-Length"),
            }
        }
        _ => fail("missing or invalid Content-Length"),
    }
}

/// Downloads the archive to `out`. A failed download leaves no file behind.
pub fn download_archive(
    host: &str,
    port: u16,
    out: &Path,
    options: &ReceiveOptions,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<()> {
    let mut s = connect(host, port, options.timeout)?;
    // One write: some senders read the request only once.
    let request = format!(
        "GET / HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
        host.trim()
    );
    s.write_all(request.as_bytes()).transport("send request")?;
    let (length, first) = read_head(&mut s)?;
    let l = &options.limits;
    let max = l
        .total
        .saturating_add(l.manifest_bytes)
        .saturating_add(64 << 20);
    if length > max {
        return fail("the archive is larger than allowed");
    }
    if first.len() as u64 > length {
        return fail("more data than declared");
    }
    let partial = out.with_extension("partial");
    let result = (|| {
        let mut f = File::create(&partial).transport("create download")?;
        f.write_all(&first).transport("write download")?;
        let mut done = first.len() as u64;
        let mut buf = vec![0u8; 256 * 1024];
        progress(done, length);
        while done < length {
            let want = buf.len().min((length - done) as usize);
            match s.read(&mut buf[..want]).transport("download")? {
                0 => return fail("the download was cut short"),
                n => {
                    f.write_all(&buf[..n]).transport("write download")?;
                    done += n as u64;
                    progress(done, length);
                }
            }
        }
        drop(f);
        fsutil::rename(&partial, out).transport("save download")
    })();
    if result.is_err() {
        let _ = fs::remove_file(&partial);
    }
    result
}

#[derive(Debug, Clone)]
pub struct ReceiveOptions {
    pub limits: Limits,
    /// Longest wait for the other device at any single step.
    pub timeout: Duration,
}

impl Default for ReceiveOptions {
    fn default() -> Self {
        ReceiveOptions {
            limits: Limits::default(),
            timeout: Duration::from_secs(30),
        }
    }
}

/// Recovers earlier work, then downloads, validates and restores. The sender is
/// told to stop only after success, so a failed attempt can be repeated.
pub fn receive_from_host(
    host: &str,
    port: u16,
    state_root: &Path,
    options: &ReceiveOptions,
    resolve: &mut dyn FnMut(&Title) -> Option<PathBuf>,
    progress: &mut dyn FnMut(u64, u64),
) -> Result<Receipt> {
    transaction::recover(state_root)?;
    let downloads = state_root.join("downloads");
    fsutil::ensure_dir(&downloads).transport("create download folder")?;
    let path = downloads.join(format!("{}.zip", fsutil::new_id()));
    let result = download_archive(host, port, &path, options, progress).and_then(|()| {
        let mut archive = Archive::open(&path, &options.limits)?;
        transaction::receive_titles(&mut archive, resolve, state_root)
    });
    let _ = fs::remove_file(&path);
    if result.is_ok() {
        send_shutdown(host, port);
    }
    result
}

/// Serves one archive until a receiver sends `SHUTDOWN` or it is stopped.
pub struct ArchiveServer {
    listener: TcpListener,
    stop: AtomicBool,
}

impl ArchiveServer {
    /// Bind to the address of one network interface where possible.
    pub fn bind(address: SocketAddr) -> Result<ArchiveServer> {
        let listener = TcpListener::bind(address).transport("open port")?;
        listener.set_nonblocking(true).transport("open port")?;
        Ok(ArchiveServer {
            listener,
            stop: AtomicBool::new(false),
        })
    }

    pub fn local_addr(&self) -> Result<SocketAddr> {
        self.listener.local_addr().transport("open port")
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn run(&self, archive: &Path) -> Result<()> {
        let clients = AtomicUsize::new(0);
        thread::scope(|scope| {
            while !self.stop.load(Ordering::Relaxed) {
                match self.listener.accept() {
                    Ok((stream, _)) => {
                        if clients.fetch_add(1, Ordering::Relaxed) >= MAX_CLIENTS {
                            clients.fetch_sub(1, Ordering::Relaxed);
                            continue;
                        }
                        let clients = &clients;
                        scope.spawn(move || {
                            // One client's connection error must not end the server.
                            let _ = self.handle(stream, archive);
                            clients.fetch_sub(1, Ordering::Relaxed);
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(25));
                    }
                    Err(e)
                        if matches!(
                            e.kind(),
                            io::ErrorKind::Interrupted
                                | io::ErrorKind::ConnectionReset
                                | io::ErrorKind::ConnectionAborted
                        ) => {}
                    Err(e) => {
                        self.stop();
                        return Err(e).transport("accept connection");
                    }
                }
            }
            Ok(())
        })
    }

    fn handle(&self, mut s: TcpStream, archive: &Path) -> io::Result<()> {
        s.set_nonblocking(false)?;
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        s.set_write_timeout(Some(Duration::from_secs(30)))?;
        let mut request = Vec::new();
        let mut buf = [0u8; 1024];
        while !request.starts_with(b"SHUTDOWN")
            && !request.windows(4).any(|w| w == b"\r\n\r\n")
            && request.len() < MAX_HEADER
        {
            match s.read(&mut buf)? {
                0 => break,
                n => request.extend_from_slice(&buf[..n]),
            }
        }
        if request.starts_with(b"SHUTDOWN") {
            self.stop();
            return s.write_all(b"HTTP/1.1 200 OK\r\n\r\nServer shutting down");
        }
        if !request.starts_with(b"GET ") {
            return s.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
        }
        let mut file = File::open(archive)?;
        write!(
            s,
            "HTTP/1.1 200 OK\r\nContent-Type: application/zip\r\n\
             Content-Disposition: attachment; filename=\"temp.zip\"\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n",
            file.metadata()?.len()
        )?;
        io::copy(&mut file, &mut s)?;
        s.shutdown(std::net::Shutdown::Write)?;
        // Closing with unread input resets the connection and can discard the
        // end of the archive, so wait for the receiver to close first.
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        io::copy(&mut s.take(MAX_HEADER as u64), &mut io::sink()).map(|_| ())
    }
}
