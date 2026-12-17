//! The centre of the window: one or more panes side by side, each with its own tabs.

use super::*;
use crate::search_view::{SearchEvent, SearchView};

/// What a tab shows.
pub(super) enum TabView {
    File(Entity<FileView>),
    Search(Entity<SearchView>),
}

impl TabView {
    pub fn file(&self) -> Option<&Entity<FileView>> {
        match self {
            Self::File(view) => Some(view),
            Self::Search(_) => None,
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::File(view) => view.focus_handle(cx),
            Self::Search(view) => view.focus_handle(cx),
        }
    }

    fn entity_id(&self) -> gpui::EntityId {
        match self {
            Self::File(view) => view.entity_id(),
            Self::Search(view) => view.entity_id(),
        }
    }
}

/// One tab: a file view or the project search.
pub(super) struct Tab {
    /// Repo-relative for a file; the search tab's is its title.
    pub path: String,
    pub view: TabView,
    /// Opened by a single click in the tree: the next such open reuses this tab.
    pub preview: bool,
    /// Kept at the left of its pane, and not closed by ⌘W or "Close Others".
    pub pinned: bool,
    _subscription: Subscription,
}

/// A group of tabs with one of them showing.
pub(super) struct Pane {
    pub tabs: Vec<Tab>,
    pub active: Option<usize>,
    /// Panes with the same number are stacked in one column.
    column: usize,
    /// The column's share of the width, kept on its first pane.
    weight: f32,
}

impl Default for Pane {
    fn default() -> Self {
        Self {
            tabs: Vec::new(),
            active: None,
            column: 0,
            weight: 1.,
        }
    }
}

/// A column edge being dragged: the first pane of the column on its right, where the
/// pointer started, and the two columns' weights then.
#[derive(Clone, Copy)]
pub(super) struct PaneResize {
    right: usize,
    start_x: f32,
    weights: (f32, f32),
}

