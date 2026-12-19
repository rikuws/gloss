//! The small design system shared by the chrome, the panel and the cards.
//!
//! Type scale (information never goes below 12px, overlines excepted):
//!   body 14 · byline 14 semibold · readout 12 mono muted · overline 11 mono caps · chip 12 mono

use crate::theme::{blend, readable, theme, Theme, NON_TEXT_MIN, TEXT_MIN};
use gloss_core::{Actor, ActorKind};
use gpui::prelude::*;
use gpui::{
    canvas, div, fill, point, px, AnyView, App, Div, FontWeight, Hsla, PathBuilder, Pixels, Point,
    SharedString, Stateful, Window,
};

pub use lucide_icons::Icon;

const ICON_FONT: &str = "lucide";

pub fn icon(icon: Icon, size: f32, color: Hsla) -> Div {
    div()
        .size(px(size))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .font_family(ICON_FONT)
        .text_size(px(size))
        .line_height(px(size))
        .text_color(color)
        .child(icon.unicode().to_string())
}

/// Gloss's mark, the bead: a disc with one curved highlight cut out of it in the upper left.
/// The same geometry as the app icon (`scripts/gloss-icon.swift`), without its tile: `color`
/// fills the disc and `ground`, the surface behind the mark, shows through the highlight.
pub fn mark(size: f32, color: Hsla, ground: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            window.paint_quad(fill(bounds, color).corner_radii(bounds.size.width / 2.));
            // The icon's highlight is a round-ended stroke 58 wide along a circle of radius
            // 143, from 98° to 172°, in a disc of radius 262. Here it is that stroke's outline.
            let radius = f32::from(bounds.size.width) / 2.;
            let (arc, half) = (radius * 143. / 262., radius * 29. / 262.);
            let centre = bounds.center();
            let at = |distance: f32, degrees: f32| -> Point<Pixels> {
                let (sin, cos) = degrees.to_radians().sin_cos();
                point(centre.x + px(distance * cos), centre.y - px(distance * sin))
            };
            let radii = |r: f32| point(px(r), px(r));
            let (outer, inner) = (arc + half, arc - half);
            let mut path = PathBuilder::fill();
            path.move_to(at(outer, 98.));
            path.arc_to(radii(outer), px(0.), false, false, at(outer, 172.));
            path.arc_to(radii(half), px(0.), false, false, at(inner, 172.));
            path.arc_to(radii(inner), px(0.), false, true, at(inner, 98.));
            path.arc_to(radii(half), px(0.), false, false, at(outer, 98.));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, ground);
            }
        },
    )
    .size(px(size))
    .flex_none()
}

pub fn h_flex() -> Div {
    div().flex().flex_row().items_center()
}

pub fn v_flex() -> Div {
    div().flex().flex_col()
}

/// Body text: 14px in the UI face.
pub fn label(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(14.))
        .line_height(px(20.))
        .child(text.into())
}

/// Small text: 12px in the UI face.
pub fn small(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(18.))
        .child(text.into())
}

/// Metadata as an instrument readout: 12px mono, muted.
pub fn readout(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .font_family(theme(cx).mono_font.clone())
        .text_size(px(12.))
        .line_height(px(18.))
        .text_color(theme(cx).muted)
        .child(text.into())
}

