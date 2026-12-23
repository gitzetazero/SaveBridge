//! The window. It shows a [`View`] and returns what the user asks for.

use std::net::IpAddr;

use eframe::egui::{
    self, Align, Button, CentralPanel, Color32, ComboBox, Frame, Label, Layout, Margin, Modal,
    Panel, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, vec2,
};
use savebridge_link::SaveId;
use savebridge_sync::{GAMES, Side};

use crate::{
    config::GameLink,
    fritchii::Profile,
    text::Lang,
    theme::{Palette, bold, palette},
    worker::{Command, GameView, Message, Phase, Status, VersionView, View},
};

#[derive(Debug, Clone)]
pub enum Action {
    Send(Command),
    PickEmulator,
    Autostart(bool),
}

/// What the window needs besides the worker's view.
#[derive(Debug, Clone, Default)]
pub struct Extra {
    pub profiles: Vec<Profile>,
    pub autostart: bool,
    /// The simulated console's code, in the demo.
    pub demo: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Game,
    Add,
    Settings,
}

#[derive(Debug, Clone)]
enum Confirm {
    Restore(SaveId, VersionView),
    Forget,
    Remove(SaveId, &'static str),
}

pub struct Screen {
    lang: Lang,
    page: Page,
    selected: usize,
    code: String,
    /// The message about a new link was already there.
    paired: bool,
    address: String,
    show_address: bool,
    save: usize,
    profile: usize,
    confirm: Option<Confirm>,
}

struct Cx<'a> {
    l: Lang,
    p: &'static Palette,
    view: &'a View,
    extra: &'a Extra,
    out: Vec<Action>,
}

impl Cx<'_> {
    fn send(&mut self, c: Command) {
        self.out.push(Action::Send(c));
    }

    fn live(&self) -> bool {
        self.view.phase.is_live()
    }

    /// Saves on the console that are not synchronized yet.
    fn addable(&self) -> Vec<SaveId> {
        let on = |id: &SaveId| self.view.config.games.iter().any(|g| g.title == id.title);
        let all = self.view.available.iter().copied();
        all.filter(|id| !on(id)).collect()
    }
}

fn game_name(title: u64) -> &'static str {
    GAMES
        .iter()
        .find(|g| g.switch_title == title)
        .map_or("?", |g| g.name)
}

fn primary(ui: &mut Ui, p: &Palette, text: &str, on: bool) -> bool {
    let label = RichText::new(text).color(p.on_accent).family(bold());
    let button = Button::new(label)
        .fill(p.accent)
        .stroke(Stroke::new(1.0, p.accent));
    let r = ui.add_enabled(on, button);
    if r.has_focus() {
        let edge = Stroke::new(2.0, p.text);
        ui.painter()
            .rect_stroke(r.rect.expand(2.0), 8.0, edge, egui::StrokeKind::Outside);
    }
    r.clicked()
}

fn muted(ui: &mut Ui, p: &Palette, text: impl Into<String>) {
    ui.add(Label::new(RichText::new(text).color(p.muted)).wrap());
}

fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(16.0).family(bold()));
}

fn dot(ui: &mut Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
    ui.painter().circle_filled(rect.center(), 4.5, color);
}

impl Screen {
    pub fn new(lang: Lang) -> Screen {
        Screen {
            lang,
            page: Page::Game,
            selected: 0,
            code: String::new(),
            paired: false,
            address: String::new(),
            show_address: false,
            save: 0,
            profile: 0,
            confirm: None,
        }
    }

