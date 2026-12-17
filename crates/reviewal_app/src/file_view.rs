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
use crate::markdown::{code_line, code_line_marked, markdown};
use crate::review::{byline, color_slot, when, AskSeed, RepoReview, StepRef};
use crate::syntax::{self, LineColors};
use crate::theme::{blend, readable, theme, Theme, MONO_FONT, NON_TEXT_MIN, TEXT_MIN};
use crate::ui::{
    avatar, button, chip, h_flex, icon, icon_button, keep_last_word, label, readout, small,
    tooltip, v_flex, ButtonStyle, Icon,
};
use gpui::prelude::*;
use gpui::{
    actions, anchored, deferred, div, list, px, AnyElement, App, ClipboardItem, Context, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, ListAlignment, ListOffset, ListState,
    MouseButton, MouseDownEvent, MouseMoveEvent, Pixels, Point, Subscription, Task, Window,
};
use reviewal_core::{
    blame::Attribution, resolve_anchor, schema::Severity, state::Status, Actor, ActorKind,
    PreparedText,
};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::time::{Duration, SystemTime};

const LINE_HEIGHT: f32 = 24.;
const CODE_SIZE: f32 = 15.;
/// Advance of one Geist Mono character at the code size.
const CHAR_WIDTH: f32 = 9.;
const CARD_MAX_WIDTH: f32 = 720.;
const LONG_REPLY_LINES: usize = 12;

