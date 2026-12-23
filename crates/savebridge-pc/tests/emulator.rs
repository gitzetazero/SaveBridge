//! Finding the saves of each emulator, always in invented folders.

mod common;

use std::{
    fs,
    path::{Path, PathBuf},
};

use common::*;
use savebridge_pc::{
    emulator::{
        Emulator, Folder, Kind, Places, Problem, Profile, profiles, save_folder, sizes, titles,
    },
    system::Process,
};

const USUAL: &str = "00112233445566778899AABBCCDDEEFF";
const ACCOUNT: &str = "ffeeddccbbaa99887766554433221100";
const TITLE: u64 = 0x0100_0000_0000_1000;

/// A folder with the program, and with its data beside it if `portable`.
fn program(t: &Temp, kind: Kind, portable: bool) -> PathBuf {
    let folder = t.0.join(kind.name());
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join(kind.program()), b"").unwrap();
    if portable {
        fs::create_dir_all(folder.join("user/nand")).unwrap();
    }
    folder
}

fn settings(data: &Path, text: &str) {
    fs::create_dir_all(data.join("config")).unwrap();
    fs::write(data.join("config/qt-config.ini"), text).unwrap();
}

fn find(kind: Kind, folder: &Path) -> Result<Places, Problem> {
    Emulator::choose(kind, folder)?.places(None)
}

fn both(folder: PathBuf) -> Result<Places, Problem> {
    Ok(Places {
        nand: folder.clone(),
        saves: folder,
        linked: Vec::new(),
    })
}

#[test]
fn portable_data_is_beside_the_program() {
    for kind in Kind::ALL {
        let t = Temp::new();
        let folder = program(&t, kind, true);
        assert_eq!(find(kind, &folder), both(folder.join("user/nand")));
        // Choosing the data is the same.
        let chosen = Emulator::choose(kind, &folder.join("user")).unwrap();
        assert_eq!(chosen, Emulator::choose(kind, &folder).unwrap());
    }
}

#[test]
fn eden_can_keep_its_data_in_the_users_folder() {
    let t = Temp::new();
    let folder = program(&t, Kind::Eden, false);
    let eden = Emulator::choose(Kind::Eden, &folder).unwrap();
    let appdata = t.0.join("appdata");
    assert_eq!(eden.places(Some(&appdata)), Err(Problem::NoData));
    let nand = appdata.join("eden/nand");
    fs::create_dir_all(&nand).unwrap();
    assert_eq!(eden.places(Some(&appdata)), both(nand));
    assert_eq!(eden.places(None), Err(Problem::NoData));
    // The one beside the program wins.
    let folder = program(&t, Kind::Eden, true);
    assert_eq!(eden.places(Some(&appdata)), both(folder.join("user/nand")));
}

#[test]
fn a_place_that_is_not_known_is_never_guessed() {
    let t = Temp::new();
    let folder = program(&t, Kind::Fritchii, false);
    let fritchii = Emulator::choose(Kind::Fritchii, &folder).unwrap();
    let appdata = t.0.join("appdata");
    for name in ["eden", "fritchii", "Fritchii"] {
        fs::create_dir_all(appdata.join(name).join("nand")).unwrap();
    }
    assert_eq!(fritchii.places(Some(&appdata)), Err(Problem::NoData));
    // The user can say it.
    let data = t.0.join("data");
    fs::create_dir_all(data.join("nand")).unwrap();
    assert_eq!(find(Kind::Fritchii, &data), both(data.join("nand")));
}

#[test]
fn a_folder_of_something_else_is_refused() {
    let t = Temp::new();
    let eden = program(&t, Kind::Eden, true);
    let no = Err(Problem::NotThisEmulator);
    assert_eq!(Emulator::choose(Kind::Fritchii, &eden), no);
    assert_eq!(Emulator::choose(Kind::Fritchii, &eden.join("user")), no);
    assert_eq!(Emulator::choose(Kind::Eden, &t.0), no);
    assert_eq!(Emulator::choose(Kind::Eden, &t.0.join("missing")), no);
}

