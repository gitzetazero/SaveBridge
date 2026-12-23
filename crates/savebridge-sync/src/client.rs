//! What the PC can ask of the console.

use std::{
    fs::{self, File},
    io::{Read, Write},
    net::{SocketAddr, TcpStream},
    path::Path,
    time::Duration,
};

use savebridge_core::{Limits, check_paths, inventory};
use savebridge_link::{
    Channel, FileMeta, Fingerprint, Identity, Key, LinkError, Listing, MAX_FILES, MAX_ICON, Mode,
    Refusal, Request, Response, SaveId, SaveInfo, Session, Token, Told, User, VERSION,
};

use crate::{SyncError, random};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const TIMEOUT: Duration = Duration::from_secs(10);
/// For what makes the console read whole saves or all of them.
const LONG_TIMEOUT: Duration = Duration::from_secs(120);

pub struct PairedConsole {
    pub key: Key,
    pub name: String,
}

/// What [`Client::saves`] knows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Saves {
    /// Those of the active games, also of other users.
    pub saves: Vec<SaveInfo>,
    /// Games that were turned off on the console.
    pub off: Vec<u64>,
}

/// Everything that the console could keep in sync.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    pub users: Vec<User>,
    pub saves: Vec<SaveInfo>,
}

pub struct Client {
    channel: Channel<TcpStream>,
    /// The same connection, to change how long it waits.
    socket: TcpStream,
}

fn open(
    addr: SocketAddr,
    mode: Mode,
    session: Session,
    name: &str,
) -> Result<(Client, String), SyncError> {
    let io = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)?;
    io.set_read_timeout(Some(TIMEOUT))?;
    io.set_write_timeout(Some(TIMEOUT))?;
    io.set_nodelay(true)?;
    let socket = io.try_clone()?;
    let channel = Channel::connect(io, mode, session)?;
    let mut client = Client { channel, socket };
    let hello = Request::Hello {
        version: VERSION,
        name: name.into(),
    };
    match client.ask(&hello)? {
        Response::Hello { version, name } if version == VERSION => Ok((client, name)),
        Response::Hello { version, .. } => Err(LinkError::Version(version).into()),
        _ => Err(LinkError::Protocol.into()),
    }
}

/// Pairs with the console that shows `code`. Save the returned key: only that
/// console will be accepted from then on.
pub fn pair(
    addr: SocketAddr,
    own: &Identity,
    code: &str,
    name: &str,
) -> Result<PairedConsole, SyncError> {
    let session = Session::pair(true, own, code, random)?;
    let (client, name) = open(addr, Mode::Pair, session, name)?;
    Ok(PairedConsole {
        key: client.channel.peer(),
        name,
    })
}

impl Client {
    pub fn connect(
        addr: SocketAddr,
        own: &Identity,
        console: &Key,
        name: &str,
    ) -> Result<Client, SyncError> {
        let session = Session::sync(true, own, console, random)?;
        Ok(open(addr, Mode::Sync, session, name)?.0)
    }

    /// Key of the console at the other end.
    pub fn console(&self) -> Key {
        self.channel.peer()
    }

    fn ask(&mut self, request: &Request) -> Result<Response, SyncError> {
        self.channel.send(request)?;
        self.answer()
    }

    /// Like `ask`, for what the console needs a while to answer.
    fn ask_long(&mut self, request: &Request) -> Result<Response, SyncError> {
        self.channel.send(request)?;
        self.answer_long()
    }

    fn answer_long(&mut self) -> Result<Response, SyncError> {
        let wait = |time| self.socket.set_read_timeout(Some(time));
        wait(LONG_TIMEOUT).map_err(|_| LinkError::Io)?;
        let answer = self.answer();
        let wait = |time| self.socket.set_read_timeout(Some(time));
        wait(TIMEOUT).map_err(|_| LinkError::Io)?;
        answer
    }

    fn answer(&mut self) -> Result<Response, SyncError> {
        match self.channel.recv()? {
            Response::Refused(r) => Err(r.into()),
            other => Ok(other),
        }
    }

    /// `active` are the saves that this PC keeps in sync. The console shows
    /// them.
    pub fn saves(&mut self, active: &[SaveId]) -> Result<Saves, SyncError> {
        let active = active.to_vec();
        match self.ask_long(&Request::List { active })? {
            Response::Saves { saves, off } => Ok(Saves { saves, off }),
            _ => Err(LinkError::Protocol.into()),
        }
    }

    pub fn catalog(&mut self) -> Result<Catalog, SyncError> {
        match self.ask_long(&Request::Catalog)? {
            Response::Catalog { users, saves } => Ok(Catalog { users, saves }),
            _ => Err(LinkError::Protocol.into()),
        }
    }

    /// Name and picture (JPEG) of a game. Both can be empty.
    pub fn game(&mut self, title: u64) -> Result<(String, Vec<u8>), SyncError> {
        let Response::Game { name, icon } = self.ask(&Request::Game(title))? else {
            return Err(LinkError::Protocol.into());
        };
        if icon as usize > MAX_ICON {
            return Err(LinkError::TooLong.into());
        }
        let mut picture = Vec::with_capacity(icon as usize);
        self.channel.recv_data(icon.into(), &mut |data| {
            picture.extend_from_slice(data);
            Ok(())
        })?;
        Ok((name, picture))
    }

