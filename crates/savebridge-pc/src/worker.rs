//! The thread that finds the console and keeps the saves in sync.

use std::{
    io,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use savebridge_core::history::VersionKind;
use savebridge_link::{Identity, Key, SaveId, discovery};
use savebridge_sync::{
    Choice, Client, Engine, GAMES, Link, Outcome, Report, Restored, Side, SyncError, Wait, pair,
};

use crate::{
    config::{Config, Console, GameLink, load_identity},
    fritchii,
};

type Find = Box<dyn Fn(&Key) -> Option<SocketAddr> + Send>;
type Discover = Box<dyn Fn() -> Vec<SocketAddr> + Send>;
type EmulatorOpen = Arc<dyn Fn(Option<&Path>) -> bool + Send + Sync>;
type OnEvent = Box<dyn Fn(Event) + Send>;

pub struct Options {
    /// Folder that belongs to SaveBridge.
    pub data: PathBuf,
    /// Where the paired console is.
    pub find: Find,
    /// Consoles that could be paired.
    pub discover: Discover,
    pub emulator_open: EmulatorOpen,
    /// Looks for the emulator until the user chooses one.
    pub detect: Box<dyn Fn() -> Option<PathBuf> + Send>,
    /// Time between checks, with and without a console.
    pub every: Duration,
    pub every_absent: Duration,
}

impl Options {
    /// The real network and emulator.
    pub fn new(data: PathBuf) -> Options {
        let at = |ip: IpAddr| SocketAddr::new(ip, discovery::TCP_PORT);
        Options {
            data,
            find: Box::new(move |key| savebridge_sync::find(key).map(at)),
            discover: Box::new(move || {
                let found = savebridge_sync::discover();
                found.into_iter().map(at).collect()
            }),
            emulator_open: Arc::new(fritchii::is_running),
            detect: Box::new(fritchii::detect),
            every: Duration::from_secs(15),
            every_absent: Duration::from_secs(5),
        }
    }
}

#[derive(Debug, Clone)]
pub enum Command {
    Check,
    Pair {
        code: String,
        /// Only if the console cannot be found by itself.
        address: Option<IpAddr>,
    },
    /// Stops using the paired console. Saves and history stay.
    Forget,
    SetEmulator(PathBuf),
    SetGames(Vec<GameLink>),
    SetNotify(bool),
    Choose {
        id: SaveId,
        choice: Choice,
    },
    Restore {
        id: SaveId,
        version: PathBuf,
    },
    Dismiss,
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Unpaired,
    /// Nothing is known yet.
    Searching,
    Absent,
    /// It is on the network but does not accept this PC.
    NoAnswer,
    /// Checking for the first time since it appeared.
    Comparing,
    /// Checking again.
    Working,
    Connected,
}

impl Phase {
    /// True if what was seen of the saves still counts as current.
    pub fn is_live(self) -> bool {
        matches!(self, Phase::Working | Phase::Connected)
    }

    pub fn is_checking(self) -> bool {
        matches!(self, Phase::Working | Phase::Comparing)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Unknown,
    /// Neither side has a save.
    Nothing,
    InSync,
    Ask {
        choice_for: (Choice, Choice),
        /// When the PC save was last written.
        pc_at: Option<i64>,
        /// When this PC read the console's save.
        switch_at: Option<i64>,
    },
    EmulatorOpen,
    GameOpen,
    Changed,
    CreateOnConsole,
    OtherUser,
    TooBig,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionView {
    pub path: PathBuf,
    pub side: Side,
    pub discarded: bool,
    /// When it was replaced.
    pub at: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameView {
    pub id: SaveId,
    pub name: &'static str,
    pub status: Status,
    /// When `status` was last confirmed.
    pub checked: Option<i64>,
    /// The last copy since SaveBridge started.
    pub moved: Option<(Side, i64)>,
    /// Newest first.
    pub versions: Vec<VersionView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Paired(String),
    BadCode,
    WrongCode,
    NoConsole,
    /// This PC's key could not be read: the console must be paired again.
    KeyLost,
    ConfigDamaged,
    NotAnEmulator,
    Restored,
    EmulatorOpen,
    SaveChanged,
    /// Recovering an interrupted copy moved saves to the history.
    SetAside,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Moved { game: &'static str, to: Side },
    Ask { game: &'static str },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// There is a new [`View`].
    Changed,
    Notice(Notice),
}

/// Everything the window shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct View {
    pub phase: Phase,
    pub config: Config,
    pub games: Vec<GameView>,
    /// Saves on the console, as of the last connection.
    pub available: Vec<SaveId>,
    pub message: Option<Message>,
}

pub struct Worker {
    view: Arc<Mutex<View>>,
    commands: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    pub fn start(options: Options, on_event: OnEvent) -> io::Result<Worker> {
        let mut state = Work::new(options, on_event)?;
        let view = state.view.clone();
        let (commands, received) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("sync".into())
            .spawn(move || state.run(&received))?;
        Ok(Worker {
            view,
            commands,
            thread: Some(thread),
        })
    }

    pub fn view(&self) -> View {
        self.view.lock().unwrap().clone()
    }

    pub fn send(&self, command: Command) {
        // It only fails after `Quit`.
        let _ = self.commands.send(command);
    }

    /// Lets the current copy end, for a while. Stopping halfway is safe: the
    /// next start repairs it.
    pub fn stop(&mut self, limit: Duration) {
        self.send(Command::Quit);
        let end = Instant::now() + limit;
        if let Some(thread) = self.thread.take() {
            while !thread.is_finished() && Instant::now() < end {
                thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

struct Work {
    options: Options,
    on_event: OnEvent,
    identity: Identity,
    /// Missing if the saved state cannot be used.
    engine: Option<Engine>,
    links: Vec<Link>,
    current: View,
    view: Arc<Mutex<View>>,
}

fn now() -> i64 {
    unix(SystemTime::now())
}

fn unix(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(0))
}

impl Work {
    fn new(options: Options, on_event: OnEvent) -> io::Result<Work> {
        std::fs::create_dir_all(&options.data)?;
        let (mut config, damaged) = Config::load(&options.data.join("config.json"))?;
        let (identity, lost) = load_identity(&options.data.join("identity.json"))?;
        let mut message = damaged.then_some(Message::ConfigDamaged);
        if lost {
            config.console = None;
            config.save(&options.data.join("config.json"))?;
            message = Some(Message::KeyLost);
        }
        if config.emulator.is_none() {
            config.emulator = (options.detect)();
        }
        let current = View {
            phase: match config.console {
                Some(_) => Phase::Searching,
                None => Phase::Unpaired,
            },
            config,
            games: Vec::new(),
            available: Vec::new(),
            message,
        };
        let mut work = Work {
            options,
            on_event,
            identity,
            engine: None,
            links: Vec::new(),
            view: Arc::new(Mutex::new(current.clone())),
            current,
        };
        work.open_engine();
        *work.view.lock().unwrap() = work.current.clone();
        Ok(work)
    }

    fn publish(&self) {
        let mut view = self.view.lock().unwrap();
        if *view != self.current {
            *view = self.current.clone();
            drop(view);
            (self.on_event)(Event::Changed);
        }
    }

    fn say(&mut self, message: Message) {
        self.current.message = Some(message);
    }

    fn fail(&mut self, e: impl ToString) {
        self.say(Message::Error(e.to_string()));
    }

    /// Starts the engine again with the current games.
    fn open_engine(&mut self) {
        // The old one holds the lock.
        self.engine = None;
        let old_links = std::mem::take(&mut self.links);
        self.links = match self.current.config.links() {
            Ok(links) => links,
            Err(e) => {
                self.fail(e);
                Vec::new()
            }
        };
        let open = self.options.emulator_open.clone();
        let install = self.current.config.emulator.clone();
        let emulator_open = Box::new(move || open(install.as_deref()));
        let data = self.options.data.join("sync");
        let mut failed = None;
        match Engine::new(data, self.links.clone(), emulator_open) {
            Ok(engine) => self.engine = Some(engine),
            Err(e) => {
                self.fail(&e);
                failed = Some(e.to_string());
            }
        }
        let old = std::mem::take(&mut self.current.games);
        self.current.games = self
            .links
            .iter()
            .map(|l| {
                let same = |o: &Link| o.id() == l.id() && o.pc_folder == l.pc_folder;
                let known = old.iter().find(|g| g.id == l.id());
                let known = known.filter(|_| old_links.iter().any(same));
                known.cloned().unwrap_or(GameView {
                    id: l.id(),
                    name: l.game.name,
                    status: Status::Unknown,
                    checked: None,
                    moved: None,
                    versions: Vec::new(),
                })
            })
            .collect();
        if let Some(why) = failed {
            for g in &mut self.current.games {
                g.status = Status::Failed(why.clone());
            }
        }
        self.list_versions();
    }

    /// Tries again if the engine could not start before. What was wrong is
    /// told once, and then only in the state of each game.
    fn retry_engine(&mut self) {
        if self.engine.is_none() {
            let message = self.current.message.clone();
            self.open_engine();
            self.current.message = message;
        }
    }

    /// The engine, or `None` after telling the user why.
    fn engine(&mut self) -> Option<&mut Engine> {
        if self.engine.is_none() {
            self.open_engine();
        }
        self.engine.as_mut()
    }

    fn list_versions(&mut self) {
        let Some(engine) = &self.engine else { return };
        for g in &mut self.current.games {
            let mut all = Vec::new();
            for side in [Side::Pc, Side::Switch] {
                // The list is only for show: an error leaves it shorter.
                for v in engine.versions(&g.id, side).unwrap_or_default() {
                    all.push(VersionView {
                        at: replaced_at(&v.path),
                        path: v.path,
                        side,
                        discarded: v.kind == VersionKind::Conflict,
                    });
                }
            }
            all.sort_by(|a, b| b.path.file_name().cmp(&a.path.file_name()));
            g.versions = all;
        }
    }

    fn run(&mut self, commands: &Receiver<Command>) {
        let mut next = Instant::now();
        loop {
            self.publish();
            let left = next.saturating_duration_since(Instant::now());
            let check = match commands.recv_timeout(left) {
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(command) => self.obey(command),
                Err(RecvTimeoutError::Timeout) => true,
            };
            self.publish();
            if check {
                self.check();
                next = Instant::now()
                    + match self.current.phase {
                        Phase::Connected => self.options.every,
                        _ => self.options.every_absent,
                    };
            }
        }
    }

    /// Returns `true` if the saves must be checked now.
    fn obey(&mut self, command: Command) -> bool {
        let mut config = self.current.config.clone();
        match command {
            Command::Check => return true,
            Command::Dismiss => {
                self.current.message = None;
                return false;
            }
            Command::Pair { code, address } => return self.pair(&code, address),
            Command::Restore { id, version } => return self.restore(&id, &version),
            Command::Choose { id, choice } => {
                if let Some(engine) = self.engine()
                    && let Err(e) = engine.choose(&id, choice)
                {
                    self.fail(e);
                }
                return true;
            }
            Command::Forget => {
                config.console = None;
                self.current.available.clear();
                self.current.message = None;
            }
            Command::SetEmulator(folder) => {
                if !fritchii::is_install(&folder) {
                    self.say(Message::NotAnEmulator);
                    return false;
                }
                if config.emulator.as_ref() != Some(&folder) {
                    // Profiles belong to one installation.
                    config.games.clear();
                }
                config.emulator = Some(folder);
            }
            Command::SetGames(games) => config.games = games,
            Command::SetNotify(on) => config.notify = on,
            Command::Quit => return false,
        }
        if let Err(e) = config.links() {
            self.fail(e);
            return false;
        }
        self.apply(config)
    }

    fn apply(&mut self, config: Config) -> bool {
        if let Err(e) = config.save(&self.options.data.join("config.json")) {
            self.fail(e);
            return false;
        }
        let old = std::mem::replace(&mut self.current.config, config);
        let new = &self.current.config;
        if (&old.emulator, &old.games) != (&new.emulator, &new.games) {
            self.open_engine();
        }
        let new = &self.current.config;
        if old.console != new.console {
            self.current.phase = match new.console {
                Some(_) => Phase::Searching,
                None => Phase::Unpaired,
            };
        }
        self.current.config.console.is_some()
    }

    fn pair(&mut self, code: &str, address: Option<IpAddr>) -> bool {
        self.current.message = None;
        let code: String = code
            .chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if code.len() != 16 {
            self.say(Message::BadCode);
            return false;
        }
        let before = self.current.phase;
        self.current.phase = Phase::Searching;
        self.publish();
        let places = match address {
            Some(ip) => vec![SocketAddr::new(ip, discovery::TCP_PORT)],
            None => (self.options.discover)(),
        };
        let name = std::env::var("COMPUTERNAME").unwrap_or_else(|_| "PC".into());
        let mut answered = false;
        for place in places {
            match pair(place, &self.identity, &code, &name) {
                Ok(found) => {
                    let mut config = self.current.config.clone();
                    config.console = Some(Console {
                        key: found.key,
                        name: found.name.clone(),
                    });
                    self.current.available.clear();
                    let saved = self.apply(config);
                    if saved {
                        self.current.phase = Phase::Searching;
                        self.say(Message::Paired(found.name));
                    } else {
                        self.current.phase = before;
                    }
                    return saved;
                }
                Err(SyncError::Io(_)) => {}
                Err(_) => answered = true,
            }
        }
        self.current.phase = before;
        self.say(match answered {
            true => Message::WrongCode,
            false => Message::NoConsole,
        });
        false
    }

    fn restore(&mut self, id: &SaveId, version: &Path) -> bool {
        let Some(engine) = self.engine() else {
            return false;
        };
        let done = engine.restore(id, version);
        self.list_versions();
        let changed = matches!(done, Ok(Restored::Done));
        match done {
            Ok(Restored::Done) => self.say(Message::Restored),
            Ok(Restored::EmulatorOpen) => self.say(Message::EmulatorOpen),
            Ok(Restored::Changed) => self.say(Message::SaveChanged),
            Err(e) => self.fail(e),
        }
        // What was shown described the save that is no longer there.
        if changed && let Some(g) = self.current.games.iter_mut().find(|g| g.id == *id) {
            g.status = Status::Unknown;
        }
        true
    }

    fn check(&mut self) {
        let Some(console) = self.current.config.console.clone() else {
            return;
        };
        let Some(place) = (self.options.find)(&console.key) else {
            self.current.phase = Phase::Absent;
            return;
        };
        let mut client = match Client::connect(place, &self.identity, &console.key, "PC") {
            Ok(client) => client,
            Err(e) => {
                self.current.phase = match e {
                    SyncError::Io(_) => Phase::Absent,
                    _ => Phase::NoAnswer,
                };
                return;
            }
        };
        self.current.phase = match self.current.phase {
            Phase::Connected => Phase::Working,
            _ => Phase::Comparing,
        };
        self.publish();
        self.current.phase = match self.sync(&mut client) {
            Ok(()) => Phase::Connected,
            Err(_) => Phase::Absent,
        };
    }

    fn sync(&mut self, client: &mut Client) -> Result<(), SyncError> {
        let saves = client.saves()?;
        let supported = |id: &SaveId| GAMES.iter().any(|g| g.switch_title == id.title);
        self.current.available = saves.iter().map(|s| s.id).filter(supported).collect();
        self.retry_engine();
        let Some(engine) = &mut self.engine else {
            return Ok(());
        };
        let report = engine.sync(client);
        self.show(report)
    }

    fn show(&mut self, report: Report) -> Result<(), SyncError> {
        if !report.set_aside.is_empty() {
            self.say(Message::SetAside);
        }
        for (id, outcome) in report.outcomes {
            let Some(g) = self.current.games.iter_mut().find(|g| g.id == id) else {
                continue;
            };
            let asked = matches!(g.status, Status::Ask { .. });
            g.checked = Some(now());
            g.status = match outcome {
                Outcome::Nothing => Status::Nothing,
                Outcome::InSync => Status::InSync,
                Outcome::Moved { to } => {
                    g.moved = Some((to, now()));
                    (self.on_event)(Event::Notice(Notice::Moved { game: g.name, to }));
                    Status::InSync
                }
                Outcome::Ask { pc, switch } => {
                    if !asked {
                        (self.on_event)(Event::Notice(Notice::Ask { game: g.name }));
                    }
                    let keep = |keep| Choice { keep, pc, switch };
                    let choice_for = (keep(Side::Switch), keep(Side::Pc));
                    let folder = self.links.iter().find(|l| l.id() == id);
                    let switch_at = match &g.status {
                        // The same save as before: it was read then.
                        Status::Ask {
                            choice_for: (c, _),
                            switch_at,
                            ..
                        } if c.switch == switch => *switch_at,
                        _ => Some(now()),
                    };
                    Status::Ask {
                        choice_for,
                        pc_at: folder.and_then(|l| last_write(&l.pc_folder)),
                        switch_at,
                    }
                }
                Outcome::Waiting(Wait::EmulatorOpen) => Status::EmulatorOpen,
                Outcome::Waiting(Wait::GameOpen) => Status::GameOpen,
                Outcome::Waiting(Wait::Changed) => Status::Changed,
                Outcome::CreateOnConsole => Status::CreateOnConsole,
                Outcome::OtherUser => Status::OtherUser,
                Outcome::TooBig => Status::TooBig,
                Outcome::Failed(why) => Status::Failed(why),
            };
        }
        self.list_versions();
        report.error.map_or(Ok(()), Err)
    }
}

/// The newest file in a save.
fn last_write(folder: &Path) -> Option<i64> {
    let entries = std::fs::read_dir(folder).ok()?.flatten();
    entries
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            match meta.is_dir() {
                true => last_write(&e.path()),
                false => meta.modified().ok().map(unix),
            }
        })
        .max()
}

/// Reads the time at the start of a version's name: `20261223T194200.…`.
fn replaced_at(version: &Path) -> Option<i64> {
    let name = version.file_name()?.to_str()?;
    let number = |from: usize, to: usize| name.get(from..to)?.parse::<u8>().ok();
    let month = time::Month::try_from(number(4, 6)?).ok()?;
    let date = time::Date::from_calendar_date(name.get(..4)?.parse().ok()?, month, number(6, 8)?);
    let clock = time::Time::from_hms(number(9, 11)?, number(11, 13)?, number(13, 15)?);
    let at = time::PrimitiveDateTime::new(date.ok()?, clock.ok()?);
    Some(at.assume_utc().unix_timestamp())
}