#[test]
fn the_settings_can_move_the_saves() {
    let t = Temp::new();
    let folder = program(&t, Kind::Eden, true);
    let user = folder.join("user");
    let usual = user.join("nand");
    let (nand, saves) = (t.0.join("other nand"), t.0.join("saves"));
    fs::create_dir_all(&nand).unwrap();
    fs::create_dir_all(&saves).unwrap();
    fs::create_dir_all(folder.join("near")).unwrap();
    let slashes = |p: &Path| p.to_str().unwrap().replace('\\', "/");
    let (nand_text, saves_text) = (slashes(&nand), slashes(&saves));
    let read = |ini: &str| {
        settings(&user, ini);
        find(Kind::Eden, &folder)
    };
    let own = |key: &str, value: &str| format!("{key}\\default=false\r\n{key}={value}\r\n");
    let head = "[Data%20Storage]\r\n";

    // Absolute, also with quotes and with a mark at the start of the file.
    for value in [nand_text.clone(), format!("\"{nand_text}\"")] {
        let ini = format!("\u{feff}{head}{}", own("nand_directory", &value));
        assert_eq!(read(&ini), both(PathBuf::from(&nand_text)));
    }
    // From the program's folder.
    let ini = format!("{head}{}", own("nand_directory", "near"));
    assert_eq!(read(&ini), both(folder.join("near")));
    // The folder for saves wins, and the names stay in the other one.
    let two = own("nand_directory", &nand_text) + &own("save_directory", &saves_text);
    let expected = Places {
        nand: PathBuf::from(&nand_text),
        saves: PathBuf::from(&saves_text),
        linked: Vec::new(),
    };
    assert_eq!(read(&format!("{head}{two}")), Ok(expected));
    // The emulator does not look at the mark if the folder is there.
    for mark in ["", "nand_directory\\default=true\r\n"] {
        let ini = format!("{head}{mark}nand_directory={nand_text}");
        assert_eq!(read(&ini), both(PathBuf::from(&nand_text)), "{ini}");
    }
    // Values that the emulator does not use.
    for ini in [
        String::new(),
        // Its default, written when the folder was somewhere else.
        format!("{head}nand_directory\\default=true\r\nnand_directory=Q:/nowhere/nand"),
        format!("{head}{}", own("save_directory", "")),
        format!("[Other]\r\n{}", own("nand_directory", &nand_text)),
    ] {
        assert_eq!(read(&ini), both(usual.clone()), "{ini}");
    }
    // A drive that is not connected is not an emulator without saves.
    for bad in [
        "missing",
        "Q:/nowhere/nand",
        &format!("{nand_text}/missing"),
    ] {
        let ini = format!("{head}{}", own("save_directory", bad));
        assert_eq!(read(&ini), Err(Problem::Settings), "{bad}");
    }
    fs::write(user.join("config/qt-config.ini"), [0xff, 0xfe, 0, 1]).unwrap();
    assert_eq!(find(Kind::Eden, &folder), Err(Problem::Settings));
}

/// The link can be in the other emulator, where it cannot be seen.
#[test]
fn a_game_that_eden_says_is_linked_is_shared() {
    let t = Temp::new();
    let folder = program(&t, Kind::Eden, true);
    let ini = "[UI]\nPaths\\ryujinx_linked\\1\\program_id=72057594037927936\n\
        ryujinx_linked\\1\\program_id=72057594037927937\n\
        ryujinx_linked\\2\\program_id=\"72057594037927938\"\n\
        ryujinx_linked\\3\\program_id=72057594037927939\n\
        ryujinx_linked\\size=2\nfavorites\\1\\program_id=72057594037927940\n";
    settings(&folder.join("user"), ini);
    let places = find(Kind::Eden, &folder).unwrap();
    let base = 0x0100_0000_0000_0000;
    let shared = |n: u64| save_folder(&places, PROFILE, base + n) == Some(Folder::Linked);
    assert_eq!([1, 2, 3, 4].map(shared), [true, true, false, false]);
}

