use savebridge_screens::{Input::*, *};

const LANGS: [Lang; 2] = [Lang::Es, Lang::En];
const PCS: [Pc; 4] = [Pc::Unlinked, Pc::Searching, Pc::Absent, Pc::Connected];
const STATES: [State; 9] = [
    State::Unknown,
    State::InSync,
    State::Ask,
    State::EmulatorOpen,
    State::GameOpen,
    State::CreateSave,
    State::TooBig,
    State::Failed,
    State::Receiving(3_500_000, 8_000_000),
];
/// The buttons that lead from the start to each screen, with a game that is
/// on and another one that is off.
const WAYS: [(&str, &[Input]); 7] = [
    ("home", &[]),
    ("pc", &[Up, Down, Left, Left, A]),
    ("question", &[Up, Down, Left, Left, A, Down, A]),
    ("game", &[Down, Up, A]),
    ("add", &[Down, Up, Right, A]),
    ("settings", &[Up, Down, Left, Left, Right, A]),
    ("help", &[Up, Down, Right, Right, A]),
];

fn font(name: &str) -> Vec<u8> {
    std::fs::read(format!("C:/Windows/Fonts/{name}")).unwrap()
}

fn moment(year: u16, month: u8, day: u8) -> Moment {
    Moment {
        year,
        month,
        day,
        hour: 18,
        minute: 42,
    }
}

fn icon(side: u32, color: [u8; 4]) -> Icon {
    Icon {
        side,
        rgba: color.repeat((side * side) as usize),
    }
}

fn game(title: u64, on: bool) -> Game {
    Game {
        title,
        name: format!("Juego {title}"),
        icon: Some(icon(256, [40, 90, 200, 255])),
        on,
        state: State::InSync,
        checked: Some(moment(2026, 12, 23)),
        moved: Some((Direction::FromPc, moment(2026, 12, 23))),
        size: 64 << 20,
    }
}

fn model(on: u64, off: u64) -> Model {
    Model {
        pc: Pc::Connected,
        pc_name: Some("Salón".into()),
        games: (1..=on + off).map(|i| game(i, i <= on)).collect(),
        code: None,
        notices: true,
        now: Some(moment(2026, 12, 23)),
        address: Some("192.0.2.10".into()),
        problem: None,
        version: "0.1.0".into(),
    }
}

struct App {
    screens: Screens,
    model: Model,
    out: Vec<u8>,
}

impl App {
    fn new(model: Model) -> Self {
        Self::with(Lang::Es, false, model)
    }

    fn with(lang: Lang, dark: bool, model: Model) -> Self {
        let screens = Screens::new(lang, dark, vec![font("segoeui.ttf")]).unwrap();
        let out = vec![7; WIDTH * HEIGHT * 4];
        let mut app = Self {
            screens,
            model,
            out,
        };
        app.draw();
        app
    }

    fn draw(&mut self) -> bool {
        self.screens.draw(&self.model, &mut self.out)
    }

    fn press(&mut self, input: Input) -> Option<Action> {
        let action = self.screens.input(&self.model, input);
        self.draw();
        action
    }

    /// Presses them all. Only the last one can ask for something.
    fn go(&mut self, inputs: &[Input]) -> Option<Action> {
        let mut action = None;
        for &input in inputs {
            assert_eq!(action, None, "too early, in {inputs:?}");
            action = self.screens.input(&self.model, input);
        }
        self.draw();
        action
    }

    fn find(&self, text: &str) -> Rect {
        let all = self.screens.texts();
        let found = all.iter().find(|(t, _)| t == text);
        found.unwrap_or_else(|| panic!("no «{text}» in {all:?}")).1
    }

    fn tap(&mut self, text: &str) -> Option<Action> {
        let r = self.find(text);
        self.press(Tap(r.x + r.w / 2, r.y + r.h / 2))
    }

    fn says(&self, text: &str) -> bool {
        self.screens.texts().iter().any(|(t, _)| t.contains(text))
    }

    fn pixel(&self, x: i32, y: i32) -> [u8; 4] {
        let i = (y as usize * WIDTH + x as usize) * 4;
        self.out[i..i + 4].try_into().unwrap()
    }
}

fn set(title: u64, on: bool) -> Option<Action> {
    Some(Action::SetGame { title, on })
}

