//! The file tree's scrollbar: a thumb of our own that shows the position and can be dragged.

use super::ReviewPanel;
use crate::theme::Theme;
use gpui::prelude::*;
use gpui::{div, point, px, Context, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels};

impl ReviewPanel {
    /// (thumb top, thumb height, viewport height, scrollable distance) once the tree is laid out.
    fn tree_scrollbar_metrics(&self) -> Option<(Pixels, Pixels, Pixels, Pixels)> {
        let handle = self.tree_scroll.0.borrow().base_handle.clone();
        let viewport = handle.bounds().size.height;
        let max = handle.max_offset().height;
        if viewport <= px(0.) || max <= px(0.) {
            return None;
        }
        let offset = handle.offset().y.abs().min(max);
        let thumb = (viewport * (viewport / (viewport + max)))
            .max(px(28.))
            .min(viewport);
        let top = (viewport - thumb) * (offset / max);
        Some((top, thumb, viewport, max))
    }

    pub(super) fn render_tree_scrollbar(
        &self,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let (top, thumb, ..) = self.tree_scrollbar_metrics()?;
        let dragging = self.tree_drag.is_some();
        let hover = t.muted.opacity(0.4);
        Some(
            div()
                .id("tree-scroll-thumb")
                .absolute()
                .top(top)
                .right(px(2.))
                .w(px(6.))
                .h(thumb)
                .rounded(px(3.))
                .bg(t.muted.opacity(if dragging { 0.4 } else { 0.25 }))
                .hover(move |d| d.bg(hover))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, event: &MouseDownEvent, _, cx| {
                        let handle = this.tree_scroll.0.borrow().base_handle.clone();
                        this.tree_drag = Some((event.position.y, handle.offset().y.abs()));
                        cx.stop_propagation();
                        cx.notify();
                    }),
                ),
        )
    }

    pub(super) fn tree_scrollbar_dragged(
        &mut self,
        event: &MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some((start_y, start_offset)) = self.tree_drag else {
            return;
        };
        if event.pressed_button != Some(MouseButton::Left) {
            self.tree_drag = None;
            cx.notify();
            return;
        }
        let Some((_, thumb, viewport, max)) = self.tree_scrollbar_metrics() else {
            return;
        };
        let track = viewport - thumb;
        if track <= px(0.) {
            return;
        }
        let offset =
            (start_offset + max * ((event.position.y - start_y) / track)).clamp(px(0.), max);
        let handle = self.tree_scroll.0.borrow().base_handle.clone();
        handle.set_offset(point(handle.offset().x, -offset));
        cx.notify();
    }
}
