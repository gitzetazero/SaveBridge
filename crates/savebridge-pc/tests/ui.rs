//! The window, used as a person with a keyboard or a screen reader would.

mod common;

use std::{fs, path::Path, sync::Arc};

use common::*;
use eframe::egui::accesskit::Role;
use egui_kittest::{Harness, kittest::Queryable};
use savebridge_link::{Fingerprint, SaveId, SaveInfo, User};
use savebridge_pc::{
    config::{Config, Console, LinkProblem},
    emulator::{Kind, Problem},
    library::Library,
    text::Lang,
    ui::{Action, Extra, Screen},
    worker::{Command, GameView, Message, Phase, Status, VersionView, View},
};
use savebridge_sync::{Catalog, Choice, Side};
use time::macros::datetime;

struct State {
    screen: Screen,
    view: View,
    extra: Extra,
    actions: Vec<Action>,
}

fn open(lang: Lang, view: View) -> Harness<'static, State> {
    let state = State {
        screen: Screen::new(lang),
        view,
        extra: Extra::default(),
        actions: Vec::new(),
    };
    let mut h = Harness::builder().with_size([940.0, 700.0]).build_ui_state(
        |ui, s: &mut State| {
            savebridge_pc::theme::apply(ui.ctx());
            let actions = s.screen.show(ui, &s.view, &s.extra);
            s.actions.extend(actions);
        },
        state,
    );
    h.run_steps(3);
    h
}

fn unpaired() -> View {
    View {
        phase: Phase::Unpaired,
        config: Config::default(),
        games: Vec::new(),
        catalog: None,
        library: Arc::default(),
        message: None,
        set_aside: false,
    }
}

fn paired() -> View {
    let mut view = unpaired();
    view.phase = Phase::Connected;
    view.config.console = Some(Console {
        key: [7; 32],
        name: "Switch".into(),
    });
    view
}

fn with_game(status: Status) -> View {
    let mut view = paired();
    view.config.games = vec![game_link()];
    view.games = vec![GameView {
        id: GAME,
        name: "Pokémon Pokopia".into(),
        emulator: Kind::Fritchii,
        status,
        checked: Some(1_798_000_000),
        moved: None,
        versions: vec![VersionView {
            path: "version".into(),
            side: Side::Switch,
            discarded: false,
            at: Some(1_798_000_000),
        }],
    }];
    view
}

fn ask() -> Status {
    let choice = |keep| Choice {
        keep,
        pc: Fingerprint([1; 32]),
        switch: Fingerprint([2; 32]),
    };
    Status::Ask {
        choice_for: (choice(Side::Switch), choice(Side::Pc)),
        pc_at: Some(1_798_000_000),
        switch_at: None,
    }
}

fn press(h: &mut Harness<State>, label: &str) {
    h.get_by_label(label).click();
    h.run_steps(3);
}

fn sent(h: &Harness<State>) -> Vec<Command> {
    let send = |a: &Action| match a {
        Action::Send(c) => Some(c.clone()),
        _ => None,
    };
    h.state().actions.iter().filter_map(send).collect()
}

#[test]
fn the_code_is_sent_only_when_asked() {
    let mut h = open(Lang::Es, unpaired());
    press(&mut h, "Vincular");
    assert!(sent(&h).is_empty(), "there is no code yet");
    h.get_by_label("Código de la Switch").focus();
    h.run_steps(2);
    h.get_by_label("Código de la Switch").type_text("abcd");
    h.run_steps(2);
    assert!(sent(&h).is_empty());
    press(&mut h, "Vincular");
    let all = sent(&h);
    assert!(
        matches!(&all[..], [Command::Pair { code, address: None }] if code == "abcd"),
        "{all:?}"
    );
}

#[test]
fn each_answer_sends_its_own_choice() {
    for (label, keep) in [
        ("Usar la de Switch", Side::Switch),
        ("Usar la del PC", Side::Pc),
    ] {
        let mut h = open(Lang::Es, with_game(ask()));
        assert!(sent(&h).is_empty());
        press(&mut h, label);
        let all = sent(&h);
        assert!(
            matches!(&all[..], [Command::Choose { id: GAME, choice }] if choice.keep == keep),
            "{all:?}"
        );
    }
}

