//! A simulated console and emulators, to try the window without a Switch.

use std::{fs, io, path::Path, sync::Arc, time::Duration};

use savebridge_link::{
    Agent, Identity, SaveId,
    fake::{self, FakeSwitch, Served},
};
use savebridge_sync::random;

use crate::{
    config::{Config, Last},
    emulator::{Emulator, Folder, Kind, save_folder},
    games::emulator_title,
    worker::Options,
};

const PROFILE: &str = "00000000000000000000000000000001";
const ICON: &[u8] = include_bytes!("../../../switch/app/icon.jpg");
const POKOPIA: u64 = 0x0100_2895_8464_8000;

/// Invented games: title, name, picture, console users, and the size of the
/// save in Eden.
type Game = (u64, &'static str, bool, &'static [u8], Option<usize>);

const GAMES: &[Game] = &[
    (
        0x0100_AAAA_0001_0000,
        "La isla de los faros",
        true,
        &[1, 2],
        Some(100),
    ),
    (
        0x0100_AAAA_0002_0000,
        "Carreras de otoño",
        false,
        &[1],
        None,
    ),
    (
        0x0100_AAAA_0003_0000,
        "Mundo enorme",
        true,
        &[1],
        Some(3 << 20),
    ),
    (
        0x0100_AAAA_0004_0000,
        "El taller",
        false,
        &[1, 2],
        Some(100),
    ),
    (0x0100_AAAA_0005_0000, "", false, &[1], Some(100)),
];

pub struct Demo {
    served: Served,
}

impl Demo {
    /// Starts from nothing in the empty folder `root`. Both sides have
    /// different progress.
    pub fn start(root: &Path) -> io::Result<(Demo, Options)> {
        let switch = FakeSwitch::new();
        for (user, name) in [(1, "Ana"), (2, "Leo")] {
            switch.name_user([user; 16], name);
        }
        let save = |title, user: u8| {
            let id = SaveId {
                title,
                user: [user; 16],
            };
            switch.add_save(id, &[("save", b"Switch")]);
            switch.set_limits(id, 8 << 20, 1 << 20);
        };
        let mut config = Config::default();
        config.last = Some(Last {
            user: [1; 16],
            emulator: Kind::Eden,
            profile: PROFILE.into(),
        });
        for kind in Kind::ALL {
            let install = root.join(kind.name());
            fs::create_dir_all(install.join("user/nand"))?;
            fs::write(install.join(kind.program()), b"")?;
            config.set_emulator(Emulator {
                kind,
                program: Some(install),
                data: None,
            });
        }
        let on_pc = |kind, title, size| {
            let emulator = config.emulator(kind).expect("it was just added");
            let places = emulator.places(None).expect("it was just made");
            let title = emulator_title(kind, title);
            let Some(Folder::Own(folder)) = save_folder(&places, PROFILE, title) else {
                unreachable!("the name is valid")
            };
            fs::create_dir_all(&folder)?;
            fs::write(folder.join("save"), vec![b'P'; size])
        };
        save(POKOPIA, 1);
        switch.name_game(POKOPIA, "Pokémon Pokopia", &[]);
        on_pc(Kind::Fritchii, POKOPIA, 100)?;
        for (title, name, icon, users, size) in GAMES {
            for user in *users {
                save(*title, *user);
            }
            if !name.is_empty() {
                switch.name_game(*title, name, if *icon { ICON } else { &[] });
            }
            if let Some(size) = size {
                on_pc(Kind::Eden, *title, *size)?;
            }
        }
        let own = Identity::generate(random).map_err(io::Error::other)?;
        let agent = Agent::new(switch, own, "Switch".into(), None, Vec::new(), random);
        let served = fake::serve(agent);
        let addr = served.addr;

        let data = root.join("data");
        fs::create_dir_all(&data)?;
        config.save(&data.join("config.json"))?;
        let options = Options {
            appdata: None,
            find: Box::new(move |_| Some(addr)),
            discover: Box::new(move || vec![addr]),
            emulator_open: Arc::new(|_| false),
            detect: Box::new(|_| None),
            every: Duration::from_secs(5),
            ..Options::new(data)
        };
        Ok((Demo { served }, options))
    }

    /// The code that the console shows. There is a new one after each attempt.
    pub fn code(&self) -> String {
        self.served.agent().begin_pairing()
    }
}