actions!(
    file_view,
    [
        MoveUp,
        MoveDown,
        SelectUp,
        SelectDown,
        Copy,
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
    exists: bool,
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

/// Find in file: the query and where it matches, as (line, byte range in the displayed line).
struct FindBar {
    input: Entity<TextInput>,
    matches: Vec<(u32, Range<usize>)>,
    active: usize,
    _subscription: Subscription,
}

/// Case-insensitive matches of `query` in `lines` (ASCII case folding keeps byte offsets stable).
fn find_matches(lines: &[String], query: &str) -> Vec<(u32, Range<usize>)> {
    let mut out = Vec::new();
    if query.is_empty() {
        return out;
    }
    let needle = query.to_ascii_lowercase();
    for (ix, line) in lines.iter().enumerate() {
        let hay = line.to_ascii_lowercase();
        let mut from = 0usize;
        while let Some(pos) = hay[from..].find(&needle) {
            let start = from + pos;
            out.push((ix as u32 + 1, start..start + needle.len()));
            from = start + needle.len();
        }
    }
    out
}

/// A web link to `path` at `sha` for the usual hosts, from a git remote URL.
fn permalink(remote: &str, sha: &str, path: &str, start: u32, end: u32) -> Option<String> {
    let remote = remote.trim().trim_end_matches(".git");
    let (host, repo) = if let Some(rest) = remote.strip_prefix("git@") {
        rest.split_once(':')?
    } else {
        let rest = remote.split_once("://")?.1;
        let rest = rest.rsplit_once('@').map(|(_, r)| r).unwrap_or(rest);
        rest.split_once('/')?
    };
    let lines = if start == end {
        format!("L{start}")
    } else {
        format!("L{start}-L{end}")
    };
    Some(format!("https://{host}/{repo}/blob/{sha}/{path}#{lines}"))
}

pub struct FileView {
    review: Entity<RepoReview>,
    pub path: String,
    focus: FocusHandle,
    doc: Option<Doc>,
    load_key: Option<(String, Option<SystemTime>, bool)>,
    loading: Option<Task<()>>,
    rows: Vec<Row>,
    cards: Vec<Card>,
    marker: Option<Marker>,
    /// Author colour slot per line (0-based), for the ribbon.
    ribbons: Vec<Option<usize>>,
    list: ListState,
    /// (anchor, head) as 1-based line numbers; the head is the cursor line.
    selection: Option<(u32, u32)>,
    dragging: bool,
    composer: Option<Composer>,
    /// Long replies the reviewer expanded ("<thread>:<index>").
    expanded_replies: HashSet<String>,
    /// Agent attribution per line (0-based), from the blame notes.
    blame: Vec<Option<Attribution>>,
    blame_generation: Option<u64>,
    blame_task: Option<Task<()>>,
    pending_reveal: Option<u32>,
    find: Option<FindBar>,
    /// Where the right-click menu is open, in window coordinates.
    menu: Option<Point<Pixels>>,
    /// A scrollbar drag in progress: (pointer y at the start, scroll offset at the start).
    scroll_drag: Option<(Pixels, Pixels)>,
    _subscription: Subscription,
    _watch: Task<()>,
}

impl EventEmitter<FileViewEvent> for FileView {}

impl Focusable for FileView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn expand_tabs(line: &str) -> String {
    if !line.contains('\t') {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 8);
    let mut column = 0usize;
    for ch in line.chars() {
        if ch == '\t' {
            let width = 4 - column % 4;
            out.extend(std::iter::repeat_n(' ', width));
            column += width;
        } else {
            out.push(ch);
            column += 1;
        }
    }
    out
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

fn load(root: std::path::PathBuf, path: String, against: String, dark: bool) -> Doc {
    let on_disk = std::fs::read(root.join(&path)).ok();
    let exists = on_disk.is_some();
    let text = on_disk
        .map(|bytes| String::from_utf8_lossy(&bytes).to_string())
        .unwrap_or_default();
    let base = git::show(&root, &against, &path);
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
    let mut added = vec![base.is_none() && exists; lines.len()];
    for h in &hunks {
        for n in h.new_start..h.new_start + h.new_count {
            if let Some(flag) = added.get_mut(n as usize - 1) {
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
    Doc {
        text,
        lines,
        colors,
        added,
        hunks,
        base_colors,
        exists,
    }
}

impl FileView {
    pub fn new(review: Entity<RepoReview>, path: String, cx: &mut Context<Self>) -> Self {
        let subscription = cx.observe(&review, |this: &mut Self, _, cx| {
            this.refresh(cx);
            cx.notify();
        });
        // Files change under a review (the agent is still working): look once a second.
        let watch = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            if this.update(cx, |this, cx| this.ensure_loaded(cx)).is_err() {
                break;
            }
        });
        let mut this = Self {
            review,
            path,
            focus: cx.focus_handle(),
            doc: None,
            load_key: None,
            loading: None,
            rows: Vec::new(),
            cards: Vec::new(),
            marker: None,
            ribbons: Vec::new(),
            list: ListState::new(0, ListAlignment::Top, px(600.)),
            selection: None,
            dragging: false,
            composer: None,
            expanded_replies: HashSet::new(),
            blame: Vec::new(),
            blame_generation: None,
            blame_task: None,
            pending_reveal: None,
            find: None,
            menu: None,
            scroll_drag: None,
            _subscription: subscription,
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
        let mtime = std::fs::metadata(root.join(&self.path))
            .and_then(|m| m.modified())
            .ok();
        let key = (against.clone(), mtime, dark);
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
                this.doc = Some(doc);
                this.loading = None;
                this.blame_generation = None;
                this.refresh(cx);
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
        self.selection = Some((line, line));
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
        self.selection.map(|(a, b)| (a.min(b), a.max(b)))
    }

    fn line_count(&self) -> u32 {
        self.doc.as_ref().map(|d| d.lines.len() as u32).unwrap_or(0)
    }

    fn gutter_width(&self) -> f32 {
        let digits = self.line_count().max(1).to_string().len().max(3) as f32;
        3. + 12. + digits * CHAR_WIDTH + 14.
    }

    // ------------------------------------------------------------------ model → rows

    /// Rebuild cards, ribbons and rows from the review and the loaded file.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = &self.doc else { return };
        let review = self.review.read(cx);
        let state = review.state.clone();
        let prepared = PreparedText::new(&doc.text);
        let path = &self.path;
        let composer_host = self.composer.as_ref().and_then(|c| c.host_card.clone());

        let mut cards: Vec<Card> = Vec::new();
        let mut note_ribbons: Vec<(usize, u32, u32)> = Vec::new();
        let mut marker = None;

        for a in state.annotations.iter().filter(|a| {
            (a.status == Status::Open || review.recently_resolved.contains(&a.id))
                && a.anchor.path == *path
                && a.anchor.side == reviewal_core::anchor::Side::New
        }) {
            let Some(at) = resolve_anchor(&a.anchor, &prepared) else {
                continue;
            };
            let (author, model) = byline(&a.actor);
            let resolved = a.status != Status::Open;
            if !resolved {
                note_ribbons.push((color_slot(&a.actor), at.start_line, at.end_line));
            }
            let run = review.asks.get(&a.id).map(|r| RunView {
                agent: r.agent.clone(),
                elapsed: r.started.elapsed().as_secs(),
                output: r.output.clone(),
                error: r.error.clone(),
            });
            cards.push(Card {
                id: a.id.clone(),
                actor: a.actor.clone(),
                author,
                model,
                slot: color_slot(&a.actor),
                body: a.body.clone(),
                created_at: a.created_at.clone(),
                severity: Some(a.severity),
                step: None,
                replies: a
                    .replies
                    .iter()
                    .enumerate()
                    .map(|(i, r)| {
                        let key = format!("{}:{i}", a.id);
                        let lines = r.body.lines().count();
                        let long = (lines > LONG_REPLY_LINES)
                            .then(|| (self.expanded_replies.contains(&key), lines));
                        let text = match long {
                            Some((false, _)) => lead(&r.body),
                            _ => r.body.clone(),
                        };
                        ReplyView {
                            actor: r.actor.clone(),
                            text,
                            key,
                            long,
                        }
                    })
                    .collect(),
                end_line: at.end_line,
                is_current: false,
                resolved,
                seed: AskSeed {
                    path: path.clone(),
                    start_line: at.start_line,
                    end_line: at.end_line,
                    step: None,
                },
                thread: Some(a.id.clone()),
                run,
            });
        }
        if let Some(w) = review.walkthrough() {
            let total = w.steps.len();
            for (i, s) in w.steps.iter().enumerate() {
                if s.anchor.path != *path {
                    continue;
                }
                let Some(at) = resolve_anchor(&s.anchor, &prepared) else {
                    continue;
                };
                let step = StepRef {
                    walkthrough_id: w.id.clone(),
                    index: i,
                };
                let is_current = review.current_step.as_ref() == Some(&step);
                let title = s.body.lines().next().unwrap_or("").to_string();
                if is_current {
                    marker = Some(Marker {
                        line: at.start_line,
                        n: i + 1,
                        total,
                        title: title.trim_end_matches('.').to_string(),
                        slot: color_slot(&s.actor),
                    });
                }
                let (author, model) = byline(&s.actor);
                note_ribbons.push((color_slot(&s.actor), at.start_line, at.end_line));
                cards.push(Card {
                    id: s.id.clone(),
                    actor: s.actor.clone(),
                    author,
                    model,
                    slot: color_slot(&s.actor),
                    body: s.body.clone(),
                    created_at: w.created_at.clone(),
                    severity: None,
                    step: Some((step, total)),
                    replies: Vec::new(),
                    end_line: at.end_line,
                    is_current,
                    resolved: false,
                    seed: AskSeed {
                        path: path.clone(),
                        start_line: at.start_line,
                        end_line: at.end_line,
                        step: Some(title),
                    },
                    thread: None,
                    run: None,
                });
            }
        }
        // Steps before notes when both end on the same line.
        cards.sort_by_key(|c| (c.end_line, c.step.is_none()));

        // Ribbons per author colour: real agent blame when known, else the ranges notes cover.
        let mut ribbons: Vec<Option<usize>> = vec![None; doc.lines.len()];
        if self.blame.iter().any(|a| a.is_some()) {
            for (ix, attribution) in self.blame.iter().enumerate() {
                if let (Some(a), Some(slot)) = (attribution, ribbons.get_mut(ix)) {
                    *slot = Some(color_slot(&Actor {
                        kind: ActorKind::Agent,
                        name: a.agent.clone(),
                        session: None,
                        model: None,
                    }));
                }
            }
        } else {
            for (slot, start, end) in note_ribbons {
                for line in start..=end {
                    if let Some(r) = ribbons.get_mut(line as usize - 1) {
                        *r = Some(slot);
                    }
                }
            }
        }

        // Rows: the file top to bottom, removed lines in place, cards under their last line.
        let own_composer = self
            .composer
            .as_ref()
            .filter(|c| c.host_card.is_none())
            .map(|c| c.seed.end_line);
        let mut removed_after: HashMap<u32, Vec<usize>> = HashMap::new();
        for (ix, h) in doc.hunks.iter().enumerate() {
            if h.removed.is_empty() {
                continue;
            }
            // Removed lines sit above what replaced them, or after the line they followed.
            let after = if h.new_count == 0 {
                h.new_start
            } else {
                h.new_start.saturating_sub(1)
            };
            removed_after.entry(after).or_default().push(ix);
        }
        let mut rows: Vec<Row> = Vec::with_capacity(doc.lines.len() + cards.len() + 8);
        let mut card_ix = 0usize;
        let push_removed = |after: u32, rows: &mut Vec<Row>| {
            for hunk in removed_after.get(&after).into_iter().flatten() {
                rows.extend((0..doc.hunks[*hunk].removed.len()).map(|i| Row::Removed(*hunk, i)));
            }
        };
        push_removed(0, &mut rows);
        for line in 1..=doc.lines.len() as u32 {
            if marker.as_ref().is_some_and(|m| m.line == line) {
                rows.push(Row::Marker);
            }
            rows.push(Row::Line(line));
            while cards.get(card_ix).is_some_and(|c| c.end_line <= line) {
                rows.push(Row::Card(card_ix));
                card_ix += 1;
            }
            if own_composer == Some(line) {
                rows.push(Row::Composer);
            }
            push_removed(line, &mut rows);
        }
        rows.extend((card_ix..cards.len()).map(Row::Card));
        let _ = composer_host;

        self.cards = cards;
        self.marker = marker;
        self.ribbons = ribbons;
        if rows == self.rows {
            // Same structure: only cards can have changed size (a streamed answer, a reply).
            for (ix, row) in rows.iter().enumerate() {
                if matches!(row, Row::Card(_) | Row::Composer) {
                    self.list.splice(ix..ix + 1, 1);
                }
            }
        } else {
            let top = self.list.logical_scroll_top();
            self.list.reset(rows.len());
            if top.item_ix < rows.len() {
                self.list.scroll_to(top);
            }
            self.rows = rows;
        }
        self.schedule_blame(cx);
    }

    // ------------------------------------------------------------------ asking and resolving

    pub fn open_composer(
        &mut self,
        seed: AskSeed,
        thread: Option<String>,
        host_card: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(agent) = ask::preferred(&self.review.read(cx).state) else {
            log::warn!("no agent CLI found (copilot, claude or codex)");
            return;
        };
        let placeholder = if thread.is_some() {
            "Ask a follow-up question"
        } else {
            "Why was this changed?"
        };
        let input = cx.new(|cx| TextInput::new(placeholder, cx));
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Submit => this.submit_composer(window, cx),
                InputEvent::Cancel => this.close_composer(window, cx),
                InputEvent::SubmitBack | InputEvent::Changed => {}
            },
        );
        window.focus(&input.focus_handle(cx));
        self.composer = Some(Composer {
            seed,
            thread,
            host_card,
            input,
            agent,
            _subscription: subscription,
        });
        self.review.update(cx, |r, cx| r.set_composing(true, cx));
        self.refresh(cx);
        cx.notify();
    }

    /// Ask about the selected lines (or the cursor line).
    pub fn ask_about_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((start, end)) = self.selected_lines() else {
            return;
        };
        let seed = AskSeed {
            path: self.path.clone(),
            start_line: start,
            end_line: end,
            step: None,
        };
        self.open_composer(seed, None, None, window, cx);
    }

    fn close_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.take().is_some() {
            self.review.update(cx, |r, cx| r.set_composing(false, cx));
            self.refresh(cx);
        }
        window.focus(&self.focus);
        cx.notify();
    }

    pub fn submit_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(c) = self.composer.as_ref() else {
            return;
        };
        let question = c.input.read(cx).text().to_string();
        if question.trim().is_empty() {
            return; // nothing to ask; keep the composer open and focused
        }
        let Some(text) = self.doc.as_ref().map(|d| d.text.clone()) else {
            return;
        };
        let Some(c) = self.composer.take() else {
            return;
        };
        self.review.update(cx, |r, cx| {
            r.set_composing(false, cx);
            r.ask(c.seed, c.thread, question, c.agent, text, cx);
        });
        self.refresh(cx);
        window.focus(&self.focus);
        cx.notify();
    }

    /// Test hook: open the composer on `start..=end` with `question` typed.
    pub fn demo_ask(
        &mut self,
        start: u32,
        end: u32,
        question: String,
        submit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.selection = Some((start, end));
        self.open_composer(
            AskSeed {
                path: self.path.clone(),
                start_line: start,
                end_line: end,
                step: None,
            },
            None,
            None,
            window,
            cx,
        );
        if let Some(c) = &self.composer {
            c.input.update(cx, |input, cx| input.set_text(question, cx));
        }
        if submit {
            self.submit_composer(window, cx);
        }
    }

    fn cycle_agent(&mut self, cx: &mut Context<Self>) {
        let agents = ask::available(&self.review.read(cx).state);
        if let Some(c) = self.composer.as_mut() {
            if let Some(ix) = agents.iter().position(|a| a.kind == c.agent.kind) {
                c.agent = agents[(ix + 1) % agents.len()].clone();
                cx.notify();
            }
        }
    }

    fn toggle_reply(&mut self, key: &str, cx: &mut Context<Self>) {
        if !self.expanded_replies.remove(key) {
            self.expanded_replies.insert(key.to_string());
        }
        self.refresh(cx);
        cx.notify();
    }

    /// Resolve the open note whose range covers the cursor line.
    pub fn resolve_at_cursor(&mut self, cx: &mut Context<Self>) {
        let Some((_, line)) = self.selection else {
            return;
        };
        let hit = self
            .cards
            .iter()
            .find(|c| {
                c.thread.is_some()
                    && !c.resolved
                    && c.seed.start_line <= line
                    && line <= c.seed.end_line
            })
            .map(|c| c.id.clone());
        if let Some(id) = hit {
            self.review.update(cx, |r, cx| r.resolve(&id, cx));
        }
    }

    // ------------------------------------------------------------------ cursor and selection

    fn move_cursor(&mut self, delta: i32, extend: bool, cx: &mut Context<Self>) {
        let count = self.line_count();
        if count == 0 {
            return;
        }
        let (anchor, head) = self.selection.unwrap_or((1, 1));
        let head = (head as i32 + delta).clamp(1, count as i32) as u32;
        self.selection = Some((if extend { anchor } else { head }, head));
        if let Some(ix) = self.rows.iter().position(|r| *r == Row::Line(head)) {
            self.list.scroll_to_reveal_item(ix);
        }
        cx.notify();
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let (Some((start, end)), Some(doc)) = (self.selected_lines(), &self.doc) else {
            return;
        };
        let original: Vec<&str> = doc.text.split('\n').collect();
        let text: Vec<&str> = (start..=end)
            .filter_map(|n| original.get(n as usize - 1).copied())
            .collect();
        cx.write_to_clipboard(ClipboardItem::new_string(text.join("\n")));
    }

    fn line_mouse_down(
        &mut self,
        line: u32,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus);
        let anchor = match self.selection {
            Some((anchor, _)) if event.modifiers.shift => anchor,
            _ => line,
        };
        self.selection = Some((anchor, line));
        self.dragging = true;
        cx.notify();
    }

    fn line_mouse_move(&mut self, line: u32, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if !self.dragging {
            return;
        }
        if event.pressed_button != Some(MouseButton::Left) {
            self.dragging = false;
            return;
        }
        if let Some((anchor, head)) = self.selection {
            if head != line {
                self.selection = Some((anchor, line));
                cx.notify();
            }
        }
    }

    // ------------------------------------------------------------------ find

    pub fn open_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(find) = &self.find {
            window.focus(&find.input.focus_handle(cx));
            return;
        }
        let input = cx.new(|cx| TextInput::new("Find in file", cx).single_line());
        let subscription = cx.subscribe_in(
            &input,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Changed => this.update_find(cx),
                InputEvent::Submit => this.step_find(1, cx),
                InputEvent::SubmitBack => this.step_find(-1, cx),
                InputEvent::Cancel => this.close_find(window, cx),
            },
        );
        window.focus(&input.focus_handle(cx));
        self.find = Some(FindBar {
            input,
            matches: Vec::new(),
            active: 0,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        window.focus(&self.focus);
        cx.notify();
    }

    fn update_find(&mut self, cx: &mut Context<Self>) {
        let (Some(find), Some(doc)) = (self.find.as_mut(), self.doc.as_ref()) else {
            return;
        };
        let query = find.input.read(cx).text().to_string();
        find.matches = find_matches(&doc.lines, &query);
        // Start at the first match at or after the cursor line.
        let from = self.selection.map(|(_, head)| head).unwrap_or(1);
        find.active = find
            .matches
            .iter()
            .position(|(line, _)| *line >= from)
            .unwrap_or(0);
        self.show_active_match(cx);
    }

    fn step_find(&mut self, delta: isize, cx: &mut Context<Self>) {
        let Some(find) = self.find.as_mut() else {
            return;
        };
        if find.matches.is_empty() {
            return;
        }
        find.active =
            (find.active as isize + delta).rem_euclid(find.matches.len() as isize) as usize;
        self.show_active_match(cx);
    }

    fn show_active_match(&mut self, cx: &mut Context<Self>) {
        let line = self
            .find
            .as_ref()
            .and_then(|f| f.matches.get(f.active))
            .map(|(line, _)| *line);
        if let Some(line) = line {
            self.selection = Some((line, line));
            if let Some(ix) = self.rows.iter().position(|r| *r == Row::Line(line)) {
                self.list.scroll_to_reveal_item(ix);
            }
        }
        cx.notify();
    }

    fn render_find_bar(&self, t: &Theme, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let find = self.find.as_ref()?;
        let count = match (find.matches.len(), find.input.read(cx).text().is_empty()) {
            (_, true) => String::new(),
            (0, false) => "No matches".to_string(),
            (n, false) => format!("{} / {n}", find.active + 1),
        };
        Some(
            h_flex()
                .h(px(36.))
                .w_full()
                .flex_none()
                .px(px(12.))
                .gap(px(8.))
                .bg(t.editor)
                .border_b_1()
                .border_color(t.border_variant)
                .child(icon(Icon::Search, 14., t.muted))
                .child(
                    div()
                        .w(px(320.))
                        .px(px(8.))
                        .py(px(2.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(readable(t.border, t.editor, NON_TEXT_MIN))
                        .child(find.input.clone()),
                )
                .child(readout(count, cx))
                .child(div().flex_1())
                .child(
                    icon_button(
                        "find-prev",
                        Icon::ChevronUp,
                        "Previous match (Shift-Enter)",
                        cx,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.step_find(-1, cx))),
                )
                .child(
                    icon_button("find-next", Icon::ChevronDown, "Next match (Enter)", cx)
                        .on_click(cx.listener(|this, _, _, cx| this.step_find(1, cx))),
                )
                .child(
                    icon_button("find-close", Icon::X, "Close (Esc)", cx)
                        .on_click(cx.listener(|this, _, window, cx| this.close_find(window, cx))),
                ),
        )
    }

    // ------------------------------------------------------------------ right-click menu

    fn copy_path(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(self.path.clone()));
    }

    fn copy_permalink(&mut self, cx: &mut Context<Self>) {
        let Some((start, end)) = self.selected_lines() else {
            return;
        };
        let root = self.review.read(cx).root.clone();
        let link = git::git(&root, &["remote", "get-url", "origin"])
            .zip(git::git(&root, &["rev-parse", "HEAD"]))
            .and_then(|(remote, sha)| permalink(&remote, &sha, &self.path, start, end));
        match link {
            Some(link) => cx.write_to_clipboard(ClipboardItem::new_string(link)),
            None => log::warn!("no origin remote to build a permalink from"),
        }
    }

    fn reveal(&mut self, cx: &mut Context<Self>) {
        let path = self.review.read(cx).root.join(&self.path);
        cx.reveal_path(&path);
    }

    /// What a reviewer does with code: ask, copy, find it elsewhere. No editing commands.
    fn render_menu(
        &self,
        position: Point<Pixels>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let multi = self.selected_lines().is_some_and(|(a, b)| a != b);
        let agent = ask::preferred(&self.review.read(cx).state);
        let hover = t.hover;
        let item = |id: &'static str, text: String, key: Option<&'static str>| {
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
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            this.menu = None;
            cx.notify();
        };
        let mut menu = v_flex()
            .id("line-menu")
            .occlude()
            .min_w(px(240.))
            .p(px(4.))
            .rounded(px(8.))
            .bg(t.elevated)
            .border_1()
            .border_color(t.border)
            .shadow_lg()
            .text_color(t.text)
            .font_family(crate::theme::UI_FONT)
            .on_mouse_down_out(cx.listener(move |this, _, _, cx| close(this, cx)));
        if let Some(agent) = agent {
            let what = if multi { "Selection" } else { "This Line" };
            menu = menu
                .child(
                    item(
                        "menu-ask",
                        format!("Ask {} About {what}", agent.kind.label()),
                        Some("⌥A"),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        close(this, cx);
                        this.ask_about_selection(window, cx);
                    })),
                )
                .child(separator());
        }
        let menu = menu
            .child(
                item(
                    "menu-copy",
                    "Copy".into(),
                    Some(if cfg!(target_os = "macos") {
                        "⌘C"
                    } else {
                        "Ctrl-C"
                    }),
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    close(this, cx);
                    this.copy(cx);
                })),
            )
            .child(
                item("menu-copy-path", "Copy Path".into(), None).on_click(cx.listener(
                    move |this, _, _, cx| {
                        close(this, cx);
                        this.copy_path(cx);
                    },
                )),
            )
            .child(
                item("menu-permalink", "Copy Permalink to Line".into(), None).on_click(
                    cx.listener(move |this, _, _, cx| {
                        close(this, cx);
                        this.copy_permalink(cx);
                    }),
                ),
            )
            .child(separator())
            .child(
                item(
                    "menu-find",
                    "Find in File".into(),
                    Some(if cfg!(target_os = "macos") {
                        "⌘F"
                    } else {
                        "Ctrl-F"
                    }),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    close(this, cx);
                    this.open_find(window, cx);
                })),
            )
            .child(
                item(
                    "menu-reveal",
                    if cfg!(target_os = "macos") {
                        "Reveal in Finder".into()
                    } else {
                        "Reveal in File Manager".into()
                    },
                    None,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    close(this, cx);
                    this.reveal(cx);
                })),
            );
        deferred(
            anchored()
                .position(position)
                .snap_to_window_with_margin(px(8.))
                .child(menu),
        )
        .with_priority(1)
    }

    // ------------------------------------------------------------------ scrollbar

    /// (thumb top, thumb height, viewport height, scrollable distance), once the list has been laid out.
    fn scrollbar_metrics(&self) -> Option<(Pixels, Pixels, Pixels, Pixels)> {
        let viewport = self.list.viewport_bounds().size.height;
        let max = self.list.max_offset_for_scrollbar().height;
        if viewport <= px(0.) || max <= px(0.) {
            return None;
        }
        let offset = self.list.scroll_px_offset_for_scrollbar().y.abs().min(max);
        let thumb = (viewport * (viewport / (viewport + max))).max(px(28.));
        let top = (viewport - thumb) * (offset / max);
        Some((top, thumb, viewport, max))
    }

    fn render_scrollbar(&self, t: &Theme, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let (top, thumb, _, _) = self.scrollbar_metrics()?;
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

    fn scrollbar_dragged(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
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

    fn end_scrollbar_drag(&mut self, cx: &mut Context<Self>) {
        if self.scroll_drag.take().is_some() {
            self.list.scrollbar_drag_ended();
            cx.notify();
        }
    }

    // ------------------------------------------------------------------ rendering

    fn render_row(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = theme(cx).clone();
        match self.rows.get(ix).cloned() {
            Some(Row::Line(n)) => self.render_line(n, &t, cx),
            Some(Row::Removed(hunk, i)) => self.render_removed(hunk, i, &t),
            Some(Row::Marker) => self.render_marker(&t, cx),
            Some(Row::Card(card)) => self.render_card(card, &t, window, cx),
            Some(Row::Composer) => self.render_composer_block(&t, window, cx),
            None => div().into_any_element(),
        }
    }

    fn gutter(
        &self,
        number: Option<u32>,
        ribbon: Option<gpui::Hsla>,
        bar: Option<gpui::Hsla>,
        active: bool,
        t: &Theme,
    ) -> gpui::Div {
        let clear = gpui::transparent_black();
        h_flex()
            .h_full()
            .flex_none()
            .w(px(self.gutter_width()))
            .child(
                div()
                    .w(px(3.))
                    .h_full()
                    .flex_none()
                    .bg(ribbon.unwrap_or(clear)),
            )
            .child(
                div()
                    .flex_1()
                    .pr(px(10.))
                    .flex()
                    .justify_end()
                    .text_color(if active {
                        t.active_line_number
                    } else {
                        t.line_number
                    })
                    .children(number.map(|n| n.to_string())),
            )
            .child(
                div()
                    .w(px(2.))
                    .h_full()
                    .flex_none()
                    .bg(bar.unwrap_or(clear)),
            )
    }

    fn render_line(&mut self, n: u32, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let Some(doc) = &self.doc else {
            return div().into_any_element();
        };
        let ix = n as usize - 1;
        let text = doc.lines.get(ix).map(String::as_str).unwrap_or("");
        let empty = LineColors::new();
        let colors = doc.colors.get(ix).unwrap_or(&empty);
        let added = doc.added.get(ix).copied().unwrap_or(false);
        let selected = self.selected_lines().is_some_and(|(a, b)| a <= n && n <= b);
        let is_cursor = self.selection.is_some_and(|(_, head)| head == n);
        let multi = self.selected_lines().is_some_and(|(a, b)| a != b);
        // Never hide the diff: selection is laid over the added tint, not instead of it.
        let mut bg = if added {
            blend(t.added.opacity(0.13), t.editor)
        } else {
            t.editor
        };
        if selected && multi {
            bg = blend(t.players[0].opacity(0.16), bg);
        } else if is_cursor && !added {
            bg = t.active_line;
        }
        let ribbon = self
            .ribbons
            .get(ix)
            .copied()
            .flatten()
            .map(|slot| t.player(slot));
        // Who wrote the cursor line, as a quiet hint after the code.
        // Search matches on this line; the active one is stronger.
        let marks: Vec<(Range<usize>, gpui::Hsla)> = self
            .find
            .as_ref()
            .map(|f| {
                f.matches
                    .iter()
                    .enumerate()
                    .filter(|(_, (line, _))| *line == n)
                    .map(|(i, (_, range))| {
                        (
                            range.clone(),
                            t.signal.opacity(if i == f.active { 0.42 } else { 0.22 }),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let blame = is_cursor
            .then(|| self.blame.get(ix).cloned().flatten())
            .flatten()
            .map(|a| match &a.model {
                Some(model) => format!("{} with {model}", a.agent),
                None => a.agent.clone(),
            });
        h_flex()
            .id(("line", n as usize))
            .h(px(LINE_HEIGHT))
            .w_full()
            .bg(bg)
            .font_family(MONO_FONT)
            .text_size(px(CODE_SIZE))
            .line_height(px(LINE_HEIGHT))
            .child(self.gutter(Some(n), ribbon, added.then_some(t.added), is_cursor, t))
            .child(
                div()
                    .pl(px(10.))
                    .flex_none()
                    .whitespace_nowrap()
                    .child(code_line_marked(text, colors, &marks, t)),
            )
            .when_some(blame, |d, who| {
                d.child(
                    h_flex()
                        .pl(px(32.))
                        .gap(px(6.))
                        .flex_none()
                        .child(icon(Icon::Sparkle, 12., t.muted))
                        .child(
                            small(who)
                                .font_family(crate::theme::UI_FONT)
                                .text_color(t.muted),
                        ),
                )
            })
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, event, window, cx| {
                    this.line_mouse_down(n, event, window, cx)
                }),
            )
            .on_mouse_move(
                cx.listener(move |this, event, _, cx| this.line_mouse_move(n, event, cx)),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus);
                    // Right-clicking outside the selection moves the cursor there first.
                    if !this.selected_lines().is_some_and(|(a, b)| a <= n && n <= b) {
                        this.selection = Some((n, n));
                    }
                    this.menu = Some(event.position);
                    cx.notify();
                }),
            )
            .into_any_element()
    }

    fn render_removed(&self, hunk: usize, i: usize, t: &Theme) -> AnyElement {
        let Some(doc) = &self.doc else {
            return div().into_any_element();
        };
        let Some(h) = doc.hunks.get(hunk) else {
            return div().into_any_element();
        };
        let text = expand_tabs(h.removed.get(i).map(String::as_str).unwrap_or(""));
        let empty = LineColors::new();
        let colors = doc
            .base_colors
            .get(h.old_start as usize - 1 + i)
            .unwrap_or(&empty);
        h_flex()
            .h(px(LINE_HEIGHT))
            .w_full()
            .bg(blend(t.deleted.opacity(0.13), t.editor))
            .font_family(MONO_FONT)
            .text_size(px(CODE_SIZE))
            .line_height(px(LINE_HEIGHT))
            .child(self.gutter(None, None, Some(t.deleted), false, t))
            .child(
                div()
                    .pl(px(10.))
                    .flex_none()
                    .whitespace_nowrap()
                    .child(code_line(&text, colors, t)),
            )
            .into_any_element()
    }

    /// One row above the current step's first line: "Step 2/3 · <title>" in the author's colour.
    fn render_marker(&self, t: &Theme, _cx: &mut Context<Self>) -> AnyElement {
        let Some(m) = &self.marker else {
            return div().into_any_element();
        };
        let accent = t.player(m.slot);
        h_flex()
            .h(px(LINE_HEIGHT))
            .pl(px(self.gutter_width()))
            .gap(px(8.))
            .child(div().w(px(16.)).h(px(2.)).flex_none().bg(accent))
            .child(
                div()
                    .font_family(MONO_FONT)
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(readable(accent, t.editor, TEXT_MIN))
                    .flex_none()
                    .child(format!("Step {}/{}", m.n, m.total)),
            )
            .child(
                small(keep_last_word(&m.title))
                    .text_color(t.muted)
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis(),
            )
            .into_any_element()
    }

    /// The agent answering in a thread: progress and Stop, the streamed answer, or what went wrong.
    fn render_run(
        &self,
        thread: &str,
        run: &RunView,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let name = run.agent.kind.label();
        let review = self.review.clone();
        let id = thread.to_string();
        let base = v_flex()
            .pt(px(8.))
            .border_t_1()
            .border_color(t.border_variant);
        if let Some(error) = &run.error {
            let (retry_review, retry_id) = (review.clone(), id.clone());
            return base
                .gap(px(6.))
                .child(
                    h_flex()
                        .gap(px(8.))
                        .items_start()
                        .child(icon(Icon::AlertTriangle, 14., t.error))
                        .child(small(error.clone())),
                )
                .child(
                    h_flex()
                        .gap(px(4.))
                        .child(
                            button(format!("retry-{thread}"), "Try again")
                                .style(ButtonStyle::Outlined)
                                .start(Icon::RefreshCw)
                                .build(cx)
                                .on_click(move |_, _, cx| {
                                    retry_review.update(cx, |r, cx| r.retry(&retry_id, cx))
                                }),
                        )
                        .child(
                            button(format!("dismiss-{thread}"), "Dismiss")
                                .build(cx)
                                .on_click(move |_, _, cx| {
                                    review.update(cx, |r, cx| r.stop(&id, cx))
                                }),
                        ),
                );
        }
        let status = if run.output.trim().is_empty() {
            "Reading the code"
        } else {
            "Answering"
        };
        base.gap(px(4.))
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(avatar(
                        &run.agent.actor,
                        color_slot(&run.agent.actor),
                        16.,
                        cx,
                    ))
                    .child(small(name).font_weight(FontWeight::SEMIBOLD))
                    .child(readout(
                        format!("{status} · {}", elapsed_label(run.elapsed)),
                        cx,
                    ))
                    .child(div().flex_1())
                    .child(
                        button(format!("stop-{thread}"), "Stop")
                            .start(Icon::Square)
                            .tooltip(format!("Stop {name}"))
                            .build(cx)
                            .on_click(move |_, _, cx| review.update(cx, |r, cx| r.stop(&id, cx))),
                    ),
            )
            .when(!run.output.trim().is_empty(), |d| {
                d.child(div().pl(px(24.)).child(markdown(&run.output, cx)))
            })
    }

    /// Writing a question: who is asked, about what, the input, and Ask.
    fn render_composer(
        &self,
        follow_up: bool,
        t: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let Some(c) = &self.composer else {
            return div();
        };
        let slot = color_slot(&c.agent.actor);
        let accent = t.player(slot);
        let focused = c.input.focus_handle(cx).is_focused(window);
        let name = c.agent.kind.label();
        let agents = ask::available(&self.review.read(cx).state).len();
        let file = c.seed.path.rsplit('/').next().unwrap_or(&c.seed.path);
        let about = if c.thread.is_some() {
            String::new()
        } else if c.seed.start_line == c.seed.end_line {
            format!("about {file}:{}", c.seed.start_line)
        } else {
            format!("about {file}:{}–{}", c.seed.start_line, c.seed.end_line)
        };
        v_flex()
            .gap(px(6.))
            .when(follow_up, |d| {
                d.pt(px(8.)).border_t_1().border_color(t.border_variant)
            })
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(avatar(&c.agent.actor, slot, 16., cx))
                    .child(
                        small(if follow_up {
                            format!("Ask {name} a follow-up")
                        } else {
                            format!("Ask {name}")
                        })
                        .font_weight(FontWeight::SEMIBOLD),
                    )
                    .when(!about.is_empty(), |d| {
                        d.child(small(about).text_color(t.muted))
                    })
                    .child(div().flex_1())
                    .when(agents > 1, |d| {
                        d.child(
                            button("switch-agent", "Switch agent")
                                .tooltip("Ask a different installed agent")
                                .build(cx)
                                .on_click(cx.listener(|this, _, _, cx| this.cycle_agent(cx))),
                        )
                    }),
            )
            .child(
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .bg(t.editor)
                    .border_1()
                    .border_color(if focused {
                        accent
                    } else {
                        readable(t.border, t.editor, NON_TEXT_MIN)
                    })
                    .child(c.input.clone()),
            )
            .child(
                h_flex()
                    .gap(px(8.))
                    .child(small("Enter to ask · Shift-Enter for a new line").text_color(t.muted))
                    .child(div().flex_1())
                    .child(
                        button("ask-cancel", "Cancel")
                            .tooltip("Cancel (Esc)")
                            .build(cx)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.close_composer(window, cx)),
                            ),
                    )
                    .child(
                        button("ask-submit", "Ask")
                            .style(ButtonStyle::Filled(t.signal))
                            .end(Icon::ArrowRight)
                            .tooltip(format!("Ask {name} (Enter)"))
                            .build(cx)
                            .on_click(
                                cx.listener(|this, _, window, cx| this.submit_composer(window, cx)),
                            ),
                    ),
            )
    }

    /// ⌥A: a composer of its own, under the selected lines.
    fn render_composer_block(
        &self,
        t: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        div()
            .pl(px(self.gutter_width()))
            .pr(px(24.))
            .py(px(2.))
            .child(
                v_flex()
                    .max_w(px(CARD_MAX_WIDTH))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(t.elevated)
                    .border_1()
                    .border_color(t.border_variant)
                    .shadow_md()
                    .child(self.render_composer(false, t, window, cx)),
            )
            .into_any_element()
    }

    fn render_card(
        &mut self,
        card_ix: usize,
        t: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(card) = self.cards.get(card_ix) else {
            return div().into_any_element();
        };
        if card.resolved {
            return self.render_resolved(card, t, cx);
        }
        let accent = t.player(card.slot);
        // Hairline cards on the elevated surface, no tints. The current step is outlined in its
        // author's colour; a note's severity is a 2px bar on its leading edge.
        let surface = t.elevated;
        let border = if card.is_current { accent } else { t.border };
        let (ago, exact) = when(&card.created_at);
        let has_composer = self
            .composer
            .as_ref()
            .is_some_and(|c| c.host_card.as_deref() == Some(card.id.as_str()));

        // Who, with what model, what kind of note, when: one line, metadata as mono readouts.
        let mut header = h_flex()
            .gap(px(8.))
            .child(avatar(&card.actor, card.slot, 18., cx))
            .child(label(card.author.clone()).font_weight(FontWeight::SEMIBOLD))
            .when_some(card.model.clone(), |d, m| d.child(readout(m, cx)));
        if let Some((step, total)) = &card.step {
            header = header.child(chip(
                format!("Step {}/{}", step.index + 1, total),
                accent,
                None,
                surface,
                false,
                cx,
            ));
        }
        let severity = match card.severity {
            Some(Severity::Blocker) => Some(("Blocker", t.error, Icon::AlertTriangle)),
            Some(Severity::Warning) => Some(("Warning", t.warning, Icon::AlertTriangle)),
            Some(Severity::Suggestion) => Some(("Suggestion", t.info, Icon::Info)),
            _ => None,
        };
        let severity_bar = severity.as_ref().map(|(_, tone, _)| *tone);
        if let Some((text, tone, glyph)) = severity {
            header = header.child(chip(text, tone, Some(glyph), surface, true, cx));
        }
        header = header.child(div().flex_1()).child(
            div()
                .id(gpui::SharedString::from(format!("when-{}", card.id)))
                .child(readout(ago, cx))
                .tooltip(move |_, cx| tooltip(exact.clone(), cx)),
        );

        let mut body = v_flex().gap(px(8.)).child(markdown(&card.body, cx));
        for reply in &card.replies {
            let (name, _) = byline(&reply.actor);
            let toggle = reply.long.map(|(expanded, lines)| {
                let key = reply.key.clone();
                button(
                    format!("more-{}", reply.key),
                    if expanded {
                        "Show less".to_string()
                    } else {
                        format!("Show full answer · {lines} lines")
                    },
                )
                .end(if expanded {
                    Icon::ChevronUp
                } else {
                    Icon::ChevronDown
                })
                .build(cx)
                .on_click(cx.listener(move |this, _, _, cx| this.toggle_reply(&key, cx)))
            });
            body = body.child(
                h_flex()
                    .items_start()
                    .gap(px(8.))
                    .pt(px(8.))
                    .border_t_1()
                    .border_color(t.border_variant)
                    .child(avatar(&reply.actor, color_slot(&reply.actor), 16., cx))
                    .child(
                        v_flex()
                            .gap(px(2.))
                            .min_w_0()
                            .flex_1()
                            .child(small(name).font_weight(FontWeight::SEMIBOLD))
                            .child(markdown(&reply.text, cx))
                            .children(toggle.map(|b| h_flex().child(b))),
                    ),
            );
        }
        if let (Some(run), Some(thread)) = (&card.run, &card.thread) {
            body = body.child(self.render_run(thread, run, t, cx));
        }
        if has_composer {
            body = body.child(self.render_composer(true, t, window, cx));
        }

        // One clear action per card: the next step on a walkthrough card, Resolve on a note.
        let mut actions = h_flex().gap(px(4.)).child(div().flex_1());
        let agent = ask::preferred(&self.review.read(cx).state);
        if let Some(agent) =
            agent.filter(|_| !has_composer && card.run.as_ref().is_none_or(|r| r.error.is_some()))
        {
            let (seed, thread, host) = (card.seed.clone(), card.thread.clone(), card.id.clone());
            let tip = if card.thread.is_some() {
                "Ask a follow-up in this thread"
            } else {
                "Ask about this step's lines"
            };
            actions = actions.child(
                button(
                    format!("ask-{}", card.id),
                    format!("Ask {}", agent.kind.label()),
                )
                .start(Icon::MessageSquare)
                .tooltip(tip)
                .build(cx)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.open_composer(seed.clone(), thread.clone(), Some(host.clone()), window, cx)
                })),
            );
        }
        if let Some((step, total)) = card.step.clone() {
            if step.index > 0 {
                let prev = StepRef {
                    index: step.index - 1,
                    ..step.clone()
                };
                actions = actions.child(
                    button(format!("prev-{}", card.id), format!("Step {}", step.index))
                        .start(Icon::ArrowLeft)
                        .tooltip("Previous step (⌥[)")
                        .build(cx)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.emit(FileViewEvent::GoToStep(prev.clone()))
                        })),
                );
            }
            if step.index + 1 < total {
                let next = StepRef {
                    index: step.index + 1,
                    ..step.clone()
                };
                // The review bar's "Next step" is the one filled control; on the card it is secondary.
                actions = actions.child(
                    button(
                        format!("next-{}", card.id),
                        format!("Step {}", step.index + 2),
                    )
                    .style(ButtonStyle::Outlined)
                    .end(Icon::ArrowRight)
                    .tooltip("Next step (⌥])")
                    .build(cx)
                    .on_click(cx.listener(move |_, _, _, cx| {
                        cx.emit(FileViewEvent::GoToStep(next.clone()))
                    })),
                );
            } else {
                actions = actions.child(small("Last step").text_color(t.muted));
            }
        } else {
            let (review, id) = (self.review.clone(), card.id.clone());
            actions = actions.child(
                button(format!("resolve-{}", card.id), "Resolve")
                    .style(ButtonStyle::Outlined)
                    .start(Icon::Check)
                    .tooltip("Resolve note (⌥R)")
                    .build(cx)
                    .on_click(move |_, _, cx| review.update(cx, |r, cx| r.resolve(&id, cx))),
            );
        }

        div()
            .pl(px(self.gutter_width()))
            .pr(px(24.))
            .py(px(2.))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .max_w(px(CARD_MAX_WIDTH))
                    .rounded(px(6.))
                    .overflow_hidden()
                    .bg(surface)
                    .border_1()
                    .border_color(border)
                    .text_color(t.text)
                    .when_some(severity_bar, |d, tone| {
                        d.child(div().w(px(2.)).flex_none().bg(tone))
                    })
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.))
                            .px(px(12.))
                            .py(px(8.))
                            .child(header)
                            .child(body)
                            // While a composer is open in the card, it carries the card's actions.
                            .when(!has_composer, |d| d.child(actions)),
                    ),
            )
            .into_any_element()
    }

    /// A note resolved this session: one quiet line that keeps the decision undoable.
    fn render_resolved(&self, card: &Card, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let first = card.body.lines().next().unwrap_or("").to_string();
        let (review, id) = (self.review.clone(), card.id.clone());
        div()
            .pl(px(self.gutter_width()))
            .pr(px(24.))
            .py(px(2.))
            .child(
                h_flex()
                    .max_w(px(CARD_MAX_WIDTH))
                    .gap(px(8.))
                    .px(px(12.))
                    .py(px(4.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(t.border_variant)
                    .text_color(t.text)
                    .child(icon(Icon::Check, 14., t.success))
                    .child(
                        small("Resolved")
                            .font_weight(FontWeight::SEMIBOLD)
                            .flex_none(),
                    )
                    .child(
                        small(format!("{}: {first}", card.author))
                            .text_color(t.muted)
                            .min_w_0()
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis(),
                    )
                    .child(div().flex_1())
                    .child(
                        button(format!("reopen-{}", card.id), "Reopen")
                            .start(Icon::Undo2)
                            .build(cx)
                            .on_click(move |_, _, cx| review.update(cx, |r, cx| r.reopen(&id, cx))),
                    ),
            )
            .into_any_element()
    }
}

impl Render for FileView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.ensure_loaded(cx);
        let t = theme(cx).clone();
        let shell = v_flex()
            .size_full()
            .bg(t.editor)
            .text_color(t.text)
            .track_focus(&self.focus)
            .key_context("FileView")
            .on_action(cx.listener(|this, _: &MoveUp, _, cx| this.move_cursor(-1, false, cx)))
            .on_action(cx.listener(|this, _: &MoveDown, _, cx| this.move_cursor(1, false, cx)))
            .on_action(cx.listener(|this, _: &SelectUp, _, cx| this.move_cursor(-1, true, cx)))
            .on_action(cx.listener(|this, _: &SelectDown, _, cx| this.move_cursor(1, true, cx)))
            .on_action(cx.listener(|this, _: &Copy, _, cx| this.copy(cx)))
            .on_action(cx.listener(|this, _: &Find, window, cx| this.open_find(window, cx)))
            .on_action(cx.listener(|this, _: &CopyPath, _, cx| this.copy_path(cx)))
            .on_action(cx.listener(|this, _: &CopyPermalink, _, cx| this.copy_permalink(cx)))
            .on_action(cx.listener(|this, _: &RevealInFileManager, _, cx| this.reveal(cx)))
            .on_mouse_move(cx.listener(|this, event, _, cx| this.scrollbar_dragged(event, cx)))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| this.end_scrollbar_drag(cx)),
            )
            .children(self.render_find_bar(&t, cx))
            .children(self.menu.map(|position| self.render_menu(position, &t, cx)));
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
    fn finds_matches_case_insensitively() {
        let lines: Vec<String> = ["const Mac = mac;", "none", "MAC"]
            .map(String::from)
            .to_vec();
        let found = find_matches(&lines, "mac");
        assert_eq!(found, vec![(1, 6..9), (1, 12..15), (3, 0..3)]);
        assert!(find_matches(&lines, "").is_empty());
    }

    #[test]
    fn permalinks_cover_ssh_and_https_remotes() {
        let want = Some("https://github.com/acme/app/blob/abc/src/a.ts#L3-L5".to_string());
        assert_eq!(
            permalink("git@github.com:acme/app.git", "abc", "src/a.ts", 3, 5),
            want
        );
        assert_eq!(
            permalink("https://github.com/acme/app.git\n", "abc", "src/a.ts", 3, 5),
            want
        );
        assert_eq!(
            permalink("https://user@github.com/acme/app", "abc", "a.ts", 7, 7),
            Some("https://github.com/acme/app/blob/abc/a.ts#L7".to_string())
        );
        assert_eq!(permalink("/local/path", "abc", "a.ts", 1, 1), None);
    }

    #[test]
    fn elapsed_reads_as_a_readout() {
        assert_eq!(elapsed_label(12), "12s");
        assert_eq!(elapsed_label(75), "1m 15s");
    }
}
