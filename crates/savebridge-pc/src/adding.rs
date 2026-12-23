//! The page that turns games on.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align, Button, ComboBox, Label, Layout, Modal, RichText, Stroke, Ui, vec2,
};
use savebridge_sync::Catalog;

use crate::{
    config::{Config, GameLink, Last},
    emulator::{Kind, Places, Profile, profiles, titles},
    games::emulator_title,
    library::Library,
    offers::{Offer, OfferState, offers},
    text::Lang,
    ui::{Cx, bold_title, muted, primary},
    worker::{Command, View},
};

/// The emulator can have new saves although nothing else changed.
const FRESH: Duration = Duration::from_secs(5);

#[derive(Default)]
pub struct Adding {
    choice: Option<Last>,
    marked: BTreeSet<u64>,
    by_hand: Option<ByHand>,
    seen: Option<Seen>,
}

/// Choosing which save of the emulator belongs to a game.
struct ByHand {
    title: u64,
    name: String,
    picked: Option<u64>,
}

/// What was read from the disk.
struct Seen {
    at: Instant,
    config: Config,
    catalog: Option<Arc<Catalog>>,
    library: Arc<Library>,
    choice: Option<Last>,
    places: BTreeMap<Kind, Places>,
    profiles: Vec<Profile>,
    offers: Vec<Offer>,
}

/// Users that have saves, with a name for each.
fn users(l: Lang, catalog: &Catalog) -> Vec<([u8; 16], String)> {
    let ids: BTreeSet<[u8; 16]> = catalog.saves.iter().map(|s| s.id.user).collect();
    let name = |(i, id)| {
        let user = catalog.users.iter().find(|u| u.id == id);
        let name = user.map(|u| u.name.trim()).filter(|n| !n.is_empty());
        let number = || format!("{} {}", l.pick("Usuario", "User"), i + 1);
        (id, name.map_or_else(number, Into::into))
    };
    ids.into_iter().enumerate().map(name).collect()
}

fn profile_name(l: Lang, all: &[Profile], id: &str) -> String {
    let Some(i) = all.iter().position(|p| p.id == id) else {
        return "?".into();
    };
    match &all[i].name {
        // Two can have the same one.
        Some(name) if all.iter().filter(|p| p.name.as_ref() == Some(name)).count() == 1 => {
            name.clone()
        }
        name => {
            let name = name.as_deref().unwrap_or(l.pick("Perfil", "Profile"));
            format!("{name} · {}…", &id[..4])
        }
    }
}

fn pick<T: PartialEq + Clone>(
    ui: &mut Ui,
    id: &str,
    label: &str,
    all: &[(T, String)],
    now: &mut T,
) {
    let label = ui.label(label);
    let name = all.iter().find(|a| a.0 == *now).map_or("?", |a| &a.1);
    ComboBox::from_id_salt(id)
        .width(240.0)
        .truncate()
        .selected_text(name)
        .show_ui(ui, |ui| {
            for (value, name) in all {
                ui.selectable_value(now, value.clone(), name);
            }
        })
        .response
        .labelled_by(label.id);
}

impl Adding {
    /// Reads the disk again if something changed, or after a while.
    fn look(&mut self, view: &View, appdata: Option<&Path>) -> &Seen {
        let same = |s: &Seen| {
            s.at.elapsed() < FRESH
                && s.config == view.config
                && s.catalog == view.catalog
                && s.library == view.library
                && s.choice == self.choice
        };
        if !self.seen.as_ref().is_some_and(same) {
            let places = view.config.emulators.iter();
            let places: BTreeMap<Kind, Places> = places
                .filter_map(|e| Some((e.kind, e.places(appdata).ok()?)))
                .collect();
            let choice = self.choice.as_ref();
            let there = choice.and_then(|c| places.get(&c.emulator));
            self.seen = Some(Seen {
                at: Instant::now(),
                config: view.config.clone(),
                catalog: view.catalog.clone(),
                library: view.library.clone(),
                choice: self.choice.clone(),
                profiles: there.map(profiles).unwrap_or_default(),
                offers: match (there, choice) {
                    (Some(places), Some(choice)) => offers(view, places, choice),
                    _ => Vec::new(),
                },
                places,
            });
        }
        self.seen.as_ref().expect("it was just read")
    }

