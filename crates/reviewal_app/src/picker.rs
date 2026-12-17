//! The centred pick-one-of-many modal behind the file finder and the command palette.

use crate::file_view::find::FindOptions;
use crate::input::{InputEvent, TextInput};
use crate::theme::{readable, theme, NON_TEXT_MIN};
use crate::ui::{h_flex, readout, small, tooltip, v_flex};
use gpui::prelude::*;
use gpui::{
    div, px, uniform_list, App, Context, Entity, EventEmitter, FocusHandle, Focusable,
    KeyDownEvent, MouseButton, ScrollStrategy, SharedString, Subscription, Task,
    UniformListScrollHandle, Window,
};
use std::cell::Cell;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
pub struct PickerItem {
    pub label: SharedString,
    /// Quieter text after the label: a folder, or nothing.
    pub detail: SharedString,
    /// A key readout at the right edge.
    pub key: SharedString,
}

pub enum PickerEvent {
    /// The index into the items the picker was created with (or, with a source, into the
    /// items it last answered with).
    Confirm(usize),
    Dismiss,
}

/// How well `query` matches `text` as a subsequence, case-insensitively. Higher is better; `None`
/// when a character is missing. Runs of adjacent characters and starts of words score extra, so
/// "fv" finds `file_view.rs` before `favourites`.
pub fn fuzzy_score(query: &str, text: &str) -> Option<i32> {
    let mut score = 0i32;
    // Positions are counted in characters, so adjacency holds for non-ASCII text too.
    let mut chars = text.chars().enumerate();
    let mut previous: Option<char> = None;
    let mut last_match: Option<usize> = None;
    for wanted in query.chars().filter(|c| !c.is_whitespace()) {
        let wanted = wanted.to_ascii_lowercase();
        loop {
            let (ix, c) = chars.next()?;
            let boundary = previous.is_none_or(|p| !p.is_alphanumeric())
                || (c.is_uppercase() && previous.is_some_and(|p| p.is_lowercase()));
            previous = Some(c);
            if c.to_ascii_lowercase() == wanted {
                score += 1;
                if boundary {
                    score += 8;
                }
                if last_match.is_some_and(|last| last + 1 == ix) {
                    score += 5;
                }
                last_match = Some(ix);
                break;
            }
        }
    }
    // Among equal matches the shorter text is the closer one.
    Some(score * 4 - (text.len() as i32).min(200) / 8)
}

/// Indices of the items matching `query`, best first; every item in order for an empty query.
pub fn filter(items: &[PickerItem], query: &str) -> Vec<usize> {
    if query.trim().is_empty() {
        return (0..items.len()).collect();
    }
    let mut scored: Vec<(i32, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(ix, item)| {
            // A match in the name beats the same match spread over the folder.
            let label = fuzzy_score(query, &item.label).map(|s| s + 40);
            let whole = if item.detail.is_empty() {
                None
            } else {
                fuzzy_score(query, &format!("{}/{}", item.detail, item.label))
            };
            label.max(whole).map(|score| (score, ix))
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, ix)| ix).collect()
}

/// Where a picker gets its items when they depend on the query (find in project): asked on
/// every change, answered off the main thread. A newer question drops the older answer.
pub type Source = Box<dyn Fn(String, &mut App) -> Task<Vec<PickerItem>>>;

pub struct Picker {
    source: Option<Source>,
    /// Toggles beside the query (find in project); the source reads them when asked.
    options: Option<Rc<Cell<FindOptions>>>,
    pending: Option<Task<()>>,
    input: Entity<TextInput>,
    items: Vec<PickerItem>,
    shown: Vec<usize>,
    selected: usize,
    scroll: UniformListScrollHandle,
    _subscription: Subscription,
}

impl EventEmitter<PickerEvent> for Picker {}

impl Focusable for Picker {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.input.focus_handle(cx)
    }
}

