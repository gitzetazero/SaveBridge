//! Turns a list of simple commands into pixels.

use alloc::{collections::BTreeMap, vec, vec::Vec};
use tiny_skia::{
    FillRule, LineCap, LineJoin, Mask, Path, PathBuilder, Stroke, StrokeDash, Transform,
};

use crate::{HEIGHT, Icon, Model, WIDTH, font::Fonts};

const W: i32 = WIDTH as i32;
const H: i32 = HEIGHT as i32;
const MAX_ICONS: usize = 64;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Self { x, y, w, h }
    }

    pub const fn grow(self, by: i32) -> Self {
        Self::new(self.x - by, self.y - by, self.w + 2 * by, self.h + 2 * by)
    }

    pub const fn contains(self, x: i32, y: i32) -> bool {
        // Compared this way round because `x` can be any number.
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    pub const fn on_screen(self) -> bool {
        self.x >= 0 && self.y >= 0 && self.x + self.w <= W && self.y + self.h <= H
    }

    fn clip(self) -> Self {
        let (x, y) = (self.x.clamp(0, W), self.y.clamp(0, H));
        Self {
            x,
            y,
            w: (self.x + self.w).clamp(x, W) - x,
            h: (self.y + self.h).clamp(y, H) - y,
        }
    }
}

pub type Color = [u8; 3];

/// Drawings of one colour, inside a square.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Shape {
    Disc,
    Mark,
    Dashes,
    Plus,
    Pc,
    Gear,
    Help,
    Up,
    Down,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cmd {
    Fill(Rect, Color),
    /// With this radius in the corners.
    Round(Rect, i32, Color),
    /// Left, top and side.
    Shape(Shape, i32, i32, i32, Color),
    /// Which text of the list, baseline, size.
    Text(usize, i32, u16, Color),
    /// Which game, a number made from its picture, left, top, side.
    Icon(usize, u64, i32, i32, i32),
    /// Darkens what is behind.
    Dim(Rect),
}

/// The mark of SaveBridge, as in assets/brand/mark.svg.
fn mark() -> Option<Path> {
    /// How far the handles of a curve are for a quarter of a circle.
    const K: f32 = 0.552_284_8;
    let mut p = PathBuilder::new();
    let (c3, c6, c14) = (3.0 * (1.0 - K), 6.0 * (1.0 - K), 14.0 * (1.0 - K));
    p.move_to(16.0, 8.0);
    p.line_to(40.0, 8.0);
    p.line_to(54.0, 22.0);
    p.line_to(54.0, 53.0);
    p.cubic_to(54.0, 56.0 - c3, 54.0 - c3, 56.0, 51.0, 56.0);
    p.line_to(46.0, 56.0);
    p.line_to(46.0, 46.0);
    p.cubic_to(46.0, 32.0 + c14, 46.0 - c14, 32.0, 32.0, 32.0);
    p.cubic_to(18.0 + c14, 32.0, 18.0, 32.0 + c14, 18.0, 46.0);
    p.line_to(18.0, 56.0);
    p.line_to(13.0, 56.0);
    p.cubic_to(10.0 + c3, 56.0, 10.0, 56.0 - c3, 10.0, 53.0);
    p.line_to(10.0, 14.0);
    p.cubic_to(10.0, 8.0 + c6, 10.0 + c6, 8.0, 16.0, 8.0);
    p.close();
    p.finish()
}

/// Lines in a square of 24.
fn lines(shape: Shape) -> Option<Path> {
    let mut p = PathBuilder::new();
    let mut line = |points: &[(f32, f32)]| {
        for (i, &(x, y)) in points.iter().enumerate() {
            match i {
                0 => p.move_to(x, y),
                _ => p.line_to(x, y),
            }
        }
    };
    match shape {
        Shape::Plus => {
            line(&[(12.0, 5.0), (12.0, 19.0)]);
            line(&[(5.0, 12.0), (19.0, 12.0)]);
        }
        Shape::Up => line(&[(6.0, 15.0), (12.0, 9.0), (18.0, 15.0)]),
        Shape::Down => line(&[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]),
        Shape::Right => line(&[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)]),
        Shape::Pc => {
            line(&[(8.0, 20.0), (16.0, 20.0)]);
            line(&[(12.0, 16.0), (12.0, 20.0)]);
            line(&[(3.0, 4.0), (21.0, 4.0), (21.0, 16.0), (3.0, 16.0)]);
            p.close();
        }
        Shape::Gear => {
            p.push_circle(12.0, 12.0, 6.6);
            p.push_circle(12.0, 12.0, 2.4);
        }
        Shape::Help => {
            line(&[(12.0, 18.4), (12.0, 18.5)]);
            p.move_to(8.4, 8.6);
            p.cubic_to(8.6, 6.4, 10.2, 5.2, 12.1, 5.2);
            p.cubic_to(14.2, 5.2, 15.8, 6.6, 15.8, 8.5);
            p.cubic_to(15.8, 11.2, 12.0, 11.4, 12.0, 14.4);
        }
        Shape::Disc | Shape::Mark | Shape::Dashes => {}
    }
    p.finish()
}

