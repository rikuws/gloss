//! The window: a review tool, not an editor with extras.
//!  - title bar: the review bar (the mark, what is being reviewed, head → base, step progress)
//!  - left: the review panel (walkthrough and files)
//!  - centre: tabs of read-only files with the review layer on them
//!  - status bar: open notes and severities, the agent that is answering, and the keys that move
//!    a review along

use crate::file_view::{FileView, FileViewEvent};
use crate::git;
use crate::launch::Request;
use crate::panel::{PanelEvent, ReviewPanel};
use crate::picker::{Picker, PickerEvent, PickerItem};
use crate::project_search::{self, Hit};
use crate::review::{RepoReview, ReviewEvent, StepRef};
use crate::settings::{settings, MAX_PANEL_WIDTH, MIN_PANEL_WIDTH};
use crate::theme::{readable, theme, Theme, NON_TEXT_MIN, TEXT_MIN};
use crate::ui::{
    button, h_flex, icon, icon_button, key_label, label, mark, menu_item, menu_separator, readout,
    small, tooltip, v_flex, ButtonStyle, Icon,
};
use gloss_core::{resolve_anchor, schema::Severity, PreparedText};
use gpui::prelude::*;
use gpui::{
    actions, anchored, deferred, div, px, relative, Action, AnyElement, App, Context, Entity,
    FocusHandle, Focusable, FontWeight, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PathPromptOptions, Pixels, Point, SharedString, Subscription, Task, Window, WindowControlArea,
};
use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

mod chrome;
mod code;
mod modals;
mod panes;
mod tabs;

use panes::{Pane, PaneResize};

actions!(
    gloss,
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
        /// Show the open file in a second pane to the right.
        SplitRight,
        /// Show the open file in a second pane below.
        SplitDown,
        /// Move to the pane on the right, around to the first.
        NextPane,
        /// Move to the pane on the left, around to the last.
        PreviousPane,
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

/// Whether two paths name the same place, through symlinks too.
fn same_path(a: &Path, b: &Path) -> bool {
    a == b || matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// A window and everything in it.
pub struct Workspace {
    review: Option<Entity<RepoReview>>,
    panel: Option<Entity<ReviewPanel>>,
    /// Side by side, left to right; never empty.
    panes: Vec<Pane>,
    /// The pane that keys and newly opened files go to.
    pane: usize,
    /// The last column number given out.
    next_column: usize,
    resizing_pane: Option<PaneResize>,
    /// The tab whose right-click menu is open: where, and (pane, tab).
    tab_menu: Option<(Point<Pixels>, usize, usize)>,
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
            panes: vec![Pane::default()],
            pane: 0,
            next_column: 0,
            resizing_pane: None,
            tab_menu: None,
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
        self.panes = vec![Pane::default()];
        self.pane = 0;
        self.tab_menu = None;
        self.resizing_pane = None;
        self.review = Some(review.clone());
        self.panel = Some(panel);

        // Test hooks for screenshots and UI review (see DESIGN.md).
        if let Some(step) = review.read(cx).current_step.clone() {
            self.navigate_to_step(step, window, cx);
        }
        if let Some((target, question)) = std::env::var("GLOSS_DEMO_ASK").ok().and_then(|v| {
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
                let submit = std::env::var("GLOSS_DEMO_ASK_SUBMIT").is_ok();
                cx.spawn_in(window, async move |_, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(1200))
                        .await;
                    view.update_in(cx, |view, window, cx| {
                        view.demo_ask(start, end, question, submit, window, cx);
                    })
                    .ok();
                })
                .detach();
            }
        }
        cx.notify();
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
            .map_or(anchor.start_line, |at| at.start_line);
        self.open_file(&anchor.path, Some(line), false, window, cx);
    }

    fn step_by(&mut self, delta: isize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.review.clone() else {
            return;
        };
        let target = {
            let r = review.read(cx);
            let Some(w) = r.walkthrough() else { return };
            let current = r.current_index().map_or(-1, |c| c as isize);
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
        let centre = self.render_centre(cx);
        v_flex()
            .size_full()
            .bg(t.chrome)
            .text_color(t.text)
            .font_family(t.ui_font)
            .text_size(px(14.))
            .track_focus(&self.focus)
            .key_context("Workspace")
            .on_action(cx.listener(|this, _: &NextStep, window, cx| this.step_by(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousStep, window, cx| this.step_by(-1, window, cx)),
            )
            .on_action(cx.listener(|this, _: &ToggleReviewPanel, window, cx| {
                this.toggle_panel(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Open, window, cx| this.prompt_open(window, cx)))
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(
                cx.listener(|this, _: &FileFinder, window, cx| this.toggle_file_finder(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &FindInProject, window, cx| this.open_search(window, cx)),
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
                this.toggle_command_palette(window, cx);
            }))
            .on_action(
                cx.listener(|this, _: &CloseTab, window, cx| match this.pane().active {
                    // A pinned tab stays: unpin it first, or close it from its menu.
                    Some(ix) if this.pane().tabs[ix].pinned => {
                        this.say("This tab is pinned".into(), cx);
                    }
                    Some(ix) => this.close_tab(this.pane, ix, window, cx),
                    None => window.remove_window(),
                }),
            )
            .on_action(cx.listener(|this, _: &NextTab, window, cx| this.cycle_tab(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &SplitRight, window, cx| this.split(false, window, cx)),
            )
            .on_action(cx.listener(|this, _: &SplitDown, window, cx| this.split(true, window, cx)))
            .on_action(cx.listener(|this, _: &NextPane, window, cx| this.cycle_pane(1, window, cx)))
            .on_action(
                cx.listener(|this, _: &PreviousPane, window, cx| this.cycle_pane(-1, window, cx)),
            )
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
            .on_mouse_move(cx.listener(Self::drag_pane_edge))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release_pane_edge))
            .when(self.resizing_panel || self.resizing_pane.is_some(), |d| {
                d.cursor_col_resize()
            })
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
