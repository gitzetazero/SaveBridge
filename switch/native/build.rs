//! Draws the notices that the module shows over the games. The module has very
//! little memory, so it only gets the finished pictures.

use std::{env, fs, path::Path};

use tiny_skia::{Color, FillRule, Paint, PathBuilder, Pixmap, Rect, Transform};
use ttf_parser::{Face, OutlineBuilder};

const WIDTH: u32 = 640;
const HEIGHT: u32 = 72;

/// Received and no PC, in Spanish and English.
const TEXTS: [&str; 4] = [
    "Partida recibida del PC",
    "Save received from your PC",
    "PC no encontrado: puede haber una partida más nueva",
    "PC not found. There may be a newer save on it.",
];

struct Outline {
    path: PathBuilder,
    x: f32,
    y: f32,
    scale: f32,
}

impl Outline {
    fn at(&self, x: f32, y: f32) -> (f32, f32) {
        (self.x + x * self.scale, self.y - y * self.scale)
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let ((x1, y1), (x, y)) = (self.at(x1, y1), self.at(x, y));
        self.path.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (a, b, c) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.path.cubic_to(a.0, a.1, b.0, b.1, c.0, c.1);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

fn paint(r: u8, g: u8, b: u8) -> Paint<'static> {
    let mut paint = Paint {
        anti_alias: true,
        ..Paint::default()
    };
    paint.set_color(Color::from_rgba8(r, g, b, 255));
    paint
}

/// The brand mark of `assets/brand/mark.svg`, 64 units wide.
fn mark() -> tiny_skia::Path {
    let mut p = PathBuilder::new();
    p.move_to(16.0, 8.0);
    p.line_to(40.0, 8.0);
    p.line_to(54.0, 22.0);
    p.line_to(54.0, 53.0);
    p.quad_to(54.0, 56.0, 51.0, 56.0);
    p.line_to(46.0, 56.0);
    p.line_to(46.0, 46.0);
    // Half a circle around (32, 46).
    p.cubic_to(46.0, 38.27, 39.73, 32.0, 32.0, 32.0);
    p.cubic_to(24.27, 32.0, 18.0, 38.27, 18.0, 46.0);
    p.line_to(18.0, 56.0);
    p.line_to(13.0, 56.0);
    p.quad_to(10.0, 56.0, 10.0, 53.0);
    p.line_to(10.0, 14.0);
    p.quad_to(10.0, 8.0, 16.0, 8.0);
    p.close();
    p.finish().unwrap()
}

fn draw(face: &Face, text: &str) -> Pixmap {
    let mut image = Pixmap::new(WIDTH, HEIGHT).unwrap();
    image.fill(Color::from_rgba8(0x2d, 0x2d, 0x2d, 255));
    let id = Transform::identity();
    let edge = Rect::from_xywh(0.0, 0.0, 6.0, HEIGHT as f32).unwrap();
    image.fill_rect(edge, &paint(0x8f, 0xd6, 0xcd), id, None);
    let place = Transform::from_row(0.75, 0.0, 0.0, 0.75, 16.0, 12.0);
    let green = paint(0x8f, 0xd6, 0xcd);
    image.fill_path(&mark(), &green, FillRule::Winding, place, None);

    const SIZE: f32 = 21.0;
    let mut out = Outline {
        path: PathBuilder::new(),
        x: 76.0,
        y: 43.0,
        scale: SIZE / f32::from(face.units_per_em()),
    };
    for c in text.chars() {
        let glyph = face.glyph_index(c).expect("a letter that the font has");
        face.outline_glyph(glyph, &mut out);
        out.x += f32::from(face.glyph_hor_advance(glyph).unwrap()) * out.scale;
    }
    assert!(out.x < WIDTH as f32 - 12.0, "too long: {text}");
    let white = paint(0xff, 0xff, 0xff);
    image.fill_path(
        &out.path.finish().unwrap(),
        &white,
        FillRule::Winding,
        id,
        None,
    );
    image
}

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let folder = env::var("OUT_DIR").unwrap();
    let face = Face::parse(epaint_default_fonts::UBUNTU_LIGHT, 0).unwrap();
    let mut code = String::new();
    for (n, text) in TEXTS.iter().enumerate() {
        let image = draw(&face, text);
        // Lengths and colours, RGBA4444. Most of the picture is flat.
        let mut runs: Vec<(u16, u16)> = Vec::new();
        for p in image.pixels() {
            let four = |v: u8| (u16::from(v) + 8) / 17;
            let color = four(p.red()) | four(p.green()) << 4 | four(p.blue()) << 8 | 0xf000;
            match runs.last_mut() {
                Some((len, last)) if *last == color && *len < u16::MAX => *len += 1,
                _ => runs.push((1, color)),
            }
        }
        code += &format!("const N{n}: &[(u16, u16)] = &{runs:?};\n");
        // To look at it. Nothing uses it.
        fs::write(
            Path::new(&folder).join(format!("{n}.png")),
            image.encode_png().unwrap(),
        )
        .unwrap();
    }
    code += &format!("pub const WIDTH: usize = {WIDTH};\npub const HEIGHT: usize = {HEIGHT};\n");
    code += "pub static NOTICES: [&[(u16, u16)]; 4] = [N0, N1, N2, N3];\n";
    fs::write(Path::new(&folder).join("notices.rs"), code).unwrap();
}
