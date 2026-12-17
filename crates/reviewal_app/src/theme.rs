//! Reviewal Night / Day: the "Instrument" identity as plain colour tokens.
//!
//! Graphite neutrals and hairlines, one signal colour (lime at night, olive by day), and one
//! colour per author. Any coloured *text* goes through [`readable`], which moves the colour's
//! lightness until it reaches the WCAG ratio against the surface it renders on.

use gpui::{rgb, App, Global, Hsla, Rgba, SharedString, WindowAppearance};

use crate::settings::{Settings, ThemeMode};

pub const TEXT_MIN: f32 = 4.5;
pub const NON_TEXT_MIN: f32 = 3.0;

pub const UI_FONT: &str = "Geist";
pub const MONO_FONT: &str = "Geist Mono";

/// The colours of code.
#[derive(Clone, Debug)]
pub struct Syntax {
    pub comment: Hsla,
    pub keyword: Hsla,
    pub function: Hsla,
    pub type_: Hsla,
    pub string: Hsla,
    pub constant: Hsla,
    pub operator: Hsla,
    pub punctuation: Hsla,
    pub property: Hsla,
    pub special: Hsla,
    pub tag: Hsla,
}

/// Every colour and font the app draws with, for Night or Day.
#[derive(Clone, Debug)]
pub struct Theme {
    pub dark: bool,
    /// Title bar, tab bar and status bar.
    pub chrome: Hsla,
    pub editor: Hsla,
    pub tab_active: Hsla,
    pub panel: Hsla,
    pub elevated: Hsla,
    pub border: Hsla,
    pub border_variant: Hsla,
    pub border_focused: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub placeholder: Hsla,
    /// The one signal colour: the Δ and the single primary action on screen.
    pub signal: Hsla,
    pub hover: Hsla,
    pub selected: Hsla,
    pub active_line: Hsla,
    pub line_number: Hsla,
    pub active_line_number: Hsla,
    pub added: Hsla,
    pub deleted: Hsla,
    pub modified: Hsla,
    pub warning: Hsla,
    pub error: Hsla,
    pub info: Hsla,
    pub success: Hsla,
    /// 0 human, 2 Codex, 3 Claude, 4 Copilot; the rest by name hash.
    pub players: [Hsla; 8],
    pub syntax: Syntax,
    /// From the settings file: the fonts, and the code size with its line height.
    pub ui_font: SharedString,
    pub mono_font: SharedString,
    pub code_size: f32,
    pub code_line_height: f32,
}

impl Global for Theme {}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

impl Theme {
    pub fn night() -> Self {
        Theme {
            dark: true,
            chrome: c(0x0e1013),
            editor: c(0x0e1013),
            tab_active: c(0x0e1013),
            panel: c(0x121519),
            elevated: c(0x161a1f),
            border: c(0x262b33),
            border_variant: c(0x1c2127),
            border_focused: c(0xa9cc2e),
            text: c(0xe6e8eb),
            muted: c(0x8a929c),
            placeholder: c(0x5d646d),
            signal: c(0xd4ff3a),
            hover: c(0x1b2026),
            selected: c(0x1f252d),
            active_line: c(0x14181d),
            line_number: c(0x5a616a),
            active_line_number: c(0xc4c9cf),
            added: c(0x3fb950),
            deleted: c(0xff7b72),
            modified: c(0x79c0ff),
            warning: c(0xe3b341),
            error: c(0xff7b72),
            info: c(0x79c0ff),
            success: c(0x3fb950),
            players: [
                c(0x6cb6ff),
                c(0xf778ba),
                c(0xf0883e),
                c(0xb79cf0),
                c(0x56d4c4),
                c(0xf2c879),
                c(0x8db8ff),
                c(0xff8f8f),
            ],
            syntax: Syntax {
                comment: c(0x7d8590),
                keyword: c(0xc5a3ff),
                function: c(0x8db8ff),
                type_: c(0xf2c879),
                string: c(0xb5e08a),
                constant: c(0xf59e7a),
                operator: c(0x9aa5b1),
                punctuation: c(0x8a929c),
                property: c(0xd7dce1),
                special: c(0x56d4c4),
                tag: c(0xff8f8f),
            },
            ui_font: UI_FONT.into(),
            mono_font: MONO_FONT.into(),
            code_size: 15.,
            code_line_height: 24.,
        }
    }

