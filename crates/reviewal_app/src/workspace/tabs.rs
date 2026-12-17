//! A pane's tab bar: its tabs, the menu on a right-click, and dragging a tab to a new place.

use super::panes::{Tab, TabView};
use super::*;

impl Workspace {
    /// The right-click menu of a tab.
    pub(super) fn render_tab_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (position, pane, ix) = self.tab_menu?;
        let tab = self.panes.get(pane)?.tabs.get(ix)?;
        let t = theme(cx).clone();
        let hover = t.hover;
        let item = |id: &'static str, text: &'static str, key: Option<String>| {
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
        };
        let separator = || div().h(px(1.)).my(px(4.)).bg(t.border_variant);
        let pin = if tab.pinned { "Unpin Tab" } else { "Pin Tab" };
        let path = tab.path.clone();
        let menu = v_flex()
            .id("tab-menu")
            .occlude()
            .min_w(px(220.))
            .p(px(4.))
            .rounded(px(8.))
            .bg(t.elevated)
            .border_1()
            .border_color(t.border)
            .shadow_lg()
            .text_color(t.text)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.tab_menu = None;
                cx.notify();
            }))
            .child(
                item("tab-menu-close", "Close", Some(key_label("W"))).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.tab_menu = None;
                        this.close_tab(pane, ix, window, cx);
                    },
                )),
            )
            .child(
                item("tab-menu-close-others", "Close Others", None).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.tab_menu = None;
                        this.close_others(pane, ix, window, cx);
                    },
                )),
            )
            .child(separator())
            .child(
                item("tab-menu-pin", pin, None).on_click(cx.listener(move |this, _, _, cx| {
                    this.tab_menu = None;
                    this.toggle_pin(pane, ix, cx);
                })),
            )
            .child(separator())
            .child(
                item("tab-menu-split-right", "Split Right", Some(key_label("\\"))).on_click(
                    cx.listener(move |this, _, window, cx| {
                        this.tab_menu = None;
                        this.activate_tab(pane, ix, window, cx);
                        this.split(false, window, cx);
                    }),
                ),
            )
            .child(
                item("tab-menu-split-down", "Split Down", None).on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.tab_menu = None;
                        this.activate_tab(pane, ix, window, cx);
                        this.split(true, window, cx);
                    },
                )),
            )
            .child(separator())
            .child(
                item("tab-menu-copy-path", "Copy Path", None).on_click(cx.listener(
                    move |this, _, _, cx| {
                        this.tab_menu = None;
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(path.clone()));
                        cx.notify();
                    },
                )),
            );
        Some(
            deferred(
                anchored()
                    .position(position)
                    .snap_to_window_with_margin(px(8.))
                    .child(menu),
            )
            .with_priority(1),
        )
    }

    pub(super) fn render_tab_bar(
        &self,
        pane_ix: usize,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = theme(cx).clone();
        let pane = &self.panes[pane_ix];
        let current = pane_ix == self.pane;
        let mut bar = h_flex()
            .h(px(TAB_BAR_HEIGHT))
            .w_full()
            .flex_none()
            .overflow_hidden()
            .bg(t.chrome);
        for (ix, tab) in pane.tabs.iter().enumerate() {
            let active = pane.active == Some(ix);
            let name = crate::tree::file_name(&tab.path).to_string();
            let (glyph, path) = match &tab.view {
                TabView::File(_) => (crate::file_icon::file_icon(&name), tab.path.clone()),
                TabView::Search(view) => (
                    Icon::Search,
                    format!("Project search: {}", view.read(cx).query(cx)),
                ),
            };
            let hover = t.hover;
            let drop_bg = t.selected;
            let drag_name = SharedString::from(name.clone());
            bar = bar.child(
                h_flex()
                    .id(("tab", pane_ix * 1000 + ix))
                    .group("tab")
                    .h_full()
                    .flex_none()
                    .gap(px(6.))
                    .pl(px(12.))
                    .pr(px(6.))
                    .cursor_pointer()
                    .border_r_1()
                    .border_color(t.border_variant)
                    .when(active, |d| d.bg(t.tab_active))
                    .when(!active, |d| d.border_b_1())
                    .child(icon(glyph, 14., t.muted))
                    .child(
                        label(name)
                            .text_color(if active && current { t.text } else { t.muted })
                            .when(tab.preview, |d| d.italic()),
                    )
                    .when(tab.pinned, |d| {
                        d.child(
                            div()
                                .size(px(18.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(icon(Icon::Pin, 12., t.muted)),
                        )
                    })
                    .when(!tab.pinned, |d| {
                        d.child(
                            div()
                                .id(("tab-close", pane_ix * 1000 + ix))
                                .size(px(18.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(4.))
                                .invisible()
                                .group_hover("tab", |d| d.visible())
                                .hover(move |d| d.bg(hover))
                                .child(icon(Icon::X, 12., t.muted))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close_tab(pane_ix, ix, window, cx);
                                })),
                        )
                    })
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                            this.tab_menu = Some((event.position, pane_ix, ix));
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    // The path, unless the tab's menu is open where it would appear.
                    .when(self.tab_menu.is_none(), |d| {
                        d.tooltip(move |_, cx| tooltip(path.clone(), cx))
                    })
                    .on_drag(
                        DraggedTab {
                            pane: pane_ix,
                            ix,
                            name: drag_name,
                        },
                        |tab, _, _, cx| cx.new(|_| tab.clone()),
                    )
                    .drag_over::<DraggedTab>(move |d, _, _, _| d.bg(drop_bg))
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
                        this.move_tab((dragged.pane, dragged.ix), (pane_ix, ix), window, cx);
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.activate_tab(pane_ix, ix, window, cx);
                    })),
            );
        }
        let last = pane.tabs.len();
        let drop_bg = t.selected;
        bar.child(
            div()
                .flex_1()
                .h_full()
                .border_b_1()
                .border_color(t.border_variant)
                .drag_over::<DraggedTab>(move |d, _, _, _| d.bg(drop_bg))
                .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
                    this.move_tab((dragged.pane, dragged.ix), (pane_ix, last), window, cx);
                })),
        )
    }

    /// Move the tab at `from` (pane, index) to where `to` is; the index may be one past the
    /// end. Into another pane the tab goes before `to`, and a pane left empty closes.
    fn move_tab(
        &mut self,
        from: (usize, usize),
        to: (usize, usize),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panes = self.panes.len();
        if from.0 >= panes || to.0 >= panes || from.1 >= self.panes[from.0].tabs.len() {
            return;
        }
        if from.0 == to.0 {
            let pane = &mut self.panes[from.0];
            // Pinned tabs move among themselves, and the others among themselves.
            let pinned = pane.tabs.iter().filter(|t| t.pinned).count();
            let to_ix = if pane.tabs[from.1].pinned {
                to.1.min(pinned.saturating_sub(1))
            } else {
                to.1.max(pinned)
            };
            let Some(order) = tab_order(pane.tabs.len(), from.1, to_ix) else {
                return;
            };
            let active = pane
                .active
                .and_then(|a| order.iter().position(|ix| *ix == a));
            let mut tabs: Vec<Option<Tab>> = pane.tabs.drain(..).map(Some).collect();
            pane.tabs = order.iter().filter_map(|ix| tabs[*ix].take()).collect();
            pane.active = active;
        } else {
            let source = &mut self.panes[from.0];
            let mut tab = source.tabs.remove(from.1);
            // A pin belongs to the pane it was made in.
            tab.pinned = false;
            source.active = match source.active {
                _ if source.tabs.is_empty() => None,
                Some(active) if active > from.1 || active >= source.tabs.len() => {
                    Some(active.saturating_sub(1))
                }
                other => other,
            };
            let target = &mut self.panes[to.0];
            // A file the pane already shows keeps its tab; the dragged one is let go.
            let ix = match target.tabs.iter().position(|t| t.path == tab.path) {
                Some(ix) => ix,
                None => {
                    let pinned = target.tabs.iter().filter(|t| t.pinned).count();
                    let ix = to.1.clamp(pinned, target.tabs.len());
                    target.tabs.insert(ix, tab);
                    ix
                }
            };
            target.active = Some(ix);
            self.pane = to.0;
            self.drop_if_empty(from.0);
            self.focus_current(window, cx);
        }
        cx.notify();
    }
}