    /// The first thing to show: what was used last, or the likeliest.
    fn first_choice(&mut self, view: &View, appdata: Option<&Path>, users: &[([u8; 16], String)]) {
        let seen = self.look(view, appdata);
        let known = |c: &Last| {
            let profile = seen.profiles.iter().any(|p| p.id == c.profile);
            users.iter().any(|u| u.0 == c.user)
                && seen.places.contains_key(&c.emulator)
                && (profile || seen.profiles.is_empty() && c.profile.is_empty())
        };
        if seen.choice.as_ref().is_some_and(known) {
            return;
        }
        let places = seen.places.clone();
        let wanted = self.choice.clone().or_else(|| view.config.last.clone());
        let user = wanted.as_ref().map(|w| w.user);
        let user = user.filter(|u| users.iter().any(|(id, _)| id == u));
        let emulator = wanted.as_ref().map(|w| w.emulator);
        let emulator = emulator.filter(|e| places.contains_key(e));
        let (Some(user), Some(emulator)) = (
            user.or_else(|| users.first().map(|u| u.0)),
            emulator.or_else(|| places.keys().next().copied()),
        ) else {
            self.choice = None;
            return;
        };
        let all = profiles(&places[&emulator]);
        let name = users.iter().find(|u| u.0 == user).map(|u| &u.1);
        let same = wanted.as_ref().filter(|w| w.emulator == emulator);
        let profile = same
            .and_then(|w| all.iter().find(|p| p.id == w.profile))
            .or_else(|| all.iter().find(|p| p.name.as_ref() == name))
            .or_else(|| all.first());
        let choice = Some(Last {
            user,
            emulator,
            profile: profile.map(|p| p.id.clone()).unwrap_or_default(),
        });
        if self.choice != choice {
            // They were about other saves.
            self.marked.clear();
            self.by_hand = None;
        }
        self.choice = choice;
    }