#[test]
fn buttons_reach_every_action() {
    let mut app = App::new(model(2, 1));
    assert_eq!(app.press(X), Some(Action::Check));
    assert_eq!(app.press(Plus), Some(Action::Quit));

    assert_eq!(app.go(&[Right, A, A]), set(2, false));
    app.model.games[1].on = false;
    app.draw();
    assert!(app.says("Este juego está desactivado"));
    assert_eq!(app.press(A), set(2, true));
    app.model.games[1].on = true;

    assert_eq!(app.go(&[B, Right, A, A]), set(3, true));
    assert!(app.screens.is_home());
    app.model.games[2].on = true;
    app.draw();
    assert!(app.says("Juego 3"), "the new game is the chosen one");

    // From the third tile, the nearest button is the last one.
    assert_eq!(app.go(&[Down, Left, A, A]), Some(Action::SetNotices(false)));
    app.model.notices = false;
    assert_eq!(app.press(A), Some(Action::SetNotices(true)));

    assert_eq!(app.go(&[B, Left, A, A]), Some(Action::Pair));
    app.model.code = Some(("ABCDEFGHJKLMNPQR".into(), 120_000));
    app.draw();
    assert_eq!(app.press(B), Some(Action::CancelPairing));
    app.model.code = None;
    assert_eq!(app.go(&[A, Down, A, Right, A]), Some(Action::Forget));
}

#[test]
fn touch_reaches_every_action() {
    let mut app = App::new(model(2, 1));
    let tile = |i: i32| Tap(102 + i * 272 + 100, 300);
    assert_eq!(app.tap("Comprobar ahora"), Some(Action::Check));
    assert_eq!(app.tap("Salir"), Some(Action::Quit));

    // The first touch only chooses.
    app.press(tile(1));
    assert!(app.screens.is_home());
    assert!(app.says("Juego 2"));
    app.press(tile(1));
    assert!(!app.screens.is_home());
    assert_eq!(app.tap("Mantener al día este juego"), set(2, false));
    app.tap("Volver");

    app.press(tile(2));
    assert_eq!(app.tap("Juego 3"), set(3, true));

    app.press(Tap(640, 588));
    let notices = "Mostrar avisos en la consola";
    assert_eq!(app.tap(notices), Some(Action::SetNotices(false)));
    app.tap("Volver");
    app.press(Tap(738, 588));
    assert!(app.says("Ayuda"));
    app.tap("Volver");

    app.press(Tap(542, 588));
    assert_eq!(app.tap("Vincular otro PC"), Some(Action::Pair));
    app.model.code = Some(("ABCDEFGHJKLMNPQR".into(), 120_000));
    app.draw();
    assert_eq!(app.tap("Cancelar"), Some(Action::CancelPairing));
    app.model.code = None;
    app.press(Tap(542, 588));
    assert_eq!(app.tap("Olvidar este PC"), None);
    assert_eq!(app.tap("Olvidar"), Some(Action::Forget));
}

#[test]
fn forgetting_needs_confirmation() {
    let mut app = App::new(model(1, 1));
    assert_eq!(app.go(WAYS[2].1), None);
    assert!(app.says("¿Olvidar «Salón»?"));
    // Behind the question nothing can be touched.
    assert_eq!(app.press(Tap(200, 293)), None);
    assert!(app.says("¿Olvidar «Salón»?"));
    // Cancel is the chosen one, and going back cancels too.
    assert_eq!(app.press(A), None);
    assert!(!app.says("¿Olvidar"));
    assert_eq!(app.go(&[A, B]), None);
    assert!(!app.says("¿Olvidar") && !app.screens.is_home());
    assert_eq!(app.go(&[A, Right, Left, A]), None);
    assert_eq!(app.go(&[A, Right, A]), Some(Action::Forget));
    // The question goes away if the PC does.
    app.go(&[Down, A]);
    app.model.pc = Pc::Unlinked;
    app.draw();
    assert!(!app.says("¿Olvidar"));
}

#[test]
fn b_always_goes_back_to_the_start() {
    for (name, way) in WAYS {
        let mut app = App::new(model(1, 1));
        assert_eq!(app.go(way), None);
        assert_eq!(app.screens.is_home(), name == "home");
        assert_eq!(app.press(Plus), Some(Action::Quit), "{name}");
        if name == "question" {
            app.press(B);
        }
        assert_eq!(app.press(B), None, "{name}");
        assert!(app.screens.is_home(), "{name}");
        assert_eq!(app.press(B), None);
        assert!(app.screens.is_home());
    }
}

