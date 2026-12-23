//! The window, used as a person with a keyboard or a screen reader would.

mod common;

use std::path::PathBuf;

use common::*;
use egui_kittest::{Harness, kittest::Queryable};
use savebridge_link::{Fingerprint, SaveId};
use savebridge_pc::{
    config::{Config, Console},
    fritchii::Profile,
    text::Lang,
    ui::{Action, Extra, Screen},
    worker::{Command, GameView, Message, Phase, Status, VersionView, View},
};
use savebridge_sync::{Choice, Side};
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
        extra: Extra {
            profiles: vec![Profile {
                id: PROFILE.into(),
                games: vec![GAME.title],
            }],
            ..Extra::default()
        },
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
        available: Vec::new(),
        message: None,
    }
}

fn paired() -> View {
    let mut view = unpaired();
    view.phase = Phase::Connected;
    view.config.console = Some(Console {
        key: [7; 32],
        name: "Switch".into(),
    });
    view.config.emulator = Some(PathBuf::from("emulator"));
    view
}

fn with_game(status: Status) -> View {
    let mut view = paired();
    view.config.games = vec![game_link()];
    view.available = vec![GAME];
    view.games = vec![GameView {
        id: GAME,
        name: "Pokémon Pokopia",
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

#[test]
fn a_new_game_goes_through_the_form() {
    let mut view = paired();
    let other = SaveId {
        user: [2; 16],
        ..GAME
    };
    view.available = vec![GAME, other];
    let mut h = open(Lang::Es, view);
    press(&mut h, "Activar");
    let all = sent(&h);
    assert!(
        matches!(&all[..], [Command::SetGames(g)] if *g == [game_link()]),
        "{all:?}"
    );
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
            Message::NotAnEmulator,
            Message::Restored,
            Message::EmulatorOpen,
            Message::SaveChanged,
            Message::SetAside,
        ] {
            seen.push(lang.message(&m));
        }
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
    for message in [Message::SetAside, Message::Restored] {
        let mut view = with_game(ask());
        view.message = Some(message);
        let mut h = open(Lang::Es, view);
        h.set_size([760.0, 460.0].into());
        h.run_steps(3);
        let close = h.get_by_label("Cerrar").rect();
        assert!(h.ctx.content_rect().contains_rect(close), "{close}");
        let answer = h.get_by_label("Usar la de Switch").rect();
        assert!(answer.bottom() < 460.0, "{answer}");
        press(&mut h, "Cerrar");
        assert!(matches!(&sent(&h)[..], [Command::Dismiss]));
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