    pub fn show(&mut self, ui: &mut Ui, view: &View, extra: &Extra) -> Vec<Action> {
        let mut cx = Cx {
            l: self.lang,
            p: palette(ui.visuals().dark_mode),
            view,
            extra,
            out: Vec::new(),
        };
        let paired = matches!(view.message, Some(Message::Paired(_)));
        if paired && !self.paired {
            self.code.clear();
        }
        self.paired = paired;
        self.selected = self.selected.min(view.games.len().saturating_sub(1));
        let side = Frame::new()
            .fill(cx.p.side)
            .inner_margin(Margin::symmetric(12, 14));
        Panel::left("games")
            .exact_size(270.0)
            .resizable(false)
            .frame(side)
            .show(ui, |ui| self.side(ui, &mut cx));
        let body = Frame::new()
            .fill(cx.p.window)
            .inner_margin(Margin::symmetric(28, 20));
        CentralPanel::default().frame(body).show(ui, |ui| {
            ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                self.banner(ui, &mut cx);
                self.body(ui, &mut cx);
            });
        });
        self.confirm(ui, &mut cx);
        cx.out
    }

    fn side(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let l = cx.l;
        Panel::bottom("state")
            .resizable(false)
            .frame(Frame::new())
            .show(ui, |ui| {
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    dot(ui, if cx.live() { cx.p.accent } else { cx.p.muted });
                    ui.label(l.phase(cx.view.phase));
                });
                let check = Button::new(l.pick("Comprobar ahora", "Check now"));
                let idle = !cx.view.phase.is_checking();
                if cx.view.config.console.is_some() && ui.add_enabled(idle, check).clicked() {
                    cx.send(Command::Check);
                }
                let settings = l.pick("Ajustes", "Settings");
                if self.entry(ui, cx, settings, None, self.page == Page::Settings) {
                    self.page = Page::Settings;
                }
            });
        ScrollArea::vertical().show(ui, |ui| {
            for (i, g) in cx.view.games.iter().enumerate() {
                let on = self.page == Page::Game && self.selected == i;
                let asks = matches!(g.status, Status::Ask { .. });
                let color = if asks { cx.p.amber } else { cx.p.muted };
                let status = l.short_status(&g.status, cx.live());
                if self.entry(ui, cx, g.name, Some((status, color)), on) {
                    (self.page, self.selected) = (Page::Game, i);
                }
            }
            // While something is missing, its page is the only one.
            let setup = cx.view.config.console.is_none() || cx.view.config.emulator.is_none();
            let (name, page) = match cx.view.games.is_empty() {
                true if setup => (l.pick("Empezar", "Get started"), Page::Game),
                true => (l.pick("Añadir juego", "Add game"), Page::Game),
                false => (l.pick("Añadir juego", "Add game"), Page::Add),
            };
            let wanted = cx.view.games.is_empty() || !cx.addable().is_empty();
            if wanted && self.entry(ui, cx, name, None, self.page == page) {
                self.page = page;
            }
        });
    }

    fn entry(
        &self,
        ui: &mut Ui,
        cx: &Cx,
        name: &str,
        status: Option<(&str, Color32)>,
        on: bool,
    ) -> bool {
        let mut text = egui::text::LayoutJob::default();
        let font = |size| egui::FontId::proportional(size);
        let part = |size, color| egui::TextFormat::simple(font(size), color);
        text.append(name, 0.0, part(15.0, cx.p.text));
        if let Some((status, color)) = status {
            text.append("\n", 0.0, part(13.0, color));
            text.append(status, 0.0, part(13.0, color));
        }
        let fill = match on {
            true => cx.p.accent.gamma_multiply(0.16),
            false => Color32::TRANSPARENT,
        };
        let width = ui.available_width();
        let button = Button::selectable(on, text)
            .fill(fill)
            .min_size(vec2(width, 40.0));
        ui.add(button).clicked()
    }

    fn banner(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if let Some(code) = &cx.extra.demo {
            let what = cx.l.pick(
                "Demostración: la Switch y las partidas son simuladas.",
                "Demo: the Switch and the saves are simulated.",
            );
            let code = match cx.view.phase {
                Phase::Unpaired => format!(" {} {code}", cx.l.pick("Código:", "Code:")),
                _ => String::new(),
            };
            muted(ui, cx.p, format!("{what}{code}"));
            ui.add_space(8.0);
        }
        let Some(message) = &cx.view.message else {
            return;
        };
        let text = cx.l.message(message);
        let frame = Frame::new()
            .stroke(Stroke::new(1.0, cx.p.line))
            .corner_radius(8.0)
            .fill(cx.p.side)
            .inner_margin(Margin::symmetric(14, 8));
        frame.show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(text);
                if ui.button(cx.l.pick("Cerrar", "Close")).clicked() {
                    cx.send(Command::Dismiss);
                }
            });
        });
        ui.add_space(14.0);
    }

    fn body(&mut self, ui: &mut Ui, cx: &mut Cx) {
        if self.page == Page::Settings {
            return self.settings(ui, cx);
        }
        if cx.view.config.console.is_none() {
            return self.pairing(ui, cx);
        }
        if cx.view.config.emulator.is_none() {
            return self.emulator(ui, cx);
        }
        let view = cx.view;
        match view.games.get(self.selected) {
            Some(game) if self.page == Page::Game => self.game(ui, cx, game),
            _ => self.add(ui, cx),
        }
    }

    fn pairing(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let l = cx.l;
        ui.heading(l.pick(
            "Vincula tu Switch para empezar",
            "Link your Switch to begin",
        ));
        muted(
            ui,
            cx.p,
            l.pick(
                "Abre SaveBridge en la Switch y elige «PC». Escribe aquí el código que aparece. Caduca a los dos minutos.",
                "Open SaveBridge on the Switch and choose “PC”. Type the code it shows here. It expires in two minutes.",
            ),
        );
        ui.add_space(12.0);
        let name = ui.label(l.pick("Código de la Switch", "Code from the Switch"));
        let field = TextEdit::singleline(&mut self.code)
            .hint_text("XXXX-XXXX-XXXX-XXXX")
            .font(egui::TextStyle::Monospace)
            .margin(Margin::symmetric(12, 9))
            .char_limit(32)
            .desired_width(290.0);
        let field = ui.add(field).labelled_by(name.id);
        let mut address = Ok(None);
        if self.show_address {
            ui.add_space(4.0);
            let name = ui.label(l.pick(
                "Dirección IP de la Switch (Configuración > Internet)",
                "IP address of the Switch (System Settings > Internet)",
            ));
            let field = TextEdit::singleline(&mut self.address)
                .margin(Margin::symmetric(12, 9))
                .desired_width(290.0);
            ui.add(field).labelled_by(name.id);
            let typed = self.address.trim();
            if !typed.is_empty() {
                address = typed.parse::<IpAddr>().map(Some);
            }
            if address.is_err() {
                muted(
                    ui,
                    cx.p,
                    l.pick(
                        "La dirección son cuatro números separados por puntos.",
                        "The address is four numbers separated by dots.",
                    ),
                );
            }
        }
        ui.add_space(8.0);
        let ready = !self.code.trim().is_empty() && address.is_ok();
        let ready = ready && cx.view.phase == Phase::Unpaired;
        ui.horizontal(|ui| {
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if primary(ui, cx.p, l.pick("Vincular", "Link"), ready) || (enter && ready) {
                cx.send(Command::Pair {
                    code: self.code.clone(),
                    address: address.ok().flatten(),
                });
            }
            let other = l.pick("No la encuentra", "It is not found");
            if !self.show_address && ui.button(other).clicked() {
                self.show_address = true;
            }
        });
    }

    fn emulator(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let l = cx.l;
        ui.heading(l.pick("¿Dónde está Fritchii?", "Where is Fritchii?"));
        muted(
            ui,
            cx.p,
            l.pick(
                "Elige la carpeta que contiene fritchii.exe. SaveBridge solo usa las partidas de los juegos que actives.",
                "Choose the folder with fritchii.exe. SaveBridge only uses the saves of the games you turn on.",
            ),
        );
        ui.add_space(12.0);
        if primary(ui, cx.p, l.pick("Elegir carpeta", "Choose folder"), true) {
            cx.out.push(Action::PickEmulator);
        }
    }

    fn add(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let l = cx.l;
        ui.heading(l.pick("Añade un juego", "Add a game"));
        let saves = cx.addable();
        if saves.is_empty() {
            let why = match cx.live() {
                true => l.pick(
                    "La Switch no tiene ninguna partida de un juego compatible. Abre el juego allí una vez y actívalo en SaveBridge.",
                    "The Switch has no save of a supported game. Open the game there once and turn it on in SaveBridge.",
                ),
                false => l.pick(
                    "Enciende la Switch para ver sus juegos.",
                    "Turn on the Switch to see its games.",
                ),
            };
            return muted(ui, cx.p, why);
        }
        let profiles = &cx.extra.profiles;
        if profiles.is_empty() {
            let why = l.pick(
                "Fritchii todavía no tiene ningún perfil con partidas. Abre un juego allí una vez.",
                "Fritchii has no profile with saves yet. Open a game there once.",
            );
            return muted(ui, cx.p, why);
        }
        muted(
            ui,
            cx.p,
            l.pick(
                "Elige qué partida de la Switch corresponde a qué perfil de Fritchii.",
                "Choose which Switch save goes with which Fritchii profile.",
            ),
        );
        ui.add_space(12.0);
        self.save = self.save.min(saves.len() - 1);
        self.profile = self.profile.min(profiles.len() - 1);
        let mut users: Vec<[u8; 16]> = cx.view.available.iter().map(|s| s.user).collect();
        users.sort_unstable();
        users.dedup();
        let save_name = |s: &SaveId| {
            let name = game_name(s.title);
            let user = users.iter().position(|u| *u == s.user).unwrap_or(0) + 1;
            match users.len() {
                1 => name.to_string(),
                _ => format!("{name} · {} {user}", l.pick("usuario", "user")),
            }
        };
        let title = saves[self.save].title;
        let profile_name = |i: usize| {
            let p = &profiles[i];
            let has = match p.games.contains(&title) {
                true => l.pick("con partida", "with a save"),
                false => l.pick("sin partida", "without a save"),
            };
            let start = &p.id[..4];
            format!(
                "{} {} · {start}… · {has}",
                l.pick("Perfil", "Profile"),
                i + 1
            )
        };
        let label = ui.label(l.pick("Partida de la Switch", "Switch save"));
        ComboBox::from_id_salt("save")
            .width(360.0)
            .selected_text(save_name(&saves[self.save]))
            .show_ui(ui, |ui| {
                for (i, s) in saves.iter().enumerate() {
                    ui.selectable_value(&mut self.save, i, save_name(s));
                }
            })
            .response
            .labelled_by(label.id);
        let label = ui.label(l.pick("Perfil de Fritchii", "Fritchii profile"));
        ComboBox::from_id_salt("profile")
            .width(360.0)
            .selected_text(profile_name(self.profile))
            .show_ui(ui, |ui| {
                for i in 0..profiles.len() {
                    ui.selectable_value(&mut self.profile, i, profile_name(i));
                }
            })
            .response
            .labelled_by(label.id);
        ui.add_space(8.0);
        if primary(ui, cx.p, l.pick("Activar", "Turn on"), true) {
            let mut games = cx.view.config.games.clone();
            games.push(GameLink {
                title,
                user: saves[self.save].user,
                profile: profiles[self.profile].id.clone(),
            });
            self.selected = games.len() - 1;
            self.page = Page::Game;
            cx.send(Command::SetGames(games));
        }
    }

    fn game(&mut self, ui: &mut Ui, cx: &mut Cx, game: &GameView) {
        let l = cx.l;
        ui.heading(game.name);
        muted(ui, cx.p, l.status(game, cx.live()));
        if let Status::Ask {
            choice_for: (switch, pc),
            pc_at,
            switch_at,
        } = &game.status
        {
            ui.add_space(12.0);
            let when = |at: &Option<i64>, es, en| match at {
                Some(at) => format!("{} {}", l.pick(es, en), l.date_inside(*at)),
                None => l.pick("Sin fecha", "No date").into(),
            };
            let sides = [
                (
                    "Switch",
                    choice_label(l, Side::Switch),
                    when(switch_at, "Leída por el PC:", "Read by the PC:"),
                    switch,
                ),
                (
                    "PC",
                    choice_label(l, Side::Pc),
                    when(pc_at, "Guardada:", "Saved:"),
                    pc,
                ),
            ];
            ui.columns(2, |columns| {
                for (ui, (name, button, date, choice)) in columns.iter_mut().zip(sides) {
                    let frame = Frame::new()
                        .stroke(Stroke::new(1.0, cx.p.amber))
                        .corner_radius(8.0)
                        .inner_margin(16.0);
                    frame.show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        title(ui, name);
                        ui.label(date);
                        ui.add_space(6.0);
                        if ui.button(button).clicked() {
                            let choice = *choice;
                            cx.send(Command::Choose {
                                id: game.id,
                                choice,
                            });
                        }
                    });
                }
            });
            muted(
                ui,
                cx.p,
                l.pick(
                    "Las fechas orientan, pero dependen del reloj de este PC y no dicen cuál tiene más progreso.",
                    "The dates are a hint. They depend on this PC's clock and do not tell which save has more progress.",
                ),
            );
        } else if let Some((to, at)) = game.moved {
            muted(ui, cx.p, l.moved(to, at));
        }
        ui.add_space(22.0);
        title(ui, l.pick("Versiones guardadas", "Saved versions"));
        if game.versions.is_empty() {
            muted(
                ui,
                cx.p,
                l.pick(
                    "Cuando se sustituya una partida, la anterior aparecerá aquí.",
                    "When a save is replaced, the earlier one will appear here.",
                ),
            );
        }
        if !game.versions.is_empty() {
            let text = l.pick(
                "La fecha es el momento en que se sustituyó cada una.",
                "The date is when each one was replaced.",
            );
            muted(ui, cx.p, text);
        }
        for v in &game.versions {
            ui.separator();
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let at = v.at.map(|at| l.date(at));
                    ui.label(at.unwrap_or_else(|| l.pick("Sin fecha", "No date").into()));
                    let side = l.side(v.side);
                    let detail = match v.discarded {
                        true => format!("{side} · {}", l.pick("descartada", "discarded")),
                        false => side.to_string(),
                    };
                    ui.label(RichText::new(detail).small().color(cx.p.muted));
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(l.pick("Recuperar", "Restore")).clicked() {
                        self.confirm = Some(Confirm::Restore(game.id, v.clone()));
                    }
                });
            });
        }
    }

    fn settings(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let l = cx.l;
        ui.heading(l.pick("Ajustes", "Settings"));
        ui.add_space(8.0);
        let mut on = cx.extra.autostart;
        let text = l.pick("Iniciar con Windows", "Start with Windows");
        if ui.checkbox(&mut on, text).changed() {
            cx.out.push(Action::Autostart(on));
        }
        let mut on = cx.view.config.notify;
        let text = l.pick(
            "Avisar cuando una partida se copia o hay que elegir",
            "Notify when a save is copied or there is a choice to make",
        );
        if ui.checkbox(&mut on, text).changed() {
            cx.send(Command::SetNotify(on));
        }
        ui.add_space(16.0);
        title(ui, "Fritchii");
        match &cx.view.config.emulator {
            Some(folder) => muted(ui, cx.p, folder.display().to_string()),
            None => muted(ui, cx.p, l.pick("Sin elegir", "Not chosen")),
        }
        let text = l.pick("Cambiar carpeta", "Change folder");
        if ui.button(text).clicked() {
            cx.out.push(Action::PickEmulator);
        }
        ui.add_space(16.0);
        title(ui, l.pick("Switch vinculada", "Linked Switch"));
        match &cx.view.config.console {
            None => muted(ui, cx.p, l.pick("Ninguna", "None")),
            Some(console) => {
                muted(ui, cx.p, &console.name);
                if ui.button(l.pick("Desvincular", "Unlink")).clicked() {
                    self.confirm = Some(Confirm::Forget);
                }
            }
        }
        if !cx.view.games.is_empty() {
            ui.add_space(16.0);
            title(ui, l.pick("Juegos activados", "Games turned on"));
        }
        for g in &cx.view.games {
            ui.horizontal(|ui| {
                ui.label(g.name);
                if ui.button(l.pick("Desactivar", "Turn off")).clicked() {
                    self.confirm = Some(Confirm::Remove(g.id, g.name));
                }
            });
        }
        ui.add_space(16.0);
        muted(ui, cx.p, concat!("SaveBridge ", env!("CARGO_PKG_VERSION")));
    }

    fn confirm(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let Some(confirm) = self.confirm.clone() else {
            return;
        };
        let l = cx.l;
        let (heading, text, yes) = match &confirm {
            Confirm::Restore(_, v) => {
                let when = v.at.map(|at| l.date(at)).unwrap_or_default();
                let side = l.side(v.side);
                let text = match l {
                    Lang::Es => format!(
                        "La versión «{when} ({side})» sustituirá la partida actual del PC, y después la de la Switch. La partida actual se guarda antes."
                    ),
                    Lang::En => format!(
                        "The version “{when} ({side})” will replace the current save on the PC, and then the one on the Switch. The current save is kept first."
                    ),
                };
                let heading = l.pick("¿Recuperar esta versión?", "Restore this version?");
                (heading, text, l.pick("Recuperar", "Restore"))
            }
            Confirm::Forget => (
                l.pick("¿Desvincular la Switch?", "Unlink the Switch?"),
                l.pick(
                    "Dejará de sincronizarse hasta que la vincules otra vez. Tus partidas y sus versiones se quedan donde están.",
                    "It will not sync until you link it again. Your saves and their versions stay where they are.",
                )
                .to_string(),
                l.pick("Desvincular", "Unlink"),
            ),
            Confirm::Remove(_, name) => (
                l.pick("¿Desactivar este juego?", "Turn off this game?"),
                match l {
                    Lang::Es => format!("{name} dejará de sincronizarse. Sus partidas y versiones se quedan donde están."),
                    Lang::En => format!("{name} will not sync any more. Its saves and versions stay where they are."),
                },
                l.pick("Desactivar", "Turn off"),
            ),
        };
        let frame = Frame::window(ui.style()).inner_margin(20.0);
        let modal = Modal::new(egui::Id::unique("confirm")).frame(frame);
        let shown = modal.show(ui.ctx(), |ui| {
            ui.set_width(400.0);
            ui.label(RichText::new(heading).size(19.0).family(bold()));
            ui.add(Label::new(text).wrap());
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let no = ui.button(l.pick("Cancelar", "Cancel")).clicked();
                (primary(ui, cx.p, yes, true), no)
            })
            .inner
        });
        let (yes, no) = shown.inner;
        if yes {
            match confirm {
                Confirm::Restore(id, v) => cx.send(Command::Restore {
                    id,
                    version: v.path,
                }),
                Confirm::Forget => cx.send(Command::Forget),
                Confirm::Remove(id, _) => {
                    let mut games = cx.view.config.games.clone();
                    games.retain(|g| (g.title, g.user) != (id.title, id.user));
                    cx.send(Command::SetGames(games));
                }
            }
        }
        if yes || no || shown.should_close() {
            self.confirm = None;
        }
    }

    /// Opens the game that needs an answer, if there is one.
    pub fn go_to_question(&mut self, view: &View) {
        let asks = |g: &GameView| matches!(g.status, Status::Ask { .. });
        if let Some(i) = view.games.iter().position(asks) {
            (self.page, self.selected) = (Page::Game, i);
        }
    }
}

/// The state in a few words, for the tray icon.
pub fn tooltip(l: Lang, view: &View) -> String {
    let asks = |g: &&GameView| matches!(g.status, Status::Ask { .. });
    match view.games.iter().find(asks) {
        Some(g) => format!(
            "SaveBridge\n{}: {}",
            g.name,
            l.short_status(&g.status, true)
        ),
        None => format!("SaveBridge\n{}", l.phase(view.phase)),
    }
}

fn choice_label(l: Lang, side: Side) -> &'static str {
    match side {
        Side::Switch => l.pick("Usar la de Switch", "Use the Switch save"),
        Side::Pc => l.pick("Usar la del PC", "Use the PC save"),
    }
}
