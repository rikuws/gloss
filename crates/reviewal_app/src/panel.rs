//! The review panel: the agent's walkthrough above the changes and the file tree.
//! Fully keyboard-operable: ↑/↓ move through steps and files, Enter or Space opens (or expands a
//! folder), ←/→ collapse and expand; the selected row carries a focus ring while the panel has
//! focus. F switches the tree between changed files and every file.

use crate::review::{byline, color_slot, when, RepoReview, StepRef};
use crate::theme::{readable, theme, NON_TEXT_MIN, TEXT_MIN};
use crate::tree::{self, TreeRow};
use crate::ui::{
    avatar, button, h_flex, icon, keep_last_word, label, overline, readout, small, tooltip, v_flex,
    ButtonStyle, Icon,
};
use gpui::prelude::*;
use gpui::{
    actions, div, px, relative, uniform_list, AnyElement, App, Context, Entity, EventEmitter,
    FocusHandle, Focusable, FontWeight, Hsla, ScrollStrategy, Subscription,
    UniformListScrollHandle, Window,
};
use std::collections::{HashMap, HashSet};
use std::ops::Range;

const ROW_HEIGHT: f32 = 26.;

actions!(
    review_panel,
    [
        SelectNext,
        SelectPrevious,
        SelectFirst,
        SelectLast,
        Confirm,
        Collapse,
        Expand,
        ToggleAllFiles
    ]
);

pub enum PanelEvent {
    OpenStep(StepRef),
    OpenFile(String),
    /// "Trust Folder…" on the Restricted Mode notice.
    TrustFolder,
}

#[derive(Clone, PartialEq)]
enum NavItem {
    Step(StepRef),
    Tree(usize),
}

pub struct ReviewPanel {
    review: Entity<RepoReview>,
    focus: FocusHandle,
    /// Expanded folders in the file tree (repo-relative, unix separators).
    expanded: HashSet<String>,
    seeded: bool,
    /// false: the tree shows only changed and annotated files (and their folders).
    show_all: bool,
    /// Every file in the repository, listed when "All" is first shown and after each change.
    rows: Vec<TreeRow>,
    rows_key: Option<(u64, u64)>,
    expanded_generation: u64,
    tree_scroll: UniformListScrollHandle,
    /// Keyboard selection over [steps, tree rows] in that order.
    selected: Option<usize>,
    /// Navigable items as of the last render, used by the key handlers.
    nav: Vec<NavItem>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<PanelEvent> for ReviewPanel {}

impl Focusable for ReviewPanel {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl ReviewPanel {
    pub fn new(review: Entity<RepoReview>, cx: &mut Context<Self>) -> Self {
        let intel = review.read(cx).intel.clone();
        let subscriptions = [
            cx.observe(&review, |_, _, cx| cx.notify()),
            cx.observe(&intel, |_, _, cx| cx.notify()),
        ];
        Self {
            review,
            focus: cx.focus_handle(),
            expanded: HashSet::new(),
            seeded: false,
            show_all: false,
            rows: Vec::new(),
            rows_key: None,
            expanded_generation: 0,
            tree_scroll: UniformListScrollHandle::new(),
            selected: None,
            nav: Vec::new(),
            _subscriptions: subscriptions,
        }
    }

    pub fn toggle_all_files(&mut self, cx: &mut Context<Self>) {
        self.show_all = !self.show_all;
        self.expanded_generation += 1;
        cx.notify();
    }

    fn move_selection(&mut self, delta: isize, cx: &mut Context<Self>) {
        if self.nav.is_empty() {
            return;
        }
        let next = match self.selected {
            None => 0,
            Some(i) => (i as isize + delta).clamp(0, self.nav.len() as isize - 1) as usize,
        };
        self.set_selected(Some(next), cx);
    }

    fn set_selected(&mut self, ix: Option<usize>, cx: &mut Context<Self>) {
        self.selected = ix;
        if let Some(NavItem::Tree(row)) = ix.and_then(|i| self.nav.get(i)) {
            self.tree_scroll
                .scroll_to_item(*row, ScrollStrategy::Center);
        }
        cx.notify();
    }

    fn selected_tree_row(&self) -> Option<TreeRow> {
        match self.selected.and_then(|i| self.nav.get(i)) {
            Some(NavItem::Tree(ix)) => self.rows.get(*ix).cloned(),
            _ => None,
        }
    }

