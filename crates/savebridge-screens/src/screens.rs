//! What each screen shows and what each button does there.

use alloc::{
    format,
    string::{String, ToString},
    vec::Vec,
};

use crate::{
    Action, Game, HEIGHT, Input, Lang, Model, Pc, State, WIDTH,
    font::Fonts,
    paint::{Cmd, Color, Painter, Rect, Shape, fingerprint},
    text::{Status, Tone, clock},
};

/// Icons come from the console with this side, so they are not scaled.
const TILE: i32 = 256;
const STEP: i32 = TILE + 16;
/// Where the content of the home screen starts, and how wide it is.
const LEFT: i32 = 102;
const ROOM: i32 = WIDTH as i32 - 2 * LEFT;
const TILES_TOP: i32 = 211;
const FOOT: i32 = 650;
/// Games on each page of the list of games to add.
const PAGE: usize = 5;

struct Colors {
    back: Color,
    text: Color,
    soft: Color,
    panel: Color,
    line: Color,
    accent: Color,
    amber: Color,
    shadow: Color,
}

const GREEN: Color = [0x0b, 0x6e, 0x69];
const WHITE: Color = [255; 3];

const LIGHT: Colors = Colors {
    back: [0xeb; 3],
    text: [0x2d; 3],
    soft: [0x66; 3],
    panel: WHITE,
    line: [0xcd; 3],
    accent: GREEN,
    amber: [0xd4, 0x7a, 0],
    shadow: [0xcf; 3],
};

const DARK: Colors = Colors {
    back: [0x2d; 3],
    text: WHITE,
    soft: [0xb4; 3],
    panel: [0x3a; 3],
    line: [0x55; 3],
    accent: [0x8f, 0xd6, 0xcd],
    amber: [0xf0, 0xa0, 0x30],
    shadow: [0x22; 3],
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Pc,
    Game(u64),
    Add,
    Settings,
    Help,
}

/// The round buttons of the home screen.
const BUTTONS: [(Page, Shape); 3] = [
    (Page::Pc, Shape::Pc),
    (Page::Settings, Shape::Gear),
    (Page::Help, Shape::Help),
];

/// The chosen tile. Games are remembered by title, because the list can change.
#[derive(Debug, Clone, Copy)]
enum Tile {
    Game { title: u64, at: usize },
    Add,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Tiles,
    Button(usize),
}

/// What an element of a list does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Do {
    Pair,
    AskForget,
    KeepPc,
    Forget,
    Game(u64, bool),
    Add(u64),
    Notices(bool),
}

/// What a finger can touch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Touch {
    Press(Input),
    Tile(usize),
    Button(usize),
    /// Chooses an element of the list and does it.
    Row(usize),
    /// Only chooses it.
    Look(usize),
}

#[derive(Default)]
struct Scene {
    cmds: Vec<Cmd>,
    texts: Vec<(String, Rect)>,
    /// Texts before this one are behind a question.
    front: usize,
    touches: Vec<(Rect, Touch)>,
    focus: Option<Rect>,
}

/// The screens, and where the user is in them.
pub struct Screens {
    lang: Lang,
    colors: &'static Colors,
    fonts: Fonts,
    painter: Painter,
    page: Page,
    /// Asking if the PC should be forgotten.
    forget: bool,
    /// None until the user moves: then the best place depends on the model.
    spot: Option<Spot>,
    tile: Tile,
    scroll: i32,
    row: usize,
    /// A code was asked for and has not been seen yet.
    asked: bool,
    last: Option<Scene>,
}

/// The pairing code, while it is good.
fn code(model: &Model) -> Option<(&str, u64)> {
    let (code, left) = model.code.as_ref()?;
    (*left > 0 && !code.trim().is_empty()).then_some((code.as_str(), *left))
}

/// Positions of the games that are turned on.
fn active(model: &Model) -> Vec<usize> {
    let games = model.games.iter().enumerate();
    games.filter(|(_, g)| g.on).map(|(i, _)| i).collect()
}