/// Overline: 11px mono caps, muted.
pub fn overline(text: &str, cx: &App) -> Div {
    div()
        .font_family(theme(cx).mono_font.clone())
        .text_size(px(11.))
        .line_height(px(16.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme(cx).muted)
        .child(text.to_uppercase())
}

/// Keep a short last word ("==", "on", "it") on the line before it: no lone word on the last line.
pub fn keep_last_word(text: &str) -> String {
    match text.trim_end().rsplit_once(' ') {
        Some((head, last)) if last.chars().count() <= 3 => format!("{head}\u{a0}{last}"),
        _ => text.to_string(),
    }
}

/// Author avatar: an author-coloured disc with a glyph that says what kind of author it is,
/// so identity never rests on colour alone.
pub fn avatar(actor: &Actor, slot: usize, size: f32, cx: &App) -> Div {
    let t = theme(cx);
    let bg = t.player(slot);
    let fg = readable(t.editor, bg, NON_TEXT_MIN);
    let glyph = match actor.kind {
        ActorKind::Agent => Icon::Sparkle,
        ActorKind::Human => Icon::User,
        ActorKind::Github => Icon::GitPullRequest,
    };
    div()
        .size(px(size))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(bg)
        .child(icon(glyph, (size * 0.62).round(), fg))
}

/// An outlined readout chip. With `toned`, the label and hairline take the tone (severities).
pub fn chip(
    text: impl Into<SharedString>,
    tone: Hsla,
    glyph: Option<Icon>,
    surface: Hsla,
    toned: bool,
    cx: &App,
) -> Div {
    let t = theme(cx);
    let fg = if toned {
        readable(tone, surface, TEXT_MIN)
    } else {
        t.muted
    };
    let border = if toned {
        blend(tone.opacity(0.45), surface)
    } else {
        t.border
    };
    h_flex()
        .flex_none()
        .gap(px(4.))
        .px(px(6.))
        .rounded(px(4.))
        .border_1()
        .border_color(border)
        .when_some(glyph, |d, g| {
            d.child(icon(g, 12., readable(tone, surface, NON_TEXT_MIN)))
        })
        .child(
            div()
                .font_family(theme(cx).mono_font.clone())
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(fg)
                .child(text.into()),
        )
}

/// How much a button stands out.
#[derive(Clone, Copy, PartialEq)]
pub enum ButtonStyle {
    /// No border until hovered.
    Subtle,
    /// Hairline border.
    Outlined,
    /// The one filled control on screen, in the given colour.
    Filled(Hsla),
}

/// A button being described, before it is rendered.
pub struct ButtonSpec {
    pub id: SharedString,
    pub label: SharedString,
    pub style: ButtonStyle,
    pub start: Option<Icon>,
    pub end: Option<Icon>,
    pub key: Option<SharedString>,
    pub tooltip: Option<SharedString>,
}

pub fn button(id: impl Into<SharedString>, label: impl Into<SharedString>) -> ButtonSpec {
    ButtonSpec {
        id: id.into(),
        label: label.into(),
        style: ButtonStyle::Subtle,
        start: None,
        end: None,
        key: None,
        tooltip: None,
    }
}

impl ButtonSpec {
    pub fn style(mut self, style: ButtonStyle) -> Self {
        self.style = style;
        self
    }
    pub fn start(mut self, icon: Icon) -> Self {
        self.start = Some(icon);
        self
    }
    pub fn end(mut self, icon: Icon) -> Self {
        self.end = Some(icon);
        self
    }
    pub fn key(mut self, key: impl Into<SharedString>) -> Self {
        self.key = Some(key.into());
        self
    }
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }

    pub fn build(self, cx: &App) -> Stateful<Div> {
        let t = theme(cx);
        let (fg, icon_fg) = match self.style {
            ButtonStyle::Filled(bg) => {
                let fg = readable(t.editor, bg, TEXT_MIN);
                (fg, fg)
            }
            ButtonStyle::Outlined => (t.text, t.text),
            ButtonStyle::Subtle => (t.text, t.muted),
        };
        let hover = t.hover;
        let weight = if matches!(self.style, ButtonStyle::Filled(_)) {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::NORMAL
        };
        let mut el = h_flex()
            .id(self.id)
            .flex_none()
            .gap(px(4.))
            .px(px(8.))
            .h(px(22.))
            .rounded(px(4.))
            .cursor_pointer()
            .border_1()
            .text_color(fg);
        el = match self.style {
            ButtonStyle::Filled(bg) => el.bg(bg).border_color(bg).hover(|d| d.opacity(0.9)),
            ButtonStyle::Outlined => el.border_color(t.border).hover(move |d| d.bg(hover)),
            ButtonStyle::Subtle => el
                .border_color(gpui::transparent_black())
                .hover(move |d| d.bg(hover)),
        };
        el = el
            .when_some(self.start, |d, g| d.child(icon(g, 14., icon_fg)))
            .child(
                div()
                    .text_size(px(12.))
                    .line_height(px(18.))
                    .font_weight(weight)
                    .child(self.label),
            )
            .when_some(self.end, |d, g| d.child(icon(g, 14., icon_fg)))
            .when_some(self.key, |d, k| {
                d.child(
                    div()
                        .font_family(theme(cx).mono_font.clone())
                        .text_size(px(12.))
                        .line_height(px(18.))
                        .text_color(fg.opacity(0.7))
                        .child(k),
                )
            });
        match self.tooltip {
            Some(text) => el.tooltip(move |_, cx| tooltip(text.clone(), cx)),
            None => el,
        }
    }
}