#[test]
fn restoring_needs_a_confirmation() {
    let mut h = open(Lang::En, with_game(Status::InSync));
    press(&mut h, "Restore");
    assert!(sent(&h).is_empty());
    press(&mut h, "Cancel");
    assert!(sent(&h).is_empty());
    assert!(h.query_by_label("Restore this version?").is_none());

    press(&mut h, "Restore");
    let buttons: Vec<_> = h.get_all_by_label("Restore").collect();
    buttons.last().unwrap().click();
    h.run_steps(3);
    let all = sent(&h);
    assert!(
        matches!(&all[..], [Command::Restore { id: GAME, version }] if version.ends_with("version")),
        "{all:?}"
    );
}

#[test]
fn only_a_live_connection_says_up_to_date() {
    let h = open(Lang::Es, with_game(Status::InSync));
    assert!(h.query_by_label_contains("Al día").is_some());
    for phase in [Phase::Absent, Phase::Searching, Phase::NoAnswer] {
        let mut view = with_game(Status::InSync);
        view.phase = phase;
        let h = open(Lang::Es, view);
        assert!(h.query_by_label_contains("Al día").is_none());
        assert!(h.query_by_label_contains("Última comprobación").is_some());
    }
}

const LIGHTHOUSE: u64 = 0x0100_0000_0001_0000;
const RACES: u64 = 0x0100_0000_0002_0000;
const WORKSHOP: u64 = 0x0100_0000_0003_0000;
/// Only in the emulator.
const STRANGE: u64 = 0x0500_0000_0009_0000;

/// Three games on the console. Eden has two of them, and another one.
fn with_catalog(root: &Path) -> View {
    let mut view = paired();
    let install = eden(root, &[LIGHTHOUSE, WORKSHOP, STRANGE]);
    fs::create_dir(saves(&install).join("F".repeat(32))).unwrap();
    view.config.set_emulator(portable(Kind::Eden, &install));
    let save = |title, user| SaveInfo {
        id: SaveId { title, user },
        commit: 1,
        capacity: 8 << 20,
        journal: 1 << 20,
        received: None,
    };
    let titles = [LIGHTHOUSE, RACES, WORKSHOP];
    let mut saves: Vec<_> = titles.map(|t| save(t, GAME.user)).into();
    saves.push(save(WORKSHOP, [2; 16]));
    let user = |id, name: &str| User {
        id,
        name: name.into(),
    };
    view.catalog = Some(Arc::new(Catalog {
        users: vec![user(GAME.user, "Ana"), user([2; 16], "Leo")],
        saves,
    }));
    let mut library = Library::load(&root.join("games"));
    library.add(LIGHTHOUSE, "La isla de los faros", &[]);
    library.add(RACES, "Carreras de otoño", &[]);
    library.add(WORKSHOP, "El taller", &[]);
    view.library = Arc::new(library);
    view
}

fn games_sent(h: &Harness<State>) -> Vec<Vec<savebridge_pc::config::GameLink>> {
    let games = sent(h).into_iter().filter_map(|c| match c {
        Command::SetGames(games) => Some(games),
        _ => None,
    });
    games.collect()
}

#[test]
fn several_games_are_turned_on_at_once() {
    let t = Temp::new();
    let mut h = open(Lang::Es, with_catalog(&t.0));
    assert!(matches!(&sent(&h)[..], [Command::Browse]), "only once");
    // Nothing is marked, so there is nothing to turn on.
    press(&mut h, "Activar juegos");
    h.get_by_role_and_label(Role::CheckBox, "Carreras de otoño")
        .click();
    h.run_steps(3);
    assert!(h.query_by_label("Activar juegos").is_some());
    assert!(games_sent(&h).is_empty());
    for name in ["La isla de los faros", "El taller"] {
        h.get_by_role_and_label(Role::CheckBox, name).click();
        h.run_steps(3);
    }
    press(&mut h, "Activar 2 juegos");
    let expected = vec![eden_link(LIGHTHOUSE), eden_link(WORKSHOP)];
    assert_eq!(games_sent(&h), [expected]);
}

