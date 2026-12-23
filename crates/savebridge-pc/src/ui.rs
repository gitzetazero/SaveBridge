//! The window. It shows a [`View`] and returns what the user asks for.

use std::{
    collections::HashMap,
    net::IpAddr,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use eframe::egui::{
    self, Align, Button, CentralPanel, Color32, ColorImage, Frame, Label, Layout, Margin, Modal,
    Panel, RichText, ScrollArea, Sense, Stroke, TextEdit, TextureHandle, TextureOptions, Ui, vec2,
};
use savebridge_link::SaveId;
use savebridge_sync::Side;
use zune_jpeg::{
    JpegDecoder,
    zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions},
};

use crate::{
    adding::{Adding, choose_emulator},
    emulator::{Emulator, Kind, Problem},
    library::Library,
    text::Lang,
    theme::{Palette, bold, palette},
    worker::{Command, GameView, Message, Phase, Status, VersionView, View},
};

#[derive(Debug, Clone)]
pub enum Action {
    Send(Command),
    PickEmulator(Kind),
    Autostart(bool),
}

/// What the window needs besides the worker's view.
#[derive(Debug, Clone, Default)]
pub struct Extra {
    /// `%APPDATA%`, where some emulators keep their data.
    pub appdata: Option<PathBuf>,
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
    Remove(SaveId, String),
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
    adding: Adding,
    /// The page that adds games was already in sight.
    browsed: bool,
    icons: Icons,
    emulators: Option<Emulators>,
    confirm: Option<Confirm>,
}

/// If the emulators can be used. It is not asked to the disk in each frame.
struct Emulators {
    at: Instant,
    all: Vec<Emulator>,
    problems: Vec<(Kind, Problem)>,
}

/// Pictures that were already read. `None` if there was a problem.
type Icons = HashMap<PathBuf, Option<TextureHandle>>;

pub(crate) struct Cx<'a> {
    pub l: Lang,
    pub p: &'static Palette,
    pub view: &'a View,
    pub extra: &'a Extra,
    problems: Vec<(Kind, Problem)>,
    icons: Icons,
    /// Only one for each frame, because reading takes a while.
    may_read: bool,
    out: Vec<Action>,
}

impl Cx<'_> {
    pub fn send(&mut self, c: Command) {
        self.out.push(Action::Send(c));
    }

    pub fn live(&self) -> bool {
        self.view.phase.is_live()
    }

    pub fn pick_emulator(&mut self, kind: Kind) {
        self.out.push(Action::PickEmulator(kind));
    }

    /// Why an emulator that was chosen cannot be used.
    pub fn problem(&self, kind: Kind) -> Option<Problem> {
        let mut problems = self.problems.iter();
        problems.find(|p| p.0 == kind).map(|p| p.1)
    }

    /// True if there is an emulator to use.
    fn has_emulator(&self) -> bool {
        let known = |k: &Kind| self.view.config.emulator(*k).is_some();
        let mut known = Kind::ALL.into_iter().filter(known);
        known.any(|k| self.problem(k).is_none())
    }

    /// The picture of a game, or an empty space.
    pub fn icon(&mut self, ui: &mut Ui, title: u64, size: f32) {
        let (rect, _) = ui.allocate_exact_size(vec2(size, size), Sense::hover());
        let texture = self.texture(ui, &self.view.library, title);
        match texture {
            Some(texture) => egui::Image::new((texture, rect.size()))
                .corner_radius(5.0)
                .paint_at(ui, rect),
            None => {
                ui.painter().rect_filled(rect, 5.0, self.p.line);
            }
        }
    }

    fn texture(&mut self, ui: &Ui, library: &Library, title: u64) -> Option<egui::TextureId> {
        let path = library.icon(title)?;
        if !self.icons.contains_key(&path) {
            if !std::mem::take(&mut self.may_read) {
                ui.ctx().request_repaint();
                return None;
            }
            let load = |image| {
                let name = format!("{title:016X}");
                ui.ctx().load_texture(name, image, TextureOptions::LINEAR)
            };
            let texture = read_icon(&path).map(load);
            self.icons.insert(path.clone(), texture);
        }
        self.icons[&path].as_ref().map(TextureHandle::id)
    }
}