impl Picker {
    pub fn new(
        placeholder: &'static str,
        items: Vec<PickerItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| TextInput::new(placeholder, cx).single_line());
        let subscription =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, _, cx| match event {
                    InputEvent::Changed => this.query_changed(cx),
                    InputEvent::Submit | InputEvent::SubmitBack => this.confirm(cx),
                    InputEvent::Cancel => cx.emit(PickerEvent::Dismiss),
                },
            );
        Self {
            source: None,
            options: None,
            pending: None,
            input,
            shown: (0..items.len()).collect(),
            items,
            selected: 0,
            scroll: UniformListScrollHandle::new(),
            _subscription: subscription,
        }
    }

    /// Ask `source` for the items instead of filtering a fixed list.
    pub fn with_source(mut self, source: Source) -> Self {
        self.source = Some(source);
        self
    }

    /// Show match case, whole word and regular expression toggles that flip `options`.
    pub fn with_options(mut self, options: Rc<Cell<FindOptions>>) -> Self {
        self.options = Some(options);
        self
    }

    fn render_toggles(&self, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let options = self.options.as_ref()?.get();
        let t = theme(cx).clone();
        let toggle = |id: &'static str,
                      text: &'static str,
                      hint: &'static str,
                      on: bool,
                      flip: fn(&mut FindOptions),
                      cx: &mut Context<Self>| {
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
                    readable(t.border_focused, t.elevated, NON_TEXT_MIN)
                } else {
                    gpui::transparent_black()
                })
                .when(on, |d| d.bg(t.selected))
                .hover(|d| d.bg(t.hover))
                .cursor_pointer()
                .font_family(t.mono_font.clone())
                .text_size(px(12.))
                .text_color(if on { t.text } else { t.muted })
                .child(text)
                .tooltip(move |_, cx| tooltip(hint, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(options) = &this.options {
                        let mut now = options.get();
                        flip(&mut now);
                        options.set(now);
                    }
                    // Typing carries on in the field after a click on a toggle.
                    window.focus(&this.input.focus_handle(cx));
                    this.query_changed(cx);
                }))
        };
        Some(
            h_flex()
                .flex_none()
                .gap(px(2.))
                .child(toggle(
                    "picker-case",
                    "Aa",
                    "Match case",
                    options.case_sensitive,
                    |o| o.case_sensitive = !o.case_sensitive,
                    cx,
                ))
                .child(toggle(
                    "picker-word",
                    "ab",
                    "Match whole words",
                    options.whole_word,
                    |o| o.whole_word = !o.whole_word,
                    cx,
                ))
                .child(toggle(
                    "picker-regex",
                    ".*",
                    "Regular expression",
                    options.regex,
                    |o| o.regex = !o.regex,
                    cx,
                )),
        )
    }

    fn query_changed(&mut self, cx: &mut Context<Self>) {
        let query = self.input.read(cx).text().to_string();
        let Some(source) = &self.source else {
            self.shown = filter(&self.items, &query);
            self.select(0, cx);
            return;
        };
        let answer = source(query, cx);
        self.pending = Some(cx.spawn(async move |this, cx| {
            let items = answer.await;
            this.update(cx, |this, cx| {
                this.shown = (0..items.len()).collect();
                this.items = items;
                this.pending = None;
                this.select(0, cx);
            })
            .ok();
        }));
        cx.notify();
    }

    fn select(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected = ix.min(self.shown.len().saturating_sub(1));
        self.scroll
            .scroll_to_item(self.selected, ScrollStrategy::Top);
        cx.notify();
    }

    fn confirm(&mut self, cx: &mut Context<Self>) {
        match self.shown.get(self.selected) {
            Some(ix) => cx.emit(PickerEvent::Confirm(*ix)),
            None => cx.emit(PickerEvent::Dismiss),
        }
    }

    /// Arrow keys move through the list; everything else is the query's.
    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let count = self.shown.len();
        if count == 0 {
            return;
        }
        let next = match event.keystroke.key.as_str() {
            "up" => (self.selected + count - 1) % count,
            "down" => (self.selected + 1) % count,
            "pageup" => self.selected.saturating_sub(8),
            "pagedown" => (self.selected + 8).min(count - 1),
            _ => return,
        };
        self.select(next, cx);
        cx.stop_propagation();
    }
}