/// The narrowest a column gets when its edge is dragged, as a share of the two it sits between.
const MIN_COLUMN_SHARE: f32 = 0.15;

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
            view: TabView::File(view),
            preview,
            pinned: false,
            _subscription: subscription,
        }
    }

    /// The columns, left to right, as runs of pane indices.
    fn columns(&self) -> Vec<std::ops::Range<usize>> {
        let mut columns: Vec<std::ops::Range<usize>> = Vec::new();
        for (ix, pane) in self.panes.iter().enumerate() {
            match columns.last_mut() {
                Some(run) if self.panes[run.start].column == pane.column => run.end = ix + 1,
                _ => columns.push(ix..ix + 1),
            }
        }
        columns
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
        let found = self
            .pane()
            .tabs
            .iter()
            .position(|t| t.path == path && t.view.file().is_some());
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
        let view = pane.tabs[ix]
            .view
            .file()
            .cloned()
            .expect("the tab was found or made as a file");
        if let Some(line) = line {
            view.update(cx, |view, _| view.reveal_line(line));
        }
        window.focus(&view.focus_handle(cx));
        cx.notify();
        view
    }

    /// Project search: its tab, made in the current pane the first time, with the query ready
    /// to type over.
    pub(super) fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.review.clone() else {
            return;
        };
        let open = self.panes.iter().enumerate().find_map(|(pane, p)| {
            let ix = p.tabs.iter().position(|t| t.view.file().is_none())?;
            Some((pane, ix))
        });
        let (pane, ix) = match open {
            Some(place) => place,
            None => {
                let view = cx.new(|cx| SearchView::new(review, window, cx));
                let subscription =
                    cx.subscribe_in(&view, window, |this, _, event: &SearchEvent, window, cx| {
                        let SearchEvent::Open { path, line } = event;
                        this.open_file(path, Some(*line), true, window, cx);
                    });
                let tabs = &mut self.panes[self.pane].tabs;
                tabs.push(Tab {
                    path: "Search".into(),
                    view: TabView::Search(view),
                    preview: false,
                    pinned: false,
                    _subscription: subscription,
                });
                (self.pane, tabs.len() - 1)
            }
        };
        self.activate_tab(pane, ix, window, cx);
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
            let removed = self.panes.remove(pane);
            // The next pane down, if any, now leads the column and carries its width.
            if let Some(next) = self
                .panes
                .get_mut(pane)
                .filter(|p| p.column == removed.column)
            {
                next.weight = removed.weight;
            }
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

    /// Show the current file in a new pane, at the same line: to the right of this pane's
    /// column, or below this pane in the same column.
    pub(super) fn split(&mut self, down: bool, window: &mut Window, cx: &mut Context<Self>) {
        // Only a file splits; the search stays where it is.
        let Some((path, file)) = self
            .pane()
            .active_tab()
            .and_then(|tab| Some((tab.path.clone(), tab.view.file()?.clone())))
        else {
            return;
        };
        let line = file.read(cx).cursor_line();
        let tab = self.new_tab(&path, false, window, cx);
        if let (Some(line), Some(view)) = (line, tab.view.file()) {
            view.update(cx, |view, _| view.reveal_line(line));
        }
        let run = self
            .columns()
            .into_iter()
            .find(|run| run.contains(&self.pane))
            .unwrap_or(self.pane..self.pane + 1);
        let (at, column, weight) = if down {
            (self.pane + 1, self.pane().column, 1.)
        } else {
            // The new column takes half of this one's width.
            let half = self.panes[run.start].weight / 2.;
            self.panes[run.start].weight = half;
            self.next_column += 1;
            (run.end, self.next_column, half)
        };
        self.panes.insert(
            at,
            Pane {
                tabs: vec![tab],
                active: Some(0),
                column,
                weight,
            },
        );
        self.pane = at;
        self.focus_current(window, cx);
        cx.notify();
    }

    /// Pin or unpin a tab. Pinned tabs sit together at the left of their pane.
    fn toggle_pin(&mut self, pane: usize, ix: usize, cx: &mut Context<Self>) {
        let Some(p) = self.panes.get_mut(pane).filter(|p| ix < p.tabs.len()) else {
            return;
        };
        let active_view = p.active_tab().map(|tab| tab.view.entity_id());
        let mut tab = p.tabs.remove(ix);
        tab.pinned = !tab.pinned;
        tab.preview = false;
        let pinned = p.tabs.iter().filter(|t| t.pinned).count();
        p.tabs.insert(pinned, tab);
        p.active = p
            .tabs
            .iter()
            .position(|tab| Some(tab.view.entity_id()) == active_view);
        cx.notify();
    }

    /// Close every unpinned tab of `pane` but the one at `keep`.
    fn close_others(
        &mut self,
        pane: usize,
        keep: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = self.panes.get_mut(pane).filter(|p| keep < p.tabs.len()) else {
            return;
        };
        let kept = p.tabs[keep].view.entity_id();
        p.tabs
            .retain(|tab| tab.pinned || tab.view.entity_id() == kept);
        p.active = p.tabs.iter().position(|tab| tab.view.entity_id() == kept);
        self.pane = pane;
        self.focus_current(window, cx);
        cx.notify();
    }

    pub(super) fn drag_pane_edge(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(resize) = self.resizing_pane else {
            return;
        };
        if !event.dragging() {
            self.resizing_pane = None;
            return cx.notify();
        }
        let columns = self.columns();
        let Some(at) = columns.iter().position(|run| run.start == resize.right) else {
            self.resizing_pane = None;
            return;
        };
        if at == 0 {
            return;
        }
        let side = if self.panel_open && self.panel.is_some() {
            self.panel_width
        } else {
            0.
        };
        let width = (f32::from(window.viewport_size().width) - side).max(1.);
        let total: f32 = columns.iter().map(|run| self.panes[run.start].weight).sum();
        let both = resize.weights.0 + resize.weights.1;
        let moved = (f32::from(event.position.x) - resize.start_x) / width * total;
        let left = (resize.weights.0 + moved)
            .clamp(both * MIN_COLUMN_SHARE, both * (1. - MIN_COLUMN_SHARE));
        self.panes[columns[at - 1].start].weight = left;
        self.panes[resize.right].weight = both - left;
        cx.notify();
    }

    pub(super) fn release_pane_edge(
        &mut self,
        _: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.resizing_pane.take().is_some() {
            cx.notify();
        }
    }

    /// The handle on a column's left edge.
    fn render_pane_handle(&self, right: usize, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let dragging = self.resizing_pane.is_some_and(|r| r.right == right);
        let line = if dragging {
            t.border_focused
        } else {
            gpui::transparent_black()
        };
        div()
            .id(("pane-resize-handle", right))
            .absolute()
            .top_0()
            .bottom_0()
            .left(px(-3.))
            .w(px(6.))
            .cursor_col_resize()
            .occlude()
            .flex()
            .justify_center()
            .child(div().w(px(2.)).h_full().bg(line))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                    let columns = this.columns();
                    let Some(at) = columns.iter().position(|run| run.start == right) else {
                        return;
                    };
                    if at == 0 {
                        return;
                    }
                    let left = columns[at - 1].start;
                    if event.click_count >= 2 {
                        // Twice: the two columns share their width equally again.
                        let both = this.panes[left].weight + this.panes[right].weight;
                        this.panes[left].weight = both / 2.;
                        this.panes[right].weight = both / 2.;
                    } else {
                        this.resizing_pane = Some(PaneResize {
                            right,
                            start_x: f32::from(event.position.x),
                            weights: (this.panes[left].weight, this.panes[right].weight),
                        });
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(Self::drag_pane_edge))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release_pane_edge))
    }

    /// The right-click menu of a tab.
    fn render_tab_menu(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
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

    pub(super) fn active_view(&self) -> Option<Entity<FileView>> {
        self.pane()
            .active_tab()
            .and_then(|t| t.view.file().cloned())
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
        let columns = self.columns();
        let total: f32 = columns.iter().map(|run| self.panes[run.start].weight).sum();
        let mut row = h_flex().flex_1().min_w_0().h_full().items_start();
        for (at, run) in columns.into_iter().enumerate() {
            let first = run.start;
            let share = self.panes[first].weight / total.max(f32::EPSILON);
            let mut column = v_flex()
                .relative()
                .flex_none()
                .w(relative(share))
                .min_w_0()
                .h_full()
                .when(at > 0, |d| d.border_l_1().border_color(t.border_variant));
            for ix in run {
                let Some(tab) = self.panes[ix].active_tab() else {
                    continue;
                };
                column = column.child(
                    v_flex()
                        .id(("pane", ix))
                        .flex_1()
                        .flex_basis(px(0.))
                        .min_h_0()
                        .w_full()
                        .when(ix > first, |d| {
                            d.border_t_1().border_color(t.border_variant)
                        })
                        .capture_any_mouse_down(cx.listener(move |this, _, _, cx| {
                            if this.pane != ix && ix < this.panes.len() {
                                this.pane = ix;
                                cx.notify();
                            }
                        }))
                        .child(self.render_tab_bar(ix, cx))
                        .map(|d| match &tab.view {
                            TabView::File(view) => d
                                .child(self.render_breadcrumbs(&tab.path, view, cx))
                                .child(div().flex_1().min_h_0().child(view.clone())),
                            TabView::Search(view) => {
                                d.child(div().flex_1().min_h_0().child(view.clone()))
                            }
                        }),
                );
            }
            if at > 0 {
                column = column.child(self.render_pane_handle(first, cx));
            }
            row = row.child(column);
        }
        row = row.children(self.render_tab_menu(cx));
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