    /// Returns `true` after turning some on.
    pub fn show(&mut self, ui: &mut Ui, cx: &mut Cx) -> bool {
        let l = cx.l;
        ui.heading(l.pick("Añadir juegos", "Add games"));
        let view = cx.view;
        let Some(catalog) = &view.catalog else {
            let why = match cx.live() {
                true => l.pick(
                    "Leyendo los juegos de la Switch…",
                    "Reading the games on the Switch…",
                ),
                false => l.pick(
                    "Enciende la Switch para ver sus juegos.",
                    "Turn on the Switch to see its games.",
                ),
            };
            muted(ui, cx.p, why);
            return false;
        };
        let users = users(l, catalog);
        if users.is_empty() {
            let why = l.pick(
                "La Switch no tiene ninguna partida. Abre allí un juego una vez y vuelve aquí.",
                "The Switch has no saves. Open a game there once and come back here.",
            );
            muted(ui, cx.p, why);
            return false;
        }
        ui.ctx().request_repaint_after(FRESH);
        let appdata = cx.extra.appdata.as_deref();
        self.first_choice(view, appdata, &users);
        let Some(mut choice) = self.choice.clone() else {
            return false;
        };
        let seen = self.look(view, appdata);
        let emulators: Vec<(Kind, String)> = seen
            .places
            .keys()
            .map(|k| (*k, k.name().to_string()))
            .collect();
        let all = &seen.profiles;
        let named: Vec<(String, String)> = all
            .iter()
            .map(|p| (p.id.clone(), profile_name(l, all, &p.id)))
            .collect();
        ui.add_space(8.0);
        egui::Grid::new("whose")
            .spacing([12.0, 8.0])
            .show(ui, |ui| {
                let user = l.pick("Usuario de la Switch", "Switch user");
                pick(ui, "user", user, &users, &mut choice.user);
                ui.end_row();
                let emulator = l.pick("Emulador", "Emulator");
                pick(ui, "emulator", emulator, &emulators, &mut choice.emulator);
                ui.end_row();
                if !named.is_empty() {
                    let profile = l.pick("Perfil", "Profile");
                    pick(ui, "profile", profile, &named, &mut choice.profile);
                }
            });
        let offers = seen.offers.clone();
        if let Some(before) = self.choice.take_if(|c| *c != choice) {
            if before.user != choice.user {
                // Whoever plays there has probably the same name here.
                choice.profile.clear();
            }
            // They were about other saves.
            self.marked.clear();
            self.choice = Some(choice);
            ui.ctx().request_repaint();
            return false;
        }
        ui.add_space(10.0);
        if named.is_empty() {
            let name = choice.emulator.name();
            let why = match l {
                Lang::Es => {
                    format!("{name} todavía no tiene perfiles. Abre allí un juego una vez.")
                }
                Lang::En => format!("{name} has no profiles yet. Open a game there once."),
            };
            muted(ui, cx.p, why);
            return false;
        }
        let ready = |t: &u64| {
            let mut offers = offers.iter();
            offers.any(|o| o.title == *t && o.state == OfferState::Ready)
        };
        self.marked.retain(ready);
        let count = self.marked.len();
        let text = match (l, count) {
            (Lang::Es, 0) => "Activar juegos".to_string(),
            (Lang::Es, 1) => "Activar 1 juego".to_string(),
            (Lang::Es, n) => format!("Activar {n} juegos"),
            (Lang::En, 0) => "Turn on games".to_string(),
            (Lang::En, 1) => "Turn on 1 game".to_string(),
            (Lang::En, n) => format!("Turn on {n} games"),
        };
        let link = |title, there| GameLink {
            title,
            user: choice.user,
            emulator: choice.emulator,
            profile: choice.profile.clone(),
            emulator_title: there,
        };
        let mut new = Vec::new();
        if primary(ui, cx.p, &text, count > 0) {
            let there = |t| emulator_title(choice.emulator, t);
            new.extend(self.marked.iter().map(|t| link(*t, there(*t))));
            self.marked.clear();
        }
        // Under the button, because there can be hundreds.
        ui.add_space(8.0);
        for offer in &offers {
            self.row(ui, cx, offer, choice.emulator);
        }
        if let Some((title, there)) = self.by_hand(ui, cx, &choice) {
            new.push(link(title, there));
        }
        let done = !new.is_empty();
        if done {
            let mut games = view.config.games.clone();
            games.extend(new);
            cx.send(Command::SetGames(games));
        }
        done
    }

