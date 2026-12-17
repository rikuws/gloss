//! A file under review: the whole file with its diff inline, read-only, and the review layer on it.
//!  - note and step cards directly under the lines they explain: who (glyph, name, model), when,
//!    the note, replies, and the one action that matters (next step or resolve)
//!  - notes resolved this session collapse to a one-line "Resolved · Reopen" strip
//!  - a ribbon in the author's colour beside the lines that author wrote
//!  - removed lines shown in place above what replaced them; nothing paints over the diff colours
//!  - ⌥A asks the reviewer's agent about the selected lines; ⌥R resolves the note under the cursor

use crate::ask::{self, AgentCli};
use crate::git::{self, Hunk};
use crate::input::{InputEvent, TextInput};
use crate::markdown::{code_line_marked, markdown};
use crate::review::{byline, color_slot, when, AskSeed, RepoReview, ReviewEvent, StepRef};
use crate::settings::settings;
use crate::syntax::{self, LineColors};
use crate::theme::{blend, readable, theme, Theme, NON_TEXT_MIN, TEXT_MIN};
use crate::ui::{
    avatar, button, chip, h_flex, icon, icon_button, keep_last_word, label, readout, small,
    tooltip, v_flex, ButtonStyle, Icon,
};
use gpui::prelude::*;
use gpui::{
    actions, anchored, canvas, deferred, div, list, point, px, AnyElement, App, ClipboardItem,
    Context, DispatchPhase, Entity, EventEmitter, FocusHandle, Focusable, FontWeight,
    ListAlignment, ListOffset, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, Pixels,
    Point, ScrollWheelEvent, Subscription, Task, Window,
};
use reviewal_core::{
    blame::Attribution, resolve_anchor, schema::Severity, state::Status, Actor, ActorKind,
    PreparedText,
};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::{Duration, SystemTime};

mod asking;
pub(crate) mod blame;
mod cards;
mod code;
pub(crate) mod find;
mod lines;
mod menu;
mod rows;
mod scrollbar;
mod selection;
mod word_diff;

use find::FindBar;
use selection::{Pos, Selection};

/// Advance of one Geist Mono character, in ems.
const CHAR_WIDTH_EM: f32 = 0.6;
const TAB_WIDTH: usize = 4;
const CARD_MAX_WIDTH: f32 = 720.;
const LONG_REPLY_LINES: usize = 12;

actions!(
    file_view,
    [
        MoveUp,
        MoveDown,
        MoveLeft,
        MoveRight,
        MoveWordLeft,
        MoveWordRight,
        MoveToLineStart,
        MoveToLineEnd,
        MoveToStart,
        MoveToEnd,
        SelectUp,
        SelectDown,
        SelectLeft,
        SelectRight,
        SelectWordLeft,
        SelectWordRight,
        SelectToLineStart,
        SelectToLineEnd,
        SelectToStart,
        SelectToEnd,
        SelectAll,
        Copy,
        /// Go to where the name under the cursor is defined.
        GoToDefinition,
        /// List every use of the name under the cursor.
        FindReferences,
        /// Find in this file.
        Find,
        CopyPath,
        /// Copy a link to the selected lines on the repository's host.
        CopyPermalink,
        RevealInFileManager,
    ]
);

pub enum FileViewEvent {
    GoToStep(StepRef),
    /// Go to a place the language server named (a definition).
    Open(crate::lsp::types::Location),
    /// Several places to choose from (definitions, references).
    Places {
        title: &'static str,
        places: Vec<crate::lsp::types::Location>,
    },
    /// A short word for the status bar ("No definition found").
    Notice(String),
    /// The symbols around the cursor may have changed.
    TrailChanged,
}