/// A smaller copy of a picture, enough for the sizes in the window.
fn read_icon(path: &Path) -> Option<ColorImage> {
    const SIDE: usize = 128;
    let data = std::fs::read(path).ok()?;
    let options = DecoderOptions::default()
        .set_max_width(1024)
        .set_max_height(1024)
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(&data[..]), options);
    let rgb = decoder.decode().ok()?;
    let (width, height) = decoder.dimensions()?;
    if width == 0 || height == 0 || rgb.len() != width * height * 3 {
        return None;
    }
    let step = (width.min(height) / SIDE).max(1);
    let (w, h) = (width / step, height / step);
    let mut small = Vec::with_capacity(w * h * 3);
    for y in 0..h {
        for x in 0..w {
            for c in 0..3 {
                let at = |i| ((y * step + i / step) * width + x * step + i % step) * 3 + c;
                let sum: usize = (0..step * step).map(|i| usize::from(rgb[at(i)])).sum();
                small.push((sum / (step * step)) as u8);
            }
        }
    }
    Some(ColorImage::from_rgb([w, h], &small))
}

pub(crate) fn primary(ui: &mut Ui, p: &Palette, text: &str, on: bool) -> bool {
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

pub(crate) fn muted(ui: &mut Ui, p: &Palette, text: impl Into<String>) {
    ui.add(Label::new(RichText::new(text).color(p.muted)).wrap());
}

pub(crate) fn bold_title(ui: &mut Ui, text: &str) {
    ui.add(Label::new(RichText::new(text).size(19.0).family(bold())).wrap());
}

fn title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).size(16.0).family(bold()));
}