#[test]
fn games_already_on_are_kept() {
    let t = Temp::new();
    let mut view = with_catalog(&t.0);
    view.config.games = vec![eden_link(WORKSHOP)];
    let mut h = open(Lang::En, view);
    assert!(h.query_by_label("Already on").is_some());
    h.get_by_role_and_label(Role::CheckBox, "El taller").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::CheckBox, "La isla de los faros")
        .click();
    h.run_steps(3);
    press(&mut h, "Turn on 1 game");
    let expected = vec![eden_link(WORKSHOP), eden_link(LIGHTHOUSE)];
    assert_eq!(games_sent(&h), [expected]);
}

#[test]
fn another_user_starts_without_marks() {
    let t = Temp::new();
    let mut h = open(Lang::Es, with_catalog(&t.0));
    h.get_by_role_and_label(Role::CheckBox, "El taller").click();
    h.run_steps(3);
    assert!(h.query_by_label("Activar 1 juego").is_some());
    h.get_by_label("Usuario de la Switch").click();
    h.run_steps(3);
    press(&mut h, "Leo");
    assert!(h.query_by_label("Activar juegos").is_some());
    assert!(h.query_by_label("La isla de los faros").is_none());
    h.get_by_role_and_label(Role::CheckBox, "El taller").click();
    h.run_steps(3);
    press(&mut h, "Activar 1 juego");
    assert_eq!(games_sent(&h)[0][0].user, [2; 16]);
}

#[test]
fn choosing_by_hand_shows_its_warning() {
    let t = Temp::new();
    let mut h = open(Lang::Es, with_catalog(&t.0));
    press(&mut h, "Elegir a mano");
    assert!(h.query_by_label_contains("no funcionará").is_some());
    // The saves of other games are not offered.
    let strange = format!("{STRANGE:016X}");
    assert!(
        h.query_by_role_and_label(Role::RadioButton, "El taller")
            .is_none()
    );
    press(&mut h, "Unir");
    assert!(games_sent(&h).is_empty(), "nothing was chosen");
    press(&mut h, &strange);
    press(&mut h, "Unir");
    let sent = games_sent(&h);
    assert_eq!(sent[0][0].title, RACES);
    assert_eq!(sent[0][0].emulator_title, STRANGE);
    assert!(h.query_by_label_contains("no funcionará").is_none());
}

#[test]
fn the_keyboard_is_enough_to_turn_on() {
    let t = Temp::new();
    let mut h = open(Lang::Es, with_catalog(&t.0));
    let go = |h: &mut Harness<State>, role, name: &str, key| {
        for _ in 0..30 {
            h.key_press(eframe::egui::Key::Tab);
            h.run_steps(2);
            if h.get_by_role_and_label(role, name).is_focused() {
                h.key_press(key);
                h.run_steps(2);
                return;
            }
        }
        panic!("{name} never gets the focus");
    };
    use eframe::egui::Key;
    go(&mut h, Role::CheckBox, "El taller", Key::Space);
    go(&mut h, Role::Button, "Activar 1 juego", Key::Enter);
    assert_eq!(games_sent(&h), [vec![eden_link(WORKSHOP)]]);
}

