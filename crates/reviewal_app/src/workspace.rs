//! The window: a review tool, not an editor with extras.
//!  - title bar: the review bar (Δ, what is being reviewed, head → base, step progress)
//!  - left: the review panel (walkthrough and files)
//!  - centre: tabs of read-only files with the review layer on them
//!  - status bar: open notes and severities, the agent that is answering, and the keys that move
//!    a review along

use crate::file_view::find::FindOptions;
use crate::file_view::{FileView, FileViewEvent};
use crate::git;
use crate::launch::Request;
use crate::panel::{PanelEvent, ReviewPanel};
use crate::picker::{self, Picker, PickerEvent, PickerItem};
use crate::project_search::{self, Hit};
use crate::review::{RepoReview, ReviewEvent, StepRef};
use crate::settings::{settings, MAX_PANEL_WIDTH, MIN_PANEL_WIDTH};
use crate::theme::{readable, theme, Theme, NON_TEXT_MIN, TEXT_MIN};
use crate::ui::{
    button, h_flex, icon, icon_button, label, readout, small, tooltip, v_flex, ButtonStyle, Icon,
};
use gpui::prelude::*;
use gpui::{
    actions, deferred, div, px, relative, Action, AnyElement, App, Context, Entity, FocusHandle,
    Focusable, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PathPromptOptions, SharedString, Subscription, Task, Window, WindowControlArea,
};
use reviewal_core::{resolve_anchor, schema::Severity, PreparedText};
use std::cell::{Cell, RefCell};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

mod code;

actions!(
    reviewal,
    [
        /// Show or hide the review panel.
        ToggleReviewPanel,
        /// Go to the next walkthrough step.
        NextStep,
        /// Go to the previous walkthrough step.
        PreviousStep,
        /// Resolve the note that covers the cursor line.
        ResolveNoteAtCursor,
        /// Ask your agent (Copilot CLI, Claude Code or Codex) about the selected lines.
        AskAgent,
        /// Open a folder to review.
        Open,
        CloseTab,
        NextTab,
        PreviousTab,
        /// Go to a file by name.
        FileFinder,
        /// Run a command by name.
        CommandPalette,
        /// Find text in every file of the project.
        FindInProject,
        /// List the problems the language servers reported.
        ShowProblems,
        /// Let language servers run for this folder.
        TrustFolder,
        /// List the commits that changed the open file.
        FileHistory,
        /// Minimize the window.
        Minimize,
        /// Zoom the window.
        Zoom,
    ]
);

const TITLE_BAR_HEIGHT: f32 = 34.;
const TAB_BAR_HEIGHT: f32 = 32.;
const STATUS_BAR_HEIGHT: f32 = 28.;

/// What the open picker chooses between.
enum ModalKind {
    Files(Vec<String>),
    Commands(Vec<Box<dyn Action>>),
    /// Find in project: the hits behind the items the picker shows now.
    Search(Rc<RefCell<Vec<Hit>>>),
    /// File history: each commit's sha and, when the remote is a known host, its web page.
    Commits(Vec<(String, Option<String>)>),
}

struct Modal {
    picker: Entity<Picker>,
    kind: ModalKind,
    /// Where focus goes back to, so a command acts on what the reviewer was looking at.
    previous_focus: Option<FocusHandle>,
    _subscription: Subscription,
}

/// The commands the palette offers, with the key that already runs each one.
fn commands() -> Vec<(&'static str, String, Box<dyn Action>)> {
    use crate::file_view as fv;
    let cmd = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl-"
    };
    let key = |k: &str| format!("{cmd}{k}");
    let plain = |k: &str| k.to_string();
    let command = |label, key, action: Box<dyn Action>| (label, key, action);
    vec![
        command("review: next step", plain("⌥]"), Box::new(NextStep)),
        command("review: previous step", plain("⌥["), Box::new(PreviousStep)),
        command(
            "review: ask agent about selection",
            plain("⌥A"),
            Box::new(AskAgent),
        ),
        command(
            "review: resolve note at cursor",
            plain("⌥R"),
            Box::new(ResolveNoteAtCursor),
        ),
        command(
            "review panel: toggle",
            key("B"),
            Box::new(ToggleReviewPanel),
        ),
        command("file finder: toggle", key("P"), Box::new(FileFinder)),
        command("editor: find in file", key("F"), Box::new(fv::Find)),
        command(
            "search: find in project",
            key("Shift-F"),
            Box::new(FindInProject),
        ),
        command("editor: select all", key("A"), Box::new(fv::SelectAll)),
        command(
            "editor: go to definition",
            plain("F12"),
            Box::new(fv::GoToDefinition),
        ),
        command(
            "editor: find all references",
            plain("Shift-F12"),
            Box::new(fv::FindReferences),
        ),
        command(
            "diagnostics: show problems",
            plain(""),
            Box::new(ShowProblems),
        ),
        command("workspace: trust folder", plain(""), Box::new(TrustFolder)),
        command("git: file history", plain(""), Box::new(FileHistory)),
        command("editor: copy", key("C"), Box::new(fv::Copy)),
        command("editor: copy path", plain(""), Box::new(fv::CopyPath)),
        command(
            "editor: copy permalink to line",
            plain(""),
            Box::new(fv::CopyPermalink),
        ),
        command(
            "editor: reveal in file manager",
            plain(""),
            Box::new(fv::RevealInFileManager),
        ),
        command("workspace: open folder", key("O"), Box::new(Open)),
        command("pane: close tab", key("W"), Box::new(CloseTab)),
        command("pane: next tab", plain("Ctrl-Tab"), Box::new(NextTab)),
        command(
            "pane: previous tab",
            plain("Ctrl-Shift-Tab"),
            Box::new(PreviousTab),
        ),
        command(
            "reviewal: open settings",
            key(","),
            Box::new(crate::OpenSettings),
        ),
        command("reviewal: quit", key("Q"), Box::new(crate::Quit)),
    ]
}

