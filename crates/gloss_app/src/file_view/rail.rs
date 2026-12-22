//! The notes rail: step and note cards in a column beside the code instead of between its
//! lines, so a long explanation never pushes away the code it explains. The card whose lines
//! are in view is lit and kept on screen, and a band joins each card to its lines.

use super::*;
use gpui::{Bounds, ContentMask, Hsla, PathBuilder};

const RAIL_WIDTH: f32 = 380.;
const BAND_WIDTH: f32 = 44.;
/// A view narrower than this keeps its cards between the lines.
const RAIL_MIN_VIEW: f32 = 900.;
/// The space above and below a card in the rail.
const CARD_GAP: f32 = 5.;

/// What a band joins: a card, and the rows of the lines it is about.
struct Band {
    card: usize,
    rows: (usize, usize),
    color: Hsla,
    lit: bool,
}

impl FileView {
    /// Whether the cards are in the rail (and not between the lines).
    pub(super) fn has_rail(&self) -> bool {
        self.rail_on && !self.cards.is_empty()
    }

    /// The view was laid out `width` wide: the rail needs room, a narrow pane goes without.
    pub(super) fn set_width(&mut self, width: Pixels, cx: &mut Context<Self>) {
        let on = width >= px(RAIL_MIN_VIEW);
        if on != self.rail_on {
            self.rail_on = on;
            self.refresh(cx);
            cx.notify();
        }
    }

    /// The lines on screen (1-based, inclusive), once the list has measured its rows.
    fn visible_lines(&self) -> Option<(u32, u32)> {
        let viewport = self.list.viewport_bounds();
        let mut lines: Option<(u32, u32)> = None;
        for ix in self.list.logical_scroll_top().item_ix..self.rows.len() {
            let Some(bounds) = self.list.bounds_for_item(ix) else {
                break;
            };
            if bounds.top() >= viewport.bottom() {
                break;
            }
            if let Row::Line(n) = self.rows[ix] {
                lines = Some((lines.map_or(n, |l| l.0), n));
            }
        }
        lines
    }

    /// Light the card whose lines are in view and bring it to the top of the rail.
    pub(super) fn follow_scroll(&mut self) {
        if !self.has_rail() {
            self.in_view = None;
            return;
        }
        let Some((first, last)) = self.visible_lines() else {
            return;
        };
        let spans: Vec<_> = self
            .cards
            .iter()
            .map(|c| (!c.resolved).then_some((c.seed.start_line, c.seed.end_line, c.is_current)))
            .collect();
        let in_view = card_in_view(&spans, first, last);
        if in_view != self.in_view {
            self.in_view = in_view;
            if let Some(ix) = in_view {
                // To the top of the rail, so a long explanation has the whole column.
                self.rail.scroll_to(ListOffset {
                    item_ix: ix,
                    offset_in_item: px(0.),
                });
            }
        }
    }

    /// The frame a card sits in: beside the gutter between the lines, edge to edge in the rail.
    pub(super) fn card_frame(&self) -> gpui::Div {
        if self.has_rail() {
            div().pr(px(14.)).py(px(CARD_GAP))
        } else {
            div().pl(px(self.gutter_width())).pr(px(24.)).py(px(2.))
        }
    }

    /// The bands and the rail, to the right of the code.
    pub(super) fn render_rail(&mut self, t: &Theme, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let count = self.cards.iter().filter(|c| !c.resolved).count();
        let file = crate::tree::file_name(&self.path).to_uppercase();
        let rail = v_flex()
            .w(px(RAIL_WIDTH))
            .flex_none()
            .h_full()
            .bg(t.panel)
            .child(
                h_flex()
                    .h(px(34.))
                    .flex_none()
                    .pr(px(14.))
                    .child(readout(format!("NOTES · {file} · {count}"), cx))
                    .child(div().flex_1())
                    .child(readout("follows scroll", cx)),
            )
            // The list draws rows it has scrolled past: keep them out of the heading.
            .child(
                v_flex().flex_1().min_h_0().overflow_hidden().child(
                    list(
                        self.rail.clone(),
                        cx.processor(|this: &mut Self, ix, window, cx| {
                            let t = theme(cx).clone();
                            this.render_card(ix, &t, window, cx)
                        }),
                    )
                    .flex_1()
                    .min_h_0(),
                ),
            );
        [self.render_bands(t), rail.into_any_element()]
    }

