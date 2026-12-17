//! One row of the file: a line of code with its gutter and ribbon, a removed line shown in
//! place, and the marker above the current step. Also the sideways scroll the rows share.

use super::*;

impl FileView {
    pub(super) fn render_row(
        &mut self,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = theme(cx).clone();
        match self.rows.get(ix).cloned() {
            Some(Row::Line(n)) => self.render_line(n, &t, cx),
            Some(Row::Removed(hunk, i)) => self.render_removed(hunk, i, &t),
            Some(Row::Marker) => self.render_marker(&t, cx),
            Some(Row::Card(card)) => self.render_card(card, &t, window, cx),
            Some(Row::Composer) => self.render_composer_block(&t, window, cx),
            None => div().into_any_element(),
        }
    }

    /// A row of code: one line high, or as tall as its wrapped text.
    fn code_row(&self, t: &Theme) -> gpui::Div {
        let row = div()
            .flex()
            .flex_row()
            .w_full()
            .font_family(t.mono_font.clone())
            .text_size(px(t.code_size))
            .line_height(px(t.code_line_height));
        if self.metrics.2 {
            row.min_h(px(t.code_line_height))
        } else {
            row.items_center().h(px(t.code_line_height))
        }
    }

    /// The code beside the gutter. Unwrapped, it is clipped to the view and shifted by the
    /// sideways scroll; `after` (the blame hint) follows the text. Wrapped, it takes the width
    /// there is.
    fn code_cell(
        &self,
        text: gpui::StyledText,
        after: Option<gpui::Div>,
        over: Option<AnyElement>,
    ) -> gpui::Div {
        if self.metrics.2 {
            return div()
                .relative()
                .flex_1()
                .min_w_0()
                .pl(px(10.))
                .child(text)
                .children(after)
                .children(over);
        }
        div()
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .child(
                h_flex()
                    .h_full()
                    .flex_none()
                    .ml(px(-self.scroll_x))
                    .child(
                        div()
                            .pl(px(10.))
                            .flex_none()
                            .whitespace_nowrap()
                            .child(text),
                    )
                    .children(after),
            )
            .children(over)
    }

    /// The furthest the code can scroll sideways: the widest line just fits, with a margin.
    pub(super) fn max_scroll_x(&self) -> f32 {
        let Some(doc) = &self.doc else { return 0. };
        let content = doc.widest as f32 * self.metrics.0 * CHAR_WIDTH_EM + 10. + 48.;
        let room = f32::from(self.list.viewport_bounds().size.width) - self.gutter_width();
        (content - room).max(0.)
    }

    /// A sideways wheel or trackpad movement (or Shift with the wheel) scrolls long lines.
    /// Returns whether the event was a sideways scroll (and so must not also scroll the list).
    pub(super) fn scroll_sideways(
        &mut self,
        event: &ScrollWheelEvent,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.metrics.2 {
            return false;
        }
        let delta = event.delta.pixel_delta(px(self.metrics.1));
        let (dx, dy) = (f32::from(delta.x), f32::from(delta.y));
        let dx = if event.modifiers.shift && dx == 0. {
            dy
        } else {
            dx
        };
        let sideways = event.modifiers.shift || dx.abs() > dy.abs();
        if dx == 0. || !sideways {
            return false;
        }
        let x = (self.scroll_x - dx).clamp(0., self.max_scroll_x());
        if x != self.scroll_x {
            self.scroll_x = x;
            cx.notify();
        }
        true
    }

    fn gutter(
        &self,
        number: Option<u32>,
        ribbon: Option<gpui::Hsla>,
        bar: Option<gpui::Hsla>,
        active: bool,
        t: &Theme,
    ) -> gpui::Div {
        let clear = gpui::transparent_black();
        // Stretched to the row, so the ribbon and the diff bar run the full height of a
        // wrapped line while its number stays on the first line.
        div()
            .flex()
            .flex_row()
            .h_full()
            .flex_none()
            .w(px(self.gutter_width()))
            .child(div().w(px(3.)).flex_none().bg(ribbon.unwrap_or(clear)))
            .child(
                div()
                    .flex_1()
                    .pr(px(10.))
                    .flex()
                    .justify_end()
                    .text_color(if active {
                        t.active_line_number
                    } else {
                        t.line_number
                    })
                    .children(number.map(|n| n.to_string())),
            )
            .child(div().w(px(2.)).flex_none().bg(bar.unwrap_or(clear)))
    }