    fn toggle_dir(&mut self, path: &str, cx: &mut Context<Self>) {
        if !self.expanded.remove(path) {
            self.expanded.insert(path.to_string());
        }
        self.expanded_generation += 1;
        cx.notify();
    }

    fn activate(&mut self, item: NavItem, cx: &mut Context<Self>) {
        match item {
            NavItem::Step(step) => cx.emit(PanelEvent::OpenStep(step)),
            NavItem::Tree(ix) => {
                let Some(row) = self.rows.get(ix).cloned() else {
                    return;
                };
                if row.is_dir {
                    self.toggle_dir(&row.path, cx);
                } else {
                    cx.emit(PanelEvent::OpenFile(row.path));
                }
            }
        }
    }

    /// Rebuild the visible rows when the review, the mode or the expanded folders changed.
    fn rebuild_rows(&mut self, cx: &mut Context<Self>) {
        let review = self.review.read(cx);
        let key = (review.generation, self.expanded_generation);
        if self.rows_key == Some(key) {
            return; // hover and focus re-renders reuse the rows
        }
        self.rows_key = Some(key);
        let changed: HashMap<String, (char, u32, u32)> = review
            .changed_files
            .iter()
            .map(|f| (f.path.clone(), (f.status, f.added, f.removed)))
            .collect();
        let mut notes: HashMap<String, usize> = HashMap::new();
        for a in review.open_annotations() {
            *notes.entry(a.anchor.path.clone()).or_default() += 1;
        }
        if !self.seeded {
            self.seeded = true;
            self.expanded.extend(tree::parents(
                changed.keys().chain(notes.keys()).map(String::as_str),
            ));
        }
        let files: Vec<String> = if self.show_all {
            let all_files = review.all_files.clone();
            let mut files = all_files.to_vec();
            // Deleted files are not in the working tree but are still part of the change.
            files.extend(
                changed
                    .keys()
                    .filter(|p| all_files.binary_search(p).is_err())
                    .cloned(),
            );
            files
        } else {
            let mut set: HashSet<&String> = changed.keys().collect();
            set.extend(notes.keys());
            let mut files: Vec<String> = set.into_iter().cloned().collect();
            files.sort();
            files
        };
        self.rows = tree::build_rows(&files, &self.expanded, &changed, &notes);
    }