/// The teeth of the gear, wider than its other lines.
fn teeth() -> Option<Path> {
    const D: f32 = core::f32::consts::FRAC_1_SQRT_2;
    let mut p = PathBuilder::new();
    for (x, y) in [(0.0, 1.0), (D, D), (1.0, 0.0), (D, -D)] {
        for r in [-1.0, 1.0] {
            p.move_to(12.0 + x * 7.0 * r, 12.0 + y * 7.0 * r);
            p.line_to(12.0 + x * 10.4 * r, 12.0 + y * 10.4 * r);
        }
    }
    let stroke = Stroke {
        width: 3.6,
        ..Stroke::default()
    };
    p.finish()?.stroke(&stroke, 2.0)
}

fn draw_shape(shape: Shape, side: i32) -> Option<Vec<u8>> {
    let mut mask = Mask::new(side as u32, side as u32)?;
    let size = side as f32;
    let (path, scale) = match shape {
        Shape::Disc => (
            PathBuilder::from_circle(size / 2.0, size / 2.0, size / 2.0),
            1.0,
        ),
        Shape::Mark => (mark(), size / 64.0),
        Shape::Dashes => {
            let edge = tiny_skia::Rect::from_ltrb(1.0, 1.0, size - 1.0, size - 1.0)?;
            // A whole number of dashes on each side, so the corners match.
            let step = (size - 2.0) / 20.0;
            let stroke = Stroke {
                width: 2.0,
                dash: StrokeDash::new(vec![step * 0.6, step * 0.4], step * 0.3),
                ..Stroke::default()
            };
            let path = PathBuilder::from_rect(edge);
            let path = path.dash(stroke.dash.as_ref()?, 1.0)?;
            (path.stroke(&stroke, 1.0), 1.0)
        }
        _ => {
            let stroke = Stroke {
                width: match shape {
                    Shape::Gear | Shape::Help => 2.2,
                    _ => 2.0,
                },
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            let scale = size / 24.0;
            (lines(shape)?.stroke(&stroke, scale), scale)
        }
    };
    let transform = Transform::from_scale(scale, scale);
    mask.fill_path(&path?, FillRule::Winding, true, transform);
    if shape == Shape::Gear {
        mask.fill_path(&teeth()?, FillRule::Winding, true, transform);
    }
    Some(mask.take())
}

/// Tells two pictures apart. Zero means that there is nothing to show.
pub fn fingerprint(icon: &Icon) -> u64 {
    let side = u64::from(icon.side);
    let bytes = (side * side).checked_mul(4);
    if side == 0 || bytes != Some(icon.rgba.len() as u64) {
        return 0;
    }
    let mut hash = side;
    let (words, rest) = icon.rgba.as_chunks();
    for word in words {
        let word = u64::from_le_bytes(*word);
        hash = (hash.rotate_left(5) ^ word).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    // The last pixel, when the side is odd.
    for &byte in rest {
        hash = (hash.rotate_left(5) ^ u64::from(byte)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
    hash.max(1)
}

/// Averages the pixels under each new pixel, over the background.
fn scale(icon: &Icon, side: i32, behind: Color) -> Vec<u8> {
    let (from, to) = (u64::from(icon.side), side as u64);
    // In units of 1/to of a source pixel: first pixel, last one and weights.
    let spans: Vec<Vec<(usize, u64)>> = (0..to)
        .map(|i| {
            let (start, end) = (i * from, (i + 1) * from);
            (start / to..end.div_ceil(to))
                .map(|p| (p as usize, end.min((p + 1) * to) - start.max(p * to)))
                .collect()
        })
        .collect();
    let mut out = Vec::with_capacity((to * to * 4) as usize);
    for rows in &spans {
        for cols in &spans {
            let (mut sum, mut alpha) = ([0u64; 3], 0);
            for &(y, wy) in rows {
                for &(x, wx) in cols {
                    let i = (y * from as usize + x) * 4;
                    let weight = wy * wx * u64::from(icon.rgba[i + 3]);
                    alpha += weight;
                    for c in 0..3 {
                        sum[c] += weight * u64::from(icon.rgba[i + c]);
                    }
                }
            }
            let all = from * from * 255;
            for c in 0..3 {
                let value = sum[c] + (all - alpha) * u64::from(behind[c]);
                out.push(((value + all / 2) / all) as u8);
            }
            out.push(255);
        }
    }
    out
}

fn mix(under: u8, over: u8, cover: u32) -> u8 {
    let sum = u32::from(under) * (255 - cover) + u32::from(over) * cover + 128;
    ((sum + (sum >> 8)) >> 8) as u8
}

fn fill(out: &mut [u8], r: Rect, [red, green, blue]: Color) {
    let r = r.clip();
    if r.w == 0 || r.h == 0 {
        return;
    }
    let (start, bytes) = ((r.y * W + r.x) as usize * 4, r.w as usize * 4);
    for px in out[start..start + bytes].as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[red, green, blue, 255]);
    }
    for y in 1..r.h as usize {
        out.copy_within(start..start + bytes, start + y * WIDTH * 4);
    }
}

/// Paints `part` of a drawing `width` wide with its left top corner at x, y.
fn stamp(out: &mut [u8], cover: &[u8], width: i32, part: Rect, x: i32, y: i32, color: Color) {
    let seen = Rect::new(x, y, part.w, part.h).clip();
    if seen.w == 0 {
        return;
    }
    for row in seen.y..seen.y + seen.h {
        let from = ((row - y + part.y) * width + seen.x - x + part.x) as usize;
        let start = (row * W + seen.x) as usize * 4;
        let pixels = out[start..start + seen.w as usize * 4]
            .as_chunks_mut::<4>()
            .0;
        for (px, &cover) in pixels.iter_mut().zip(&cover[from..from + seen.w as usize]) {
            match cover {
                0 => {}
                255 => px[..3].copy_from_slice(&color),
                _ => {
                    for c in 0..3 {
                        px[c] = mix(px[c], color[c], u32::from(cover));
                    }
                }
            }
        }
    }
}

#[derive(Default)]
pub struct Painter {
    shapes: BTreeMap<(Shape, i32), Vec<u8>>,
    icons: BTreeMap<(u64, i32), Vec<u8>>,
}

impl Painter {
    fn shape(&mut self, shape: Shape, side: i32) -> &[u8] {
        self.shapes.entry((shape, side)).or_insert_with(|| {
            draw_shape(shape, side).unwrap_or_else(|| vec![0; (side * side) as usize])
        })
    }

    fn round(&mut self, out: &mut [u8], r: Rect, radius: i32, color: Color) {
        let radius = radius.min(r.w / 2).min(r.h / 2);
        if radius <= 0 {
            return fill(out, r, color);
        }
        fill(
            out,
            Rect::new(r.x + radius, r.y, r.w - 2 * radius, radius),
            color,
        );
        fill(
            out,
            Rect::new(r.x, r.y + radius, r.w, r.h - 2 * radius),
            color,
        );
        let bottom = r.y + r.h - radius;
        fill(
            out,
            Rect::new(r.x + radius, bottom, r.w - 2 * radius, radius),
            color,
        );
        let disc = self.shape(Shape::Disc, 2 * radius);
        let right = r.x + r.w - radius;
        for (px, x) in [(0, r.x), (radius, right)] {
            for (py, y) in [(0, r.y), (radius, bottom)] {
                let part = Rect::new(px, py, radius, radius);
                stamp(out, disc, 2 * radius, part, x, y, color);
            }
        }
    }

    pub fn run(
        &mut self,
        out: &mut [u8],
        cmds: &[Cmd],
        texts: &[(alloc::string::String, Rect)],
        fonts: &mut Fonts,
        model: &Model,
        panel: Color,
    ) {
        for cmd in cmds {
            match *cmd {
                Cmd::Fill(r, color) => fill(out, r, color),
                Cmd::Round(r, radius, color) => self.round(out, r, radius, color),
                Cmd::Shape(shape, x, y, side, color) => {
                    let part = Rect::new(0, 0, side, side);
                    stamp(out, self.shape(shape, side), side, part, x, y, color);
                }
                Cmd::Text(which, baseline, size, color) => {
                    let (text, r) = &texts[which];
                    let mut x = r.x as f32;
                    for c in text.chars() {
                        let g = fonts.glyph(size, c);
                        if g.width > 0 {
                            let part = Rect::new(0, 0, g.width, g.cover.len() as i32 / g.width);
                            let left = (x + 0.5) as i32 + g.left;
                            stamp(out, &g.cover, g.width, part, left, baseline - g.top, color);
                        }
                        x += g.advance;
                    }
                }
                Cmd::Icon(game, hash, x, y, side) => {
                    if !self.icons.contains_key(&(hash, side)) {
                        let Some(icon) = &model.games[game].icon else {
                            continue;
                        };
                        if self.icons.len() >= MAX_ICONS {
                            self.icons.clear();
                        }
                        self.icons.insert((hash, side), scale(icon, side, panel));
                    }
                    let pixels = &self.icons[&(hash, side)];
                    let seen = Rect::new(x, y, side, side).clip();
                    for row in seen.y..seen.y + seen.h {
                        let from = ((row - y) * side + seen.x - x) as usize * 4;
                        let start = (row * W + seen.x) as usize * 4;
                        let bytes = seen.w as usize * 4;
                        out[start..start + bytes].copy_from_slice(&pixels[from..from + bytes]);
                    }
                }
                Cmd::Dim(r) => {
                    let r = r.clip();
                    for y in r.y..r.y + r.h {
                        let start = (y * W + r.x) as usize * 4;
                        for px in out[start..start + r.w as usize * 4].as_chunks_mut::<4>().0 {
                            for c in &mut px[..3] {
                                *c = ((u32::from(*c) * 115) >> 8) as u8;
                            }
                        }
                    }
                }
            }
        }
    }
}
