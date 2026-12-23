//! Writes an image of every screen: cargo run --release --example shots -- FOLDER [FONT...]

use std::{fs::File, hint::black_box, io::BufWriter, path::Path, time::Instant};

use savebridge_screens::*;

const FONTS: [&str; 2] = [
    "C:/Windows/Fonts/segoeui.ttf",
    "C:/Windows/Fonts/msgothic.ttc",
];

/// Other fonts can be given after the folder.
fn fonts() -> Vec<Vec<u8>> {
    let given: Vec<String> = std::env::args().skip(2).collect();
    let names = match given.is_empty() {
        true => FONTS.map(String::from).to_vec(),
        false => given,
    };
    names.iter().filter_map(|f| std::fs::read(f).ok()).collect()
}

fn at(day: u8, hour: u8, minute: u8) -> Moment {
    Moment {
        year: 2026,
        month: 12,
        day,
        hour,
        minute,
    }
}

/// An invented picture: hills under a sun.
fn icon(sky: [u8; 3], hill: [u8; 3]) -> Icon {
    let mut rgba = Vec::new();
    for y in 0..256i32 {
        for x in 0..256i32 {
            let sun = (x - 190).pow(2) + (y - 66).pow(2) < 900;
            let near = (x - 60).pow(2) + (y - 300).pow(2) < 21000;
            let far = (x - 230).pow(2) + (y - 310).pow(2) < 19000;
            let color = match (sun, near, far) {
                (_, true, _) => hill,
                (_, _, true) => hill.map(|c| c.saturating_add(22)),
                (true, ..) => [255, 240, 168],
                _ => sky,
            };
            rgba.extend(color);
            rgba.push(255);
        }
    }
    Icon { side: 256, rgba }
}

fn model() -> Model {
    let game = |title: u64, name: &str, icon: Option<Icon>, on: bool, state: State| Game {
        title,
        name: name.into(),
        icon,
        on,
        state,
        checked: Some(at(23, 18, 45)),
        moved: Some((Direction::FromPc, at(23, 18, 42))),
        size: 64 << 20,
    };
    Model {
        pc: Pc::Connected,
        pc_name: Some("PC del salón".into()),
        games: vec![
            game(
                1,
                "La isla de los faros",
                Some(icon([99, 181, 216], [47, 125, 59])),
                true,
                State::InSync,
            ),
            game(
                2,
                "Carreras de otoño",
                Some(icon([232, 164, 110], [140, 51, 35])),
                true,
                State::Ask,
            ),
            game(
                3,
                "El taller de las estrellas y otros cuentos muy largos",
                None,
                true,
                State::GameOpen,
            ),
            game(
                4,
                "Montañas",
                Some(icon([120, 120, 160], [60, 66, 84])),
                false,
                State::Unknown,
            ),
            game(5, "星の工房", None, false, State::Unknown),
        ],
        code: None,
        notices: true,
        now: Some(at(23, 18, 45)),
        address: Some("192.0.2.10".into()),
        problem: None,
        version: "0.1.0".into(),
    }
}

fn save(folder: &Path, name: &str, pixels: &[u8]) {
    let file = BufWriter::new(File::create(folder.join(name)).unwrap());
    let mut png = png::Encoder::new(file, WIDTH as u32, HEIGHT as u32);
    png.set_color(png::ColorType::Rgba);
    png.write_header()
        .unwrap()
        .write_image_data(pixels)
        .unwrap();
}

type Shot = (&'static str, &'static [Input], fn(&mut Model));