/// A tab while it is being dragged along the tab bar.
#[derive(Clone)]
struct DraggedTab {
    pane: usize,
    ix: usize,
    name: SharedString,
}

impl Render for DraggedTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        h_flex()
            .h(px(TAB_BAR_HEIGHT))
            .px(px(12.))
            .gap(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(t.border)
            .bg(t.elevated)
            .child(icon(crate::file_icon::file_icon(&self.name), 14., t.muted))
            .child(label(self.name.clone()).text_color(t.text))
    }
}

/// The new order of `len` tabs after the one at `from` is dropped on position `to`
/// (`to == len` means after the last). `None` when nothing would move.
fn tab_order(len: usize, from: usize, to: usize) -> Option<Vec<usize>> {
    if from >= len || to > len {
        return None;
    }
    // Dropped on a tab to its right, it lands after that tab; to its left, before it.
    let target = if to > from { to.min(len - 1) } else { to };
    if target == from {
        return None;
    }
    let mut order: Vec<usize> = (0..len).filter(|ix| *ix != from).collect();
    order.insert(target, from);
    Some(order)
}

/// A key with this platform's command modifier, as menus show it.
fn key_label(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("⌘{key}")
    } else {
        format!("Ctrl-{key}")
    }
}

#[cfg(test)]
mod tests {
    use super::tab_order;

    #[test]
    fn a_dropped_tab_takes_the_place_it_was_dropped_on() {
        assert_eq!(tab_order(4, 0, 2), Some(vec![1, 2, 0, 3]));
        assert_eq!(tab_order(4, 3, 1), Some(vec![0, 3, 1, 2]));
        assert_eq!(tab_order(3, 0, 3), Some(vec![1, 2, 0]));
    }

    #[test]
    fn a_tab_dropped_where_it_is_does_not_move() {
        assert_eq!(tab_order(3, 1, 1), None);
        assert_eq!(tab_order(3, 2, 3), None);
        assert_eq!(tab_order(3, 5, 0), None);
    }
}