    pub fn day() -> Self {
        Theme {
            dark: false,
            chrome: c(0xf3f4f6),
            editor: c(0xffffff),
            tab_active: c(0xffffff),
            panel: c(0xf7f8fa),
            elevated: c(0xffffff),
            border: c(0xd5d9de),
            border_variant: c(0xe4e7eb),
            border_focused: c(0x4f6b00),
            text: c(0x16181b),
            muted: c(0x596169),
            placeholder: c(0x8a929c),
            signal: c(0x4f6b00),
            hover: c(0xeceef1),
            selected: c(0xe6e9ed),
            active_line: c(0xf6f7f9),
            line_number: c(0x8f969e),
            active_line_number: c(0x16181b),
            added: c(0x1a7f37),
            deleted: c(0xcf222e),
            modified: c(0x0969da),
            warning: c(0x9a6700),
            error: c(0xcf222e),
            info: c(0x0969da),
            success: c(0x1a7f37),
            players: [
                c(0x0969da),
                c(0xbf3989),
                c(0xbc4c00),
                c(0x8250df),
                c(0x0e8a7e),
                c(0x9a6700),
                c(0x2f6fb5),
                c(0xcf222e),
            ],
            syntax: Syntax {
                comment: c(0x6e7781),
                keyword: c(0x7b3fd0),
                function: c(0x0b5cc5),
                type_: c(0x8a5a00),
                string: c(0x2e7d32),
                constant: c(0xb3451e),
                operator: c(0x57606a),
                punctuation: c(0x6e7781),
                property: c(0x24292f),
                special: c(0x0e8a7e),
                tag: c(0xcf222e),
            },
            ui_font: UI_FONT.into(),
            mono_font: MONO_FONT.into(),
            code_size: 15.,
            code_line_height: 24.,
        }
    }

    /// The theme for a window: `REVIEWAL_THEME=night|day` wins, then the settings file's mode,
    /// then the system appearance. Fonts and the code size come from the settings.
    pub fn resolve(appearance: WindowAppearance, settings: &Settings) -> Self {
        let forced = match std::env::var("REVIEWAL_THEME").ok().as_deref() {
            Some("day") | Some("light") => ThemeMode::Day,
            Some("night") | Some("dark") => ThemeMode::Night,
            _ => settings.theme,
        };
        let mut theme = match forced {
            ThemeMode::Day => Theme::day(),
            ThemeMode::Night => Theme::night(),
            ThemeMode::System => match appearance {
                WindowAppearance::Light | WindowAppearance::VibrantLight => Theme::day(),
                _ => Theme::night(),
            },
        };
        theme.ui_font = settings.ui_font_family.clone().into();
        theme.mono_font = settings.buffer_font_family.clone().into();
        theme.code_size = settings.buffer_font_size;
        // The "comfortable" line height: the golden ratio, on whole pixels so rows stay crisp.
        theme.code_line_height = (settings.buffer_font_size * 1.618).round();
        theme
    }

    pub fn player(&self, slot: usize) -> Hsla {
        self.players[slot % self.players.len()]
    }
}

pub fn theme(cx: &App) -> &Theme {
    cx.global::<Theme>()
}

fn luminance(c: Hsla) -> f32 {
    let rgb: Rgba = c.into();
    let ch = |v: f32| {
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * ch(rgb.r) + 0.7152 * ch(rgb.g) + 0.0722 * ch(rgb.b)
}

/// WCAG contrast ratio of two opaque colours.
pub fn contrast(a: Hsla, b: Hsla) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// `fg` with its lightness moved (away from `bg`) until it reaches `min` contrast on `bg`.
/// Hue and saturation are kept, so a yellow stays recognisably yellow.
pub fn readable(fg: Hsla, bg: Hsla, min: f32) -> Hsla {
    let mut c = fg.opacity(1.0);
    if contrast(c, bg) >= min {
        return c;
    }
    let darken = luminance(bg) > 0.18;
    for _ in 0..50 {
        c.l = if darken {
            (c.l - 0.02).max(0.0)
        } else {
            (c.l + 0.02).min(1.0)
        };
        if contrast(c, bg) >= min || c.l <= 0.0 || c.l >= 1.0 {
            break;
        }
    }
    c
}

/// `top` (with alpha) composited over an opaque `bottom`.
pub fn blend(top: Hsla, bottom: Hsla) -> Hsla {
    let (t, b): (Rgba, Rgba) = (top.into(), bottom.into());
    let a = t.a;
    Rgba {
        r: t.r * a + b.r * (1. - a),
        g: t.g * a + b.g * (1. - a),
        b: t.b * a + b.b * (1. - a),
        a: 1.,
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::hsla;

    #[test]
    fn readable_reaches_the_target_in_both_directions() {
        let light_bg = hsla(0., 0., 0.98, 1.);
        let yellow = hsla(45. / 360., 0.8, 0.5, 1.);
        let fixed = readable(yellow, light_bg, TEXT_MIN);
        assert!(contrast(fixed, light_bg) >= TEXT_MIN);
        assert_eq!(fixed.h, yellow.h, "hue is kept");

        let dark_bg = hsla(220. / 360., 0.13, 0.18, 1.);
        let dim = hsla(270. / 360., 0.4, 0.35, 1.);
        assert!(contrast(readable(dim, dark_bg, TEXT_MIN), dark_bg) >= TEXT_MIN);
        let white = hsla(0., 0., 1., 1.);
        assert_eq!(readable(white, dark_bg, TEXT_MIN), white);
    }

    #[test]
    fn theme_text_meets_its_ratios() {
        for t in [Theme::night(), Theme::day()] {
            assert!(contrast(t.text, t.chrome) >= 7.0);
            assert!(contrast(t.muted, t.chrome) >= TEXT_MIN);
            assert!(contrast(t.muted, t.panel) >= TEXT_MIN);
            assert!(contrast(t.syntax.comment, t.editor) >= TEXT_MIN);
        }
    }
}