#[test]
fn what_is_missing_is_told() {
    let t = Temp::new();
    // No emulator.
    let h = open(Lang::Es, paired());
    assert!(h.query_by_label("Elegir carpeta de Eden").is_some());
    assert!(h.query_by_label("Elegir carpeta de Fritchii").is_some());
    let mut view = with_catalog(&t.0);
    // Its data is not there any more.
    let gone = portable(Kind::Eden, &t.0.join("missing"));
    view.config.set_emulator(gone);
    let h = open(Lang::Es, view.clone());
    assert!(
        h.query_by_label_contains("No encuentro los datos")
            .is_some()
    );
    let whole = with_catalog(&t.0.join("again"));
    // The console was not asked yet, or is off.
    let mut view = whole.clone();
    view.catalog = None;
    let h = open(Lang::Es, view.clone());
    assert!(h.query_by_label_contains("Leyendo los juegos").is_some());
    view.phase = Phase::Absent;
    let h = open(Lang::Es, view);
    assert!(h.query_by_label_contains("Enciende la Switch").is_some());
    // It has nothing.
    let mut view = whole.clone();
    view.catalog = Some(Arc::default());
    let h = open(Lang::Es, view);
    assert!(h.query_by_label_contains("ninguna partida").is_some());
    // Nobody has played in the emulator.
    let mut view = whole;
    let install = t.0.join("new");
    fs::create_dir_all(install.join("user/nand")).unwrap();
    fs::write(install.join("eden.exe"), b"").unwrap();
    view.config.set_emulator(portable(Kind::Eden, &install));
    let h = open(Lang::Es, view);
    assert!(h.query_by_label_contains("no tiene perfiles").is_some());
}

#[test]
fn long_names_stay_inside() {
    let t = Temp::new();
    let mut view = with_catalog(&t.0);
    let long = "Una aventura con un nombre larguísimo ".repeat(6);
    Arc::make_mut(&mut view.library).add(WORKSHOP, &long, &[]);
    view.config.games = vec![game_link()];
    view.games = with_game(Status::InSync).games;
    view.games[0].name = long.clone();
    let mut h = open(Lang::Es, view);
    h.set_size([760.0, 460.0].into());
    h.run_steps(3);
    press(&mut h, "Añadir juegos");
    let window = h.ctx.content_rect();
    let hand = h.get_by_label("Elegir a mano").rect();
    assert!(window.contains_rect(hand), "{hand}");
    // The state is in sight below a name that is cut.
    let entry = h.get_by_label_contains("…\nAl día").rect();
    assert!(entry.right() <= 270.0 && entry.height() < 60.0, "{entry}");
    press(&mut h, "Ajustes");
    let off = h.get_by_label("Desactivar").rect();
    assert!(off.right() <= window.right(), "{off}");
}

#[test]
fn an_old_console_is_explained() {
    let mut view = with_game(Status::InSync);
    view.phase = Phase::Outdated;
    let h = open(Lang::Es, view);
    assert!(
        h.query_by_label_contains("Actualiza SaveBridge en los dos")
            .is_some()
    );
    assert!(h.query_by_label_contains("Al día").is_none());
}

#[test]
fn unlinking_needs_a_confirmation() {
    let mut h = open(Lang::Es, with_game(Status::InSync));
    press(&mut h, "Ajustes");
    press(&mut h, "Desvincular");
    assert!(sent(&h).is_empty());
    let buttons: Vec<_> = h.get_all_by_label("Desvincular").collect();
    buttons.last().unwrap().click();
    h.run_steps(3);
    assert!(matches!(&sent(&h)[..], [Command::Forget]));
}

#[test]
fn the_keyboard_is_enough_to_choose() {
    let mut h = open(Lang::Es, with_game(ask()));
    for _ in 0..20 {
        h.key_press(eframe::egui::Key::Tab);
        h.run_steps(2);
        if h.get_by_label("Usar la del PC").is_focused() {
            h.key_press(eframe::egui::Key::Enter);
            h.run_steps(2);
            assert!(
                matches!(&sent(&h)[..], [Command::Choose { choice, .. }] if choice.keep == Side::Pc)
            );
            return;
        }
    }
    panic!("the button never gets the focus");
}

