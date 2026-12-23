//! A simulated console and emulator, to try the window without a Switch.

use std::{fs, io, path::Path, sync::Arc, time::Duration};

use savebridge_link::{
    Agent, Identity, SaveId,
    fake::{self, FakeSwitch, Served},
};
use savebridge_sync::{GAMES, random};

use crate::{config::Config, fritchii, worker::Options};

const PROFILE: &str = "00000000000000000000000000000001";

pub struct Demo {
    served: Served,
}

impl Demo {
    /// Starts from nothing in the empty folder `root`. Both sides have
    /// different progress.
    pub fn start(root: &Path) -> io::Result<(Demo, Options)> {
        let game = &GAMES[0];
        let install = root.join("emulator");
        let save = fritchii::save_folder(&install, PROFILE, game.emulator_title)
            .expect("the name is valid");
        fs::create_dir_all(&save)?;
        fs::write(install.join("fritchii.exe"), b"")?;
        fs::write(save.join("save"), b"PC")?;

        let switch = FakeSwitch::new();
        let id = SaveId {
            title: game.switch_title,
            user: [1; 16],
        };
        switch.add_save(id, &[("save", b"Switch")]);
        let own = Identity::generate(random).map_err(io::Error::other)?;
        let agent = Agent::new(switch, own, "Switch".into(), None, vec![id.title], random);
        let served = fake::serve(agent);
        let addr = served.addr;

        let data = root.join("data");
        fs::create_dir_all(&data)?;
        let mut config = Config::default();
        config.emulator = Some(install);
        config.save(&data.join("config.json"))?;
        let options = Options {
            find: Box::new(move |_| Some(addr)),
            discover: Box::new(move || vec![addr]),
            emulator_open: Arc::new(|_| false),
            detect: Box::new(|| None),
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