    /// The strip between code and rail, where each card's band runs from its lines to it.
    fn render_bands(&self, t: &Theme) -> AnyElement {
        let row_of = |line: u32| self.rows.iter().position(|r| *r == Row::Line(line));
        let bands: Vec<Band> = self
            .cards
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.resolved)
            .filter_map(|(ix, c)| {
                Some(Band {
                    card: ix,
                    rows: (row_of(c.seed.start_line)?, row_of(c.seed.end_line)?),
                    color: t.player(c.slot),
                    lit: self.in_view == Some(ix),
                })
            })
            .collect();
        let (code, rail, ground) = (self.list.clone(), self.rail.clone(), t.panel);
        canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                window.with_content_mask(Some(ContentMask { bounds }), |window| {
                    // The lit band last, over the others.
                    for band in bands
                        .iter()
                        .filter(|b| !b.lit)
                        .chain(bands.iter().filter(|b| b.lit))
                    {
                        let (Some(from), Some(to)) =
                            (code_span(&code, band.rows), rail.bounds_for_item(band.card))
                        else {
                            continue;
                        };
                        // A card half scrolled out of the rail keeps the part of its band
                        // that still has somewhere to go.
                        let shown = rail.viewport_bounds();
                        let to = (
                            (to.top() + px(CARD_GAP)).max(shown.top()),
                            (to.bottom() - px(CARD_GAP)).min(shown.bottom()),
                        );
                        if to.1 <= to.0 {
                            continue;
                        }
                        paint_band(bounds, from, to, band.color, band.lit, ground, window);
                    }
                });
            },
        )
        .w(px(BAND_WIDTH))
        .flex_none()
        .h_full()
        .bg(t.panel)
        .into_any_element()
    }
}

/// The card to light when lines `first..=last` are on screen, from each open card's
/// (first line, last line, is the current step): the current step if its lines show, else the
/// first card that starts in view, else one that runs through it.
fn card_in_view(cards: &[Option<(u32, u32, bool)>], first: u32, last: u32) -> Option<usize> {
    let pick = |want: &dyn Fn(u32, bool) -> bool| {
        cards.iter().position(|c| {
            c.is_some_and(|(start, end, current)| {
                start <= last && first <= end && want(start, current)
            })
        })
    };
    pick(&|_, current| current)
        .or_else(|| pick(&|start, _| start >= first))
        .or_else(|| pick(&|_, _| true))
}

/// Where the rows `first..=last` are on screen, top and bottom, cut to the code's viewport.
/// None when they are wholly above or below it.
fn code_span(code: &ListState, (first, last): (usize, usize)) -> Option<(Pixels, Pixels)> {
    let viewport = code.viewport_bounds();
    let top_row = code.logical_scroll_top().item_ix;
    if last < top_row {
        return None;
    }
    let top = if first < top_row {
        viewport.top()
    } else {
        code.bounds_for_item(first)?.top().max(viewport.top())
    };
    let bottom = code
        .bounds_for_item(last)
        .map_or(viewport.bottom(), |b| b.bottom().min(viewport.bottom()));
    (top < viewport.bottom() && bottom > top).then_some((top, bottom))
}

/// A band across `strip` from the span `from` on its left edge to the span `to` on its right:
/// a faint fill between two hairline curves, as merge tools join the two sides of a change.
fn paint_band(
    strip: Bounds<Pixels>,
    from: (Pixels, Pixels),
    to: (Pixels, Pixels),
    color: Hsla,
    lit: bool,
    ground: Hsla,
    window: &mut Window,
) {
    let (left, right) = (strip.left(), strip.right());
    let middle = left + strip.size.width / 2.;
    // To (`x`, `b`) from a point at height `a` on the other edge, level at both ends.
    let curve = |path: &mut PathBuilder, x: Pixels, a: Pixels, b: Pixels| {
        path.cubic_bezier_to(point(x, b), point(middle, a), point(middle, b));
    };
    let mut fill = PathBuilder::fill();
    fill.move_to(point(left, from.0));
    curve(&mut fill, right, from.0, to.0);
    fill.line_to(point(right, to.1));
    curve(&mut fill, left, to.1, from.1);
    fill.close();
    if let Ok(path) = fill.build() {
        window.paint_path(path, color.opacity(if lit { 0.16 } else { 0.07 }));
    }
    let edge = if lit {
        color
    } else {
        blend(color.opacity(0.35), ground)
    };
    for (a, b) in [(from.0, to.0), (from.1, to.1)] {
        let mut line = PathBuilder::stroke(px(1.));
        line.move_to(point(left, a));
        curve(&mut line, right, a, b);
        if let Ok(path) = line.build() {
            window.paint_path(path, edge);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_current_step_wins_while_its_lines_show() {
        let cards = [
            Some((5, 9, false)),
            Some((20, 24, true)),
            Some((22, 23, false)),
        ];
        assert_eq!(card_in_view(&cards, 1, 30), Some(1));
        // Scrolled past it: the first card that starts in view.
        assert_eq!(card_in_view(&cards, 1, 12), Some(0));
    }

    #[test]
    fn a_long_card_stays_lit_while_the_view_is_inside_it() {
        let cards = [Some((10, 400, false)), None, Some((300, 310, false))];
        assert_eq!(card_in_view(&cards, 100, 140), Some(0));
        assert_eq!(card_in_view(&cards, 290, 330), Some(2));
        assert_eq!(card_in_view(&cards, 410, 450), None);
    }
}