impl Render for Picker {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let count = self.shown.len();
        let rows = count.min(12) as f32;
        v_flex()
            .id("picker")
            .occlude()
            .w(px(560.))
            .rounded(px(10.))
            .bg(t.elevated)
            .border_1()
            .border_color(readable(t.border, t.elevated, NON_TEXT_MIN))
            .shadow_lg()
            .font_family(t.ui_font.clone())
            .text_color(t.text)
            .capture_key_down(cx.listener(Self::key_down))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(PickerEvent::Dismiss)))
            .child(
                h_flex()
                    .px(px(12.))
                    .py(px(9.))
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(t.border_variant)
                    .child(div().flex_1().min_w_0().child(self.input.clone()))
                    .children(self.render_toggles(cx)),
            )
            .child(if count == 0 {
                div()
                    .px(px(12.))
                    .py(px(10.))
                    .child(
                        small(if self.pending.is_some() {
                            "Searching…"
                        } else if self.source.is_some() && self.input.read(cx).text().is_empty() {
                            "Type to search the project"
                        } else {
                            "No matches"
                        })
                        .text_color(t.muted),
                    )
                    .into_any_element()
            } else {
                uniform_list(
                    "picker-items",
                    count,
                    cx.processor(
                        move |this: &mut Self, range: std::ops::Range<usize>, _, cx| {
                            let t = theme(cx).clone();
                            range
                                .map(|row| {
                                    let item = this.items[this.shown[row]].clone();
                                    let selected = row == this.selected;
                                    h_flex()
                                        .id(row)
                                        .h(px(28.))
                                        .w_full()
                                        .px(px(8.))
                                        .gap(px(8.))
                                        .rounded(px(5.))
                                        .cursor_pointer()
                                        .when(selected, |d| d.bg(t.selected))
                                        .hover(|d| d.bg(t.hover))
                                        .child(small(item.label).text_size(px(13.)).flex_none())
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(px(12.))
                                                .text_color(t.muted)
                                                .child(item.detail),
                                        )
                                        .when(!item.key.is_empty(), |d| {
                                            d.child(readout(item.key, cx))
                                        })
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(move |this, _, _, cx| {
                                                this.selected = row;
                                                this.confirm(cx);
                                            }),
                                        )
                                })
                                .collect::<Vec<_>>()
                        },
                    ),
                )
                .track_scroll(self.scroll.clone())
                .h(px(rows * 28.))
                .mx(px(4.))
                .my(px(4.))
                .into_any_element()
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(path: &str) -> PickerItem {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        PickerItem {
            label: name.to_string().into(),
            detail: dir.to_string().into(),
            key: "".into(),
        }
    }

    #[test]
    fn fuzzy_needs_every_character_in_order() {
        assert!(fuzzy_score("fv", "file_view.rs").is_some());
        assert!(fuzzy_score("vf", "file_view.rs").is_none());
        assert!(fuzzy_score("FV", "file_view.rs").is_some());
        assert!(fuzzy_score("fv", "file_view.rs") > fuzzy_score("fv", "favourites.rs"));
        // Adjacent characters count as adjacent after a multi-byte one.
        assert!(fuzzy_score("ab", "éab") > fuzzy_score("ab", "éaxb"));
    }

    #[test]
    fn filter_ranks_names_over_folders() {
        let items: Vec<_> = [
            "src/auth.ts",
            "auth/readme.md",
            "src/config.ts",
            "test/auth.test.ts",
        ]
        .map(item)
        .to_vec();
        assert_eq!(filter(&items, ""), vec![0, 1, 2, 3]);
        assert_eq!(filter(&items, "auth")[0], 0);
        assert_eq!(filter(&items, "cfg"), vec![2]);
        assert_eq!(filter(&items, "src/auth")[0], 0);
        assert!(filter(&items, "zzz").is_empty());
        // A command has no folder: "/" must not match it.
        let command = PickerItem {
            label: "review: next step".into(),
            detail: "".into(),
            key: "".into(),
        };
        assert!(filter(&[command], "/").is_empty());
    }
}