/// The file as loaded: its lines, their colours and its diff against the review base.
struct Doc {
    /// Exact text on disk (anchors resolve against this).
    text: String,
    /// Lines for display, tabs expanded.
    lines: Vec<String>,
    colors: Vec<LineColors>,
    added: Vec<bool>,
    hunks: Vec<Hunk>,
    /// Colours of the base version's lines (0-based old line numbers), for removed lines.
    base_colors: Vec<LineColors>,
    /// Characters in the longest line shown (current or removed), for sideways scrolling.
    widest: usize,
    /// Word-level changes of small one-for-one hunks: per hunk, per removed line.
    word_removed: Vec<word_diff::LineMarks>,
    /// The same for the lines that replaced them, by 0-based line.
    word_added: HashMap<usize, Vec<std::ops::Range<usize>>>,
    exists: bool,
}

/// Where a key moves the cursor.
#[derive(Clone, Copy)]
enum Motion {
    Left,
    Right,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    Up,
    Down,
    Start,
    End,
}

#[derive(Clone, Debug, PartialEq)]
enum Row {
    /// A line of the file as it is now (1-based).
    Line(u32),
    /// A line the change removed: (hunk, index in the hunk).
    Removed(usize, usize),
    /// One row above the current step's first line.
    Marker,
    Card(usize),
    /// A new question (⌥A) gets its own block under the selected lines.
    Composer,
}

struct Card {
    id: String,
    actor: Actor,
    author: String,
    model: Option<String>,
    slot: usize,
    body: String,
    created_at: String,
    severity: Option<Severity>,
    /// (this step, total)
    step: Option<(StepRef, usize)>,
    replies: Vec<ReplyView>,
    end_line: u32,
    is_current: bool,
    /// Resolved during this session: rendered as a one-line strip with Reopen.
    resolved: bool,
    /// What Ask on this card asks about: its lines, and its thread when it is a note.
    seed: AskSeed,
    thread: Option<String>,
    run: Option<RunView>,
}

struct ReplyView {
    actor: Actor,
    text: String,
    key: String,
    /// Long answers show their lead until expanded: (expanded, total lines).
    long: Option<(bool, usize)>,
}

/// An agent answering in a thread.
struct RunView {
    agent: AgentCli,
    elapsed: u64,
    output: String,
    error: Option<String>,
}

/// A question being written: which lines, which thread (None: a new one), and where it is shown.
struct Composer {
    seed: AskSeed,
    thread: Option<String>,
    /// Card the composer sits in (Ask on a card); None: its own block under the lines (⌥A).
    host_card: Option<String>,
    input: Entity<TextInput>,
    agent: AgentCli,
    _subscription: Subscription,
}

struct Marker {
    line: u32,
    n: usize,
    total: usize,
    title: String,
    slot: usize,
}

pub struct FileView {
    review: Entity<RepoReview>,
    pub path: String,
    focus: FocusHandle,
    doc: Option<Doc>,
    load_key: Option<(String, FileStamp, bool)>,
    /// The file's (modified time, size) as the watch task last saw it.
    stamp: FileStamp,