/// `text`, or as much of it as fits in one line.
fn shorten(ui: &Ui, text: &str, font: egui::FontId, width: f32) -> String {
    let fits = |s: &str| {
        let line = ui
            .painter()
            .layout_no_wrap(s.into(), font.clone(), Color32::WHITE);
        line.size().x <= width
    };
    if fits(text) {
        return text.into();
    }
    let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let cut = |i: usize| format!("{}…", text[..ends[i]].trim_end());
    let count = (0..ends.len()).collect::<Vec<_>>();
    let count = count.partition_point(|i| fits(&cut(*i)));
    cut(count.saturating_sub(1))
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
            adding: Adding::default(),
            browsed: false,
            icons: Icons::new(),
            emulators: None,
            confirm: None,
        }
    }

    pub fn show(&mut self, ui: &mut Ui, view: &View, extra: &Extra) -> Vec<Action> {
        let mut cx = Cx {
            l: self.lang,
            p: palette(ui.visuals().dark_mode),
            view,
            extra,
            problems: self.problems(view, extra),
            icons: std::mem::take(&mut self.icons),
            may_read: true,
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
        self.icons = cx.icons;
        cx.out
    }

    fn problems(&mut self, view: &View, extra: &Extra) -> Vec<(Kind, Problem)> {
        let all = &view.config.emulators;
        let fresh = |e: &Emulators| e.at.elapsed() < Duration::from_secs(3) && e.all == *all;
        if !self.emulators.as_ref().is_some_and(fresh) {
            let problem = |e: &Emulator| {
                let places = e.places(extra.appdata.as_deref());
                Some((e.kind, places.err()?))
            };
            self.emulators = Some(Emulators {
                at: Instant::now(),
                all: all.clone(),
                problems: all.iter().filter_map(problem).collect(),
            });
        }
        let known = self.emulators.as_ref().map(|e| e.problems.clone());
        known.unwrap_or_default()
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
                if self.entry(ui, cx, None, settings, None, self.page == Page::Settings) {
                    self.page = Page::Settings;
                }
            });
        ScrollArea::vertical().show(ui, |ui| {
            for (i, g) in cx.view.games.iter().enumerate() {
                let on = self.page == Page::Game && self.selected == i;
                let asks = matches!(g.status, Status::Ask { .. });
                let color = if asks { cx.p.amber } else { cx.p.muted };
                let status = l.short_status(&g.status, cx.live());
                if self.entry(ui, cx, Some(g.id.title), &g.name, Some((status, color)), on) {
                    (self.page, self.selected) = (Page::Game, i);
                }
            }
            // While something is missing, its page is the only one.
            let setup = cx.view.config.console.is_none() || !cx.has_emulator();
            let (name, page) = match cx.view.games.is_empty() {
                true if setup => (l.pick("Empezar", "Get started"), Page::Game),
                true => (l.pick("Añadir juegos", "Add games"), Page::Game),
                false => (l.pick("Añadir juegos", "Add games"), Page::Add),
            };
            if self.entry(ui, cx, None, name, None, self.page == page) {
                self.page = page;
            }
        });
    }

    fn entry(
        &self,
        ui: &mut Ui,
        cx: &mut Cx,
        game: Option<u64>,
        name: &str,
        status: Option<(&str, Color32)>,
        on: bool,
    ) -> bool {
        let mut text = egui::text::LayoutJob::default();
        let font = |size| egui::FontId::proportional(size);
        let part = |size, color| egui::TextFormat::simple(font(size), color);
        // The status has its own line, so only the name is cut.
        let icon = if game.is_some() { 40.0 } else { 0.0 };
        let name = shorten(ui, name, font(15.0), ui.available_width() - 32.0 - icon);
        text.append(&name, 0.0, part(15.0, cx.p.text));
        if let Some((status, color)) = status {
            text.append("\n", 0.0, part(13.0, color));
            text.append(status, 0.0, part(13.0, color));
        }
        let fill = match on {
            true => cx.p.accent.gamma_multiply(0.16),
            false => Color32::TRANSPARENT,
        };
        let width = ui.available_width();
        let size = vec2(32.0, 32.0);
        let icon = game.and_then(|t| cx.texture(ui, &cx.view.library, t));
        let button = match icon {
            Some(icon) => {
                let icon = egui::Image::new((icon, size)).corner_radius(4.0);
                Button::selectable(on, (icon, text))
            }
            None => Button::selectable(on, text),
        };
        let button = button.fill(fill).min_size(vec2(width, 40.0));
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
        if let Some(message) = &cx.view.message {
            self.note(ui, cx, &cx.l.message(message), Command::Dismiss);
        }
        if cx.view.set_aside {
            self.note(ui, cx, cx.l.set_aside(), Command::DismissSetAside);
        }
        if cx.view.phase == Phase::Outdated {
            ui.add(Label::new(cx.l.outdated()).wrap());
            ui.add_space(14.0);
        }
    }

    fn note(&self, ui: &mut Ui, cx: &mut Cx, text: &str, close: Command) {
        let frame = Frame::new()
            .stroke(Stroke::new(1.0, cx.p.line))
            .corner_radius(8.0)
            .fill(cx.p.side)
            .inner_margin(Margin::symmetric(14, 8));
        frame.show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(text);
                if ui.button(cx.l.pick("Cerrar", "Close")).clicked() {
                    cx.send(close);
                }
            });
        });
        ui.add_space(14.0);
    }

    fn body(&mut self, ui: &mut Ui, cx: &mut Cx) {
        let mut adding = false;
        if self.page == Page::Settings {
            self.browsed = false;
            return self.settings(ui, cx);
        }
        if cx.view.config.console.is_none() {
            self.browsed = false;
            return self.pairing(ui, cx);
        }
        let view = cx.view;
        match view.games.get(self.selected) {
            Some(game) if self.page == Page::Game => self.game(ui, cx, game),
            _ if !cx.has_emulator() => choose_emulator(ui, cx),
            _ => {
                adding = true;
                if !self.browsed {
                    cx.send(Command::Browse);
                }
                let first = cx.view.config.games.len();
                if self.adding.show(ui, cx) {
                    (self.page, self.selected) = (Page::Game, first);
                }
            }
        }
        self.browsed = adding;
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

    fn game(&mut self, ui: &mut Ui, cx: &mut Cx, game: &GameView) {
        let l = cx.l;
        ui.add(Label::new(RichText::new(&game.name).heading()).wrap());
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
        title(ui, l.pick("Emuladores", "Emulators"));
        for kind in Kind::ALL {
            let emulator = cx.view.config.emulator(kind);
            let folder = emulator.and_then(|e| e.data.as_ref().or(e.program.as_ref()));
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(l.choose_folder(kind)).clicked() {
                        cx.pick_emulator(kind);
                    }
                    ui.with_layout(Layout::top_down(Align::Min), |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(kind.name());
                        let text = match (folder, cx.problem(kind)) {
                            (_, Some(problem)) => l.problem(kind, problem),
                            (Some(folder), None) => folder.display().to_string(),
                            (None, None) => l.pick("Sin elegir", "Not chosen").into(),
                        };
                        muted(ui, cx.p, text);
                    });
                });
            });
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
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(l.pick("Desactivar", "Turn off")).clicked() {
                        self.confirm = Some(Confirm::Remove(g.id, g.name.clone()));
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(Label::new(&g.name).truncate());
                        ui.label(RichText::new(g.emulator.name()).color(cx.p.muted));
                    });
                });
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