fn main() {
    use Input::*;
    let folder = std::env::args()
        .nth(1)
        .expect("usage: shots FOLDER [FONT...]");
    let folder = Path::new(&folder);
    std::fs::create_dir_all(folder).unwrap();
    let many = |m: &mut Model| {
        for i in 10..26 {
            let mut game = m.games[i as usize % 2].clone();
            game.title = i;
            game.name = format!("Juego de ejemplo {i}");
            game.on = i % 2 == 0;
            m.games.push(game);
        }
    };
    let shots: &[Shot] = &[
        ("home", &[], |_| ()),
        ("home-ask", &[Right], |_| ()),
        ("home-noicon", &[Right, Right], |_| ()),
        ("home-add", &[Right, Right, Right], |_| ()),
        ("home-button", &[Down, Right], |_| ()),
        ("home-many", &[Right, Right, Right, Right, Right], many),
        ("home-empty", &[], |m| m.games.clear()),
        ("home-unlinked", &[], |m| m.pc = Pc::Unlinked),
        ("home-absent", &[], |m| m.pc = Pc::Absent),
        ("home-receiving", &[], |m| {
            m.games[0].state = State::Receiving(3 << 20, 8 << 20)
        }),
        ("home-problem", &[], |m| {
            m.problem = Some("La consola no está conectada a ninguna red. Conéctala en la configuración de la consola y vuelve a abrir SaveBridge para seguir.".into());
        }),
        ("pc-unlinked", &[A], |m| m.pc = Pc::Unlinked),
        ("pc-code", &[A], |m| {
            m.pc = Pc::Unlinked;
            m.code = Some(("K7WMQ2XR9HTD4VNP".into(), 101_000));
        }),
        ("pc-linked", &[Down, A], |_| ()),
        ("pc-forget", &[Down, A, Down, A], |_| ()),
        ("game", &[A], |_| ()),
        ("game-absent", &[Right, A], |m| m.pc = Pc::Absent),
        ("game-noicon", &[Right, Right, A], |_| ()),
        ("add", &[Right, Right, Right, A], |_| ()),
        (
            "add-many",
            &[
                Down, Up, A, B, Right, Right, Right, Right, Right, Right, Right, Right, Right,
                Right, Right, A, Down,
            ],
            many,
        ),
        ("add-none", &[A], |m| m.games.clear()),
        ("settings", &[Down, Right, A], |_| ()),
        ("help", &[Down, Right, Right, A], |_| ()),
    ];
    let mut out = vec![0; WIDTH * HEIGHT * 4];
    for (lang, l) in [(Lang::Es, "es"), (Lang::En, "en")] {
        for (dark, d) in [(false, "light"), (true, "dark")] {
            for (name, inputs, change) in shots {
                let mut model = model();
                change(&mut model);
                let mut screens = Screens::new(lang, dark, fonts()).unwrap();
                for &input in *inputs {
                    screens.input(&model, input);
                }
                assert!(screens.draw(&model, &mut out));
                save(folder, &format!("{l}-{d}-{name}.png"), &out);
            }
        }
    }

    // How long things take.
    let files = fonts();
    let start = Instant::now();
    let mut screens = Screens::new(Lang::Es, false, files).unwrap();
    println!("Screens::new: {:?}", start.elapsed());
    let mut model = model();
    many(&mut model);
    let start = Instant::now();
    screens.draw(&model, &mut out);
    println!("first image: {:?}", start.elapsed());
    let mut full = |name: &str, model: &mut Model, change: fn(&mut Model, u64)| {
        let mut times: Vec<_> = (0..200)
            .map(|i| {
                change(model, i);
                let start = Instant::now();
                black_box(screens.draw(model, &mut out));
                start.elapsed()
            })
            .collect();
        times.sort();
        println!("{name}: median {:?}, slowest {:?}", times[100], times[199]);
    };
    full("same image", &mut model, |_, _| ());
    full("home", &mut model, |m, i| {
        m.now = Some(at(23, 10, (i % 60) as u8))
    });
    screens.input(&model, Down);
    screens.input(&model, A);
    model.pc = Pc::Unlinked;
    let mut full = |name: &str, model: &mut Model| {
        let mut times: Vec<_> = (1..200)
            .map(|i| {
                model.code = Some(("K7WMQ2XR9HTD4VNP".into(), i * 1000));
                let start = Instant::now();
                assert!(screens.draw(model, &mut out));
                start.elapsed()
            })
            .collect();
        times.sort();
        println!("{name}: median {:?}, slowest {:?}", times[100], times[198]);
    };
    full("countdown", &mut model);
}