#[test]
fn a_code_that_did_not_arrive_yet_is_cancelled_too() {
    let mut new = model(1, 1);
    new.pc = Pc::Unlinked;
    let mut app = App::new(new);
    // Without a PC, the first thing to do is to link it.
    assert!(app.says("Vincula tu PC para empezar"));
    assert_eq!(app.go(&[A, A]), Some(Action::Pair));
    assert_eq!(app.press(B), Some(Action::CancelPairing));
    assert_eq!(app.go(&[A, B]), None);
    // The words lead there too.
    app.tap("Vincula tu PC para empezar");
    assert!(app.says("Pedir un código"));
}

#[test]
fn the_code_is_shown_in_groups_with_its_time() {
    let mut new = model(1, 0);
    new.pc = Pc::Unlinked;
    new.code = Some(("ABCDEFGHJKLMNPQR".into(), 101_000));
    let mut app = App::new(new);
    app.press(A);
    for text in ["ABCD", "EFGH", "JKLM", "NPQR", "Caduca en 1:41"] {
        app.find(text);
    }
    // The same second gives the same image.
    app.model.code.as_mut().unwrap().1 = 100_500;
    assert!(!app.draw());
    app.model.code.as_mut().unwrap().1 = 99_900;
    assert!(app.draw());
    app.find("Caduca en 1:40");
    assert_eq!(app.press(A), None, "a new code would spoil this one");
    app.model.code.as_mut().unwrap().1 = 0;
    app.draw();
    assert_eq!(app.press(A), Some(Action::Pair));
}

#[test]
fn the_chosen_one_is_always_visible() {
    for on in [0, 1, 20] {
        let mut app = App::new(model(on, 0));
        let ways = [Right, Left].into_iter().flat_map(|d| [d; 22]);
        for (i, input) in ways.enumerate() {
            let focus = app.screens.focused().unwrap();
            assert!(focus.on_screen(), "{on} games, step {i}: {focus:?}");
            // The border is really there.
            let edge = app.pixel(focus.x + focus.w / 2, focus.y + 2);
            assert_eq!(edge, [0x0b, 0x6e, 0x69, 255]);
            app.press(input);
            let at = match i as u64 {
                right @ ..22 => (right + 1).min(on),
                left => on.saturating_sub(left - 21),
            };
            match at >= on {
                true => assert!(app.says("Añad")),
                false => assert!(app.says(&format!("Juego {}", at + 1)), "{on} {i}"),
            }
        }
    }
    let mut app = App::new(model(0, 20));
    app.press(A);
    for (i, input) in [Down, Up].into_iter().flat_map(|d| [d; 21]).enumerate() {
        assert!(app.screens.focused().unwrap().on_screen());
        app.find(&format!(
            "Juego {}",
            (i + 1).min(20).min(41usize.saturating_sub(i).max(1))
        ));
        app.press(input);
    }
}

#[test]
fn everything_can_be_reached_by_touch_with_many_games() {
    let mut app = App::new(model(20, 0));
    // The last tile is only partly visible, and it can be touched.
    for _ in 0..20 {
        app.press(Tap(1240, 300));
    }
    app.press(Tap(1000, 300));
    assert!(app.says("Añadir juego") && !app.screens.is_home());
    app.tap("Volver");
    for _ in 0..20 {
        app.press(Tap(40, 300));
    }
    assert!(app.says("Juego 1"));

    let mut app = App::new(model(0, 20));
    app.press(A);
    for _ in 0..3 {
        app.press(Tap(1192, 450));
    }
    app.find("4/4");
    assert_eq!(app.tap("Juego 20"), set(20, true));
    app.press(A);
    app.press(Right);
    app.find("2/4");
    app.press(Tap(1192, 322));
    app.find("1/4");
}

#[test]
fn games_are_turned_on_from_the_pc() {
    for games in [0, 40] {
        let mut app = App::new(model(games, 0));
        app.go(&[Down, Up]);
        app.go(&vec![Right; games as usize]);
        assert!(app.says("Se eligen en SaveBridge, en el PC"));
        app.press(A);
        assert!(app.says("Los juegos se activan en el PC"));
        assert_eq!(app.press(A), None);
    }
    // One that was turned off here can come back from here.
    let mut app = App::new(model(1, 1));
    app.go(&[Down, Up, Right, A]);
    assert!(app.says("Desactivados en esta consola"));
    assert_eq!(app.press(A), set(2, true));
}