    /// Background and focus-ring colour for navigable row `ix`.
    fn row_chrome(&self, ix: usize, focused: bool, cx: &App) -> (Hsla, Hsla) {
        let t = theme(cx);
        let selected = self.selected == Some(ix);
        let clear = gpui::transparent_black();
        (
            if selected { t.selected } else { clear },
            if selected && focused {
                t.border_focused
            } else {
                clear
            },
        )
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let t = theme(cx).clone();
        let focused = self.focus.contains_focused(window, cx);
        let tree_offset = self
            .nav
            .iter()
            .position(|n| matches!(n, NavItem::Tree(_)))
            .unwrap_or(self.nav.len());
        let mut out = Vec::with_capacity(range.len());
        for ix in range {
            let Some(row) = self.rows.get(ix).cloned() else {
                break;
            };
            let nav_ix = tree_offset + ix;
            let (bg, ring) = self.row_chrome(nav_ix, focused, cx);
            let emphasised = row.status.is_some() || row.dirty;
            let glyph = match (row.is_dir, row.expanded) {
                (true, true) => Icon::FolderOpen,
                (true, false) => Icon::Folder,
                _ => Icon::File,
            };
            let hover = t.hover;
            let path = row.path.clone();
            let mut el = h_flex()
                .id(("tree-row", ix))
                .w_full()
                .h(px(ROW_HEIGHT))
                .gap(px(6.))
                .pr(px(6.))
                .pl(px(6. + row.depth as f32 * 14.))
                .rounded(px(6.))
                .cursor_pointer()
                .bg(bg)
                .border_1()
                .border_color(ring)
                .hover(move |d| d.bg(hover))
                .child(div().w(px(12.)).flex_none().when(row.is_dir, |d| {
                    d.child(icon(
                        if row.expanded {
                            Icon::ChevronDown
                        } else {
                            Icon::ChevronRight
                        },
                        12.,
                        t.muted,
                    ))
                }))
                .child(icon(glyph, 14., t.muted))
                .child(
                    label(row.name.clone())
                        .text_color(if emphasised { t.text } else { t.muted })
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis(),
                )
                .child(div().flex_1());
            if row.is_dir && !row.expanded && row.dirty {
                el = el.child(div().size(px(6.)).flex_none().rounded_full().bg(readable(
                    t.modified,
                    t.panel,
                    NON_TEXT_MIN,
                )));
            }
            if row.notes > 0 {
                el = el.child(
                    h_flex()
                        .gap(px(2.))
                        .flex_none()
                        .child(icon(Icon::MessageSquare, 12., t.muted))
                        .child(small(row.notes.to_string()).text_color(t.muted)),
                );
            }
            if row.added > 0 {
                el = el.child(
                    small(format!("+{}", row.added))
                        .flex_none()
                        .text_color(readable(t.added, t.panel, TEXT_MIN)),
                );
            }
            if row.removed > 0 {
                el = el.child(
                    small(format!("−{}", row.removed))
                        .flex_none()
                        .text_color(readable(t.deleted, t.panel, TEXT_MIN)),
                );
            }
            if let Some(st) = row.status {
                // The letter carries the meaning; colour is the secondary cue.
                let (letter, tone) = match st {
                    'A' | '?' => ("A", t.added),
                    'D' => ("D", t.deleted),
                    'R' => ("R", t.modified),
                    _ => ("M", t.modified),
                };
                el = el.child(
                    small(letter)
                        .w(px(10.))
                        .flex_none()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(readable(tone, t.panel, TEXT_MIN)),
                );
            }
            el = el
                .tooltip(move |_, cx| tooltip(path.clone(), cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.selected = Some(nav_ix);
                    window.focus(&this.focus);
                    this.activate(NavItem::Tree(ix), cx);
                }));
            out.push(el.into_any_element());
        }
        out
    }
}

impl ReviewPanel {
    /// A thumb for the file tree when it is longer than its space. It shows the position;
    /// scrolling is by wheel and keys.
    fn render_tree_scrollbar(&self, t: &crate::theme::Theme) -> Option<impl IntoElement> {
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
        Some(
            div()
                .absolute()
                .top(top)
                .right(px(2.))
                .w(px(6.))
                .h(thumb)
                .rounded(px(3.))
                .bg(t.muted.opacity(0.25)),
        )
    }
}

impl Render for ReviewPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rebuild_rows(cx);
        let t = theme(cx).clone();
        let focused = self.focus.contains_focused(window, cx);
        let review = self.review.read(cx);
        let mut nav: Vec<NavItem> = Vec::new();
        let mut header = v_flex()
            .id("review-header")
            .flex_none()
            .max_h(relative(0.55))
            .overflow_y_scroll()
            .pb(px(8.));