    /// Commit number and fingerprint of a save, without copying it.
    pub fn stands(&mut self, id: &SaveId) -> Result<(u64, Option<Fingerprint>), SyncError> {
        match self.ask_long(&Request::Stands(*id))? {
            Response::Stands {
                commit,
                fingerprint,
            } => Ok((commit, fingerprint)),
            _ => Err(LinkError::Protocol.into()),
        }
    }

    /// Tells the console how the game ended, for its screen.
    pub fn tell(&mut self, id: &SaveId, told: Told) -> Result<(), SyncError> {
        self.ask(&Request::Tell { id: *id, told }).map(|_| ())
    }

    /// Copies a save into the empty folder `into`, creating it if needed.
    /// Returns its commit number and fingerprint. After an error `into` may
    /// hold part of the save.
    pub fn download(
        &mut self,
        id: &SaveId,
        into: &Path,
    ) -> Result<(u64, Option<Fingerprint>), SyncError> {
        let limits = Limits::default();
        let Response::Listing { commit, listing } = self.ask_long(&Request::Read(*id))? else {
            return Err(LinkError::Protocol.into());
        };
        let total = listing
            .files
            .iter()
            .fold(0u64, |sum, f| sum.saturating_add(f.size));
        if listing.files.len() > MAX_FILES || total > limits.total {
            return Err(LinkError::TooLong.into());
        }
        // The console is already sending, so a problem here is reported only
        // after reading everything. The connection stays usable.
        let mut problem = prepare(&listing, into, &limits).err();
        for f in &listing.files {
            let mut out = None;
            if problem.is_none() {
                match File::create_new(into.join(&f.path)) {
                    Ok(file) => out = Some(file),
                    Err(e) => problem = Some(e.into()),
                }
            }
            self.channel.recv_data(f.size, &mut |data| {
                if let Some(file) = &mut out
                    && let Err(e) = file.write_all(data)
                {
                    problem = Some(e.into());
                    out = None;
                }
                Ok(())
            })?;
        }
        let Response::ReadDone { commit: after } = self.answer_long()? else {
            return Err(LinkError::Protocol.into());
        };
        if let Some(e) = problem {
            return Err(e);
        }
        if after != commit {
            return Err(Refusal::Changed.into());
        }
        let expected = listing.fingerprint();
        if folder_listing(into)?.fingerprint() != expected {
            return Err(Refusal::BadData.into());
        }
        Ok((commit, expected))
    }

    /// Replaces a save with the content of `from`, but only if the console
    /// still has the save `expected`. Once it is done, the console shows
    /// `token` in the list of saves. Returns what it read back.
    pub fn replace(
        &mut self,
        id: &SaveId,
        expected: Option<Fingerprint>,
        from: &Path,
        token: Token,
    ) -> Result<(u64, Fingerprint), SyncError> {
        let new = folder_listing(from)?;
        let files = new.files.clone();
        let request = Request::Replace {
            id: *id,
            expected,
            new,
            token,
        };
        self.channel.send(&request).map_err(|e| match e {
            // Nothing was sent, so the connection is still good.
            LinkError::TooLong => Refusal::TooBig.into(),
            other => other,
        })?;
        if self.answer_long()? != Response::Ready {
            return Err(LinkError::Protocol.into());
        }
        let mut buf = vec![0; 64 * 1024];
        for f in &files {
            // If the file changed, the console gets the wrong bytes, refuses
            // them and keeps its save.
            let mut src = File::open(from.join(&f.path)).ok();
            let mut left = f.size;
            while left > 0 {
                let want = buf.len().min(usize::try_from(left).unwrap_or(usize::MAX));
                let n = match src.as_mut().map(|s| s.read(&mut buf[..want])) {
                    Some(Ok(n)) if n > 0 => n,
                    _ => {
                        src = None;
                        buf[..want].fill(0);
                        want
                    }
                };
                self.channel.send_data(&buf[..n])?;
                left -= n as u64;
            }
        }
        match self.ask_long(&Request::Commit)? {
            Response::Replaced {
                commit,
                fingerprint,
            } => Ok((commit, fingerprint)),
            _ => Err(LinkError::Protocol.into()),
        }
    }
}

/// Checks every name before creating any folder.
fn prepare(listing: &Listing, into: &Path, limits: &Limits) -> Result<(), SyncError> {
    check_paths(
        listing.files.iter().map(|f| f.path.as_str()),
        listing.dirs.iter().map(String::as_str),
        limits,
    )?;
    fs::create_dir_all(into)?;
    if fs::read_dir(into)?.next().is_some() {
        return Err(std::io::Error::other("the download folder is not empty").into());
    }
    for d in &listing.dirs {
        fs::create_dir_all(into.join(d))?;
    }
    for f in &listing.files {
        if let Some((parent, _)) = f.path.rsplit_once('/') {
            fs::create_dir_all(into.join(parent))?;
        }
    }
    Ok(())
}

/// The save in `folder`, in the form both devices compare. Empty if missing.
pub fn folder_listing(folder: &Path) -> Result<Listing, SyncError> {
    let Some(found) = inventory(folder, &Limits::default())? else {
        return Ok(Listing::default());
    };
    let files = found.files.into_iter().map(|f| {
        let sha256 = from_hex(&f.sha256).ok_or(LinkError::Protocol)?;
        Ok(FileMeta {
            path: f.path,
            size: f.size,
            sha256,
        })
    });
    Ok(Listing {
        dirs: found.dirs,
        files: files.collect::<Result<_, LinkError>>()?,
    })
}

fn from_hex(s: &str) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    if s.len() != 64 {
        return None;
    }
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}
