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
    pub(super) fn focus_current(&self, window: &mut Window, cx: &mut Context<Self>) {
        match self.pane().active_tab() {
            Some(tab) => window.focus(&tab.view.focus_handle(cx)),
            None => window.focus(&self.focus),
        }
    }

    pub(super) fn activate_tab(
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
    pub(super) fn drop_if_empty(&mut self, pane: usize) {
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
    pub(super) fn toggle_pin(&mut self, pane: usize, ix: usize, cx: &mut Context<Self>) {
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
    pub(super) fn close_others(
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

    pub(super) fn active_view(&self) -> Option<Entity<FileView>> {
        self.pane()
            .active_tab()
            .and_then(|t| t.view.file().cloned())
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
