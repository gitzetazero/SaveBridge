//! The thread that finds the console and keeps the saves in sync.

use std::{
    collections::{BTreeSet, VecDeque},
    io,
    net::{IpAddr, SocketAddr},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use savebridge_core::history::VersionKind;
use savebridge_link::{Identity, Key, LinkError, SaveId, discovery};
use savebridge_sync::{
    Catalog, Choice, Client, Engine, Link, Outcome, Report, Restored, Side, SyncError, Wait, pair,
};

use crate::{
    config::{Config, Console, GameLink, Last, LinkProblem, load_identity},
    emulator::{self, Emulator, Folder, Kind, Problem, save_folder},
    library::Library,
    system,
};

type Find = Box<dyn Fn(&Key) -> Option<SocketAddr> + Send>;
type Discover = Box<dyn Fn() -> Vec<SocketAddr> + Send>;
type EmulatorOpen = Arc<dyn Fn(&Emulator) -> bool + Send + Sync>;
type Detect = Box<dyn Fn(Kind) -> Option<Emulator> + Send>;
type OnEvent = Box<dyn Fn(Event) + Send>;

pub struct Options {
    /// Folder that belongs to SaveBridge.
    pub data: PathBuf,
    /// `%APPDATA%`, where some emulators keep their data.
    pub appdata: Option<PathBuf>,
    /// Where the paired console is.
    pub find: Find,
    /// Consoles that could be paired.
    pub discover: Discover,
    pub emulator_open: EmulatorOpen,
    /// Looks for the emulators that the user has not chosen.
    pub detect: Detect,
    /// Time between checks, with and without a console.
    pub every: Duration,
    pub every_absent: Duration,
}

impl Options {
    /// The real network and emulator.
    pub fn new(data: PathBuf) -> Options {
        let at = |ip: IpAddr| SocketAddr::new(ip, discovery::TCP_PORT);
        let appdata = std::env::var_os("APPDATA").map(PathBuf::from);
        let there = appdata.clone();
        Options {
            data,
            appdata,
            find: Box::new(move |key| savebridge_sync::find(key).map(at)),
            discover: Box::new(move || {
                let found = savebridge_sync::discover();
                found.into_iter().map(at).collect()
            }),
            emulator_open: Arc::new(|e| e.is_running(system::processes().as_deref())),
            detect: Box::new(move |kind| emulator::detect(kind, there.as_deref())),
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
    /// Asks the console for all its games.
    Browse,
    SetEmulator {
        kind: Kind,
        folder: PathBuf,
    },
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
    DismissSetAside,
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
    /// It has another version of SaveBridge.
    Outdated,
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
    /// The game was turned off on the console.
    TurnedOff,
    /// The save on this PC cannot be used.
    Blocked(LinkProblem),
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
    pub name: String,
    pub emulator: Kind,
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
    /// The console has another version of SaveBridge.
    Outdated,
    NotAnEmulator(Kind),
    /// Its program is there, but not its data.
    NeedsData(Kind),
    /// Its settings name a folder that cannot be used.
    BadSettings(Kind),
    Repeated,
    Restored,
    EmulatorOpen(Kind),
    SaveChanged,
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Moved { game: String, to: Side },
    Ask { game: String },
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
    /// Everything on the console, as of the last time it was asked.
    pub catalog: Option<Arc<Catalog>>,
    pub library: Arc<Library>,
    pub message: Option<Message>,
    /// Recovering an interrupted copy moved saves to the history. It stays
    /// until the user closes it.
    pub set_aside: bool,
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
    /// What the settings mean now. The emulator can change it by itself.
    links: Vec<(GameLink, Result<Link, LinkProblem>)>,
    /// Received while the console was being asked.
    waiting: VecDeque<Command>,
    /// The window wants to show all the games.
    browse: bool,
    /// Games whose name is not asked again until the next start.
    asked: BTreeSet<u64>,
    /// There are more names to ask.
    naming: bool,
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

/// Marks that the user has not seen the notice yet.
const SET_ASIDE: &str = "set-aside";

fn detect(options: &Options, config: &mut Config) {
    for kind in Kind::ALL {
        if config.emulator(kind).is_none()
            && let Some(found) = (options.detect)(kind)
        {
            config.set_emulator(found);
        }
    }
}

/// Only a problem with the connection matters to whoever is asking.
fn lost(e: SyncError) -> Result<(), LinkError> {
    match e {
        SyncError::Link(LinkError::Refused(_)) => Ok(()),
        SyncError::Link(e) => Err(e),
        _ => Ok(()),
    }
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
        detect(&options, &mut config);
        let current = View {
            phase: match config.console {
                Some(_) => Phase::Searching,
                None => Phase::Unpaired,
            },
            config,
            games: Vec::new(),
            catalog: None,
            library: Arc::new(Library::load(&options.data.join("games"))),
            message,
            set_aside: options.data.join(SET_ASIDE).exists(),
        };
        let mut work = Work {
            options,
            on_event,
            identity,
            engine: None,
            links: Vec::new(),
            waiting: VecDeque::new(),
            browse: false,
            asked: BTreeSet::new(),
            naming: false,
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
        let now = self.resolve();
        let old_links = std::mem::replace(&mut self.links, now);
        let good = self.links.iter().filter_map(|(_, l)| l.clone().ok());
        let stuck = self.links.iter().filter(|(_, l)| l.is_err());
        let stuck = stuck.map(|(g, _)| g.id()).collect();
        let data = self.options.data.join("sync");
        let mut failed = None;
        match Engine::new(data, good.collect(), self.emulator_open()) {
            Ok(mut engine) => {
                engine.set_stuck(stuck);
                self.engine = Some(engine);
            }
            Err(e) => {
                self.fail(&e);
                failed = Some(e.to_string());
            }
        }
        let old = std::mem::take(&mut self.current.games);
        self.current.games = self
            .links
            .iter()
            .map(|(g, link)| {
                let same = |(_, o): &(_, Result<Link, _>)| link.is_ok() && o == link;
                let known = old.iter().find(|v| v.id == g.id());
                let known = known.filter(|_| old_links.iter().any(same));
                known.cloned().unwrap_or(GameView {
                    id: g.id(),
                    name: self.current.library.name(g.title),
                    emulator: g.emulator,
                    status: match link {
                        Ok(_) => Status::Unknown,
                        Err(problem) => Status::Blocked(*problem),
                    },
                    checked: None,
                    moved: None,
                    versions: Vec::new(),
                })
            })
            .collect();
        if let Some(why) = failed {
            for g in &mut self.current.games {
                if !matches!(g.status, Status::Blocked(_)) {
                    g.status = Status::Failed(why.clone());
                }
            }
        }
        self.list_versions();
    }

    fn resolve(&self) -> Vec<(GameLink, Result<Link, LinkProblem>)> {
        let appdata = self.options.appdata.as_deref();
        self.current.config.links(appdata)
    }

    /// Tells the engine if an emulator that uses a folder is open.
    fn emulator_open(&self) -> savebridge_sync::EmulatorOpen {
        let open = self.options.emulator_open.clone();
        let plain = |f: &Path| {
            let whole = std::path::absolute(f).unwrap_or_else(|_| f.into());
            whole.to_string_lossy().to_lowercase()
        };
        // One that was not chosen can still be recognized by its name.
        let all = Kind::ALL.map(|kind| {
            let known = self.current.config.emulator(kind).cloned();
            known.unwrap_or(Emulator {
                kind,
                program: None,
                data: None,
            })
        });
        let owner = |(g, l): &(GameLink, Result<Link, _>)| {
            let emulator = all.iter().find(|e| e.kind == g.emulator)?;
            Some((plain(&l.as_ref().ok()?.pc_folder), emulator.clone()))
        };
        let owners: Vec<_> = self.links.iter().filter_map(owner).collect();
        let appdata = self.options.appdata.clone();
        // Two emulators can have the same folder in their settings.
        let shares = move |e: &Emulator, folder: &Path| match e.places(appdata.as_deref()) {
            Ok(places) => places.hold(folder),
            // One that was never set up here has nothing to say.
            Err(_) => e.program.is_some() || e.data.is_some(),
        };
        Box::new(move |folder| {
            let name = plain(folder);
            match owners.iter().find(|(f, _)| *f == name) {
                Some((_, owner)) => all
                    .iter()
                    .any(|e| (e.kind == owner.kind || shares(e, folder)) && open(e)),
                None => all.iter().any(|e| open(e)),
            }
        })
    }

    /// Follows an emulator that keeps its saves in another folder now. Also
    /// tries again if the engine could not start before. What was wrong is
    /// told once, and then only in the state of each game.
    fn refresh_engine(&mut self) {
        if self.engine.is_none() || self.resolve() != self.links {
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
            let command = match self.waiting.pop_front() {
                Some(command) => Ok(command),
                None => commands.recv_timeout(left),
            };
            let check = match command {
                Ok(Command::Quit) | Err(RecvTimeoutError::Disconnected) => return,
                Ok(command) => self.obey(command),
                Err(RecvTimeoutError::Timeout) => true,
            };
            self.publish();
            if check {
                self.check(commands);
                next = Instant::now()
                    + match self.current.phase {
                        Phase::Connected if self.naming => Duration::ZERO,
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
            Command::Check => {
                if let Some(engine) = &mut self.engine {
                    engine.try_again();
                }
                return true;
            }
            Command::Dismiss => {
                self.current.message = None;
                return false;
            }
            Command::DismissSetAside => {
                match std::fs::remove_file(self.options.data.join(SET_ASIDE)) {
                    Err(e) if e.kind() != io::ErrorKind::NotFound => self.fail(e),
                    _ => self.current.set_aside = false,
                }
                return false;
            }
            Command::Browse => {
                // The user could have opened an emulator since the start.
                detect(&self.options, &mut self.current.config);
                self.browse = true;
                return self.current.config.console.is_some();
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
                self.current.catalog = None;
                self.current.message = None;
            }
            Command::SetEmulator { kind, folder } => {
                if !self.choose_emulator(&mut config, kind, &folder) {
                    return false;
                }
            }
            Command::SetGames(games) => {
                let new = games.iter().rev().find(|g| !config.games.contains(g));
                if let Some(g) = new {
                    config.last = Some(Last {
                        user: g.user,
                        emulator: g.emulator,
                        profile: g.profile.clone(),
                    });
                }
                config.games = games;
            }
            Command::SetNotify(on) => config.notify = on,
            Command::Quit => return false,
        }
        let links = config.links(self.options.appdata.as_deref());
        for (_, link) in links {
            match link {
                Err(LinkProblem::Repeated) => self.say(Message::Repeated),
                Err(LinkProblem::Profile) => self.fail("a profile is not valid"),
                _ => continue,
            }
            return false;
        }
        self.apply(config)
    }

    /// Returns `false` after telling the user why it is no use.
    fn choose_emulator(&mut self, config: &mut Config, kind: Kind, folder: &Path) -> bool {
        let Ok(mut new) = Emulator::choose(kind, folder) else {
            self.say(Message::NotAnEmulator(kind));
            return false;
        };
        let appdata = self.options.appdata.as_deref();
        let old = config.emulator(kind).cloned();
        let old_places = old.as_ref().map(|e| e.places(appdata));
        if new.program.is_none() && old_places == Some(Err(Problem::NoData)) {
            // This is the data that was missing.
            new.program = old.as_ref().and_then(|e| e.program.clone());
        }
        let places = match new.places(appdata) {
            Ok(places) => places,
            Err(problem) => {
                self.say(match problem {
                    Problem::NoData => Message::NeedsData(kind),
                    Problem::Settings => Message::BadSettings(kind),
                    Problem::NotThisEmulator => Message::NotAnEmulator(kind),
                });
                // One that works is better.
                if !matches!(old_places, Some(Ok(_))) {
                    config.set_emulator(new);
                    return true;
                }
                return false;
            }
        };
        if old_places != Some(Ok(places.clone())) {
            // The profiles of another installation are not the same.
            config.games.retain(|g| {
                let folder = save_folder(&places, &g.profile, g.emulator_title);
                let there = matches!(folder, Some(Folder::Own(f)) if f.is_dir());
                g.emulator != kind || there
            });
        }
        config.set_emulator(new);
        true
    }

    fn apply(&mut self, config: Config) -> bool {
        if let Err(e) = config.save(&self.options.data.join("config.json")) {
            self.fail(e);
            return false;
        }
        let old = std::mem::replace(&mut self.current.config, config);
        let new = &self.current.config;
        if (&old.emulators, &old.games) != (&new.emulators, &new.games) {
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
        let mut answered = None;
        for place in places {
            match pair(place, &self.identity, &code, &name) {
                Ok(found) => {
                    let mut config = self.current.config.clone();
                    config.console = Some(Console {
                        key: found.key,
                        name: found.name.clone(),
                    });
                    self.current.catalog = None;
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
                Err(SyncError::Link(LinkError::Version(_))) => {
                    answered = Some(Message::Outdated);
                }
                Err(_) => {
                    answered.get_or_insert(Message::WrongCode);
                }
            }
        }
        self.current.phase = before;
        self.say(answered.unwrap_or(Message::NoConsole));
        false
    }

    fn restore(&mut self, id: &SaveId, version: &Path) -> bool {
        self.refresh_engine();
        let Some(engine) = self.engine() else {
            return false;
        };
        let done = engine.restore(id, version);
        let aside = engine.take_set_aside();
        self.note_set_aside(&aside);
        self.list_versions();
        let changed = matches!(done, Ok(Restored::Done));
        match done {
            Ok(Restored::Done) => self.say(Message::Restored),
            Ok(Restored::EmulatorOpen) => {
                let game = self.current.games.iter().find(|g| g.id == *id);
                let kind = game.map_or(Kind::Fritchii, |g| g.emulator);
                self.say(Message::EmulatorOpen(kind));
            }
            Ok(Restored::Changed) => self.say(Message::SaveChanged),
            Err(e) => self.fail(e),
        }
        // What was shown described the save that is no longer there.
        if changed && let Some(g) = self.current.games.iter_mut().find(|g| g.id == *id) {
            g.status = Status::Unknown;
        }
        true
    }

    fn note_set_aside(&mut self, moved: &[PathBuf]) {
        if !moved.is_empty() {
            self.current.set_aside = true;
            // If it cannot be written, it is still shown until the program ends.
            let _ = std::fs::write(self.options.data.join(SET_ASIDE), b"");
        }
    }

    fn check(&mut self, commands: &Receiver<Command>) {
        let Some(console) = self.current.config.console.clone() else {
            return;
        };
        let Some(place) = (self.options.find)(&console.key) else {
            self.current.phase = Phase::Absent;
            return;
        };
        self.refresh_engine();
        if let Some(engine) = &self.engine {
            engine.prepare();
        }
        let mut client = match Client::connect(place, &self.identity, &console.key, "PC") {
            Ok(client) => client,
            Err(e) => {
                self.current.phase = match e {
                    SyncError::Io(_) => Phase::Absent,
                    SyncError::Link(LinkError::Version(_)) => Phase::Outdated,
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
        self.current.phase = match self.sync(&mut client, commands) {
            Ok(()) => Phase::Connected,
            Err(_) => Phase::Absent,
        };
    }

    fn sync(&mut self, client: &mut Client, commands: &Receiver<Command>) -> Result<(), LinkError> {
        // The notices use the names of these.
        let active: Vec<u64> = self.links.iter().map(|(g, _)| g.title).collect();
        let before = self.current.library.clone();
        for title in active {
            self.ask_name(client, title)?;
        }
        if before != self.current.library {
            let _ = self.current.library.save();
        }
        if let Some(engine) = &mut self.engine {
            let report = engine.sync(client);
            let aside = engine.take_set_aside();
            self.note_set_aside(&aside);
            self.show(report)?;
        }
        if self.browse {
            match client.catalog() {
                Ok(catalog) => self.current.catalog = Some(Arc::new(catalog)),
                Err(e) => {
                    let why = e.to_string();
                    lost(e)?;
                    self.fail(why);
                }
            }
            self.browse = false;
        }
        self.current.phase = Phase::Connected;
        self.publish();
        self.ask_names(client, commands)
    }

    /// Asks the name of a game once.
    fn ask_name(&mut self, client: &mut Client, title: u64) -> Result<(), LinkError> {
        if self.current.library.has(title) || self.asked.contains(&title) {
            return Ok(());
        }
        match client.game(title) {
            Ok((name, icon)) => {
                Arc::make_mut(&mut self.current.library).add(title, &name, &icon);
                let name = self.current.library.name(title);
                let games = self.current.games.iter_mut();
                games
                    .filter(|g| g.id.title == title)
                    .for_each(|g| g.name.clone_from(&name));
            }
            Err(e) => lost(e)?,
        }
        self.asked.insert(title);
        Ok(())
    }

    /// Names of the games to choose from. It can take long, so it stops for
    /// the user and for the next check, and goes on later.
    fn ask_names(
        &mut self,
        client: &mut Client,
        commands: &Receiver<Command>,
    ) -> Result<(), LinkError> {
        let Some(catalog) = self.current.catalog.clone() else {
            self.naming = false;
            return Ok(());
        };
        let titles: BTreeSet<u64> = catalog.saves.iter().map(|s| s.id.title).collect();
        let unknown = |t: &u64| !self.current.library.has(*t) && !self.asked.contains(t);
        let titles: Vec<u64> = titles.into_iter().filter(unknown).collect();
        let start = Instant::now();
        self.naming = false;
        let mut done = Ok(());
        for title in &titles {
            match commands.try_recv() {
                Ok(command) => self.waiting.push_back(command),
                Err(TryRecvError::Disconnected) => self.waiting.push_back(Command::Quit),
                Err(TryRecvError::Empty) => {}
            }
            if !self.waiting.is_empty() || start.elapsed() > self.options.every {
                self.naming = true;
                break;
            }
            done = self.ask_name(client, *title);
            if done.is_err() {
                break;
            }
            self.publish();
        }
        if !titles.is_empty() {
            // If it fails, they are asked again after the next start.
            let _ = self.current.library.save();
        }
        done
    }

    fn show(&mut self, report: Report) -> Result<(), LinkError> {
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
                    (self.on_event)(Event::Notice(Notice::Moved {
                        game: g.name.clone(),
                        to,
                    }));
                    Status::InSync
                }
                Outcome::Ask { pc, switch } => {
                    if !asked {
                        (self.on_event)(Event::Notice(Notice::Ask {
                            game: g.name.clone(),
                        }));
                    }
                    let keep = |keep| Choice { keep, pc, switch };
                    let choice_for = (keep(Side::Switch), keep(Side::Pc));
                    let mut links = self.links.iter().filter_map(|(_, l)| l.as_ref().ok());
                    let folder = links.find(|l| l.id() == id);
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
                Outcome::TurnedOff => Status::TurnedOff,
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