/// Whether two paths name the same place, through symlinks too.
fn same_path(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

struct Tab {
    path: String,
    view: Entity<FileView>,
    /// Opened by a single click in the tree: the next such open reuses this tab.
    preview: bool,
    _subscription: Subscription,
}

pub struct Workspace {
    review: Option<Entity<RepoReview>>,
    panel: Option<Entity<ReviewPanel>>,
    tabs: Vec<Tab>,
    active: Option<usize>,
    panel_open: bool,
    panel_width: f32,
    /// The settings default the width was last taken from, to follow an edit of the file.
    panel_width_default: f32,
    resizing_panel: bool,
    modal: Option<Modal>,
    /// A short word in the status bar, until its timer clears it.
    notice: Option<(SharedString, Task<()>)>,
    /// The "Trust this folder?" prompt is open.
    trust_prompt: bool,
    places_task: Option<Task<()>>,
    focus: FocusHandle,
    _window_subscription: Subscription,
    /// Dropped and replaced when another repository is opened in this window.
    _repo_subscriptions: Vec<Subscription>,
}

impl Focusable for Workspace {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Workspace {
    pub fn new(request: Request, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let appearance = cx.observe_window_appearance(window, |_, window, cx| {
            let theme = Theme::resolve(window.appearance(), settings(cx));
            cx.set_global(theme);
            cx.refresh_windows();
        });
        let mut this = Self {
            review: None,
            panel: None,
            tabs: Vec::new(),
            active: None,
            panel_open: true,
            // Read once per window, at start: a small file next to the app's other state.
            panel_width: crate::state::panel_width().unwrap_or(settings(cx).panel_width),
            panel_width_default: settings(cx).panel_width,
            resizing_panel: false,
            modal: None,
            notice: None,
            trust_prompt: false,
            places_task: None,
            focus: cx.focus_handle(),
            _window_subscription: appearance,
            _repo_subscriptions: Vec::new(),
        };
        this.open_request(request, window, cx);
        window.focus(&this.focus);
        this
    }

    /// Whether this window already reviews the repository `request` is about.
    pub fn shows(&self, request: &Request, cx: &App) -> bool {
        let (Some(review), Some(root)) = (&self.review, &request.root) else {
            return false;
        };
        git::enclosing_repo(root).is_some_and(|top| same_path(&top, &review.read(cx).root))
    }

    /// Open what a launch asked for: its repository, then its file at its line.
    pub fn open_request(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = &request.root {
            if !self.shows(&request, cx) {
                self.open_repo(root, window, cx);
            }
        }
        let (Some(review), Some((file, line))) = (&self.review, request.file) else {
            return;
        };
        let root = review.read(cx).root.clone();
        // Paths arrive absolute; the repository root may be reached through a symlink.
        let relative = file
            .strip_prefix(&root)
            .map(Path::to_path_buf)
            .ok()
            .or_else(|| {
                let file = file.canonicalize().ok()?;
                Some(
                    file.strip_prefix(root.canonicalize().ok()?)
                        .ok()?
                        .to_path_buf(),
                )
            });
        let relative = relative.map(|r| r.to_string_lossy().replace('\\', "/"));
        // A file on disk, or one the change deleted (shown with its removed lines).
        let known = |path: &str| {
            root.join(path).is_file()
                || review.read(cx).changed_files.iter().any(|f| f.path == path)
        };
        match relative {
            Some(path) if known(&path) => {
                self.open_file(&path, line, false, window, cx);
            }
            _ => log::warn!("{} is not a file in {}", file.display(), root.display()),
        }
    }

    fn open_repo(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = RepoReview::open(path, cx) else {
            return;
        };
        let panel = cx.new(|cx| ReviewPanel::new(review.clone(), cx));
        self._repo_subscriptions = vec![
            cx.observe(&review, |_, _, cx| cx.notify()),
            // The status bar counts the seconds of a running answer.
            cx.subscribe(&review, |_, _, _: &ReviewEvent, cx| cx.notify()),
            // Problems in the status bar, Restricted Mode in the panel.
            cx.observe(&review.read(cx).intel.clone(), |_, _, cx| cx.notify()),
        ];
        self._repo_subscriptions.push(cx.subscribe_in(
            &panel,
            window,
            |this, _, event: &PanelEvent, window, cx| match event {
                PanelEvent::OpenStep(step) => this.navigate_to_step(step.clone(), window, cx),
                PanelEvent::OpenFile(path) => {
                    this.open_file(path, None, true, window, cx);
                }
                PanelEvent::TrustFolder => {
                    this.trust_prompt = true;
                    cx.notify();
                }
            },
        ));
        let name = review
            .read(cx)
            .root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        window.set_window_title(&name);
        self.tabs.clear();
        self.active = None;
        self.review = Some(review.clone());
        self.panel = Some(panel);

        // Test hooks for screenshots and UI review (see DESIGN.md).
        if let Some(step) = review.read(cx).current_step.clone() {
            self.navigate_to_step(step, window, cx);
        }
        if let Some((target, question)) = std::env::var("REVIEWAL_DEMO_ASK").ok().and_then(|v| {
            v.split_once('|')
                .map(|(a, b)| (a.to_string(), b.to_string()))
        }) {
            let parsed = target.rsplit_once(':').and_then(|(p, r)| {
                let (a, b) = r.split_once('-').unwrap_or((r, r));
                Some((
                    p.to_string(),
                    a.parse::<u32>().ok()?,
                    b.parse::<u32>().ok()?,
                ))
            });
            if let Some((path, start, end)) = parsed {
                let view = self.open_file(&path, Some(start), false, window, cx);
                let submit = std::env::var("REVIEWAL_DEMO_ASK_SUBMIT").is_ok();
                cx.spawn_in(window, async move |_, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(1200))
                        .await;
                    view.update_in(cx, |view, window, cx| {
                        view.demo_ask(start, end, question, submit, window, cx)
                    })
                    .ok();
                })
                .detach();
            }
        }
        cx.notify();
    }

    fn open_modal(
        &mut self,
        kind: ModalKind,
        placeholder: &'static str,
        items: Vec<PickerItem>,
        source: Option<(picker::Source, Rc<Cell<FindOptions>>)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // A picker opened over another one returns to where the first came from.
        let previous_focus = match self.modal.take() {
            Some(modal) => modal.previous_focus,
            None => window.focused(cx),
        };
        let picker = cx.new(|cx| {
            let picker = Picker::new(placeholder, items, window, cx);
            match source {
                Some((source, options)) => picker.with_source(source).with_options(options),
                None => picker,
            }
        });
        let subscription = cx.subscribe_in(
            &picker,
            window,
            |this, _, event: &PickerEvent, window, cx| {
                let Some(modal) = this.modal.take() else {
                    return;
                };
                window.focus(modal.previous_focus.as_ref().unwrap_or(&this.focus));
                if let PickerEvent::Confirm(ix) = event {
                    match modal.kind {
                        ModalKind::Files(files) => {
                            if let Some(path) = files.get(*ix) {
                                this.open_file(path, None, false, window, cx);
                            }
                        }
                        ModalKind::Commands(mut actions) => {
                            if *ix < actions.len() {
                                window.dispatch_action(actions.swap_remove(*ix), cx);
                            }
                        }
                        ModalKind::Commits(commits) => {
                            if let Some((sha, link)) = commits.get(*ix) {
                                this.open_commit(sha, link.as_deref(), cx);
                            }
                        }
                        ModalKind::Search(hits) => {
                            let hit = hits.borrow().get(*ix).cloned();
                            if let Some(hit) = hit {
                                this.open_file(&hit.path, Some(hit.line), false, window, cx);
                            }
                        }
                    }
                }
                cx.notify();
            },
        );
        window.focus(&picker.focus_handle(cx));
        self.modal = Some(Modal {
            picker,
            kind,
            previous_focus,
            _subscription: subscription,
        });
        cx.notify();
    }

    fn toggle_file_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = &self.review else { return };
        let files = review.read(cx).all_files.to_vec();
        let items = files
            .iter()
            .map(|path| {
                let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
                PickerItem {
                    label: name.to_string().into(),
                    detail: dir.to_string().into(),
                    key: "".into(),
                }
            })
            .collect();
        self.open_modal(
            ModalKind::Files(files),
            "Go to file",
            items,
            None,
            window,
            cx,
        );
    }

    fn find_in_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = &self.review else { return };
        let (root, files) = {
            let review = review.read(cx);
            (review.root.clone(), review.all_files.clone())
        };
        let hits: Rc<RefCell<Vec<Hit>>> = Rc::default();
        // Each question outdates the one before: a search still running stops at its next file.
        let asked = Arc::new(AtomicU64::new(0));
        let shown = hits.clone();
        let options: Rc<Cell<FindOptions>> = Rc::default();
        let chosen = options.clone();
        let source: picker::Source = Box::new(move |query, cx| {
            let (root, files, asked) = (root.clone(), files.clone(), asked.clone());
            let options = chosen.get();
            let mine = asked.fetch_add(1, Ordering::SeqCst) + 1;
            let search = cx.background_executor().spawn(async move {
                let outdated = || asked.load(Ordering::SeqCst) != mine;
                project_search::search(&root, &files, &query, options, &outdated)
            });
            let shown = shown.clone();
            cx.spawn(async move |_| {
                let found = search.await;
                let items = found
                    .iter()
                    .map(|hit| PickerItem {
                        label: format!("{}:{}", hit.path, hit.line).into(),
                        detail: hit.text.clone().into(),
                        key: "".into(),
                    })
                    .collect();
                *shown.borrow_mut() = found;
                items
            })
        });
        self.open_modal(
            ModalKind::Search(hits),
            "Find in project",
            Vec::new(),
            Some((source, options)),
            window,
            cx,
        );
    }

    fn toggle_command_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (items, actions) = commands()
            .into_iter()
            .map(|(label, key, action)| {
                let item = PickerItem {
                    label: label.into(),
                    detail: "".into(),
                    key: key.into(),
                };
                (item, action)
            })
            .unzip();
        self.open_modal(
            ModalKind::Commands(actions),
            "Run a command",
            items,
            None,
            window,
            cx,
        );
    }

    fn prompt_open(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Review".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                if let Some(path) = paths.into_iter().next() {
                    this.update_in(cx, |this, window, cx| this.open_repo(&path, window, cx))
                        .ok();
                }
            }
        })
        .detach();
    }

    /// Open `path` (repo-relative) in a tab and, when given, put `line` in view.
    fn open_file(
        &mut self,
        path: &str,
        line: Option<u32>,
        preview: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<FileView> {
        let ix = match self.tabs.iter().position(|t| t.path == path) {
            Some(ix) => {
                if !preview {
                    self.tabs[ix].preview = false;
                }
                ix
            }
            None => {
                let review = self
                    .review
                    .clone()
                    .expect("a file is only opened inside a repository");
                let view = cx.new(|cx| FileView::new(review, path.to_string(), cx));
                let subscription = cx.subscribe_in(
                    &view,
                    window,
                    |this, _, event: &FileViewEvent, window, cx| {
                        this.file_view_event(event, window, cx)
                    },
                );
                let tab = Tab {
                    path: path.to_string(),
                    view,
                    preview,
                    _subscription: subscription,
                };
                match self.tabs.iter().position(|t| t.preview).filter(|_| preview) {
                    Some(ix) => {
                        self.tabs[ix] = tab;
                        ix
                    }
                    None => {
                        self.tabs.push(tab);
                        self.tabs.len() - 1
                    }
                }
            }
        };
        self.active = Some(ix);
        let view = self.tabs[ix].view.clone();
        if let Some(line) = line {
            view.update(cx, |view, _| view.reveal_line(line));
        }
        window.focus(&view.focus_handle(cx));
        cx.notify();
        view
    }

    fn close_tab(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        if ix >= self.tabs.len() {
            return;
        }
        self.tabs.remove(ix);
        self.active = match self.active {
            _ if self.tabs.is_empty() => None,
            Some(active) if active > ix || active >= self.tabs.len() => {
                Some(active.saturating_sub(1))
            }
            other => other,
        };
        match self.active {
            Some(active) => window.focus(&self.tabs[active].view.focus_handle(cx)),
            None => window.focus(&self.focus),
        }
        cx.notify();
    }

    fn cycle_tab(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(active), n) = (self.active, self.tabs.len() as isize) else {
            return;
        };
        let next = (active as isize + delta).rem_euclid(n) as usize;
        self.active = Some(next);
        window.focus(&self.tabs[next].view.focus_handle(cx));
        cx.notify();
    }

    fn active_view(&self) -> Option<Entity<FileView>> {
        self.active
            .and_then(|ix| self.tabs.get(ix))
            .map(|t| t.view.clone())
    }

    /// Make `step` current, open its file and put its lines in view.
    pub fn navigate_to_step(&mut self, step: StepRef, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.review.clone() else {
            return;
        };
        let (anchor, root) = {
            let r = review.read(cx);
            let found = r
                .state
                .walkthroughs
                .iter()
                .find(|w| w.id == step.walkthrough_id)
                .and_then(|w| w.steps.get(step.index));
            let Some(found) = found else { return };
            (found.anchor.clone(), r.root.clone())
        };
        review.update(cx, |r, cx| r.set_current_step(Some(step), cx));
        // Where the step's lines are in the file as it is now.
        let line = std::fs::read_to_string(root.join(&anchor.path))
            .ok()
            .and_then(|text| resolve_anchor(&anchor, &PreparedText::new(&text)))
            .map(|at| at.start_line)
            .unwrap_or(anchor.start_line);
        self.open_file(&anchor.path, Some(line), false, window, cx);
    }

    fn step_by(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.review.clone() else {
            return;
        };
        let target = {
            let r = review.read(cx);
            let Some(w) = r.walkthrough() else { return };
            let current = r.current_index().map(|c| c as isize).unwrap_or(-1);
            StepRef {
                walkthrough_id: w.id.clone(),
                index: (current + delta).clamp(0, w.steps.len() as isize - 1) as usize,
            }
        };
        self.navigate_to_step(target, window, cx);
    }

    fn toggle_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.panel_open = !self.panel_open;
        match (&self.panel, self.panel_open) {
            (Some(panel), true) => window.focus(&panel.focus_handle(cx)),
            _ => match self.active_view() {
                Some(view) => window.focus(&view.focus_handle(cx)),
                None => window.focus(&self.focus),
            },
        }
        cx.notify();
    }

    // ------------------------------------------------------------------ chrome

    /// Left: Δ, the review's title (click: the review panel), head → base. Right: progress and steps.
    fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let mut bar = h_flex()
            .id("title-bar")
            .h(px(TITLE_BAR_HEIGHT))
            .w_full()
            .flex_none()
            .bg(t.chrome)
            .border_b_1()
            .border_color(t.border_variant)
            .window_control_area(WindowControlArea::Drag)
            // Room for the traffic lights.
            .pl(px(if cfg!(target_os = "macos") { 80. } else { 10. }))
            .pr(px(8.))
            .gap(px(8.));
        let mark = div()
            .font_weight(FontWeight::BOLD)
            .text_color(readable(t.signal, t.chrome, TEXT_MIN))
            .child("Δ");
        let Some(review) = self.review.as_ref().map(|r| r.read(cx)) else {
            return bar
                .child(mark)
                .child(label("Reviewal").font_weight(FontWeight::SEMIBOLD));
        };
        let repo = review
            .root
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let title = review
            .walkthrough()
            .map(|w| w.title.clone())
            .unwrap_or(repo);
        let head = review.head_label.clone().unwrap_or_else(|| "HEAD".into());
        let base = match &review.base {
            Some(b) if b.label.starts_with("walkthrough base") => {
                b.sha[..b.sha.len().min(7)].to_string()
            }
            Some(b) => b.label.clone(),
            None => "last commit".into(),
        };
        bar = bar
            .child(mark)
            .child(
                div()
                    .id("review-title")
                    .max_w(px(420.))
                    .cursor_pointer()
                    .child(
                        label(title)
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis(),
                    )
                    .tooltip(|_, cx| tooltip("Review panel", cx))
                    .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(window, cx))),
            )
            .child(readout(format!("{head} → {base}"), cx))
            .child(div().flex_1());

        if let Some(w) = review.walkthrough() {
            let total = w.steps.len();
            let current = review.current_index();
            let progress = current
                .map(|c| (c + 1) as f32 / total.max(1) as f32)
                .unwrap_or(0.);
            let last = current.is_some_and(|c| c + 1 >= total);
            bar = bar
                .child(
                    div()
                        .w(px(72.))
                        .h(px(2.))
                        .flex_none()
                        .bg(t.border)
                        .child(div().h(px(2.)).bg(t.signal).w(relative(progress))),
                )
                .child(readout(
                    match current {
                        Some(c) => format!("{} / {total}", c + 1),
                        None => format!("– / {total}"),
                    },
                    cx,
                ))
                .child(
                    icon_button("bar-prev", Icon::ArrowLeft, "Previous step (⌥[)", cx)
                        .on_click(cx.listener(|this, _, window, cx| this.step_by(-1, window, cx))),
                );
            bar = if last {
                bar.child(readout("Last step", cx))
            } else {
                // The one filled control on screen is the action that moves the review forward.
                // While a question is being written, its Ask is the primary and Next steps back.
                let style = if review.composing() {
                    ButtonStyle::Outlined
                } else {
                    ButtonStyle::Filled(t.signal)
                };
                bar.child(
                    button(
                        "bar-next",
                        if current.is_none() {
                            "Start review"
                        } else {
                            "Next step"
                        },
                    )
                    .style(style)
                    .key("⌥]")
                    .tooltip("Next step (⌥])")
                    .build(cx)
                    .on_click(cx.listener(|this, _, window, cx| this.step_by(1, window, cx))),
                )
            };
        }
        bar
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let mut bar = h_flex()
            .h(px(TAB_BAR_HEIGHT))
            .w_full()
            .flex_none()
            .bg(t.chrome);
        for (ix, tab) in self.tabs.iter().enumerate() {
            let active = self.active == Some(ix);
            let name = tab.path.rsplit('/').next().unwrap_or(&tab.path).to_string();
            let path = tab.path.clone();
            let hover = t.hover;
            let drop_bg = t.selected;
            let drag_name = SharedString::from(name.clone());
            bar = bar.child(
                h_flex()
                    .id(("tab", ix))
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
                            .text_color(if active { t.text } else { t.muted })
                            .when(tab.preview, |d| d.italic()),
                    )
                    .child(
                        div()
                            .id(("tab-close", ix))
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
                                this.close_tab(ix, window, cx);
                            })),
                    )
                    .tooltip(move |_, cx| tooltip(path.clone(), cx))
                    .on_drag(
                        DraggedTab {
                            ix,
                            name: drag_name,
                        },
                        |tab, _, _, cx| cx.new(|_| tab.clone()),
                    )
                    .drag_over::<DraggedTab>(move |d, _, _, _| d.bg(drop_bg))
                    .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                        this.move_tab(dragged.ix, ix, cx);
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.active = Some(ix);
                        if let Some(tab) = this.tabs.get(ix) {
                            window.focus(&tab.view.focus_handle(cx));
                        }
                        cx.notify();
                    })),
            );
        }
        let last = self.tabs.len();
        let drop_bg = t.selected;
        bar.child(
            div()
                .flex_1()
                .h_full()
                .border_b_1()
                .border_color(t.border_variant)
                .drag_over::<DraggedTab>(move |d, _, _, _| d.bg(drop_bg))
                .on_drop(cx.listener(move |this, dragged: &DraggedTab, _, cx| {
                    this.move_tab(dragged.ix, last, cx);
                })),
        )
    }

    /// Move the tab at `from` so that it sits where `to` was; `to` may be one past the end.
    fn move_tab(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        let Some(order) = tab_order(self.tabs.len(), from, to) else {
            return;
        };
        let active = self
            .active
            .and_then(|a| order.iter().position(|ix| *ix == a));
        let mut tabs: Vec<Option<Tab>> = self.tabs.drain(..).map(Some).collect();
        self.tabs = order.iter().filter_map(|ix| tabs[*ix].take()).collect();
        self.active = active;
        cx.notify();
    }

    /// The path of the open file, as a quiet line under the tabs.
    fn render_breadcrumbs(&self, path: &str, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let mut row = h_flex()
            .h(px(28.))
            .w_full()
            .flex_none()
            .px(px(12.))
            .gap(px(4.))
            .bg(t.editor);
        let parts: Vec<&str> = path.split('/').collect();
        for (i, part) in parts.iter().enumerate() {
            if i > 0 {
                row = row.child(icon(Icon::ChevronRight, 12., t.placeholder));
            }
            row = row.child(small(part.to_string()).text_color(if i + 1 == parts.len() {
                t.text
            } else {
                t.muted
            }));
        }
        // The symbols around the cursor, when a language server knows them.
        let trail = self
            .active_view()
            .map(|view| view.read(cx).symbol_trail())
            .unwrap_or_default();
        for name in trail {
            row = row
                .child(icon(Icon::ChevronRight, 12., t.placeholder))
                .child(
                    div()
                        .font_family(t.mono_font.clone())
                        .text_size(px(12.))
                        .text_color(t.muted)
                        .child(name),
                );
        }
        row
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let mark = div()
            .text_size(px(28.))
            .font_weight(FontWeight::BOLD)
            .text_color(readable(t.signal, t.editor, TEXT_MIN))
            .child("Δ");
        let body = v_flex().items_center().gap(px(8.)).child(mark);
        let body = match self.review.as_ref().map(|r| r.read(cx)) {
            None => body
                .child(label("No repository").font_weight(FontWeight::MEDIUM))
                .child(
                    small("Open a folder that is a git repository to review what agents changed.")
                        .text_color(t.muted),
                )
                .child(
                    button("open-folder", "Open…")
                        .style(ButtonStyle::Outlined)
                        .key(if cfg!(target_os = "macos") {
                            "⌘O"
                        } else {
                            "Ctrl-O"
                        })
                        .build(cx)
                        .on_click(cx.listener(|this, _, window, cx| this.prompt_open(window, cx))),
                ),
            Some(review) if review.walkthrough().is_some() => body
                .child(label("Ready to review").font_weight(FontWeight::MEDIUM))
                .child(
                    small("Start with the first step, or pick a file on the left.")
                        .text_color(t.muted),
                )
                .child(readout("⌥] next step · ⌥[ previous step", cx)),
            Some(_) => body
                .child(label("Nothing explained yet").font_weight(FontWeight::MEDIUM))
                .child(small("Pick a changed file on the left to read it.").text_color(t.muted)),
        };
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(t.editor)
            .child(body)
    }

    /// "◆ 3 open notes · 1 blocker · 2 warnings" and, while an agent answers, "Claude answering · 12s".
    /// The panel's right edge: drag to resize, double-click for the default width.
    fn render_panel_handle(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let line = if self.resizing_panel {
            t.border_focused
        } else {
            gpui::transparent_black()
        };
        div()
            .id("panel-resize-handle")
            .absolute()
            .top_0()
            .bottom_0()
            .when(!settings(cx).panel_right, |d| {
                d.left(px(self.panel_width - 3.))
            })
            .when(settings(cx).panel_right, |d| {
                d.right(px(self.panel_width - 3.))
            })
            .w(px(6.))
            .cursor_col_resize()
            .occlude()
            .flex()
            .justify_center()
            .child(div().w(px(2.)).h_full().bg(line))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, _, cx| {
                    if event.click_count >= 2 {
                        this.panel_width = settings(cx).panel_width;
                        this.remember_panel_width(None, cx);
                    } else {
                        this.resizing_panel = true;
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            // The handle sits above everything under the pointer, so it hears the drag too.
            .on_mouse_move(cx.listener(Self::drag_panel_edge))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release_panel_edge))
    }

    /// Keep the dragged width for the next launch (`None`: back to the settings default).
    fn remember_panel_width(&self, width: Option<f32>, cx: &mut Context<Self>) {
        cx.background_executor()
            .spawn(async move {
                if let Err(err) = crate::state::save_panel_width(width) {
                    log::warn!("could not remember the panel width: {err}");
                }
            })
            .detach();
    }

    fn drag_panel_edge(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.resizing_panel {
            return;
        }
        if !event.dragging() {
            self.resizing_panel = false;
            cx.notify();
            return;
        }
        let x = f32::from(event.position.x);
        let from_edge = if settings(cx).panel_right {
            f32::from(window.viewport_size().width) - x
        } else {
            x
        };
        let width = from_edge.clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
        if width != self.panel_width {
            self.panel_width = width;
            cx.notify();
        }
    }

    fn release_panel_edge(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.resizing_panel {
            self.resizing_panel = false;
            self.remember_panel_width(Some(self.panel_width), cx);
            cx.notify();
        }
    }

    fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let mut bar = h_flex()
            .h(px(STATUS_BAR_HEIGHT))
            .w_full()
            .flex_none()
            .px(px(6.))
            .gap(px(12.))
            .bg(t.chrome)
            .border_t_1()
            .border_color(t.border_variant);
        bar = bar.child(
            icon_button("toggle-panel", Icon::MessageSquare, "Review panel", cx)
                .on_click(cx.listener(|this, _, window, cx| this.toggle_panel(window, cx))),
        );
        if let Some(review) = self.review.as_ref().map(|r| r.read(cx)) {
            let open: Vec<_> = review.open_annotations().collect();
            let blockers = open
                .iter()
                .filter(|a| a.severity == Severity::Blocker)
                .count();
            let warnings = open
                .iter()
                .filter(|a| a.severity == Severity::Warning)
                .count();
            let toned = |text: String, tone| {
                div()
                    .font_family(t.mono_font.clone())
                    .text_size(px(12.))
                    .text_color(readable(tone, t.chrome, TEXT_MIN))
                    .child(text)
            };
            let plural = |n: usize| if n == 1 { "" } else { "s" };
            let running = review
                .asks
                .values()
                .find(|a| a.running())
                .map(|a| (a.agent.kind.label(), a.started.elapsed().as_secs()));
            bar = bar
                .child(readout(
                    match open.len() {
                        0 => "◆ no open notes".to_string(),
                        1 => "◆ 1 open note".to_string(),
                        n => format!("◆ {n} open notes"),
                    },
                    cx,
                ))
                .when(blockers > 0, |d| {
                    d.child(toned(
                        format!("{blockers} blocker{}", plural(blockers)),
                        t.error,
                    ))
                })
                .when(warnings > 0, |d| {
                    d.child(toned(
                        format!("{warnings} warning{}", plural(warnings)),
                        t.warning,
                    ))
                })
                .when_some(running, |d, (name, secs)| {
                    d.child(toned(format!("{name} answering · {secs}s"), t.signal))
                });
        }
        // What is wrong with the settings file, until it is fixed.
        if let Some(problem) = settings(cx).problems.first() {
            bar = bar.child(
                div()
                    .min_w_0()
                    .truncate()
                    .font_family(t.mono_font.clone())
                    .text_size(px(12.))
                    .text_color(readable(t.warning, t.chrome, TEXT_MIN))
                    .child(format!("settings.json {problem}")),
            );
        }
        if let Some((notice, _)) = &self.notice {
            bar = bar.child(readout(notice.clone(), cx));
        }
        // The keys that move a review along, always in view.
        bar.child(div().flex_1())
            .children(self.render_problem_count(cx))
            .child(
                div()
                    .pr(px(6.))
                    .child(readout("⌥A ask · ⌥R resolve · ⌥[ ⌥] steps", cx)),
            )
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx).clone();
        let on_right = settings(cx).panel_right;
        let docked = self.panel.clone().filter(|_| self.panel_open).map(|panel| {
            div()
                .w(px(self.panel_width))
                .h_full()
                .flex_none()
                .when(!on_right, |d| d.border_r_1())
                .when(on_right, |d| d.border_l_1())
                .border_color(t.border_variant)
                .child(panel)
        });
        let (panel_left, panel_right) = if on_right {
            (None, docked)
        } else {
            (docked, None)
        };
        let default_width = settings(cx).panel_width;
        if default_width != self.panel_width_default {
            self.panel_width_default = default_width;
            self.panel_width = default_width;
            self.remember_panel_width(None, cx);
        }
        let active = self
            .active
            .and_then(|ix| self.tabs.get(ix))
            .map(|tab| (tab.path.clone(), tab.view.clone()));
        let centre = match active {
            Some((path, view)) => v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(self.render_tab_bar(cx))
                .child(self.render_breadcrumbs(&path, cx))
                .child(div().flex_1().min_h_0().child(view)),
            None => v_flex()
                .flex_1()
                .min_w_0()
                .h_full()
                .child(self.render_empty(cx)),
        };
        v_flex()
            .size_full()
            .bg(t.chrome)
            .text_color(t.text)
            .font_family(t.ui_font.clone())
            .text_size(px(14.))
            .track_focus(&self.focus)
            .key_context("Workspace")
            .on_action(cx.listener(|this, _: &NextStep, window, cx| this.step_by(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousStep, window, cx| this.step_by(-1, window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ToggleReviewPanel, window, cx| {
                    this.toggle_panel(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &Open, window, cx| this.prompt_open(window, cx)))
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(
                cx.listener(|this, _: &FileFinder, window, cx| this.toggle_file_finder(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FindInProject, window, cx| this.find_in_project(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &ShowProblems, window, cx| this.show_problems(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FileHistory, window, cx| this.file_history(window, cx)),
            )
            .on_action(cx.listener(|this, _: &TrustFolder, _, cx| {
                let restricted = this
                    .review
                    .as_ref()
                    .is_some_and(|review| review.read(cx).intel.read(cx).restricted());
                if restricted {
                    this.trust_prompt = true;
                    cx.notify();
                } else {
                    this.say("This folder is not in Restricted Mode".into(), cx);
                }
            }))
            .on_action(cx.listener(|this, _: &CommandPalette, window, cx| {
                this.toggle_command_palette(window, cx)
            }))
            .on_action(
                cx.listener(|this, _: &CloseTab, window, cx| match this.active {
                    Some(ix) => this.close_tab(ix, window, cx),
                    None => window.remove_window(),
                }),
            )
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle_tab(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousTab, window, cx| this.cycle_tab(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &AskAgent, window, cx| {
                if let Some(view) = this.active_view() {
                    view.update(cx, |view, cx| view.ask_about_selection(window, cx));
                }
            }))
            .on_action(cx.listener(|this, _: &ResolveNoteAtCursor, _, cx| {
                if let Some(view) = this.active_view() {
                    view.update(cx, |view, cx| view.resolve_at_cursor(cx));
                }
            }))
            .on_mouse_move(cx.listener(Self::drag_panel_edge))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release_panel_edge))
            .when(self.resizing_panel, |d| d.cursor_col_resize())
            .child(self.render_title_bar(cx))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .relative()
                    .children(panel_left)
                    .child(centre)
                    .children(panel_right)
                    // After the centre, so the handle is above the code it overlaps.
                    .when(self.panel.is_some() && self.panel_open, |d| {
                        d.child(self.render_panel_handle(cx))
                    }),
            )
            .child(self.render_status_bar(cx))
            .when_some(self.modal.as_ref(), |d, modal| {
                d.child(
                    deferred(
                        div()
                            .absolute()
                            .top(px(TITLE_BAR_HEIGHT + 64.))
                            .left_0()
                            .right_0()
                            .flex()
                            .justify_center()
                            .child(modal.picker.clone()),
                    )
                    .with_priority(2),
                )
            })
            .children(self.render_trust_prompt(cx))
    }
}

/// A tab while it is being dragged along the tab bar.
#[derive(Clone)]
struct DraggedTab {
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
