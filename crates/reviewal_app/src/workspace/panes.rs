//! The centre of the window: one or more panes side by side, each with its own tabs.

use super::*;

pub(super) struct Tab {
    pub path: String,
    pub view: Entity<FileView>,
    /// Opened by a single click in the tree: the next such open reuses this tab.
    pub preview: bool,
    _subscription: Subscription,
}

#[derive(Default)]
pub(super) struct Pane {
    pub tabs: Vec<Tab>,
    pub active: Option<usize>,
}

impl Pane {
    pub fn active_tab(&self) -> Option<&Tab> {
        self.active.and_then(|ix| self.tabs.get(ix))
    }
}

impl Workspace {
    pub(super) fn pane(&self) -> &Pane {
        &self.panes[self.pane]
    }

    fn new_tab(
        &mut self,
        path: &str,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Tab {
        let review = self
            .review
            .clone()
            .expect("a file is only opened inside a repository");
        let view = cx.new(|cx| FileView::new(review, path.to_string(), cx));
        let subscription = cx.subscribe_in(
            &view,
            window,
            |this, _, event: &FileViewEvent, window, cx| this.file_view_event(event, window, cx),
        );
        Tab {
            path: path.to_string(),
            view,
            preview,
            _subscription: subscription,
        }
    }

    /// Open `path` (repo-relative) in a tab of the current pane and, when given, put `line`
    /// in view. A preview tab is reused by the next preview.
    pub(super) fn open_file(
        &mut self,
        path: &str,
        line: Option<u32>,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<FileView> {
        let found = self.pane().tabs.iter().position(|t| t.path == path);
        let ix = match found {
            Some(ix) => {
                if !preview {
                    self.panes[self.pane].tabs[ix].preview = false;
                }
                ix
            }
            None => {
                let tab = self.new_tab(path, preview, window, cx);
                let pane = &mut self.panes[self.pane];
                match pane.tabs.iter().position(|t| t.preview).filter(|_| preview) {
                    Some(ix) => {
                        pane.tabs[ix] = tab;
                        ix
                    }
                    None => {
                        pane.tabs.push(tab);
                        pane.tabs.len() - 1
                    }
                }
            }
        };
        let pane = &mut self.panes[self.pane];
        pane.active = Some(ix);
        let view = pane.tabs[ix].view.clone();
        if let Some(line) = line {
            view.update(cx, |view, _| view.reveal_line(line));
        }
        window.focus(&view.focus_handle(cx));
        cx.notify();
        view
    }

    /// Give the keys to what the current pane shows, or to the window when it shows nothing.
    fn focus_current(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.pane().active_tab() {
            Some(tab) => window.focus(&tab.view.focus_handle(cx)),
            None => window.focus(&self.focus),
        }
    }

    fn activate_tab(
        &mut self,
        pane: usize,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.panes.get(pane).is_none_or(|p| ix >= p.tabs.len()) {
            return;
        }
        self.pane = pane;
        self.panes[pane].active = Some(ix);
        self.focus_current(window, cx);
        cx.notify();
    }

    /// Drop a pane that has no tabs left, unless it is the only one.
    fn drop_if_empty(&mut self, pane: usize) {
        if self.panes.len() > 1 && self.panes[pane].tabs.is_empty() {
            self.panes.remove(pane);
            if self.pane > pane || self.pane >= self.panes.len() {
                self.pane = self.pane.saturating_sub(1);
            }
        }
    }

    pub(super) fn close_tab(
        &mut self,
        pane: usize,
        ix: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.panes.get_mut(pane).filter(|p| ix < p.tabs.len()) else {
            return;
        };
        p.tabs.remove(ix);
        p.active = match p.active {
            _ if p.tabs.is_empty() => None,
            Some(active) if active > ix || active >= p.tabs.len() => Some(active.saturating_sub(1)),
            other => other,
        };
        self.drop_if_empty(pane);
        self.focus_current(window, cx);
        cx.notify();
    }

    pub(super) fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let pane = &mut self.panes[self.pane];
        let (Some(active), n) = (pane.active, pane.tabs.len() as isize) else {
            return;
        };
        pane.active = Some((active as isize + delta).rem_euclid(n) as usize);
        self.focus_current(window, cx);
        cx.notify();
    }

    pub(super) fn cycle_pane(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.panes.len() as isize;
        self.pane = (self.pane as isize + delta).rem_euclid(n) as usize;
        self.focus_current(window, cx);
        cx.notify();
    }

    /// Show the current file in a new pane to the right of this one, at the same line.
    pub(super) fn split_right(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.pane().active_tab() else {
            return;
        };
        let (path, line) = (tab.path.clone(), tab.view.read(cx).cursor_line());
        let tab = self.new_tab(&path, false, window, cx);
        if let Some(line) = line {
            tab.view.update(cx, |view, _| view.reveal_line(line));
        }
        self.pane += 1;
        self.panes.insert(
            self.pane,
            Pane {
                tabs: vec![tab],
                active: Some(0),
            },
        );
        self.focus_current(window, cx);
        cx.notify();
    }

    pub(super) fn active_view(&self) -> Option<Entity<FileView>> {
        self.pane().active_tab().map(|t| t.view.clone())
    }

    fn render_tab_bar(&self, pane_ix: usize, cx: &mut Context<Self>) -> impl IntoElement {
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
            let name = tab.path.rsplit('/').next().unwrap_or(&tab.path).to_string();
            let path = tab.path.clone();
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
                    .child(icon(crate::file_icon::file_icon(&name), 14., t.muted))
                    .child(
                        label(name)
                            .text_color(if active && current { t.text } else { t.muted })
                            .when(tab.preview, |d| d.italic()),
                    )
                    .child(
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
                    .tooltip(move |_, cx| tooltip(path.clone(), cx))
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
            let Some(order) = tab_order(pane.tabs.len(), from.1, to.1) else {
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
            let tab = source.tabs.remove(from.1);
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
                    let ix = to.1.min(target.tabs.len());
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

    /// The panes, left to right, or the empty state when nothing is open.
    pub(super) fn render_centre(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        if self.panes.iter().all(|pane| pane.tabs.is_empty()) {
            return v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(self.render_empty(cx))
                .into_any_element();
        }
        let mut row = h_flex().flex_1().min_w_0().h_full().items_start();
        for (ix, pane) in self.panes.iter().enumerate() {
            let Some(tab) = pane.active_tab() else {
                continue;
            };
            row = row.child(
                v_flex()
                    .id(("pane", ix))
                    .flex_1()
                    .flex_basis(px(0.))
                    .min_w_0()
                    .h_full()
                    .when(ix > 0, |d| d.border_l_1().border_color(t.border_variant))
                    .capture_any_mouse_down(cx.listener(move |this, _, _, cx| {
                        if this.pane != ix && ix < this.panes.len() {
                            this.pane = ix;
                            cx.notify();
                        }
                    }))
                    .child(self.render_tab_bar(ix, cx))
                    .child(self.render_breadcrumbs(&tab.path, &tab.view, cx))
                    .child(div().flex_1().min_h_0().child(tab.view.clone())),
            );
        }
        row.into_any_element()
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