#[test]
fn long_names_end_with_an_ellipsis() {
    let long = "Pequeñas aventuras de un nombre larguísimo ".repeat(9);
    let mut new = model(1, 1);
    for game in &mut new.games {
        game.name = long.clone();
        game.icon = None;
    }
    new.pc_name = Some(long.clone());
    for (name, way) in WAYS {
        let mut app = App::new(new.clone());
        app.go(way);
        let cut = |(t, _): &&(String, Rect)| t.starts_with(['P', '¿']) && t.contains('…');
        let count = app.screens.texts().iter().filter(cut).count();
        match name {
            "settings" | "help" => {}
            _ => assert!(count > 0, "{name}"),
        }
    }
}

#[test]
fn every_state_has_its_own_words() {
    for lang in LANGS {
        for pc in PCS {
            let mut seen = Vec::new();
            for state in STATES {
                let mut new = model(1, 0);
                new.pc = pc;
                new.games[0].state = state;
                let app = App::with(lang, false, new);
                // The two lines under the tiles.
                let texts = app.screens.texts().iter();
                let lines: Vec<_> = texts
                    .filter(|(_, r)| (480..550).contains(&r.y))
                    .map(|(t, _)| t.clone())
                    .collect();
                assert_eq!(lines.len(), 2, "{lang:?} {pc:?} {state:?}: {lines:?}");
                assert!(lines.iter().all(|l| l.trim().len() > 3), "{lines:?}");
                if pc != Pc::Unlinked {
                    assert!(!seen.contains(&lines), "{lines:?}");
                }
                seen.push(lines);
            }
        }
    }
}

#[test]
fn up_to_date_is_only_said_when_the_pc_says_it_now() {
    for (lang, words) in [(Lang::Es, "Al día"), (Lang::En, "Up to date")] {
        for pc in PCS {
            for state in STATES {
                for (_, way) in WAYS {
                    let mut new = model(1, 1);
                    new.pc = pc;
                    new.games[0].state = state;
                    let mut app = App::with(lang, false, new);
                    app.go(way);
                    if app.says(words) {
                        assert_eq!((pc, state), (Pc::Connected, State::InSync));
                    }
                }
            }
        }
    }
    let mut new = model(1, 0);
    new.pc = Pc::Absent;
    let app = App::new(new);
    assert!(app.says("Última comprobación: hoy, 18:42."));
    assert!(App::new(model(1, 0)).says("Al día"));
}

#[test]
fn amber_is_only_for_a_decision() {
    let amber = [0xd4, 0x7a, 0, 255];
    for pc in PCS {
        for state in STATES {
            let mut new = model(1, 1);
            new.pc = pc;
            new.games[0].state = state;
            let app = App::new(new);
            let found = app.out.as_chunks().0.contains(&amber);
            let expected = pc == Pc::Connected && state == State::Ask;
            assert_eq!(found, expected, "{pc:?} {state:?}");
        }
    }
}