impl Screens {
    /// `fonts` are TTF or OTF files. Each letter comes from the first that has it.
    pub fn new(lang: Lang, dark: bool, fonts: Vec<Vec<u8>>) -> Result<Self, &'static str> {
        Ok(Self {
            lang,
            colors: if dark { &DARK } else { &LIGHT },
            fonts: Fonts::new(fonts)?,
            painter: Painter::default(),
            page: Page::Home,
            forget: false,
            spot: None,
            tile: Tile::Game { title: 0, at: 0 },
            scroll: 0,
            row: 0,
            asked: false,
            last: None,
        })
    }

    pub fn is_home(&self) -> bool {
        self.page == Page::Home
    }

    /// The texts of the last image and where they are. While there is a
    /// question, only the ones in front.
    pub fn texts(&self) -> &[(String, Rect)] {
        self.last.as_ref().map_or(&[], |s| &s.texts[s.front..])
    }

    /// The chosen element in the last image.
    pub fn focused(&self) -> Option<Rect> {
        self.last.as_ref()?.focus
    }

    /// Paints the screen (RGBA, 1280x720). Returns false and leaves `out`
    /// alone if it would look like the last time.
    pub fn draw(&mut self, model: &Model, out: &mut [u8]) -> bool {
        if out.len() != WIDTH * HEIGHT * 4 {
            return false;
        }
        self.settle(model);
        let scene = self.scene(model);
        if let Some(last) = &self.last
            && last.cmds == scene.cmds
            && last.texts == scene.texts
        {
            return false;
        }
        let behind = self.colors.panel;
        self.painter.run(
            out,
            &scene.cmds,
            &scene.texts,
            &mut self.fonts,
            model,
            behind,
        );
        self.last = Some(scene);
        true
    }

    /// Moves through the screens. Returns what the user wants, if anything.
    pub fn input(&mut self, model: &Model, input: Input) -> Option<Action> {
        self.settle(model);
        let action = match input {
            Input::Tap(x, y) => {
                let scene = self.scene(model);
                let mut touches = scene.touches.iter().rev();
                let (_, touch) = touches.find(|(r, _)| r.contains(x, y))?;
                self.touch(model, *touch)
            }
            button => self.press(model, button),
        };
        self.settle(model);
        action
    }

    fn touch(&mut self, model: &Model, touch: Touch) -> Option<Action> {
        match touch {
            Touch::Press(button) => return self.press(model, button),
            Touch::Tile(at) => {
                let games = active(model);
                // The first touch chooses a game and the second one opens it.
                let again = self.spot(model) == Spot::Tiles && self.at(model, &games) == at;
                self.choose(model, &games, at);
                if again || at == games.len() {
                    return self.press(model, Input::A);
                }
            }
            Touch::Button(i) => {
                self.spot = Some(Spot::Button(i));
                return self.press(model, Input::A);
            }
            Touch::Row(i) => {
                self.row = i;
                return self.press(model, Input::A);
            }
            Touch::Look(i) => self.row = i,
        }
        None
    }

    fn press(&mut self, model: &Model, button: Input) -> Option<Action> {
        if button == Input::Plus {
            return Some(Action::Quit);
        }
        if self.page == Page::Home {
            return self.press_home(model, button);
        }
        let items = self.items(model);
        let last = items.len().saturating_sub(1);
        match button {
            Input::B if self.forget => self.close_question(),
            Input::B => {
                let pairing = self.page == Page::Pc && (self.asked || model.code.is_some());
                self.open(Page::Home);
                return pairing.then_some(Action::CancelPairing);
            }
            Input::A => return self.act(model, *items.get(self.row)?),
            Input::Up => self.row = self.row.saturating_sub(1),
            Input::Down => self.row = (self.row + 1).min(last),
            Input::Left if self.forget => self.row = 0,
            Input::Right if self.forget => self.row = last,
            Input::Left if self.page == Page::Add => self.row = self.row.saturating_sub(PAGE),
            Input::Right if self.page == Page::Add => self.row = (self.row + PAGE).min(last),
            _ => {}
        }
        None
    }

    fn press_home(&mut self, model: &Model, button: Input) -> Option<Action> {
        let games = active(model);
        let at = self.at(model, &games);
        let spot = self.spot(model);
        match (button, spot) {
            (Input::X, _) if model.pc != Pc::Unlinked => return Some(Action::Check),
            (Input::A, Spot::Button(i)) => {
                self.spot = Some(spot);
                self.open(BUTTONS[i].0);
            }
            (Input::A, Spot::Tiles) => {
                self.choose(model, &games, at);
                self.open(match games.get(at) {
                    Some(&game) => Page::Game(model.games[game].title),
                    None => Page::Add,
                });
            }
            (Input::Left, Spot::Tiles) => self.choose(model, &games, at.saturating_sub(1)),
            (Input::Right, Spot::Tiles) => {
                self.choose(model, &games, (at + 1).min(games.len()));
            }
            (Input::Down, Spot::Tiles) => {
                // The nearest button.
                let middle = LEFT + at as i32 * STEP - self.scroll + TILE / 2;
                self.spot = Some(Spot::Button(match middle {
                    ..593 => 0,
                    593..687 => 1,
                    _ => 2,
                }));
            }
            (Input::Up, Spot::Button(_)) => self.spot = Some(Spot::Tiles),
            (Input::Left, Spot::Button(i)) => {
                self.spot = Some(Spot::Button(i.saturating_sub(1)));
            }
            (Input::Right, Spot::Button(i)) => {
                self.spot = Some(Spot::Button((i + 1).min(BUTTONS.len() - 1)));
            }
            _ => {}
        }
        None
    }

    fn act(&mut self, model: &Model, what: Do) -> Option<Action> {
        match what {
            Do::Pair => {
                self.asked = true;
                Some(Action::Pair)
            }
            Do::AskForget => {
                self.forget = true;
                self.row = 0;
                None
            }
            Do::KeepPc => {
                self.close_question();
                None
            }
            Do::Forget => {
                self.forget = false;
                self.row = 0;
                Some(Action::Forget)
            }
            Do::Game(title, on) => Some(Action::SetGame { title, on }),
            Do::Add(title) => {
                // Its tile will be the chosen one as soon as it is there.
                self.tile = Tile::Game {
                    title,
                    at: active(model).len(),
                };
                self.spot = Some(Spot::Tiles);
                self.open(Page::Home);
                Some(Action::SetGame { title, on: true })
            }
            Do::Notices(on) => Some(Action::SetNotices(on)),
        }
    }

    fn open(&mut self, page: Page) {
        self.page = page;
        self.row = 0;
        self.forget = false;
        self.asked = false;
    }

    fn close_question(&mut self) {
        self.forget = false;
        self.row = 1;
    }

    /// The elements of this screen that can be chosen.
    fn items(&self, model: &Model) -> Vec<Do> {
        match self.page {
            Page::Home | Page::Help => Vec::new(),
            Page::Pc if self.forget => Vec::from([Do::KeepPc, Do::Forget]),
            Page::Pc if code(model).is_some() => Vec::new(),
            Page::Pc if model.pc == Pc::Unlinked => Vec::from([Do::Pair]),
            Page::Pc => Vec::from([Do::Pair, Do::AskForget]),
            Page::Game(title) => {
                let game = model.games.iter().find(|g| g.title == title);
                game.map(|g| Do::Game(title, !g.on)).into_iter().collect()
            }
            Page::Add => {
                let off = model.games.iter().filter(|g| !g.on);
                off.map(|g| Do::Add(g.title)).collect()
            }
            Page::Settings => Vec::from([Do::Notices(!model.notices)]),
        }
    }

    /// Adapts to what changed in the model.
    fn settle(&mut self, model: &Model) {
        if let Page::Game(title) = self.page
            && !model.games.iter().any(|g| g.title == title)
        {
            self.open(Page::Home);
        }
        if model.pc == Pc::Unlinked || code(model).is_some() {
            self.forget = false;
        }
        if model.code.is_some() {
            self.asked = false;
        }
        self.row = self.row.min(self.items(model).len().saturating_sub(1));

        let games = active(model);
        let x = self.at(model, &games) as i32 * STEP;
        let most = (games.len() as i32 * STEP + TILE - ROOM).max(0);
        let scroll = self.scroll.min(x).max(x + TILE - ROOM);
        self.scroll = scroll.clamp(0, most);
    }

    fn spot(&self, model: &Model) -> Spot {
        self.spot.unwrap_or(match model.pc {
            Pc::Unlinked => Spot::Button(0),
            _ => Spot::Tiles,
        })
    }

    /// Position of the chosen tile. The one after the games adds another.
    fn at(&self, model: &Model, games: &[usize]) -> usize {
        let Tile::Game { title, at } = self.tile else {
            return games.len();
        };
        let is = |&game: &usize| model.games[game].title == title;
        if games.get(at).is_some_and(is) {
            return at;
        }
        games.iter().position(is).unwrap_or(at.min(games.len()))
    }

    fn choose(&mut self, model: &Model, games: &[usize], at: usize) {
        self.spot = Some(Spot::Tiles);
        self.tile = match games.get(at) {
            Some(&game) => Tile::Game {
                title: model.games[game].title,
                at,
            },
            None => Tile::Add,
        };
    }

    fn scene(&mut self, model: &Model) -> Scene {
        let games = active(model);
        let (at, spot) = (self.at(model, &games), self.spot(model));
        let (page, row, scroll, forget) = (self.page, self.row, self.scroll, self.forget);
        let items = self.items(model);
        let mut b = Build {
            s: Scene::default(),
            fonts: &mut self.fonts,
            c: self.colors,
            l: self.lang,
            m: model,
            items,
            // Behind the question is the element that asked it.
            row: if forget { 1 } else { row },
        };
        let all = Rect::new(0, 0, WIDTH as i32, HEIGHT as i32);
        b.s.cmds.push(Cmd::Fill(all, b.c.back));
        match page {
            Page::Home => b.home(&games, at, spot, scroll),
            Page::Pc => b.pc(),
            Page::Game(title) => {
                if let Some(i) = model.games.iter().position(|g| g.title == title) {
                    b.game(i);
                }
            }
            Page::Add => b.add(),
            Page::Settings => b.settings(),
            Page::Help => b.help(),
        }
        if forget {
            b.row = row;
            b.question();
        }
        b.foot(page, spot, at < games.len(), forget);
        b.s
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Side {
    Left,
    Middle,
    Right,
}

struct Build<'a> {
    s: Scene,
    fonts: &'a mut Fonts,
    c: &'static Colors,
    l: Lang,
    m: &'a Model,
    items: Vec<Do>,
    row: usize,
}