#[test]
fn every_state_has_its_words() {
    let all = [
        Status::Unknown,
        Status::Nothing,
        Status::InSync,
        ask(),
        Status::EmulatorOpen,
        Status::GameOpen,
        Status::Changed,
        Status::CreateOnConsole,
        Status::OtherUser,
        Status::TooBig,
        Status::TurnedOff,
        Status::Blocked(LinkProblem::NoEmulator),
        Status::Blocked(LinkProblem::Linked),
        Status::Blocked(LinkProblem::Repeated),
        Status::Blocked(LinkProblem::Folder(Problem::NoData)),
        Status::Blocked(LinkProblem::Folder(Problem::Settings)),
        Status::Failed("why".into()),
    ];
    let mut seen = Vec::new();
    for lang in [Lang::Es, Lang::En] {
        for status in &all {
            let game = with_game(status.clone()).games.remove(0);
            seen.push(lang.status(&game, true));
        }
        for m in [
            Message::BadCode,
            Message::WrongCode,
            Message::NoConsole,
            Message::KeyLost,
            Message::ConfigDamaged,
            Message::NotAnEmulator(Kind::Eden),
            Message::NotAnEmulator(Kind::Fritchii),
            Message::NeedsData(Kind::Eden),
            Message::BadSettings(Kind::Eden),
            Message::Outdated,
            Message::Repeated,
            Message::Restored,
            Message::EmulatorOpen(Kind::Eden),
            Message::SaveChanged,
        ] {
            seen.push(lang.message(&m));
        }
        seen.push(lang.set_aside().into());
    }
    let count = seen.len();
    seen.sort();
    seen.dedup();
    assert_eq!(seen.len(), count);
}

#[test]
fn dates_are_relative_to_today() {
    let now = datetime!(2026-12-23 00:30 UTC);
    let es = |at| Lang::Es.date_between(at, now);
    let en = |at| Lang::En.date_between(at, now);
    assert_eq!(es(datetime!(2026-12-23 00:05 UTC)), "Hoy, 0:05");
    assert_eq!(es(datetime!(2026-12-22 23:59 UTC)), "Ayer, 23:59");
    assert_eq!(
        es(datetime!(2026-12-21 20:12 UTC)),
        "21 de diciembre, 20:12"
    );
    assert_eq!(en(datetime!(2026-12-21 20:12 UTC)), "December 21, 20:12");
    assert_eq!(
        es(datetime!(2025-02-01 8:00 UTC)),
        "1 de febrero de 2025, 8:00"
    );
    // The clock of a device may be ahead.
    assert_eq!(es(datetime!(2026-12-24 8:00 UTC)), "24 de diciembre, 8:00");
}

#[test]
fn the_side_column_is_in_sight() {
    let h = open(Lang::Es, with_game(ask()));
    let window = h.ctx.content_rect();
    let mut last = window.top();
    // From top to bottom.
    for text in [
        "Tienes que elegir",
        "Switch conectada",
        "Comprobar ahora",
        "Ajustes",
    ] {
        let rect = h.get_by_label_contains(text).rect();
        assert!(window.contains_rect(rect), "{text} is at {rect}");
        assert!(rect.top() >= last, "{text} is at {rect}");
        last = rect.bottom();
    }
    assert!(last > window.bottom() - 40.0, "it ends at {last}");
}

#[test]
fn a_message_leaves_room_for_the_game() {
    // The longest message, in the smallest window.
    for set_aside in [true, false] {
        let mut view = with_game(ask());
        view.set_aside = set_aside;
        view.message = (!set_aside).then_some(Message::Restored);
        let mut h = open(Lang::Es, view);
        h.set_size([760.0, 460.0].into());
        h.run_steps(3);
        let close = h.get_by_label("Cerrar").rect();
        assert!(h.ctx.content_rect().contains_rect(close), "{close}");
        let answer = h.get_by_label("Usar la de Switch").rect();
        assert!(answer.bottom() < 460.0, "{answer}");
        press(&mut h, "Cerrar");
        let sent = sent(&h);
        let right = match set_aside {
            true => matches!(&sent[..], [Command::DismissSetAside]),
            false => matches!(&sent[..], [Command::Dismiss]),
        };
        assert!(right, "{sent:?}");
    }
}

#[test]
fn a_code_can_be_typed_after_unlinking() {
    let mut view = unpaired();
    view.message = Some(Message::Paired("Switch".into()));
    let mut h = open(Lang::Es, view);
    h.get_by_label("Código de la Switch").focus();
    h.run_steps(2);
    h.get_by_label("Código de la Switch").type_text("ABCD");
    h.run_steps(3);
    press(&mut h, "Vincular");
    assert!(matches!(&sent(&h)[..], [Command::Pair { code, .. }] if code == "ABCD"));
}