    loading: Option<Task<()>>,
    rows: Vec<Row>,
    cards: Vec<Card>,
    marker: Option<Marker>,
    /// Author colour slot per line (0-based), for the ribbon.
    ribbons: Vec<Option<usize>>,
    list: ListState,
    /// (code size, line height, soft wrap) the rows were last laid out with.
    metrics: (f32, f32, bool),
    /// How far the code is scrolled sideways, in pixels (always 0 with soft wrap).
    scroll_x: f32,
    /// The cursor and what is selected, by character.
    selection: Option<Selection>,
    /// The character column Up and Down try to keep.
    goal_column: Option<usize>,
    dragging: bool,
    /// Whether the view had the focus when it was last drawn (the cursor shows only then).
    focused: bool,
    composer: Option<Composer>,
    /// Long replies the reviewer expanded ("<thread>:<index>").
    expanded_replies: HashSet<String>,
    /// Agent attribution per line (0-based), from the blame notes.
    blame: Vec<Option<Attribution>>,
    blame_generation: Option<u64>,
    blame_task: Option<Task<()>>,
    /// The commit that last changed each line (0-based), from git blame.
    commits: Vec<Option<std::sync::Arc<git::Commit>>>,
    commits_task: Option<Task<()>>,
    /// The origin remote, for links to commits.
    remote: Option<String>,
    blame_hover: Option<blame::BlameHover>,
    pending_reveal: Option<u32>,
    /// The column (in the protocol's UTF-16 units) the cursor goes to once the line is shown.
    pending_character: Option<u32>,
    intel: Entity<crate::intel::Intel>,
    symbols: Vec<crate::lsp::types::Symbol>,
    symbols_task: Option<Task<()>>,
    /// Diagnostics by 0-based line, as ranges of the displayed text.
    problems: HashMap<usize, Vec<code::Problem>>,
    places_task: Option<Task<()>>,
    hover: Option<code::CodeHover>,
    /// The word the pointer is resting on, on its way to a hover: (line, word, where).
    resting: Option<(u32, Range<usize>, Point<Pixels>)>,
    resting_task: Option<Task<()>>,
    find: Option<FindBar>,
    /// Where the right-click menu is open, in window coordinates.
    menu: Option<Point<Pixels>>,
    /// A scrollbar drag in progress: (pointer y at the start, scroll offset at the start).
    scroll_drag: Option<(Pixels, Pixels)>,
    _subscriptions: [Subscription; 3],
    _watch: Task<()>,
}

impl EventEmitter<FileViewEvent> for FileView {}

impl Focusable for FileView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

pub(crate) fn expand_tabs(line: &str) -> String {
    if !line.contains('\t') {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 8);
    let mut column = 0usize;
    for ch in line.chars() {
        if ch == '\t' {
            let width = TAB_WIDTH - column % TAB_WIDTH;
            out.extend(std::iter::repeat_n(' ', width));
            column += width;
        } else {
            out.push(ch);
            column += 1;
        }
    }
    out
}

/// A handler that moves the cursor (or, with `extend`, the selection's end) on action `A`.
fn moves<A: gpui::Action>(
    motion: Motion,
    extend: bool,
    cx: &Context<FileView>,
) -> impl Fn(&A, &mut Window, &mut App) + 'static + use<A> {
    let view = cx.weak_entity();
    move |_: &A, _, cx| {
        view.update(cx, |this, cx| this.move_cursor(motion, extend, cx))
            .ok();
    }
}

/// The lead of a long answer: whole paragraphs up to ~420 characters (at least the first one).
fn lead(text: &str) -> String {
    let mut out = String::new();
    for para in text.split("\n\n") {
        if !out.is_empty() && out.len() + para.len() > 420 {
            break;
        }
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(para);
        if para.trim_start().starts_with("```") {
            break;
        }
    }
    out
}

fn elapsed_label(secs: u64) -> String {
    if secs < 60 {
        format!("{secs}s")
    } else {
        format!("{}m {:02}s", secs / 60, secs % 60)
    }
}

/// A file's (modified time, size): changes whenever the file is rewritten.
type FileStamp = Option<(Option<SystemTime>, u64)>;

fn file_stamp(path: &std::path::Path) -> FileStamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok(), meta.len()))
}