/// What is remembered about a save depends on the text of its path.
#[test]
fn the_default_folder_keeps_its_usual_text() {
    let t = Temp::new();
    let folder = program(&t, Kind::Fritchii, true);
    let user = folder.join("user");
    let absolute = user.join("nand").to_str().unwrap().replace('\\', "/");
    for value in ["user/nand", "USER/Nand/", "./user/../user/nand", &absolute] {
        let ini = format!(
            "[Data%20Storage]\nnand_directory\\default=false\nnand_directory={value}\n\
             save_directory\\default=true\nsave_directory=\n"
        );
        settings(&user, &ini);
        let found = find(Kind::Fritchii, &folder).unwrap();
        assert_eq!(found.saves.as_os_str(), user.join("nand").as_os_str());
    }
}

fn empty(t: &Temp) -> Places {
    find(Kind::Eden, &program(t, Kind::Eden, true)).unwrap()
}

fn own(places: &Places, profile: &str) -> PathBuf {
    match save_folder(places, profile, TITLE) {
        Some(Folder::Own(folder)) => folder,
        other => panic!("{other:?}"),
    }
}

#[test]
fn the_new_path_wins_with_the_profile_backwards() {
    let t = Temp::new();
    let p = empty(&t);
    let usual = p.saves.join("user/save/0000000000000000");
    let usual = usual.join(USUAL).join("0100000000001000");
    assert_eq!(own(&p, USUAL), usual);
    fs::create_dir_all(&usual).unwrap();
    assert_eq!(own(&p, USUAL), usual);
    let account = p.saves.join("user/save/account").join(ACCOUNT);
    let account = account.join("0100000000001000");
    // Without a save inside, the emulator does not use it.
    fs::create_dir_all(&account).unwrap();
    assert_eq!(own(&p, USUAL), usual);
    fs::create_dir_all(account.join("0")).unwrap();
    let found = own(&p, USUAL);
    let lower = |p: &Path| p.to_str().unwrap().to_lowercase().replace('\\', "/");
    assert_eq!(lower(&found), lower(&account.join("0")));
    // It is one profile with one game.
    let one = Profile {
        id: USUAL.into(),
        name: None,
        saves: 1,
    };
    assert_eq!(profiles(&p), [one]);
    assert_eq!(titles(&p, USUAL), [TITLE]);
}

#[test]
fn only_real_profiles_and_games_are_offered() {
    let t = Temp::new();
    let p = empty(&t);
    let usual = p.saves.join("user/save/0000000000000000");
    let nobody = "0".repeat(32);
    for name in [&nobody, ".savebridge", "short", &"z".repeat(32)] {
        fs::create_dir_all(usual.join(name).join("0100000000001000")).unwrap();
        assert_eq!(save_folder(&p, name, TITLE), None);
        assert!(titles(&p, name).is_empty());
    }
    for name in [
        ".savebridge",
        "short",
        "0100000000001000",
        "010000000000100g",
    ] {
        fs::create_dir_all(usual.join(USUAL).join(name)).unwrap();
    }
    fs::write(usual.join(USUAL).join("0100000000002000"), b"").unwrap();
    assert_eq!(profiles(&p).len(), 1);
    assert_eq!(titles(&p, USUAL), [TITLE]);
}

fn write_names(p: &Places, users: &[([u8; 16], &[u8])]) -> PathBuf {
    let mut data = vec![0; 0x650];
    for (i, (id, name)) in users.iter().enumerate() {
        let user = &mut data[0x10 + i * 0xC8..];
        user[..16].copy_from_slice(id);
        user[16..32].copy_from_slice(id);
        user[0x28..0x28 + name.len()].copy_from_slice(name);
    }
    let folder = p.nand.join("system/save/8000000000000010/su/avators");
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("profiles.dat"), &data).unwrap();
    folder.join("profiles.dat")
}