    fn render_line(&mut self, n: u32, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(doc) = &self.doc else {
            return div().into_any_element();
        };
        let ix = (n as usize).saturating_sub(1);
        let text = doc.lines.get(ix).map_or("", String::as_str);
        let empty = LineColors::new();
        let colors = doc.colors.get(ix).unwrap_or(&empty);
        let added = doc.added.get(ix).copied().unwrap_or(false);
        let is_cursor = self.cursor_line() == Some(n);
        let caret = self
            .selection
            .filter(|s| is_cursor && self.focused && s.head.col <= text.len())
            .map(|s| s.head.col);
        let selected = self.selection.and_then(|s| s.on_line(n, text.len()));
        // Never hide the diff: the current line's tint gives way to the added tint, and the
        // selection is laid under the characters it covers.
        let bg = if added {
            blend(t.added.opacity(0.13), t.editor)
        } else if is_cursor && self.selection.is_some_and(|s| s.is_empty()) {
            t.active_line
        } else {
            t.editor
        };
        let selection_color = t.players[0].opacity(0.28);
        let ribbon = self
            .ribbons
            .get(ix)
            .copied()
            .flatten()
            .map(|slot| t.player(slot));
        let found = self
            .find
            .as_ref()
            .map(|f| f.marks_on(n, t.signal))
            .unwrap_or_default();
        let changed = doc
            .word_added
            .get(&ix)
            .into_iter()
            .flatten()
            .map(|r| (r.clone(), t.added.opacity(0.32)))
            .collect();
        let chosen = selected
            .iter()
            .filter(|(range, _)| !range.is_empty())
            .map(|(range, _)| (range.clone(), selection_color))
            .collect();
        let marks = word_diff::overlay(word_diff::overlay(changed, chosen), found);
        // A selection that runs on past the line's end shows it took the line break too.
        let line_break = selected.is_some_and(|(_, onward)| onward).then(|| {
            div()
                .flex_none()
                .w(px(t.code_size * 0.5))
                .h_full()
                .bg(selection_color)
        });
        // Who wrote the cursor line, as a quiet hint after the code.
        let blame = is_cursor
            .then(|| self.render_blame_hint(n, t, cx))
            .flatten();
        let styled = code_line_marked(text, colors, &marks, &self.problem_marks(ix, t), t);
        // The laid-out text answers "which character is under the pointer" and "where does
        // the cursor go", whatever the font, the sideways scroll or the wrapping.
        let layout = styled.layout().clone();
        let caret = caret.map(|col| {
            let (layout, color, height) = (layout.clone(), t.players[0], t.code_line_height);
            canvas(
                |_, _, _| (),
                move |_, _, window, _| {
                    if let Some(at) = layout.position_for_index(col) {
                        let size = gpui::size(px(2.), px(height));
                        window.paint_quad(gpui::fill(gpui::Bounds::new(at, size), color));
                    }
                },
            )
            .absolute()
            .size_full()
            .into_any_element()
        });
        let after = match (line_break, blame) {
            // Wrapped, the hint sits on a line of its own and the break is not drawn.
            (_, blame) if self.metrics.2 => blame.map(|hint| h_flex().child(hint)),
            (None, None) => None,
            (line_break, blame) => Some(
                h_flex()
                    .h_full()
                    .flex_none()
                    .children(line_break)
                    .children(blame),
            ),
        };
        let (down, moved, menu) = (layout.clone(), layout.clone(), layout);
        self.code_row(t)
            .id(("line", n as usize))
            .bg(bg)
            .child(self.gutter(Some(n), ribbon, added.then_some(t.added), is_cursor, t))
            .child(self.code_cell(styled, after, caret))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    let pos = this.position_at(n, &down, event.position);
                    this.line_mouse_down(pos, event, window, cx);
                }),
            )
            .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
                if this.dragging {
                    let pos = this.position_at(n, &moved, event.position);
                    this.line_mouse_move(pos, event, cx);
                } else if event.pressed_button.is_none() {
                    let over = moved.index_for_position(event.position).ok();
                    this.pointer_over_code(n, over, event.position, cx);
                }
            }))
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if !*over {
                    this.resting = None;
                    this.leave_hover(cx);
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus);
                    // Right-clicking outside the selection moves the cursor there first.
                    if !this.selected_lines().is_some_and(|(a, b)| a <= n && n <= b) {
                        let pos = this.position_at(n, &menu, event.position);
                        this.set_cursor(pos);
                    }
                    this.menu = Some(event.position);
                    this.end_hover();
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    fn render_removed(&self, hunk: usize, i: usize, t: &Theme) -> AnyElement {
        let Some(doc) = &self.doc else {
            return div().into_any_element();
        };
        let Some(h) = doc.hunks.get(hunk) else {
            return div().into_any_element();
        };
        let text = expand_tabs(h.removed.get(i).map_or("", String::as_str));
        let empty = LineColors::new();
        let colors = (h.old_start as usize + i)
            .checked_sub(1)
            .and_then(|ix| doc.base_colors.get(ix))
            .unwrap_or(&empty);
        let marks: Vec<_> = doc
            .word_removed
            .get(hunk)
            .and_then(|lines| lines.get(i))
            .into_iter()
            .flatten()
            .map(|r| (r.clone(), t.deleted.opacity(0.32)))
            .collect();
        self.code_row(t)
            .bg(blend(t.deleted.opacity(0.13), t.editor))
            .child(self.gutter(None, None, Some(t.deleted), false, t))
            .child(self.code_cell(code_line_marked(&text, colors, &marks, &[], t), None, None))
            .into_any_element()
    }

    /// One row above the current step's first line: "Step 2/3 · <title>" in the author's colour.
    fn render_marker(&self, t: &Theme, _cx: &mut Context<Self>) -> AnyElement {
        let Some(m) = &self.marker else {
            return div().into_any_element();
        };
        let accent = t.player(m.slot);
        h_flex()
            .h(px(t.code_line_height))
            .pl(px(self.gutter_width()))
            .gap(px(8.))
            .child(div().w(px(16.)).h(px(2.)).flex_none().bg(accent))
            .child(
                div()
                    .font_family(t.mono_font.clone())
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(readable(accent, t.editor, TEXT_MIN))
                    .flex_none()
                    .child(format!("Step {}/{}", m.n, m.total)),
            )
            .child(
                small(keep_last_word(&m.title))
                    .text_color(t.muted)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis(),
            )
            .into_any_element()
    }
}