/// A square icon-only button.
pub fn icon_button(
    id: impl Into<SharedString>,
    glyph: Icon,
    tip: impl Into<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let t = theme(cx);
    let hover = t.hover;
    let tip: SharedString = tip.into();
    div()
        .id(id.into())
        .size(px(22.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |d| d.bg(hover))
        .child(icon(glyph, 14., t.muted))
        .tooltip(move |_, cx| tooltip(tip.clone(), cx))
}

struct TooltipView(SharedString);

impl Render for TooltipView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        div().pt(px(6.)).child(
            div()
                .max_w(px(420.))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(6.))
                .bg(t.elevated)
                .border_1()
                .border_color(t.border)
                .shadow_md()
                .text_size(px(12.))
                .line_height(px(18.))
                .text_color(t.text)
                .child(self.0.clone()),
        )
    }
}

/// One row of a pop-up menu: what it does and, when a key does the same, that key.
/// The caller adds what a click does.
pub fn menu_item(
    id: &'static str,
    text: impl Into<SharedString>,
    key: Option<String>,
    cx: &App,
) -> Stateful<Div> {
    let hover = theme(cx).hover;
    h_flex()
        .id(id)
        .h(px(26.))
        .px(px(8.))
        .gap(px(16.))
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |d| d.bg(hover))
        .child(small(text).text_size(px(13.)))
        .child(div().flex_1())
        .children(key.map(|k| readout(k, cx)))
}

/// The hairline between groups of menu items.
pub fn menu_separator(t: &Theme) -> Div {
    div().h(px(1.)).my(px(4.)).bg(t.border_variant)
}

/// A small on/off switch for a search option ("Aa", ".*"): a mono label, outlined when on.
/// The caller adds what a click does.
pub fn option_toggle(
    id: &'static str,
    text: &'static str,
    hint: &'static str,
    on: bool,
    t: &Theme,
) -> Stateful<Div> {
    let (selected, hover) = (t.selected, t.hover);
    div()
        .id(id)
        .h(px(24.))
        .min_w(px(26.))
        .px(px(5.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(if on {
            readable(t.border_focused, t.editor, NON_TEXT_MIN)
        } else {
            gpui::transparent_black()
        })
        .when(on, |d| d.bg(selected))
        .hover(move |d| d.bg(hover))
        .cursor_pointer()
        .font_family(t.mono_font.clone())
        .text_size(px(12.))
        .text_color(if on { t.text } else { t.muted })
        .child(text)
        .tooltip(move |_, cx| tooltip(hint, cx))
}

/// A key with this platform's command modifier, as menus and buttons show it: ⌘C or Ctrl-C.
pub fn key_label(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{key}")
    } else {
        format!("Ctrl-{key}")
    }
}

pub fn tooltip(text: impl Into<SharedString>, cx: &mut App) -> AnyView {
    let text = text.into();
    cx.new(|_| TooltipView(text)).into()
}
