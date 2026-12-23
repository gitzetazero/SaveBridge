//! SaveBridge's look: green on plain surfaces, and Windows' own typeface.

use std::sync::Arc;

use eframe::egui::{
    Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, Style,
    TextStyle, Theme, Visuals, vec2,
};

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub struct Palette {
    pub window: Color32,
    pub side: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    /// Only for what needs a decision.
    pub amber: Color32,
    pub field: Color32,
}

const LIGHT: Palette = Palette {
    window: rgb(0xffffff),
    side: rgb(0xf3f6f6),
    text: rgb(0x1d2426),
    muted: rgb(0x566266),
    line: rgb(0xd5dcdd),
    accent: rgb(0x0b6e69),
    on_accent: rgb(0xffffff),
    amber: rgb(0x9a5700),
    field: rgb(0xffffff),
};

const DARK: Palette = Palette {
    window: rgb(0x22272a),
    side: rgb(0x1b2022),
    text: rgb(0xf0f3f3),
    muted: rgb(0xaab4b7),
    line: rgb(0x3d4549),
    accent: rgb(0x8fd6cd),
    on_accent: rgb(0x14201f),
    amber: rgb(0xf2b65a),
    field: rgb(0x171b1d),
};

pub fn palette(dark: bool) -> &'static Palette {
    if dark { &DARK } else { &LIGHT }
}

/// The name of the bold typeface.
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

fn style(style: &mut Style, dark: bool) {
    let p = palette(dark);
    let mut v = if dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.panel_fill = p.window;
    v.window_fill = p.window;
    v.window_stroke = Stroke::new(1.0, p.line);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    v.extreme_bg_color = p.field;
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent.gamma_multiply(0.35);
    v.selection.stroke = Stroke::new(2.0, p.accent);
    let states = &mut v.widgets;
    for w in [
        &mut states.noninteractive,
        &mut states.inactive,
        &mut states.hovered,
        &mut states.active,
        &mut states.open,
    ] {
        w.corner_radius = CornerRadius::same(6);
        w.bg_fill = p.window;
        w.weak_bg_fill = p.window;
        w.bg_stroke = Stroke::new(1.0, p.line);
        w.fg_stroke = Stroke::new(1.0, p.text);
        w.expansion = 0.0;
    }
    // A pointed-at or focused control has a green edge.
    states.hovered.bg_stroke = Stroke::new(1.0, p.accent);
    states.active.bg_stroke = Stroke::new(2.0, p.accent);
    style.visuals = v;
    style.spacing.item_spacing = vec2(10.0, 8.0);
    style.spacing.button_padding = vec2(14.0, 7.0);
    style.spacing.interact_size.y = 32.0;
    let sizes = [
        (TextStyle::Body, 15.0),
        (TextStyle::Button, 15.0),
        (TextStyle::Small, 13.0),
        (TextStyle::Monospace, 18.0),
    ];
    for (name, size) in sizes {
        style.text_styles.insert(name, FontId::proportional(size));
    }
    let heading = FontId::new(24.0, bold());
    style.text_styles.insert(TextStyle::Heading, heading);
}

pub fn apply(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    fonts.families.insert(bold(), fallback);
    let folder = std::env::var_os("WINDIR").unwrap_or_else(|| r"C:\Windows".into());
    let folder = std::path::Path::new(&folder).join("Fonts");
    for (family, file) in [
        (FontFamily::Proportional, "segoeui.ttf"),
        (bold(), "seguisb.ttf"),
    ] {
        // Without it, the built-in typeface is used.
        if let Ok(bytes) = std::fs::read(folder.join(file)) {
            let data = Arc::new(FontData::from_owned(bytes));
            fonts.font_data.insert(file.into(), data);
            let names = fonts.families.get_mut(&family).expect("added above");
            names.insert(0, file.into());
        }
    }
    ctx.set_fonts(fonts);
    ctx.style_mut_of(Theme::Light, |s| style(s, false));
    ctx.style_mut_of(Theme::Dark, |s| style(s, true));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color32, b: Color32) -> f32 {
        let light = |c: Color32| {
            let part = |v: u8| {
                let v = f32::from(v) / 255.0;
                if v <= 0.040_45 {
                    v / 12.92
                } else {
                    ((v + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * part(c.r()) + 0.7152 * part(c.g()) + 0.0722 * part(c.b())
        };
        let (a, b) = (light(a), light(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_can_be_read() {
        for p in [&LIGHT, &DARK] {
            for back in [p.window, p.side] {
                for front in [p.text, p.muted, p.accent, p.amber] {
                    let c = contrast(front, back);
                    assert!(c >= 4.5, "{front:?} on {back:?}: {c}");
                }
            }
            assert!(contrast(p.on_accent, p.accent) >= 4.5);
        }
    }
}