    fn row(&mut self, ui: &mut Ui, cx: &mut Cx, offer: &Offer, kind: Kind) {
        let l = cx.l;
        ui.separator();
        ui.horizontal(|ui| {
            let ready = offer.state == OfferState::Ready;
            let mut on = self.marked.contains(&offer.title) || offer.state == OfferState::On;
            // The name is what a screen reader says for the box.
            let check = ui.scope(|ui| {
                // Easier to see than the edges of other things.
                ui.visuals_mut().widgets.inactive.bg_stroke = Stroke::new(1.5, cx.p.muted);
                ui.add_enabled(ready, egui::Checkbox::without_text(&mut on))
            });
            let check = check.inner;
            check.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::CheckBox, ready, on, &offer.name)
            });
            if check.changed() {
                match on {
                    true => self.marked.insert(offer.title),
                    false => self.marked.remove(&offer.title),
                };
            }
            cx.icon(ui, offer.title, 40.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if offer.state == OfferState::OpenFirst {
                    let text = l.pick("Elegir a mano", "Choose by hand");
                    if ui.button(text).clicked() {
                        self.by_hand = Some(ByHand {
                            title: offer.title,
                            name: offer.name.clone(),
                            picked: None,
                        });
                    }
                }
                ui.with_layout(Layout::top_down(Align::Min), |ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    let name = Label::new(RichText::new(&offer.name).size(15.0)).truncate();
                    let name = ui.add(name.sense(egui::Sense::click()));
                    if ready && name.clicked() && !self.marked.remove(&offer.title) {
                        self.marked.insert(offer.title);
                    }
                    let detail = RichText::new(l.offer(offer, kind)).small();
                    ui.add(Label::new(detail.color(cx.p.muted)).wrap());
                });
            });
        });
    }

    /// Asks which save of the emulator is of a game whose title is different
    /// there. Returns both titles.
    fn by_hand(&mut self, ui: &mut Ui, cx: &mut Cx, choice: &Last) -> Option<(u64, u64)> {
        let l = cx.l;
        let ByHand { title, name, .. } = self.by_hand.as_ref()?;
        let (title, name) = (*title, name.clone());
        let places = self.seen.as_ref()?.places.get(&choice.emulator)?;
        // The ones with the title of a console game belong to that game.
        let catalog = cx.view.catalog.as_ref()?;
        let taken = |t: &u64| {
            let of = |other| other == *t || emulator_title(choice.emulator, other) == *t;
            let used = |g: &GameLink| g.emulator == choice.emulator && g.emulator_title == *t;
            catalog.saves.iter().any(|s| of(s.id.title)) || cx.view.config.games.iter().any(used)
        };
        let mut free = titles(places, &choice.profile);
        free.retain(|t| !taken(t));
        let emulator = choice.emulator.name();
        let by_hand = self.by_hand.as_mut()?;
        let frame = egui::Frame::window(ui.style()).inner_margin(20.0);
        let modal = Modal::new(egui::Id::unique("by hand")).frame(frame);
        let shown = modal.show(ui.ctx(), |ui| {
            ui.set_width(440.0);
            bold_title(ui, &match l {
                Lang::Es => format!("¿Qué partida de {emulator} es de «{name}»?"),
                Lang::En => format!("Which {emulator} save belongs to “{name}”?"),
            });
            if free.is_empty() {
                muted(ui, cx.p, match l {
                    Lang::Es => format!("En ese perfil no queda ninguna partida sin dueño. Abre el juego una vez en {emulator}."),
                    Lang::En => format!("There are no other saves in that profile. Open the game once in {emulator}."),
                });
            } else {
                ui.add(Label::new(l.pick(
                    "Hazlo solo si el juego tiene otro identificador en el emulador. Si unes dos juegos distintos, la partida de uno sustituirá a la del otro y no funcionará. La anterior se guarda.",
                    "Do this only if the game has another ID in the emulator. If you join two different games, the save of one will replace the other's and will not work. The earlier one is kept.",
                )).wrap());
                ui.add_space(6.0);
            }
            egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                for t in &free {
                    ui.radio_value(&mut by_hand.picked, Some(*t), cx.view.library.name(*t));
                }
            });
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                let no = ui.button(l.pick("Cancelar", "Cancel")).clicked();
                let ready = by_hand.picked.is_some();
                (primary(ui, cx.p, l.pick("Unir", "Join"), ready), no)
            })
            .inner
        });
        let picked = by_hand.picked;
        let (yes, no) = shown.inner;
        if yes || no || shown.should_close() {
            self.by_hand = None;
        }
        picked.filter(|_| yes).map(|there| (title, there))
    }
}

/// Where the program or the data of each emulator is.
pub fn choose_emulator(ui: &mut Ui, cx: &mut Cx) {
    let l = cx.l;
    ui.heading(l.pick("¿Qué emulador usas?", "Which emulator do you use?"));
    muted(
        ui,
        cx.p,
        l.pick(
            "Elige la carpeta donde está su programa. SaveBridge solo usa las partidas de los juegos que actives.",
            "Choose the folder with its program. SaveBridge only uses the saves of the games you turn on.",
        ),
    );
    ui.add_space(12.0);
    for kind in Kind::ALL {
        let button = Button::new(l.choose_folder(kind)).min_size(vec2(240.0, 36.0));
        if ui.add(button).clicked() {
            cx.pick_emulator(kind);
        }
        if let Some(problem) = cx.problem(kind) {
            muted(ui, cx.p, l.problem(kind, problem));
        }
        ui.add_space(4.0);
    }
}