        // ---- Restricted Mode: language servers stay off until the folder is trusted
        if review.intel.read(cx).restricted() {
            header = header.child(
                v_flex()
                    .mx(px(8.))
                    .mt(px(8.))
                    .p(px(8.))
                    .gap(px(4.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(t.border_variant)
                    .bg(t.editor)
                    .child(
                        h_flex()
                            .gap(px(6.))
                            .child(icon(
                                Icon::AlertTriangle,
                                13.,
                                readable(t.warning, t.editor, NON_TEXT_MIN),
                            ))
                            .child(
                                small("Code intelligence is off").font_weight(FontWeight::SEMIBOLD),
                            ),
                    )
                    .child(
                        small(
                            "This folder is in Restricted Mode, so go to definition, references \
                             and hover info don't work until you trust it.",
                        )
                        .text_color(t.muted),
                    )
                    .child(
                        h_flex().pt(px(2.)).child(
                            button("trust-folder", "Trust Folder…")
                                .style(ButtonStyle::Outlined)
                                .tooltip("See what trusting allows, then trust this folder")
                                .build(cx)
                                .on_click(
                                    cx.listener(|_, _, _, cx| cx.emit(PanelEvent::TrustFolder)),
                                ),
                        ),
                    ),
            );
        }

        // ---- walkthrough
        if let Some(w) = review.walkthrough() {
            let total = w.steps.len();
            let current = review.current_index();
            let slot = color_slot(&w.actor);
            let accent = t.player(slot);
            let (author, model) = byline(&w.actor);
            let (ago, exact) = when(&w.created_at);
            let tip = format!("{}\n{exact}", w.title);
            // The title lives in the window's review bar; the panel says whose walkthrough it is.
            header = header.child(
                v_flex()
                    .px(px(12.))
                    .pt(px(16.))
                    .gap(px(6.))
                    .child(overline(&format!("Walkthrough · {total} steps"), cx))
                    .child(
                        h_flex()
                            .id("walkthrough-byline")
                            .gap(px(6.))
                            .flex_wrap()
                            .child(avatar(&w.actor, slot, 16., cx))
                            .child(small(author).text_color(t.text))
                            .when_some(model, |d, m| d.child(readout(m, cx)))
                            .child(readout(ago, cx))
                            .tooltip(move |_, cx| tooltip(tip.clone(), cx)),
                    ),
            );
            let mut list = v_flex().px(px(6.)).pt(px(8.)).gap(px(1.));
            for (i, s) in w.steps.iter().enumerate() {
                let ix = nav.len();
                let step = StepRef {
                    walkthrough_id: w.id.clone(),
                    index: i,
                };
                nav.push(NavItem::Step(step.clone()));
                let is_current = current == Some(i);
                let is_done = current.is_some_and(|c| i < c);
                let title =
                    keep_last_word(s.body.lines().next().unwrap_or("").trim_end_matches('.'));
                let file = s.anchor.path.rsplit('/').next().unwrap_or(&s.anchor.path);
                let loc = if s.anchor.end_line != s.anchor.start_line {
                    format!("{file}:{}–{}", s.anchor.start_line, s.anchor.end_line)
                } else {
                    format!("{file}:{}", s.anchor.start_line)
                };
                // Square readout badges: done = signal check, current = author colour, ahead = hairline.
                let badge_bg = if is_current { accent } else { t.panel };
                let badge_fg = if is_current {
                    readable(t.editor, badge_bg, TEXT_MIN)
                } else if is_done {
                    readable(t.signal, t.panel, TEXT_MIN)
                } else {
                    t.muted
                };
                let badge = div()
                    .size(px(20.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .bg(badge_bg)
                    .border_1()
                    .border_color(if is_current { badge_bg } else { t.border })
                    .child(if is_done {
                        icon(Icon::Check, 12., badge_fg)
                    } else {
                        div()
                            .font_family(t.mono_font.clone())
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(badge_fg)
                            .child((i + 1).to_string())
                    });
                let (bg, ring) = self.row_chrome(ix, focused, cx);
                let hover = t.hover;
                let body = s.body.clone();
                list = list.child(
                    h_flex()
                        .id(("step", i))
                        .gap(px(8.))
                        .items_start()
                        .px(px(6.))
                        .py(px(6.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .bg(if is_current { t.selected } else { bg })
                        .border_1()
                        .border_color(ring)
                        .hover(move |d| d.bg(hover))
                        .child(badge)
                        .child(
                            v_flex()
                                .min_w_0()
                                .flex_1()
                                .gap(px(2.))
                                .child(
                                    label(title)
                                        .text_color(if is_done { t.muted } else { t.text })
                                        .line_clamp(2),
                                )
                                .child(readout(loc, cx)),
                        )
                        .tooltip(move |_, cx| tooltip(body.clone(), cx))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.selected = Some(ix);
                            window.focus(&this.focus);
                            this.activate(NavItem::Step(step.clone()), cx);
                        })),
                );
            }
            header = header.child(list).child(
                h_flex()
                    .px(px(12.))
                    .pt(px(6.))
                    .gap(px(4.))
                    .child(readout("⌥[ ⌥]", cx))
                    .child(small("previous and next step").text_color(t.muted)),
            );
        } else {
            header = header.child(
                v_flex().px(px(12.)).pt(px(16.)).gap(px(2.)).child(label("No walkthrough yet").text_color(t.text)).child(
                    small("When an agent explains its change with `reviewal walkthrough`, its steps appear here.").text_color(t.muted),
                ),
            );
        }

        // ---- files: one tree, filtered to changed and annotated files unless "All" is on
        let n_changed = {
            let mut set: HashSet<&str> = review
                .changed_files
                .iter()
                .map(|f| f.path.as_str())
                .collect();
            set.extend(review.open_annotations().map(|a| a.anchor.path.as_str()));
            set.len()
        };
        let compared = match &review.base {
            Some(b) if b.label.starts_with("walkthrough base") => {
                format!(
                    "Compared with the walkthrough's start · {}",
                    &b.sha[..b.sha.len().min(7)]
                )
            }
            Some(b) => format!(
                "Compared with {} · {}",
                b.label,
                &b.sha[..b.sha.len().min(7)]
            ),
            None => "Compared with your last commit".to_string(),
        };
        let show_all = self.show_all;
        // Two-way switch: what changed (default) or every file in the repository.
        let segment = |id: &'static str, text: String, selected: bool, cx: &mut Context<Self>| {
            let hover = t.hover;
            let tip = if selected {
                "Showing these files"
            } else {
                "Switch the file tree (F)"
            };
            h_flex()
                .id(id)
                .px(px(6.))
                .py(px(1.))
                .rounded(px(4.))
                .cursor_pointer()
                .when(selected, |d| d.bg(t.selected))
                .when(!selected, |d| d.hover(move |d| d.bg(hover)))
                .child(small(text).text_color(if selected { t.text } else { t.muted }))
                .tooltip(move |_, cx| tooltip(tip, cx))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !selected {
                        this.toggle_all_files(cx);
                    }
                }))
        };
        let toggle = h_flex()
            .gap(px(1.))
            .p(px(1.))
            .rounded(px(6.))
            .border_1()
            .border_color(t.border_variant)
            .child(segment(
                "show-changed",
                format!("Changed {n_changed}"),
                !show_all,
                cx,
            ))
            .child(segment("show-all", "All".into(), show_all, cx));

        nav.extend((0..self.rows.len()).map(NavItem::Tree));
        self.nav = nav;
        if self.selected.is_some_and(|s| s >= self.nav.len()) {
            self.selected = None;
        }
        let empty = self.rows.is_empty();

        v_flex()
            .size_full()
            .bg(t.panel)
            .text_color(t.text)
            .track_focus(&self.focus)
            .key_context("ReviewPanel")
            .on_action(cx.listener(|this, _: &SelectNext, _, cx| this.move_selection(1, cx)))
            .on_action(cx.listener(|this, _: &SelectPrevious, _, cx| this.move_selection(-1, cx)))
            .on_action(cx.listener(|this, _: &SelectFirst, _, cx| this.set_selected(Some(0), cx)))
            .on_action(cx.listener(|this, _: &SelectLast, _, cx| {
                let last = this.nav.len().checked_sub(1);
                this.set_selected(last, cx);
            }))
            .on_action(cx.listener(|this, _: &Confirm, _, cx| {
                if let Some(item) = this.selected.and_then(|i| this.nav.get(i)).cloned() {
                    this.activate(item, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Collapse, _, cx| {
                if let Some(r) = this.selected_tree_row().filter(|r| r.is_dir && r.expanded) {
                    this.toggle_dir(&r.path, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &Expand, _, cx| {
                if let Some(r) = this.selected_tree_row().filter(|r| r.is_dir && !r.expanded) {
                    this.toggle_dir(&r.path, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleAllFiles, _, cx| this.toggle_all_files(cx)))
            .child(header)
            .child(
                v_flex()
                    .flex_none()
                    .border_t_1()
                    .border_color(t.border_variant)
                    .child(
                        h_flex()
                            .px(px(12.))
                            .pt(px(16.))
                            .pb(px(6.))
                            .child(overline("Files", cx))
                            .child(div().flex_1())
                            .child(toggle),
                    )
                    .child(
                        div().px(px(12.)).pb(px(6.)).child(
                            small(if show_all {
                                "Every file in the repository".to_string()
                            } else {
                                compared
                            })
                            .text_color(t.muted),
                        ),
                    ),
            )
            .when(empty, |d| {
                d.child(
                    div()
                        .px(px(12.))
                        .child(small("Nothing changed and no open notes.").text_color(t.muted)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .relative()
                    .child(
                        uniform_list(
                            "file-tree",
                            self.rows.len(),
                            cx.processor(Self::render_rows),
                        )
                        .size_full()
                        .px(px(6.))
                        .pb(px(16.))
                        .track_scroll(self.tree_scroll.clone()),
                    )
                    .children(self.render_tree_scrollbar(&t)),
            )
    }
}