fn load(root: std::path::PathBuf, path: String, against: String, dark: bool) -> Doc {
    let on_disk = std::fs::read(root.join(&path)).ok();
    let exists = on_disk.is_some();
    let text = on_disk
        .map(|bytes| String::from_utf8_lossy(&bytes).to_string())
        .unwrap_or_default();
    // A file outside the folder (a library a definition led to) has nothing to compare with.
    let outside = std::path::Path::new(&path).is_absolute();
    let base = (!outside)
        .then(|| git::show(&root, &against, &path))
        .flatten();
    let hunks = if base.is_some() {
        git::file_hunks(&root, &against, &path)
    } else {
        Vec::new()
    };
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|l| expand_tabs(l.trim_end_matches('\r')))
        .collect();
    if text.ends_with('\n') || text.is_empty() {
        lines.pop(); // no phantom line after the final newline
    }
    let mut added = vec![base.is_none() && exists && !outside; lines.len()];
    for h in &hunks {
        for n in h.new_start..h.new_start + h.new_count {
            if let Some(flag) = (n as usize).checked_sub(1).and_then(|ix| added.get_mut(ix)) {
                *flag = true;
            }
        }
    }
    let colors = syntax::highlight(&path, &lines.join("\n"), dark);
    let base_colors = match &base {
        Some(base) if hunks.iter().any(|h| !h.removed.is_empty()) => {
            let base_lines: Vec<String> = base
                .split('\n')
                .map(|l| expand_tabs(l.trim_end_matches('\r')))
                .collect();
            syntax::highlight(&path, &base_lines.join("\n"), dark)
        }
        _ => Vec::new(),
    };
    let widest = lines
        .iter()
        .map(|l| l.chars().count())
        .chain(
            hunks
                .iter()
                .flat_map(|h| h.removed.iter().map(|l| expand_tabs(l).chars().count())),
        )
        .max()
        .unwrap_or(0);
    let mut word_removed = vec![Vec::new(); hunks.len()];
    let mut word_added = HashMap::new();
    for (ix, h) in hunks.iter().enumerate() {
        let old: Vec<String> = h.removed.iter().map(|l| expand_tabs(l)).collect();
        let Some(first) = (h.new_start as usize).checked_sub(1) else {
            continue;
        };
        let Some(new) = lines.get(first..first + h.new_count as usize) else {
            continue;
        };
        if let Some((removed, added)) = word_diff::hunk_marks(&old, new) {
            word_removed[ix] = removed;
            word_added.extend(
                added
                    .into_iter()
                    .enumerate()
                    .map(|(i, marks)| (first + i, marks)),
            );
        }
    }
    Doc {
        text,
        lines,
        colors,
        added,
        hunks,
        base_colors,
        widest,
        word_removed,
        word_added,
        exists,
    }
}