/// Height of a line of text.
const fn tall(size: u16) -> i32 {
    (size as i32 * 13 + 9) / 10
}

impl Build<'_> {
    /// One line, cut if it does not fit in `room`. `x` is its left side, its
    /// middle or its right side. Returns where it is.
    #[allow(clippy::too_many_arguments)]
    fn text(
        &mut self,
        side: Side,
        x: i32,
        y: i32,
        room: i32,
        size: u16,
        color: Color,
        text: &str,
    ) -> Rect {
        let text = self.fonts.fit(size, text, room);
        let w = self.fonts.width(size, &text);
        let x = match side {
            Side::Left => x,
            Side::Middle => x - w / 2,
            Side::Right => x - w,
        };
        let r = Rect::new(x, y, w, tall(size));
        if !text.trim().is_empty() {
            let baseline = y + (r.h + self.fonts.capital(size) + 1) / 2;
            let which = self.s.texts.len();
            self.s.cmds.push(Cmd::Text(which, baseline, size, color));
            self.s.texts.push((text, r));
        }
        r
    }

    /// Several lines. Returns where the next thing can go.
    #[allow(clippy::too_many_arguments)]
    fn para(
        &mut self,
        x: i32,
        mut y: i32,
        room: i32,
        most: usize,
        size: u16,
        color: Color,
        text: &str,
    ) -> i32 {
        for line in self.fonts.wrap(size, text, room, most) {
            self.text(Side::Left, x, y, room, size, color, &line);
            y += tall(size) + 1;
        }
        y
    }

    fn shape(&mut self, shape: Shape, x: i32, y: i32, side: i32, color: Color) {
        self.s.cmds.push(Cmd::Shape(shape, x, y, side, color));
    }

    fn round(&mut self, r: Rect, radius: i32, color: Color) {
        self.s.cmds.push(Cmd::Round(r, radius, color));
    }

    fn touch(&mut self, r: Rect, touch: Touch) {
        self.s.touches.push((r, touch));
    }

    /// The connection and the clock, up to the right.
    fn corner(&mut self, right: i32, middle: i32) -> i32 {
        let (c, y) = (self.c, middle - tall(20) / 2);
        let mut x = right;
        if let Some(now) = self.m.now {
            x = self.text(Side::Right, x, y, 100, 20, c.text, &clock(now)).x - 26;
        }
        let words = self.l.pc(self.m.pc);
        x = self.text(Side::Right, x, y, 300, 20, c.text, words).x;
        let color = match self.m.pc {
            Pc::Connected => c.accent,
            _ => c.soft,
        };
        self.shape(Shape::Disc, x - 22, middle - 6, 12, color);
        x - 22
    }

    /// The bar over every screen except the home screen.
    fn head(&mut self, shape: Shape, title: &str) {
        let c = self.c;
        let end = self.corner(1218, 44);
        self.shape(shape, 62, 28, 32, c.text);
        self.text(
            Side::Left,
            110,
            44 - tall(26) / 2,
            end - 150,
            26,
            c.text,
            title,
        );
        self.s
            .cmds
            .push(Cmd::Fill(Rect::new(30, 87, 1220, 1), c.text));
    }

    /// A problem in its own words. Returns the height it takes.
    fn problem(&mut self, x: i32, y: i32, w: i32) -> i32 {
        let Some(problem) = self.m.problem.as_deref() else {
            return 0;
        };
        let lines = self.fonts.wrap(17, problem, w - 40, 2);
        if lines.is_empty() {
            return 0;
        }
        let h = lines.len() as i32 * 24 + 12;
        self.round(Rect::new(x, y, w, h), 6, self.c.panel);
        self.s
            .cmds
            .push(Cmd::Fill(Rect::new(x, y + 6, 4, h - 12), self.c.text));
        for (i, line) in lines.iter().enumerate() {
            let y = y + 6 + i as i32 * 24;
            self.text(Side::Left, x + 20, y, w - 40, 17, self.c.text, line);
        }
        h
    }

    /// The green border of the chosen element, around `r`.
    fn ring(&mut self, r: Rect, radius: i32, gap: i32) {
        let c = self.c;
        self.round(r.grow(gap + 5), radius + gap + 5, c.accent);
        if gap > 0 {
            self.round(r.grow(gap), radius + gap, c.back);
        }
        self.s.focus = Some(r.grow(gap + 5));
    }

    fn picture(&mut self, game: usize, x: i32, y: i32, side: i32) {
        let c = self.c;
        let hash = self.m.games[game].icon.as_ref().map_or(0, fingerprint);
        if hash != 0 {
            self.s.cmds.push(Cmd::Icon(game, hash, x, y, side));
            return;
        }
        let r = Rect::new(x, y, side, side);
        self.s.cmds.push(Cmd::Fill(r, c.panel));
        if side < TILE {
            let mark = side * 2 / 3;
            let gap = (side - mark) / 2;
            return self.shape(Shape::Mark, x + gap, y + gap, mark, c.line);
        }
        self.shape(Shape::Mark, x + side - 116, y + 16, 100, c.line);
        if r.on_screen() {
            let lines = self.fonts.wrap(24, &self.m.games[game].name, side - 32, 3);
            let mut y = y + side - 14 - lines.len() as i32 * tall(24);
            for line in lines {
                self.text(Side::Left, x + 16, y, side - 32, 24, c.text, &line);
                y += tall(24);
            }
        }
    }

    fn home(&mut self, games: &[usize], at: usize, spot: Spot, scroll: i32) {
        let (c, l, m) = (self.c, self.l, self.m);
        self.round(Rect::new(80, 43, 54, 54), 13, GREEN);
        self.shape(Shape::Mark, 87, 50, 40, WHITE);
        self.text(
            Side::Left,
            150,
            70 - tall(24) / 2,
            400,
            24,
            c.text,
            "SaveBridge",
        );
        self.corner(1200, 70);
        let under = 102 + self.problem(LEFT, 102, ROOM);

        let adding = l.pick("Añadir juego", "Add game");
        let name = games.get(at).map_or(adding, |&g| m.games[g].name.as_str());
        self.text(
            Side::Left,
            LEFT,
            148.max(under + 6),
            ROOM,
            23,
            c.accent,
            name,
        );

        for i in 0..=games.len() {
            let r = Rect::new(LEFT + i as i32 * STEP - scroll, TILES_TOP, TILE, TILE);
            if r.x >= WIDTH as i32 || r.x + r.w <= 0 {
                continue;
            }
            if i == at && spot == Spot::Tiles {
                self.ring(r, 2, 4);
            }
            self.touch(r, Touch::Tile(i));
            let Some(&game) = games.get(i) else {
                self.s.cmds.push(Cmd::Fill(r, c.panel));
                self.shape(Shape::Dashes, r.x, r.y, TILE, c.soft);
                self.shape(Shape::Plus, r.x + TILE / 2 - 36, r.y + 68, 72, c.soft);
                if r.on_screen() {
                    let middle = r.x + TILE / 2;
                    self.text(
                        Side::Middle,
                        middle,
                        r.y + 164,
                        TILE - 32,
                        22,
                        c.soft,
                        adding,
                    );
                }
                continue;
            };
            self.picture(game, r.x, r.y, TILE);
            if m.games[game].state == State::Ask && m.pc == Pc::Connected {
                // Seen without choosing the tile. The words are below.
                let (x, y) = (r.x + TILE - 46, r.y + 10);
                self.shape(Shape::Disc, x - 3, y - 3, 42, c.back);
                self.shape(Shape::Disc, x, y, 36, c.amber);
                self.s
                    .cmds
                    .push(Cmd::Fill(Rect::new(x + 16, y + 8, 4, 13), [0x1d; 3]));
                self.shape(Shape::Disc, x + 15, y + 23, 6, [0x1d; 3]);
            }
        }

        let status = match games.get(at) {
            Some(&game) => l.status(&m.games[game], m),
            None if m.pc == Pc::Unlinked => {
                // The same words that a game would have.
                let nothing = Game {
                    title: 0,
                    name: String::new(),
                    icon: None,
                    on: true,
                    state: State::Unknown,
                    checked: None,
                    moved: None,
                    size: 0,
                };
                l.status(&nothing, m)
            }
            None => Status {
                first: match games.is_empty() {
                    true => l.pick("Añade un juego para empezar", "Add a game to begin"),
                    false => l.pick("Añade otro juego", "Add another game"),
                }
                .into(),
                second: l
                    .pick(
                        "Su partida será la misma en esta consola y en el PC.",
                        "Its save will be the same on this console and on the PC.",
                    )
                    .into(),
                tone: Tone::Plain,
                progress: None,
            },
        };
        self.status(&status, LEFT, 487, ROOM, 1);
        if m.pc == Pc::Unlinked {
            self.touch(Rect::new(LEFT, 482, 500, 66), Touch::Button(0));
        }

        for (i, (page, shape)) in BUTTONS.into_iter().enumerate() {
            let (side, x) = (66, 509 + i as i32 * 98);
            let r = Rect::new(x, 555, side, side);
            let chosen = spot == Spot::Button(i);
            if chosen {
                self.ring(r, side / 2, 3);
                let (middle, name) = (x + side / 2, self.name(page));
                self.text(Side::Middle, middle, 629, 200, 15, c.accent, name);
            } else {
                self.shape(Shape::Disc, x, 557, side, c.shadow);
            }
            self.shape(Shape::Disc, x, 555, side, c.panel);
            self.shape(shape, x + 16, 571, 34, c.accent);
            self.touch(r.grow(12), Touch::Button(i));
        }
    }

    fn name(&self, page: Page) -> &'static str {
        match page {
            Page::Pc => "PC",
            Page::Settings => self.l.pick("Ajustes", "Settings"),
            Page::Help => self.l.pick("Ayuda", "Help"),
            Page::Add => self.l.pick("Añadir juego", "Add game"),
            Page::Home | Page::Game(_) => self.l.pick("Partida", "Save"),
        }
    }

    fn status(&mut self, status: &Status, x: i32, y: i32, room: i32, most: usize) {
        let c = self.c;
        let color = match status.tone {
            Tone::Good => c.accent,
            Tone::Decide => c.amber,
            Tone::Plain => c.soft,
        };
        self.shape(Shape::Disc, x, y + 8, 13, color);
        let mut y = self.para(x + 23, y, room - 23, most, 22, c.text, &status.first) + 3;
        let mut left = x;
        if let Some((got, all)) = status.progress {
            let bar = Rect::new(x, y + 8, 320, 8);
            self.round(bar, 4, c.line);
            let done = (u128::from(got) * 320 / u128::from(all.max(1))) as i32;
            if done > 0 {
                self.round(Rect::new(x, y + 8, done.max(8), 8), 4, c.accent);
            }
            left += 340;
        }
        y = self.para(left, y, room - (left - x), most, 18, c.soft, &status.second);
        let _ = y;
    }

    /// A line of a list. `item` is its place among the ones that can be chosen.
    fn line(&mut self, r: Rect, item: Option<usize>, label: &str, value: &str) {
        let c = self.c;
        let chosen = item == Some(self.row);
        if chosen && item.is_some() {
            self.ring(r, 4, 0);
            self.round(r, 4, c.panel);
        } else {
            self.s
                .cmds
                .push(Cmd::Fill(Rect::new(r.x, r.y, r.w, 1), c.line));
            self.s
                .cmds
                .push(Cmd::Fill(Rect::new(r.x, r.y + r.h, r.w, 1), c.line));
        }
        if let Some(item) = item {
            self.touch(r, Touch::Row(item));
        }
        let y = r.y + (r.h - tall(20)) / 2;
        let mut right = r.x + r.w - 20;
        if value.is_empty() && item.is_some() {
            self.shape(Shape::Right, right - 22, r.y + (r.h - 26) / 2, 26, c.accent);
            right -= 40;
        }
        let color = if item.is_some() { c.accent } else { c.soft };
        let value = self.text(Side::Right, right, y, r.w * 6 / 10, 20, color, value);
        self.text(
            Side::Left,
            r.x + 20,
            y,
            value.x - r.x - 40,
            20,
            c.text,
            label,
        );
    }

    fn button(&mut self, r: Rect, item: usize, label: &str) {
        let c = self.c;
        if item == self.row {
            self.ring(r, 6, 0);
        } else {
            self.round(r.grow(1), 7, c.line);
        }
        self.round(r, 6, c.panel);
        let y = r.y + (r.h - tall(21)) / 2;
        self.text(
            Side::Middle,
            r.x + r.w / 2,
            y,
            r.w - 32,
            21,
            c.accent,
            label,
        );
        self.touch(r, Touch::Row(item));
    }

    fn steps(&mut self, x: i32, mut y: i32, room: i32, pitch: i32, steps: &[&str]) -> i32 {
        let c = self.c;
        for (i, step) in steps.iter().enumerate() {
            self.shape(Shape::Disc, x, y, 34, c.panel);
            let number = (i + 1).to_string();
            self.text(
                Side::Middle,
                x + 17,
                y + 17 - tall(18) / 2,
                30,
                18,
                c.accent,
                &number,
            );
            self.text(
                Side::Left,
                x + 52,
                y + 17 - tall(20) / 2,
                room - 52,
                20,
                c.text,
                step,
            );
            y += pitch;
        }
        y
    }

    fn address(&mut self, side: Side, x: i32, y: i32, room: i32) {
        let Some(address) = self.m.address.as_deref().filter(|a| !a.trim().is_empty()) else {
            return;
        };
        let text = self.l.pick(
            "Si el PC no encuentra la consola al vincular, escribe allí su dirección:",
            "If the PC does not find the console when linking, type its address there:",
        );
        self.text(
            side,
            x,
            y,
            room,
            18,
            self.c.soft,
            &format!("{text} {address}"),
        );
    }

    fn pc(&mut self) {
        let (c, l, m) = (self.c, self.l, self.m);
        let (x, w) = (160, 960);
        let linked = m.pc != Pc::Unlinked;
        let shift = match self.problem(x, 100, w) {
            0 => 0,
            h => h - 10,
        };
        if let Some((code, ms)) = code(m) {
            self.head(Shape::Pc, l.pick("Vincular un PC", "Link a PC"));
            let y = 146 + shift;
            let text = l.pick(
                "Abre SaveBridge en el PC y escribe allí este código.",
                "Open SaveBridge on the PC and type this code there.",
            );
            self.text(Side::Middle, 640, y, w, 24, c.text, text);
            let letters: Vec<char> = code
                .chars()
                .filter(|c| !c.is_whitespace())
                .take(16)
                .collect();
            let groups: Vec<String> = letters.chunks(4).map(|g| g.iter().collect()).collect();
            let (side, gap) = (222, 20);
            // All of it has to be seen, also with wide letters.
            let mut size = 62;
            for group in &groups {
                while size > 20 && self.fonts.width(size, group) > side - 16 {
                    size -= 2;
                }
            }
            let mut left = 640 - (groups.len() as i32 * (side + gap) - gap) / 2;
            for group in &groups {
                let r = Rect::new(left, y + 62, side, 116);
                self.round(r, 8, c.panel);
                let y = r.y + (r.h - tall(size)) / 2;
                self.text(
                    Side::Middle,
                    left + side / 2,
                    y,
                    side - 16,
                    size,
                    c.text,
                    group,
                );
                left += side + gap;
            }
            self.text(Side::Middle, 640, y + 208, w, 24, c.accent, &l.left(ms));
            let text = l.pick(
                "El código sirve para un solo intento. Si falla, pide otro.",
                "The code works for one attempt. If it fails, get another one.",
            );
            self.text(Side::Middle, 640, y + 258, w, 20, c.text, text);
            let text = l.pick(
                "Los dos aparatos tienen que estar en la misma red.",
                "Both devices have to be on the same network.",
            );
            self.text(Side::Middle, 640, y + 292, w, 20, c.text, text);
            self.address(Side::Middle, 640, 600, w);
            return;
        }
        if linked {
            self.head(Shape::Pc, l.pick("PC vinculado", "Linked PC"));
            let y = 128 + shift;
            let unnamed = l.pick("Sin nombre", "No name");
            let name = m.pc_name.as_deref().filter(|n| !n.trim().is_empty());
            let row = |i: i32| Rect::new(x, y + i * 66, w, 66);
            self.line(
                row(0),
                None,
                l.pick("Nombre", "Name"),
                name.unwrap_or(unnamed),
            );
            self.line(row(1), None, l.pick("Conexión", "Connection"), l.pc(m.pc));
            // The chosen one goes last, so that its border is whole.
            let mut rows = [
                (0, l.pick("Vincular otro PC", "Link another PC")),
                (1, l.pick("Olvidar este PC", "Forget this PC")),
            ];
            if self.row == 0 {
                rows.reverse();
            }
            for (item, label) in rows {
                self.line(row(item as i32 + 2), Some(item), label, "");
            }
            let text = l.pick(
                "SaveBridge recuerda un solo PC. Si vinculas otro, sustituye a este.",
                "SaveBridge remembers one PC. If you link another, it replaces this one.",
            );
            self.para(x + 20, y + 290, w - 40, 2, 18, c.soft, text);
            return;
        }
        self.head(Shape::Pc, l.pick("Vincular un PC", "Link a PC"));
        let text = l.pick(
            "SaveBridge mantiene la misma partida en esta consola y en el emulador del PC.",
            "SaveBridge keeps the same save on this console and on the PC emulator.",
        );
        let y = self.para(x, 128 + shift, w, 2, 22, c.text, text) + 28;
        let steps = [
            l.pick(
                "Conecta el PC y la consola a la misma red.",
                "Connect the PC and the console to the same network.",
            ),
            l.pick("Abre SaveBridge en el PC.", "Open SaveBridge on the PC."),
            l.pick(
                "Pide aquí un código y escríbelo en el PC. Dura dos minutos.",
                "Get a code here and type it on the PC. It lasts two minutes.",
            ),
        ];
        let y = self.steps(x, y, w, 58, &steps) + 18;
        let label = l.pick("Pedir un código", "Get a code");
        self.button(Rect::new(x + 52, y, 340, 66), 0, label);
        self.address(Side::Left, x, 600, w);
    }

    fn game(&mut self, which: usize) {
        let (c, l, m) = (self.c, self.l, self.m);
        let game = &m.games[which];
        self.head(Shape::Mark, self.name(Page::Home));
        self.picture(which, LEFT, 128, TILE);
        let (x, w) = (402, 776);
        self.text(Side::Left, x, 122, w, 28, c.text, &game.name);
        let mut status = l.status(game, m);
        if status.tone == Tone::Good {
            // The date is in the list.
            status.second = l
                .pick(
                    "La misma partida está en el PC y en la Switch.",
                    "The same save is on the PC and the Switch.",
                )
                .into();
        }
        if m.pc == Pc::Unlinked {
            status.second = l
                .pick(
                    "Vuelve al inicio y elige el botón PC.",
                    "Go back to the start and choose the PC button.",
                )
                .into();
        }
        self.status(&status, x, 168, w, 2);

        let copy = match game.moved {
            Some((direction, at)) => format!("{}, {}", l.date(at, m.now), l.moved(direction)),
            None => l.pick("Ninguna todavía", "None yet").into(),
        };
        let check = match game.checked {
            Some(at) => l.date(at, m.now),
            None => l.pick("Ninguna todavía", "None yet").into(),
        };
        let space = match game.size {
            0 => l.pick("Sin datos", "No data").into(),
            size => l.size(size),
        };
        let row = |i: i32| Rect::new(x, 288 + i * 62, w, 62);
        self.line(row(0), None, l.pick("Última copia", "Last copy"), &copy);
        self.line(
            row(1),
            None,
            l.pick("Última comprobación", "Last check"),
            &check,
        );
        let label = l.pick(
            "Espacio reservado para la partida",
            "Space kept for the save",
        );
        self.line(row(2), None, label, &space);
        let label = l.pick("Mantener al día este juego", "Keep this game up to date");
        self.line(row(3), Some(0), label, self.yes(game.on));
        let text = l.pick(
            "Para recuperar una partida anterior o elegir entre dos, usa SaveBridge en el PC.",
            "To restore an earlier save or choose between two, use SaveBridge on the PC.",
        );
        self.para(x + 20, 556, w - 40, 2, 18, c.soft, text);
    }

    fn yes(&self, on: bool) -> &'static str {
        match on {
            true => self.l.pick("Sí", "Yes"),
            false => "No",
        }
    }

    fn add(&mut self) {
        let (c, l, m) = (self.c, self.l, self.m);
        self.head(Shape::Plus, self.name(Page::Add));
        let off = m.games.iter().enumerate().filter(|(_, g)| !g.on);
        let off: Vec<usize> = off.map(|(i, _)| i).collect();
        let (x, w) = (160, 960);
        if off.is_empty() {
            let (first, second) = match m.games.is_empty() {
                true => (
                    l.pick("No hay juegos para añadir", "There are no games to add"),
                    l.pick(
                        "Aquí salen los juegos compatibles que ya tienen una partida en esta consola. Si falta uno, ábrelo una vez y vuelve.",
                        "Supported games that already have a save on this console appear here. If one is missing, open it once and come back.",
                    ),
                ),
                false => (
                    l.pick("Ya has añadido todos los juegos", "All your games are already added"),
                    l.pick(
                        "Si falta uno compatible, ábrelo una vez para crear su partida y vuelve aquí.",
                        "If a supported one is missing, open it once to create its save and come back here.",
                    ),
                ),
            };
            self.shape(Shape::Mark, 580, 190, 120, c.line);
            self.text(Side::Middle, 640, 336, w, 26, c.text, first);
            let lines = self.fonts.wrap(20, second, 680, 3);
            for (i, line) in lines.iter().enumerate() {
                self.text(
                    Side::Middle,
                    640,
                    386 + i as i32 * 30,
                    760,
                    20,
                    c.soft,
                    line,
                );
            }
            return;
        }
        let text = l.pick(
            "Elige un juego para tener la misma partida aquí y en el PC.",
            "Choose a game to have the same save here and on the PC.",
        );
        self.text(Side::Left, x, 108, w, 20, c.soft, text);
        let (page, pages) = (self.row / PAGE, off.len().div_ceil(PAGE));
        let shown = off.iter().enumerate().skip(page * PAGE).take(PAGE);
        // The chosen one goes last, so that its border is whole.
        let mut shown: Vec<(usize, usize)> = shown.map(|(i, &game)| (i, game)).collect();
        shown.sort_by_key(|&(i, _)| i == self.row);
        for (i, game) in shown {
            let r = Rect::new(x, 150 + (i - page * PAGE) as i32 * 94, w, 94);
            self.line(r, Some(i), "", "");
            self.picture(game, r.x + 16, r.y + 15, 64);
            let y = r.y + (r.h - tall(22)) / 2;
            self.text(
                Side::Left,
                r.x + 100,
                y,
                w - 180,
                22,
                c.text,
                &m.games[game].name,
            );
        }
        if pages > 1 {
            let middle = 1192;
            let count = format!("{}/{pages}", page + 1);
            self.text(Side::Middle, middle, 374, 90, 20, c.soft, &count);
            for (show, shape, y, to) in [
                (page > 0, Shape::Up, 290, page.saturating_sub(1) * PAGE),
                (page + 1 < pages, Shape::Down, 418, (page + 1) * PAGE),
            ] {
                if show {
                    self.shape(Shape::Disc, middle - 32, y, 64, c.panel);
                    self.shape(shape, middle - 16, y + 16, 32, c.accent);
                    self.touch(Rect::new(middle - 40, y - 8, 80, 80), Touch::Look(to));
                }
            }
        }
    }

    fn settings(&mut self) {
        let (c, l, m) = (self.c, self.l, self.m);
        self.head(Shape::Gear, self.name(Page::Settings));
        let (x, w) = (160, 960);
        let label = l.pick(
            "Mostrar avisos en la consola",
            "Show notices on the console",
        );
        self.line(
            Rect::new(x, 128, w, 66),
            Some(0),
            label,
            self.yes(m.notices),
        );
        let text = l.pick(
            "Un mensaje corto cuando llega una partida o cuando no se ha podido comprobar.",
            "A short message when a save arrives or when it could not be checked.",
        );
        self.para(x + 20, 212, w - 40, 2, 18, c.soft, text);
        let version = match m.version.trim() {
            "" => l.pick("Desconocida", "Unknown"),
            version => version,
        };
        let label = l.pick("Versión de SaveBridge", "SaveBridge version");
        self.line(Rect::new(x, 284, w, 66), None, label, version);
    }

    fn help(&mut self) {
        let (c, l, m) = (self.c, self.l, self.m);
        self.head(Shape::Help, self.name(Page::Help));
        let (x, w) = (160, 960);
        let title = l.pick(
            "Si los aparatos no se encuentran",
            "If the devices do not find each other",
        );
        self.text(Side::Left, x, 116, w, 24, c.accent, title);
        let steps = [
            l.pick(
                "Enciende el PC y abre SaveBridge en él.",
                "Turn on the PC and open SaveBridge on it.",
            ),
            l.pick(
                "Comprueba que el PC y la consola usan la misma red.",
                "Make sure the PC and the console use the same network.",
            ),
            l.pick(
                "Vuelve al inicio y elige «Comprobar ahora».",
                "Go back to the start and choose “Check now”.",
            ),
            l.pick(
                "Si sigue igual, elige PC en el inicio y vincúlalo otra vez.",
                "If nothing changes, choose PC at the start and link it again.",
            ),
        ];
        let first = [
            steps[0],
            steps[1],
            l.pick(
                "Pide un código nuevo en PC y escríbelo allí antes de dos minutos.",
                "Get a new code in PC and type it there within two minutes.",
            ),
        ];
        let steps = match m.pc {
            Pc::Unlinked => &first[..],
            _ => &steps[..],
        };
        let y = self.steps(x, 164, w, 50, steps) + 14;
        let title = l.pick("Tus partidas", "Your saves");
        self.text(Side::Left, x, y, w, 24, c.accent, title);
        let text = l.pick(
            "Cuando una partida sustituye a otra, la anterior se guarda en el PC. Puedes recuperarla allí, en «Versiones guardadas».",
            "When a save replaces another, the earlier one is kept on the PC. You can restore it there, in “Saved versions”.",
        );
        let y = self.para(x, y + 44, w, 3, 20, c.text, text) + 8;
        let text = l.pick(
            "Si has avanzado en los dos aparatos, el PC te pregunta cuál quieres usar.",
            "If you made progress on both devices, the PC asks which save to use.",
        );
        self.para(x, y, w, 2, 20, c.text, text);
        self.address(Side::Left, x, 606, w);
    }

    /// Asks if the PC should be forgotten, over the screen.
    fn question(&mut self) {
        let (c, l, m) = (self.c, self.l, self.m);
        self.s
            .cmds
            .push(Cmd::Dim(Rect::new(0, 0, WIDTH as i32, FOOT)));
        self.s.front = self.s.texts.len();
        self.s.touches.clear();
        let r = Rect::new(280, 170, 720, 300);
        self.round(r, 10, c.back);
        let name = m.pc_name.as_deref().unwrap_or_default().trim();
        let title = match (name, l) {
            ("", _) => l.pick("¿Olvidar este PC?", "Forget this PC?").into(),
            (_, Lang::Es) => {
                let name = self.fonts.fit(26, name, 420);
                format!("¿Olvidar «{name}»?")
            }
            (_, Lang::En) => {
                let name = self.fonts.fit(26, name, 420);
                format!("Forget “{name}”?")
            }
        };
        self.text(Side::Left, r.x + 40, r.y + 34, r.w - 80, 26, c.text, &title);
        let text = l.pick(
            "Dejará de sincronizarse hasta que lo vincules otra vez. Tus partidas se quedan donde están.",
            "It will not sync until you link it again. Your saves stay where they are.",
        );
        self.para(r.x + 40, r.y + 90, r.w - 80, 3, 20, c.soft, text);
        let labels = [l.pick("Cancelar", "Cancel"), l.pick("Olvidar", "Forget")];
        for (i, label) in labels.into_iter().enumerate() {
            let x = r.x + 40 + i as i32 * 330;
            self.button(Rect::new(x, r.y + 200, 310, 64), i, label);
        }
    }

    /// The buttons that do something now. They can also be touched.
    fn foot(&mut self, page: Page, spot: Spot, on_game: bool, forget: bool) {
        let (c, l) = (self.c, self.l);
        let accept = match page {
            _ if forget => Some(l.pick("Aceptar", "OK")),
            Page::Home => Some(match (spot, on_game) {
                (Spot::Tiles, true) => l.pick("Ver partida", "See save"),
                (Spot::Tiles, false) => l.pick("Añadir juego", "Add game"),
                (Spot::Button(_), _) => l.pick("Abrir", "Open"),
            }),
            _ => self.items.get(self.row).map(|item| match item {
                Do::Pair => l.pick("Pedir un código", "Get a code"),
                Do::Add(_) => l.pick("Añadir", "Add"),
                Do::Game(_, true) | Do::Notices(true) => l.pick("Activar", "Turn on"),
                Do::Game(_, false) | Do::Notices(false) => l.pick("Desactivar", "Turn off"),
                _ => l.pick("Elegir", "Choose"),
            }),
        };
        let back = match page {
            Page::Home => None,
            _ if forget => Some(l.pick("Cancelar", "Cancel")),
            Page::Pc if code(self.m).is_some() => Some(l.pick("Cancelar", "Cancel")),
            _ => Some(l.pick("Volver", "Back")),
        };
        let check = page == Page::Home && self.m.pc != Pc::Unlinked;
        let check = check.then(|| l.pick("Comprobar ahora", "Check now"));
        self.s
            .cmds
            .push(Cmd::Fill(Rect::new(30, FOOT, 1220, 1), c.text));
        let mut right = 1218;
        // From right to left.
        for (input, key, label) in [
            (Input::A, "A", accept),
            (Input::B, "B", back),
            (Input::Plus, "+", Some(l.pick("Salir", "Exit"))),
            (Input::X, "X", check),
        ] {
            let Some(label) = label else { continue };
            let middle = FOOT + 35;
            let r = self.text(
                Side::Right,
                right,
                middle - tall(19) / 2,
                300,
                19,
                c.text,
                label,
            );
            let x = r.x - 33;
            self.shape(Shape::Disc, x, middle - 12, 25, c.text);
            match input {
                Input::Plus => self.shape(Shape::Plus, x + 3, middle - 9, 19, c.back),
                _ => {
                    let y = middle - tall(17) / 2;
                    self.text(Side::Middle, x + 13, y, 25, 17, c.back, key);
                }
            }
            let area = Rect::new(x - 15, FOOT, right - x + 30, 70);
            self.touch(area, Touch::Press(input));
            right = x - 34;
        }
    }
}