#[test]
fn it_draws_only_what_changed() {
    let mut app = App::new(model(2, 1));
    assert!(app.out.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    app.out.fill(9);
    assert!(!app.draw());
    assert!(app.out.iter().all(|&b| b == 9));
    // What is not on the screen does not matter.
    app.model.version = "9".into();
    app.model.games[0].size = 1;
    assert!(!app.draw());

    type Change = fn(&mut Model);
    let changes: [Change; 8] = [
        |m| m.pc = Pc::Absent,
        |m| m.now = Some(moment(2026, 12, 24)),
        |m| m.games[0].name = "Otro".into(),
        |m| m.games[0].icon = None,
        |m| m.games[0].icon = Some(icon(255, [1, 2, 3, 255])),
        // One pixel, in the middle of a picture that is not chosen.
        |m| m.games[1].icon.as_mut().unwrap().rgba[150_001] ^= 1,
        |m| m.problem = Some("Algo".into()),
        |m| m.games[2].on = true,
    ];
    for (i, change) in changes.into_iter().enumerate() {
        change(&mut app.model);
        assert!(app.draw(), "change {i}");
        assert!(!app.draw(), "change {i}");
    }
    app.screens.input(&app.model, Right);
    assert!(app.draw());
    // An image of another size is left alone.
    app.screens.input(&app.model, Left);
    assert!(!app.screens.draw(&app.model, &mut [0; 16]));
    assert!(app.draw());
}

#[test]
fn hostile_models_do_not_panic() {
    let bad = Moment {
        year: u16::MAX,
        month: 255,
        day: 255,
        hour: 255,
        minute: 255,
    };
    let zero = Moment {
        year: 0,
        month: 0,
        day: 0,
        hour: 0,
        minute: 0,
    };
    let names = [
        "",
        " ",
        "\n\t\0",
        "\u{202e}\u{301}\u{1f600}",
        &"W".repeat(100_000),
    ];
    let icons = [
        None,
        Some(icon(0, [0; 4])),
        Some(icon(1, [255, 0, 0, 0])),
        Some(icon(3, [255, 0, 0, 128])),
        Some(icon(700, [9; 4])),
        Some(Icon {
            side: 256,
            rgba: vec![0; 5],
        }),
        Some(Icon {
            side: u32::MAX,
            rgba: vec![0; 5],
        }),
    ];
    let mut states = STATES.to_vec();
    states.extend([
        State::Receiving(5, 0),
        State::Receiving(0, 0),
        State::Receiving(u64::MAX, 1),
        State::Receiving(u64::MAX, u64::MAX),
    ]);
    let mut games = Vec::new();
    for (i, &state) in states.iter().enumerate() {
        for on in [true, false] {
            games.push(Game {
                // Some of them repeated.
                title: i as u64 / 2,
                name: names[i % names.len()].into(),
                icon: icons[i % icons.len()].clone(),
                on,
                state,
                checked: [None, Some(bad), Some(zero)][i % 3],
                moved: [None, Some((Direction::ToPc, bad))][i % 2],
                size: [0, u64::MAX, 1023][i % 3],
            });
        }
    }
    let codes = [None, Some(""), Some("ñ"), Some("ABCDEFGHJKLMNPQRSTUVWXYZ")];
    for (i, pc) in PCS.into_iter().enumerate() {
        let model = Model {
            pc,
            pc_name: Some(names[i].into()),
            games: games.clone(),
            code: codes[i].map(|c| (c.into(), u64::MAX)),
            notices: false,
            now: [None, Some(bad), Some(zero)][i % 3],
            address: Some(names[4 - i].into()),
            problem: Some(names[4 - i].into()),
            version: names[4].into(),
        };
        let mut app = App::new(model);
        let edges = [i32::MIN, -1, 0, 1, 300, 588, 719, 1279, i32::MAX];
        for x in edges {
            for y in edges {
                app.screens.input(&app.model, Tap(x, y));
            }
            app.draw();
        }
        app.press(B);
        app.press(B);
        // A walk that is always the same.
        let mut seed = 7u32;
        for step in 0..600 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let all = [Left, Right, Up, Down, A, B, X, Plus, A, Down, Right];
            app.screens
                .input(&app.model, all[(seed >> 16) as usize % all.len()]);
            if step % 6 == 0 {
                app.draw();
            }
            if step % 50 == 49 {
                app.model.games.pop();
            }
        }
        app.model = Model::default();
        app.draw();
        app.press(A);
    }
}

fn light([r, g, b, _]: [u8; 4]) -> f64 {
    let part = |c: u8| match f64::from(c) / 255.0 {
        c if c <= 0.040_45 => c / 12.92,
        c => ((c + 0.055) / 1.055).powf(2.4),
    };
    0.2126 * part(r) + 0.7152 * part(g) + 0.0722 * part(b)
}

#[test]
fn texts_can_be_read_in_both_themes() {
    for dark in [false, true] {
        for (name, way) in WAYS {
            for (pc, code) in [(Pc::Connected, false), (Pc::Unlinked, true)] {
                let mut new = model(1, 1);
                new.pc = pc;
                new.problem = Some("Un problema".into());
                new.games[0].icon = None;
                new.code = code.then(|| ("ABCDEFGHJKLMNPQR".into(), 9000));
                let mut app = App::with(Lang::Es, dark, new);
                app.go(way);
                for (text, r) in app.screens.texts() {
                    let all = (r.y..r.y + r.h).flat_map(|y| (r.x..r.x + r.w).map(move |x| (x, y)));
                    let (mut low, mut high) = (1.0f64, 0.0f64);
                    for (x, y) in all {
                        let l = light(app.pixel(x, y));
                        (low, high) = (low.min(l), high.max(l));
                    }
                    let contrast = (high + 0.05) / (low + 0.05);
                    assert!(contrast >= 4.5, "{name}, dark {dark}: {text} {contrast:.2}");
                }
            }
        }
    }
}