impl FileView {
    pub fn new(review: Entity<RepoReview>, path: String, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&review, |this: &mut Self, _, cx| {
            this.ensure_loaded(cx);
            this.refresh(cx);
            cx.notify();
        });
        // A streaming answer ticks several times a second: only the file it is shown in
        // rebuilds its cards for it.
        let progress = cx.subscribe(&review, |this: &mut Self, _, event: &ReviewEvent, cx| {
            let ReviewEvent::AskProgress { path } = event;
            if *path == this.path {
                this.refresh(cx);
                cx.notify();
            }
        });
        // A tab closed with its composer open must not leave the review bar in "composing".
        let release_review = review.downgrade();
        let id = cx.entity_id();
        cx.on_release(move |_, cx| {
            release_review
                .update(cx, |r, cx| r.set_composing(id, false, cx))
                .ok();
        })
        .detach();
        // Files change under a review (the agent is still working): look once a second, off the
        // main thread.
        let watch = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let Ok(file) = this.update(cx, |this, cx| this.review.read(cx).root.join(&this.path))
            else {
                break;
            };
            let stamp = cx
                .background_executor()
                .spawn(async move { file_stamp(&file) })
                .await;
            let updated = this.update(cx, |this, cx| {
                if this.stamp != stamp {
                    this.stamp = stamp;
                    this.ensure_loaded(cx);
                }
            });
            if updated.is_err() {
                break;
            }
        });
        let stamp = file_stamp(&review.read(cx).root.join(&path));
        let intel = review.read(cx).intel.clone();
        let intel_events = Self::watch_intel(&intel, cx);
        let mut this = Self {
            review,
            path,
            focus: cx.focus_handle(),
            doc: None,
            load_key: None,
            stamp,
            loading: None,
            rows: Vec::new(),
            cards: Vec::new(),
            marker: None,
            ribbons: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(600.)),
            metrics: (
                theme(cx).code_size,
                theme(cx).code_line_height,
                settings(cx).soft_wrap,
            ),
            scroll_x: 0.,
            selection: None,
            goal_column: None,
            focused: false,
            dragging: false,
            composer: None,
            expanded_replies: HashSet::new(),
            blame: Vec::new(),
            blame_generation: None,
            blame_task: None,
            commits: Vec::new(),
            commits_task: None,
            remote: None,
            blame_hover: None,
            pending_reveal: None,
            pending_character: None,
            intel,
            symbols: Vec::new(),
            symbols_task: None,
            problems: HashMap::new(),
            places_task: None,
            hover: None,
            resting: None,
            resting_task: None,
            find: None,
            menu: None,
            scroll_drag: None,
            _subscriptions: [subscription, progress, intel_events],
            _watch: watch,
        };
        // The scrollbar thumb follows the list.
        let weak = cx.entity().downgrade();
        this.list.set_scroll_handler(move |_, _, cx| {
            weak.update(cx, |_, cx| cx.notify()).ok();
        });
        this.ensure_loaded(cx);
        this
    }

    /// (Re)load the file when it, the review base or the theme changed.
    fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        let review = self.review.read(cx);
        let root = review.root.clone();
        let against = review.against();
        let dark = theme(cx).dark;
        let key = (against.clone(), self.stamp, dark);
        if self.load_key.as_ref() == Some(&key) {
            return;
        }
        self.load_key = Some(key);
        let path = self.path.clone();
        self.loading = Some(cx.spawn(async move |this, cx| {
            let doc = cx
                .background_executor()
                .spawn(async move { load(root, path, against, dark) })
                .await;
            this.update(cx, |this, cx| {
                // A file that shrank must not leave the cursor past its end.
                this.selection = this.selection.map(|s| Selection {
                    anchor: selection::clamp(s.anchor, &doc.lines),
                    head: selection::clamp(s.head, &doc.lines),
                });
                this.doc = Some(doc);
                this.loading = None;
                this.blame_generation = None;
                this.schedule_commits(cx);
                this.sync_document(cx);
                this.refresh(cx);
                this.refresh_find(cx);
                if let Some(line) = this.pending_reveal.take() {
                    this.reveal_line(line);
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// Recompute agent blame for the current text in the background.
    fn schedule_blame(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else { return };
        let review = self.review.read(cx);
        if self.blame_generation == Some(review.generation) {
            return;
        }
        self.blame_generation = Some(review.generation);
        let (root, path, text) = (review.root.clone(), self.path.clone(), doc.text.clone());
        let store_dir = review
            .store
            .path()
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_default();
        self.blame_task = Some(cx.spawn(async move |this, cx| {
            let lines = cx
                .background_executor()
                .spawn(async move {
                    reviewal_core::blame::blame_contents(&root, &store_dir, &path, &text)
                })
                .await;
            this.update(cx, |this, cx| {
                let mut rows: Vec<Option<Attribution>> = Vec::new();
                for l in lines {
                    let ix = l.line.saturating_sub(1) as usize;
                    if rows.len() <= ix {
                        rows.resize(ix + 1, None);
                    }
                    rows[ix] = l.agent;
                }
                if this.blame != rows {
                    this.blame = rows;
                    this.refresh(cx);
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Scroll so `line` (1-based) sits a few lines below the top, and put the cursor on it.
    pub fn reveal_line(&mut self, line: u32) {
        if self.doc.is_none() {
            self.pending_reveal = Some(line);
            return;
        }
        self.set_cursor(Pos::new(line, 0));
        self.settle_revealed_column();
        if let Some(ix) = self.rows.iter().position(|r| *r == Row::Line(line)) {
            // Leave a few code lines above for context, but never a whole card.
            let mut top = ix;
            while top > 0
                && ix - top < 4
                && matches!(
                    self.rows[top - 1],
                    Row::Line(_) | Row::Removed(..) | Row::Marker
                )
            {
                top -= 1;
            }
            self.list.scroll_to(ListOffset {
                item_ix: top,
                offset_in_item: px(0.),
            });
        }
    }

    /// Selected lines (1-based, inclusive), or the cursor line.
    pub fn selected_lines(&self) -> Option<(u32, u32)> {
        self.selection.map(|s| s.lines())
    }

    pub fn cursor_line(&self) -> Option<u32> {
        self.selection.map(|s| s.head.line)
    }

    fn set_cursor(&mut self, pos: Pos) {
        self.selection = Some(Selection::caret(pos));
        self.goal_column = None;
    }

    /// Select whole lines (1-based, inclusive), cursor at the end of the last one.
    fn select_lines(&mut self, start: u32, end: u32) {
        let len = self
            .doc
            .as_ref()
            .and_then(|d| d.lines.get((end as usize).saturating_sub(1)))
            .map_or(0, String::len);
        self.selection = Some(Selection {
            anchor: Pos::new(start, 0),
            head: Pos::new(end, len),
        });
        self.goal_column = None;
    }

    fn line_count(&self) -> u32 {
        self.doc.as_ref().map_or(0, |d| d.lines.len() as u32)
    }

    fn gutter_width(&self) -> f32 {
        let digits = self.line_count().max(1).to_string().len().max(3) as f32;
        3. + 12. + digits * self.metrics.0 * CHAR_WIDTH_EM + 14.
    }

    // ------------------------------------------------------------------ cursor and selection

    fn move_cursor(&mut self, motion: Motion, extend: bool, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else { return };
        let lines = &doc.lines;
        if lines.is_empty() {
            return;
        }
        let current = self.selection.unwrap_or(Selection::caret(Pos::new(1, 0)));
        let from = current.head;
        let vertical = matches!(motion, Motion::Up | Motion::Down);
        let goal = self
            .goal_column
            .filter(|_| vertical)
            .unwrap_or_else(|| selection::column(from, lines));
        let head = match motion {
            // Without Shift, Left and Right first let go of a selection, at its near edge.
            Motion::Left if !extend && !current.is_empty() => current.start(),
            Motion::Right if !extend && !current.is_empty() => current.end(),
            Motion::Left => selection::left(from, lines),
            Motion::Right => selection::right(from, lines),
            Motion::WordLeft => selection::word_left(from, lines),
            Motion::WordRight => selection::word_right(from, lines),
            Motion::LineStart => selection::line_start(from, lines),
            Motion::LineEnd => selection::line_end(from, lines),
            Motion::Up => selection::vertical(from, -1, goal, lines),
            Motion::Down => selection::vertical(from, 1, goal, lines),
            Motion::Start => Pos::new(1, 0),
            Motion::End => selection::vertical(from, i32::MAX, 0, lines),
        };
        self.goal_column = vertical.then_some(goal);
        self.selection = Some(Selection {
            anchor: if extend { current.anchor } else { head },
            head,
        });
        self.reveal_cursor();
        self.end_hover();
        cx.emit(FileViewEvent::TrailChanged);
        cx.notify();
    }

    fn select_all(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else { return };
        let last = (doc.lines.len() as u32).max(1);
        self.select_lines(1, last);
        cx.notify();
    }

    /// Keep the cursor's row in view (the list scrolls only if it has to).
    fn reveal_cursor(&mut self) {
        let Some(line) = self.cursor_line() else {
            return;
        };
        if let Some(ix) = self.rows.iter().position(|r| *r == Row::Line(line)) {
            self.list.scroll_to_reveal_item(ix);
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let (Some(selection), Some(doc)) = (&self.selection, &self.doc) else {
            return;
        };
        // The file's own text (tabs intact), without the carriage returns of CRLF files.
        let original: Vec<&str> = doc
            .text
            .split('\n')
            .map(|line| line.trim_end_matches('\r'))
            .collect();
        let text = selection::text(selection, &original, TAB_WIDTH);
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    /// The position in line `line` under the pointer, from the line's laid-out text.
    fn position_at(&self, line: u32, layout: &gpui::TextLayout, at: Point<Pixels>) -> Pos {
        let col = match layout.index_for_position(at) {
            Ok(col) | Err(col) => col,
        };
        match &self.doc {
            Some(doc) => selection::clamp(Pos::new(line, col), &doc.lines),
            None => Pos::new(line, 0),
        }
    }

    fn line_mouse_down(
        &mut self,
        pos: Pos,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus);
        let Some(doc) = &self.doc else { return };
        let text = doc
            .lines
            .get((pos.line as usize).saturating_sub(1))
            .map_or("", String::as_str);
        self.goal_column = None;
        self.selection = Some(match (event.click_count, self.selection) {
            // A double click takes the word, a triple click the line with its line end.
            (2, _) => {
                let word = selection::word_at(text, pos.col);
                Selection {
                    anchor: Pos::new(pos.line, word.start),
                    head: Pos::new(pos.line, word.end),
                }
            }
            (3.., _) => Selection {
                anchor: Pos::new(pos.line, 0),
                head: if (pos.line as usize) < doc.lines.len() {
                    Pos::new(pos.line + 1, 0)
                } else {
                    Pos::new(pos.line, text.len())
                },
            },
            (_, Some(current)) if event.modifiers.shift => Selection {
                anchor: current.anchor,
                head: pos,
            },
            _ => Selection::caret(pos),
        });
        self.dragging = event.click_count == 1;
        self.end_hover();
        cx.emit(FileViewEvent::TrailChanged);
        // ⌘-click (Ctrl-click elsewhere) follows the name to its definition.
        if event.modifiers.secondary() && event.click_count == 1 {
            self.dragging = false;
            self.go_to_definition(cx);
        }
        cx.notify();
    }

    fn line_mouse_move(&mut self, pos: Pos, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.dragging = false;
            return;
        }
        if let Some(current) = self.selection {
            if current.head != pos {
                self.selection = Some(Selection {
                    anchor: current.anchor,
                    head: pos,
                });
                cx.notify();
            }
        }
    }
}

impl Render for FileView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_loaded(cx);
        let t = theme(cx).clone();
        let view = cx.weak_entity();
        self.scroll_x = self.scroll_x.min(self.max_scroll_x());
        let metrics = (t.code_size, t.code_line_height, settings(cx).soft_wrap);
        if metrics != self.metrics {
            // The list remembers each row's measured height: a new code size or wrapping
            // needs new ones.
            self.metrics = metrics;
            self.scroll_x = 0.;
            let top = self.list.logical_scroll_top();
            self.list.reset(self.rows.len());
            self.list.scroll_to(top);
            // The scrollbar reads what the list measured: draw once more after it has.
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        }
        self.focused = self.focus.is_focused(window);
        let shell = v_flex()
            .size_full()
            .bg(t.editor)
            .text_color(t.text)
            .track_focus(&self.focus)
            .key_context("FileView")
            .on_action(moves::<MoveUp>(Motion::Up, false, cx))
            .on_action(moves::<MoveDown>(Motion::Down, false, cx))
            .on_action(moves::<MoveLeft>(Motion::Left, false, cx))
            .on_action(moves::<MoveRight>(Motion::Right, false, cx))
            .on_action(moves::<MoveWordLeft>(Motion::WordLeft, false, cx))
            .on_action(moves::<MoveWordRight>(Motion::WordRight, false, cx))
            .on_action(moves::<MoveToLineStart>(Motion::LineStart, false, cx))
            .on_action(moves::<MoveToLineEnd>(Motion::LineEnd, false, cx))
            .on_action(moves::<MoveToStart>(Motion::Start, false, cx))
            .on_action(moves::<MoveToEnd>(Motion::End, false, cx))
            .on_action(moves::<SelectUp>(Motion::Up, true, cx))
            .on_action(moves::<SelectDown>(Motion::Down, true, cx))
            .on_action(moves::<SelectLeft>(Motion::Left, true, cx))
            .on_action(moves::<SelectRight>(Motion::Right, true, cx))
            .on_action(moves::<SelectWordLeft>(Motion::WordLeft, true, cx))
            .on_action(moves::<SelectWordRight>(Motion::WordRight, true, cx))
            .on_action(moves::<SelectToLineStart>(Motion::LineStart, true, cx))
            .on_action(moves::<SelectToLineEnd>(Motion::LineEnd, true, cx))
            .on_action(moves::<SelectToStart>(Motion::Start, true, cx))
            .on_action(moves::<SelectToEnd>(Motion::End, true, cx))
            .on_action(cx.listener(|this, _: &SelectAll, _, cx| this.select_all(cx)))
            .on_action(cx.listener(|this, _: &GoToDefinition, _, cx| this.go_to_definition(cx)))
            .on_action(cx.listener(|this, _: &FindReferences, _, cx| this.find_references(cx)))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Find, window, cx| this.open_find(window, cx)))
            .on_action(cx.listener(|this, _: &CopyPath, _, cx| this.copy_path(cx)))
            .on_action(cx.listener(|this, _: &CopyPermalink, _, cx| this.copy_permalink(cx)))
            .on_action(cx.listener(|this, _: &RevealInFileManager, _, cx| this.reveal(cx)))
            .on_mouse_move(cx.listener(|this, event, _, cx| this.scrollbar_dragged(event, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dragging = false;
                    this.end_scrollbar_drag(cx);
                }),
            )
            // Released outside the view (over the panel, the title bar): the drag ends too.
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dragging = false;
                    this.end_scrollbar_drag(cx);
                }),
            )
            .children(self.render_find_bar(&t, cx))
            .children(self.menu.map(|position| self.render_menu(position, &t, cx)))
            .children(self.render_hover(&t, cx));
        match &self.doc {
            None => shell.child(div().p(px(16.)).child(readout("Loading…", cx))),
            Some(doc) if !doc.exists && doc.hunks.is_empty() => shell.child(
                v_flex()
                    .p(px(16.))
                    .gap(px(2.))
                    .child(label("This file is not in the working tree"))
                    .child(small(self.path.clone()).text_color(t.muted)),
            ),
            Some(_) => shell.child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    // Sees the wheel before the list does: a sideways scroll stops there.
                    .child(
                        canvas(
                            |_, _, _| (),
                            move |bounds, _, window, _| {
                                let view = view;
                                window.on_mouse_event(
                                    move |event: &ScrollWheelEvent, phase, _, cx| {
                                        if phase != DispatchPhase::Capture
                                            || !bounds.contains(&event.position)
                                        {
                                            return;
                                        }
                                        let handled = view
                                            .update(cx, |this, cx| this.scroll_sideways(event, cx))
                                            .unwrap_or(false);
                                        if handled {
                                            cx.stop_propagation();
                                        }
                                    },
                                );
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .child(
                        list(
                            self.list.clone(),
                            cx.processor(|this: &mut Self, ix, window, cx| {
                                this.render_row(ix, window, cx)
                            }),
                        )
                        .size_full(),
                    )
                    .children(self.render_scrollbar(&t, cx)),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lead_keeps_whole_paragraphs() {
        let text = format!("First point.\n\n{}\n\nThird.", "x".repeat(500));
        assert_eq!(lead(&text), "First point.");
        assert_eq!(lead("One.\n\nTwo."), "One.\n\nTwo.");
    }

    #[test]
    fn tabs_expand_to_four_column_stops() {
        assert_eq!(expand_tabs("\tx"), "    x");
        assert_eq!(expand_tabs("ab\tx"), "ab  x");
        assert_eq!(expand_tabs("no tabs"), "no tabs");
    }

    #[test]
    fn elapsed_reads_as_a_readout() {
        assert_eq!(elapsed_label(12), "12s");
        assert_eq!(elapsed_label(75), "1m 15s");
    }
}