#[test]
fn profiles_have_their_names() {
    let t = Temp::new();
    let p = empty(&t);
    let id: [u8; 16] = std::array::from_fn(|i| 0xff - 0x11 * i as u8);
    fs::create_dir_all(p.saves.join("user/save/0000000000000000").join(USUAL)).unwrap();
    let file = write_names(
        &p,
        &[
            (id, "Begoña".as_bytes()),
            ([5; 16], &[0xff; 32]),
            ([0; 16], b"nobody"),
        ],
    );
    let find = |id: &str| profiles(&p).into_iter().find(|p| p.id == id);
    assert_eq!(find(USUAL).unwrap().name.as_deref(), Some("Begoña"));
    assert_eq!(find(&"05".repeat(16)).unwrap().name, None);
    assert_eq!(profiles(&p).len(), 2);
    // Without the names, the folders are still there.
    let whole = fs::read(&file).unwrap();
    for damaged in [&whole[..0x400], b""] {
        fs::write(&file, damaged).unwrap();
        let all = profiles(&p);
        assert_eq!((all.len(), &all[0].name), (1, &None));
    }
}

#[test]
fn a_save_shared_with_another_emulator_is_left_alone() {
    for inner in [false, true] {
        let t = Temp::new();
        let p = empty(&t);
        let real = t.0.join("ryujinx");
        fs::create_dir_all(real.join("0")).unwrap();
        let link = match inner {
            false => p.saves.join("user/save/0000000000000000").join(USUAL),
            true => p.saves.join("user/save/account").join(ACCOUNT),
        };
        fs::create_dir_all(&link).unwrap();
        junction(&link.join("0100000000001000"), &real);
        assert_eq!(save_folder(&p, USUAL, TITLE), Some(Folder::Linked));
        assert_eq!(titles(&p, USUAL), [TITLE]);
    }
}

#[test]
fn sizes_need_no_reading() {
    let t = Temp::new();
    assert!(sizes(&t.0.join("missing")).unwrap().files.is_empty());
    fs::create_dir_all(t.0.join("a/b")).unwrap();
    fs::write(t.0.join("a/one"), [0; 10]).unwrap();
    fs::write(t.0.join("two"), [0; 20]).unwrap();
    let found = sizes(&t.0).unwrap();
    assert_eq!((found.dirs.len(), found.files.len()), (2, 2));
    assert_eq!(found.files.iter().map(|f| f.size).sum::<u64>(), 30);
}

#[test]
fn recognizes_the_running_programs() {
    let run = |kind, name: &str, path: Option<&str>| {
        let emulator = Emulator {
            kind,
            program: Some(r"C:\Emulator".into()),
            data: None,
        };
        let process = Process {
            name: name.into(),
            path: path.map(Into::into),
        };
        emulator.is_running(Some(&[process]))
    };
    for name in ["Fritchii.exe", "lichii.exe"] {
        assert!(run(Kind::Fritchii, name, None));
        assert!(!run(Kind::Eden, name, Some(r"D:\other\program.exe")));
    }
    for name in ["eden.exe", "eden-cli.exe", "Eden-Windows.exe", "eden_2.exe"] {
        assert!(run(Kind::Eden, name, None), "{name}");
    }
    for name in ["edenred.exe", "eden", "garden.exe", "explorer.exe"] {
        assert!(!run(Kind::Eden, name, None), "{name}");
    }
    let renamed = Some(r"c:\emulator\renamed.exe");
    assert!(run(Kind::Eden, "renamed.exe", renamed));
    assert!(!run(Kind::Eden, "game.exe", Some(r"C:\Emulators\game.exe")));
    // Not knowing counts as open.
    let unknown = Emulator::choose(Kind::Eden, Path::new("x"));
    assert!(unknown.is_err());
    let emulator = Emulator {
        kind: Kind::Eden,
        program: None,
        data: None,
    };
    assert!(emulator.is_running(None));
    assert!(!emulator.is_running(Some(&[])));
}