/// Texts inside the screen, not cut and not over each other.
fn check_places(app: &App, what: &str, cut: bool) {
    let texts = app.screens.texts();
    assert!(!texts.is_empty());
    for (i, (text, r)) in texts.iter().enumerate() {
        assert!(r.on_screen(), "{what}: {text} {r:?}");
        let ends = text.ends_with('…') && !["Empezando…", "Starting…"].contains(&text.as_str());
        assert!(cut || !ends, "{what}: {text}");
        for (other, o) in &texts[i + 1..] {
            let apart =
                r.x + r.w <= o.x || o.x + o.w <= r.x || r.y + r.h <= o.y || o.y + o.h <= r.y;
            assert!(apart, "{what}: «{text}» {r:?} and «{other}» {o:?}");
        }
    }
}

fn check_all_places(lang: Lang) {
    // The longest date.
    let old = moment(2025, 9, 28);
    for pc in PCS {
        for state in STATES {
            for (name, way) in WAYS {
                for long in [false, true] {
                    let mut new = model(1, 1);
                    new.pc = pc;
                    new.games[0].state = state;
                    new.games[0].checked = Some(old);
                    new.games[0].moved = Some((Direction::FromPc, old));
                    new.games[0].size = (1 << 30) - 1;
                    if long {
                        for game in &mut new.games {
                            game.name = "Un nombre de juego larguísimo ".repeat(20);
                            game.icon = None;
                        }
                        new.pc_name = Some("Ordenador".repeat(30));
                        new.address = Some("192.0.2.255".repeat(20));
                        new.problem = Some("Algo ha ido mal y hay que contarlo. ".repeat(20));
                        new.version = "1.2.3".repeat(60);
                    }
                    let mut app = App::with(lang, false, new);
                    app.go(way);
                    check_places(&app, &format!("{lang:?} {pc:?} {state:?} {name}"), long);
                }
            }
        }
    }
    for (long, pc) in [
        (false, Pc::Unlinked),
        (true, Pc::Unlinked),
        (false, Pc::Absent),
    ] {
        let mut new = model(0, 0);
        new.pc = pc;
        new.code = Some(("WWWWWWWWWWWWWWWW".into(), 120_000));
        new.problem = long.then(|| "Algo ha ido mal y hay que contarlo. ".repeat(20));
        let mut app = App::with(lang, false, new);
        check_places(&app, "no games", long);
        app.go(&[Down, Left, Left, A]);
        assert!(app.says("WWWW"));
        check_places(&app, "code", long);
        app.press(B);
        app.go(&[Up, A]);
        check_places(&app, "nothing to add", long);
    }
    let mut app = App::with(lang, false, model(7, 0));
    app.go(&[Right, Right, Right, Right, A]);
    check_places(&app, "game", false);
    app.go(&[B, Right, Right, Right, A]);
    check_places(&app, "all added", false);
}

#[test]
fn spanish_texts_have_their_own_place() {
    check_all_places(Lang::Es);
}

#[test]
fn english_texts_have_their_own_place() {
    check_all_places(Lang::En);
}

#[test]
fn letters_come_from_the_first_font_that_has_them() {
    assert!(Screens::new(Lang::Es, false, vec![]).is_err());
    assert!(Screens::new(Lang::Es, false, vec![vec![1; 40]]).is_err());
    let mut new = model(1, 0);
    new.games[0].name = "☃".into();
    let mut images = Vec::new();
    for fonts in [
        vec![font("segoeui.ttf")],
        vec![vec![], font("segoeui.ttf"), font("seguisym.ttf")],
    ] {
        let mut screens = Screens::new(Lang::Es, false, fonts).unwrap();
        let mut out = vec![0; WIDTH * HEIGHT * 4];
        assert!(screens.draw(&new, &mut out));
        images.push(out);
    }
    assert!(images[0] != images[1]);
}

#[test]
fn the_screen_of_a_game_that_is_gone_closes() {
    let mut app = App::new(model(2, 0));
    app.go(&[Right, A]);
    app.model.games.pop();
    app.draw();
    assert!(app.screens.is_home() && app.says("Añadir juego"));
}
