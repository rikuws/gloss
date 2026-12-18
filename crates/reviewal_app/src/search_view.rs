//! Project search as a tab: the query and its options on top, then every hit with the lines
//! around it, grouped by file. A click on a line opens the file there.

use crate::file_view::find::FindOptions;
use crate::input::{InputEvent, TextInput};
use crate::markdown::code_line_marked;
use crate::project_search::{self, FileResult, PathFilter};
use crate::review::RepoReview;
use crate::syntax::{self, LineColors};
use crate::theme::{readable, theme, NON_TEXT_MIN};
use crate::ui::{h_flex, icon, readout, small, tooltip, v_flex, Icon};
use gpui::prelude::*;
use gpui::{
    div, px, uniform_list, App, Context, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    MouseButton, SharedString, Subscription, Task, UniformListScrollHandle, Window,
};
use std::ops::Range;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// Typing pauses this long before the search runs; Enter runs it at once.
const DEBOUNCE: Duration = Duration::from_millis(220);
const GUTTER: f32 = 56.;

/// What the search tab asks its workspace to do.
pub enum SearchEvent {
    /// Open `path` (repo-relative) with `line` (1-based) in view.
    Open { path: String, line: u32 },
}

enum Row {
    File {
        path: SharedString,
        hits: usize,
    },
    Line {
        path: SharedString,
        line: u32,
        text: String,
        colors: LineColors,
        matches: Vec<Range<usize>>,
    },
    /// The space between two excerpts of one file.
    Gap,
}

/// Where the view stands with the query as typed.
#[derive(Clone, Copy, PartialEq)]
enum Progress {
    Idle,
    Searching,
    Done {
        hits: usize,
        files: usize,
        capped: bool,
    },
}

/// The project search tab.
pub struct SearchView {
    review: Entity<RepoReview>,
    query: Entity<TextInput>,
    paths: Entity<TextInput>,
    options: FindOptions,
    rows: Vec<Row>,
    progress: Progress,
    /// Each search outdates the one before: one still running stops at its next file.
    asked: Arc<AtomicU64>,
    task: Option<Task<()>>,
    scroll: UniformListScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<SearchEvent> for SearchView {}

impl Focusable for SearchView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.query.focus_handle(cx)
    }
}

/// The results as rows, with each excerpt coloured as its file's language.
fn rows(results: Vec<FileResult>, dark: bool) -> Vec<Row> {
    let mut rows = Vec::new();
    for file in results {
        let path = SharedString::from(file.path.clone());
        rows.push(Row::File {
            path: path.clone(),
            hits: file.hits,
        });
        for (ix, excerpt) in file.excerpts.into_iter().enumerate() {
            if ix > 0 {
                rows.push(Row::Gap);
            }
            let text: Vec<&str> = excerpt.lines.iter().map(|l| l.text.as_str()).collect();
            // Coloured out of context, so a line inside a block comment may be off.
            let mut colors = syntax::highlight(&file.path, &text.join("\n"), dark).into_iter();
            for (offset, line) in excerpt.lines.into_iter().enumerate() {
                rows.push(Row::Line {
                    path: path.clone(),
                    line: excerpt.first_line + offset as u32,
                    text: line.text,
                    colors: colors.next().unwrap_or_default(),
                    matches: line.matches,
                });
            }
        }
    }
    rows
}

