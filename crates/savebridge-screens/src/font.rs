//! Letters: finds them in the fonts, keeps them drawn, and measures text.

use alloc::{
    collections::BTreeMap,
    string::{String, ToString},
    vec::Vec,
};
use tiny_skia::{FillRule, Mask, PathBuilder, Transform};
use ttf_parser::{Face, OutlineBuilder};

/// No text on a screen is longer than this.
const LONGEST: usize = 600;
const MAX_GLYPHS: usize = 4096;

#[derive(Default)]
pub struct Glyph {
    pub left: i32,
    /// From the baseline up to the first row.
    pub top: i32,
    pub width: i32,
    pub advance: f32,
    pub cover: Vec<u8>,
}

pub struct Fonts {
    fonts: Vec<Vec<u8>>,
    glyphs: BTreeMap<(u16, char), Glyph>,
}

/// Turns the outline of a letter into a path, with y going down.
struct Outline {
    path: PathBuilder,
    scale: f32,
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(x * self.scale, -y * self.scale);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(x * self.scale, -y * self.scale);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let s = self.scale;
        self.path.quad_to(x1 * s, -y1 * s, x * s, -y * s);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let s = self.scale;
        self.path
            .cubic_to(x1 * s, -y1 * s, x2 * s, -y2 * s, x * s, -y * s);
    }

    fn close(&mut self) {
        self.path.close();
    }
}

impl Fonts {
    /// Opening a font only reads its index. Each letter is read when drawn.
    pub fn new(mut fonts: Vec<Vec<u8>>) -> Result<Self, &'static str> {
        fonts.retain(|bytes| Face::parse(bytes, 0).is_ok());
        if fonts.is_empty() {
            return Err("no usable font");
        }
        Ok(Self {
            fonts,
            glyphs: BTreeMap::new(),
        })
    }

    fn rasterize(&self, size: u16, c: char) -> Option<Glyph> {
        let mut faces = self.fonts.iter().filter_map(|b| Face::parse(b, 0).ok());
        let (face, id) = faces
            .find_map(|face| face.glyph_index(c).map(|id| (face, id)))
            .or_else(|| {
                let face = Face::parse(self.fonts.first()?, 0).ok()?;
                Some((face, ttf_parser::GlyphId(0)))
            })?;
        let scale = f32::from(size) / f32::from(face.units_per_em());
        let mut glyph = Glyph {
            advance: f32::from(face.glyph_hor_advance(id).unwrap_or(0)) * scale,
            ..Glyph::default()
        };
        let mut outline = Outline {
            path: PathBuilder::new(),
            scale,
        };
        face.outline_glyph(id, &mut outline);
        if let Some(path) = outline.path.finish() {
            let b = path.bounds();
            // Rounded outwards. No letter is this far from its place.
            let limit = f32::from(size) * 4.0;
            if b.left() > -limit && b.top() > -limit && b.right() < limit && b.bottom() < limit {
                let (left, top) = (b.left() as i32 - 1, b.top() as i32 - 1);
                let (right, bottom) = (b.right() as i32 + 1, b.bottom() as i32 + 1);
                let mut mask = Mask::new((right - left) as u32, (bottom - top) as u32)?;
                let place = Transform::from_translate(-left as f32, -top as f32);
                mask.fill_path(&path, FillRule::Winding, true, place);
                glyph.left = left;
                glyph.top = -top;
                glyph.width = right - left;
                glyph.cover = mask.take();
            }
        }
        Some(glyph)
    }

    pub fn glyph(&mut self, size: u16, c: char) -> &Glyph {
        if !self.glyphs.contains_key(&(size, c)) {
            if self.glyphs.len() >= MAX_GLYPHS {
                self.glyphs.clear();
            }
            let glyph = self.rasterize(size, c).unwrap_or_default();
            self.glyphs.insert((size, c), glyph);
        }
        &self.glyphs[&(size, c)]
    }

    /// Height of a capital letter. Text is centred with it, so that it looks
    /// centred whatever the font says about its lines.
    pub fn capital(&mut self, size: u16) -> i32 {
        // One row of the drawing is empty.
        self.glyph(size, 'H').top - 1
    }

    pub fn width(&mut self, size: u16, text: &str) -> i32 {
        let width: f32 = text.chars().map(|c| self.glyph(size, c).advance).sum();
        width as i32 + 1
    }

    /// One line, cut with an ellipsis if it is wider than `room`.
    pub fn fit(&mut self, size: u16, text: &str, room: i32) -> String {
        let text = clean(text);
        if self.width(size, &text) <= room {
            return text;
        }
        let mut used = self.glyph(size, '…').advance + 1.0;
        let mut out = String::new();
        for c in text.chars() {
            used += self.glyph(size, c).advance;
            if used > room as f32 {
                break;
            }
            out.push(c);
        }
        out.truncate(out.trim_end().len());
        out.push('…');
        out
    }

    /// Lines no wider than `room`, at most `most` of them.
    pub fn wrap(&mut self, size: u16, text: &str, room: i32, most: usize) -> Vec<String> {
        let text = clean(text);
        let mut lines = Vec::new();
        let mut rest = text.trim();
        while !rest.is_empty() && lines.len() + 1 < most {
            let (mut used, mut end, mut space) = (1.0, rest.len(), None);
            for (i, c) in rest.char_indices() {
                if c == ' ' {
                    space = Some(i);
                }
                used += self.glyph(size, c).advance;
                if used > room as f32 && c != ' ' {
                    // At least one character, or it would never end.
                    end = space
                        .unwrap_or(i)
                        .max(rest.chars().next().map_or(1, char::len_utf8));
                    break;
                }
            }
            lines.push(rest[..end].trim_end().to_string());
            rest = rest[end..].trim_start();
        }
        if !rest.is_empty() {
            lines.push(self.fit(size, rest, room));
        }
        lines
    }
}

/// Without line breaks or other characters that are not drawn.
fn clean(text: &str) -> String {
    text.chars()
        .take(LONGEST)
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .filter(|c| !c.is_control())
        .collect()
}
