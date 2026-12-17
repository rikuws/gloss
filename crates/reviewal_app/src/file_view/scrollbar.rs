//! The file view's scrollbar: a thumb of our own over the list.

use super::*;

impl FileView {
    /// (thumb top, thumb height, viewport height, scrollable distance), once the list has been laid out.
    pub(super) fn scrollbar_metrics(&self) -> Option<(Pixels, Pixels, Pixels, Pixels)> {
        let viewport = self.list.viewport_bounds().size.height;
        let max = self.list.max_offset_for_scrollbar().height;
        if viewport <= px(0.) || max <= px(0.) {
            return None;
        }
        let offset = self.list.scroll_px_offset_for_scrollbar().y.abs().min(max);
        // Never taller than the track, however small the window gets.
        let thumb = (viewport * (viewport / (viewport + max)))
            .max(px(28.))
            .min(viewport);
        let top = (viewport - thumb) * (offset / max);
        Some((top, thumb, viewport, max))
    }

    pub(super) fn render_scrollbar(
        &self,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let (top, thumb, viewport, _) = self.scrollbar_metrics()?;
        let marks = self.track_marks(t).into_iter().map(|(from, to, color)| {
            let total = self.rows.len().max(1) as f32;
            let y = viewport * (from as f32 / total);
            let height = (viewport * ((to - from) as f32 / total)).max(px(2.));
            div()
                .absolute()
                .top(y.min(viewport - px(2.)))
                .right_0()
                .w(px(3.))
                .h(height)
                .bg(color)
        });
        let dragging = self.scroll_drag.is_some();
        let color = t.muted.opacity(if dragging { 0.4 } else { 0.25 });
        let hover = t.muted.opacity(0.4);
        Some(
            div()
                .absolute()
                .top_0()
                .right_0()
                .bottom_0()
                .w(px(12.))
                .children(marks)
                .child(
                    div()
                        .id("scroll-thumb")
                        .absolute()
                        .top(top)
                        .right(px(2.))
                        .w(px(6.))
                        .h(thumb)
                        .rounded(px(3.))
                        .bg(color)
                        .hover(move |d| d.bg(hover))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, event: &MouseDownEvent, _, cx| {
                                let offset = this.list.scroll_px_offset_for_scrollbar().y.abs();
                                this.scroll_drag = Some((event.position.y, offset));
                                this.list.scrollbar_drag_started();
                                cx.stop_propagation();
                                cx.notify();
                            }),
                        ),
                ),
        )
    }

    /// Where the changes and notes are, along the track: runs of rows as (first, end, colour).
    /// Placed by row, not by pixel, so a tall card shifts what is below it slightly.
    fn track_marks(&self, t: &Theme) -> Vec<(usize, usize, gpui::Hsla)> {
        let Some(doc) = &self.doc else {
            return Vec::new();
        };
        let mut marks: Vec<(usize, usize, gpui::Hsla)> = Vec::new();
        for (ix, row) in self.rows.iter().enumerate() {
            let color = match row {
                Row::Line(n) => {
                    let added = (*n as usize)
                        .checked_sub(1)
                        .and_then(|i| doc.added.get(i))
                        .copied()
                        .unwrap_or(false);
                    added.then_some(t.added)
                }
                Row::Removed(..) => Some(t.deleted),
                Row::Card(card) => self.cards.get(*card).map(|c| t.player(c.slot)),
                Row::Marker | Row::Composer => None,
            };
            let Some(color) = color else { continue };
            match marks.last_mut() {
                Some((_, end, last)) if *end == ix && *last == color => *end = ix + 1,
                _ => marks.push((ix, ix + 1, color)),
            }
        }
        marks
    }

    pub(super) fn scrollbar_dragged(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let Some((start_y, start_offset)) = self.scroll_drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.end_scrollbar_drag(cx);
            return;
        }
        let Some((_, thumb, viewport, max)) = self.scrollbar_metrics() else {
            return;
        };
        let track = viewport - thumb;
        if track <= px(0.) {
            return;
        }
        let offset =
            (start_offset + max * ((event.position.y - start_y) / track)).clamp(px(0.), max);
        self.list
            .set_offset_from_scrollbar(gpui::point(px(0.), -offset));
        cx.notify();
    }

    pub(super) fn end_scrollbar_drag(&mut self, cx: &mut Context<Self>) {
        if self.scroll_drag.take().is_some() {
            self.list.scrollbar_drag_ended();
            cx.notify();
        }
    }
}