impl SearchView {
    pub fn new(review: Entity<RepoReview>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| TextInput::new("Search the project", cx).single_line());
        let paths = cx.new(|cx| TextInput::new("Files: src, *.ts, !test", cx).single_line());
        let on_input = |this: &mut Self,
                        _: &Entity<TextInput>,
                        event: &InputEvent,
                        _: &mut Window,
                        cx: &mut Context<Self>| {
            match event {
                InputEvent::Changed => this.search(DEBOUNCE, cx),
                InputEvent::Submit | InputEvent::SubmitBack => this.search(Duration::ZERO, cx),
                InputEvent::Cancel => {}
            }
        };
        let subscriptions = [
            cx.subscribe_in(&query, window, on_input),
            cx.subscribe_in(&paths, window, on_input),
        ];
        Self {
            review,
            query,
            paths,
            options: FindOptions::default(),
            rows: Vec::new(),
            progress: Progress::Idle,
            asked: Arc::default(),
            task: None,
            scroll: UniformListScrollHandle::new(),
            _subscriptions: subscriptions,
        }
    }

    /// The query as typed, for the tab's tooltip.
    pub fn query(&self, cx: &App) -> String {
        self.query.read(cx).text().to_string()
    }

    fn search(&mut self, after: Duration, cx: &mut Context<Self>) {
        let query = self.query.read(cx).text().to_string();
        let mine = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        if query.trim().is_empty() {
            self.task = None;
            self.rows.clear();
            self.progress = Progress::Idle;
            return cx.notify();
        }
        let filter = PathFilter::parse(self.paths.read(cx).text());
        let (root, files) = {
            let review = self.review.read(cx);
            (review.root.clone(), review.all_files.clone())
        };
        let (options, dark, asked) = (self.options, theme(cx).dark, self.asked.clone());
        self.progress = Progress::Searching;
        self.task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(after).await;
            let found = cx
                .background_executor()
                .spawn(async move {
                    let outdated = || asked.load(Ordering::SeqCst) != mine;
                    let (results, capped) =
                        project_search::search(&root, &files, &query, options, &filter, &outdated);
                    let hits = results.iter().map(|file| file.hits).sum();
                    let files = results.len();
                    (
                        rows(results, dark),
                        Progress::Done {
                            hits,
                            files,
                            capped,
                        },
                    )
                })
                .await;
            this.update(cx, |this, cx| {
                // A newer question is on its way; this answer is for an older one.
                if this.asked.load(Ordering::SeqCst) != mine {
                    return;
                }
                (this.rows, this.progress) = found;
                this.scroll
                    .0
                    .borrow()
                    .base_handle
                    .set_offset(gpui::point(px(0.), px(0.)));
                cx.notify();
            })
            .ok();
        }));
        cx.notify();
    }

    fn render_toggles(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let options = self.options;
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
                    readable(t.border_focused, t.editor, NON_TEXT_MIN)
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
                    flip(&mut this.options);
                    // Typing carries on in the field after a click on a toggle.
                    window.focus(&this.query.focus_handle(cx));
                    this.search(Duration::ZERO, cx);
                }))
        };
        h_flex()
            .flex_none()
            .gap(px(2.))
            .child(toggle(
                "search-case",
                "Aa",
                "Match case",
                options.case_sensitive,
                |o| o.case_sensitive = !o.case_sensitive,
                cx,
            ))
            .child(toggle(
                "search-word",
                "ab",
                "Match whole words",
                options.whole_word,
                |o| o.whole_word = !o.whole_word,
                cx,
            ))
            .child(toggle(
                "search-regex",
                ".*",
                "Regular expression",
                options.regex,
                |o| o.regex = !o.regex,
                cx,
            ))
    }

    fn render_rows(
        &mut self,
        range: Range<usize>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let t = theme(cx).clone();
        let height = px(t.code_line_height);
        range
            .filter_map(|ix| {
                let row = match self.rows.get(ix)? {
                    Row::Gap => h_flex()
                        .w_full()
                        .h(height)
                        .child(
                            div()
                                .w(px(GUTTER))
                                .flex_none()
                                .text_right()
                                .pr(px(12.))
                                .text_color(t.placeholder)
                                .child("⋯"),
                        )
                        .into_any_element(),
                    Row::File { path, hits } => {
                        let (folder, name) = match path.rsplit_once('/') {
                            Some((folder, name)) => (format!("{folder}/"), name.to_string()),
                            None => (String::new(), path.to_string()),
                        };
                        h_flex()
                            .w_full()
                            .font_family(t.ui_font.clone())
                            .h(height)
                            .px(px(12.))
                            .gap(px(6.))
                            .when(ix > 0, |d| d.border_t_1().border_color(t.border_variant))
                            .bg(t.chrome)
                            .child(icon(crate::file_icon::file_icon(&name), 14., t.muted))
                            .child(small(folder).text_size(px(13.)).text_color(t.muted))
                            .child(
                                small(name)
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .ml(px(-6.)),
                            )
                            .child(div().flex_1())
                            .child(readout(hits.to_string(), cx))
                            .into_any_element()
                    }
                    Row::Line {
                        path,
                        line,
                        text,
                        colors,
                        matches,
                    } => {
                        let hit = !matches.is_empty();
                        let marks: Vec<_> = matches
                            .iter()
                            .map(|range| (range.clone(), t.signal.opacity(0.22)))
                            .collect();
                        let (path, line) = (path.to_string(), *line);
                        let hover = t.hover;
                        h_flex()
                            .id(("search-line", ix))
                            .w_full()
                            .h(height)
                            .cursor_pointer()
                            .hover(move |d| d.bg(hover))
                            .child(
                                div()
                                    .w(px(GUTTER))
                                    .flex_none()
                                    .text_right()
                                    .pr(px(12.))
                                    .text_color(if hit {
                                        t.active_line_number
                                    } else {
                                        t.line_number
                                    })
                                    .child(line.to_string()),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(code_line_marked(text, colors, &marks, &[], &t)),
                            )
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |_, _, _, cx| {
                                    cx.emit(SearchEvent::Open {
                                        path: path.clone(),
                                        line,
                                    })
                                }),
                            )
                            .into_any_element()
                    }
                };
                Some(row)
            })
            .collect()
    }
}

impl Render for SearchView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let summary = match self.progress {
            Progress::Idle => "Type to search the project".to_string(),
            Progress::Searching => "Searching…".to_string(),
            Progress::Done { hits: 0, .. } => "No results".to_string(),
            Progress::Done {
                hits,
                files,
                capped,
            } => format!(
                "{}{hits} result{} in {files} file{}",
                if capped { "The first " } else { "" },
                if hits == 1 { "" } else { "s" },
                if files == 1 { "" } else { "s" },
            ),
        };
        let field = |input: &Entity<TextInput>| {
            div()
                .h(px(28.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .border_1()
                .border_color(t.border_variant)
                .bg(t.editor)
                .child(div().flex_1().min_w_0().child(input.clone()))
        };
        v_flex()
            .size_full()
            .bg(t.editor)
            .text_color(t.text)
            .child(
                h_flex()
                    .flex_none()
                    .w_full()
                    .px(px(12.))
                    .py(px(8.))
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(t.border_variant)
                    .child(icon(Icon::Search, 14., t.muted))
                    .child(field(&self.query).flex_1().min_w_0())
                    .child(self.render_toggles(cx))
                    .child(field(&self.paths).w(px(220.)).flex_none()),
            )
            .child(
                h_flex()
                    .flex_none()
                    .h(px(28.))
                    .px(px(12.))
                    .child(readout(summary, cx)),
            )
            .child(
                uniform_list(
                    "search-results",
                    self.rows.len(),
                    cx.processor(Self::render_rows),
                )
                .track_scroll(self.scroll.clone())
                .flex_1()
                .min_h_0()
                .w_full()
                .font_family(t.mono_font.clone())
                .text_size(px(t.code_size)),
            )
    }
}
