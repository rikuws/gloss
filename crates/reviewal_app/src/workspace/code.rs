//! What the workspace does with code intelligence: going to the places a language server
//! names, the problems in the status bar, and trusting a folder out of Restricted Mode.

use super::*;
use crate::file_view::blame::commit_link;
use crate::lsp::types::Location;

const NOTICE_FOR: Duration = Duration::from_secs(4);
const HISTORY_LIMIT: usize = 200;

impl Workspace {
    pub(super) fn file_view_event(
        &mut self,
        event: &FileViewEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match event {
            FileViewEvent::GoToStep(step) => self.navigate_to_step(step.clone(), window, cx),
            FileViewEvent::Open(place) => self.open_place(place, window, cx),
            FileViewEvent::Places { title, places } => {
                self.choose_place(title, places.clone(), window, cx)
            }
            FileViewEvent::Notice(text) => self.say(text.clone(), cx),
            FileViewEvent::TrailChanged => cx.notify(),
        }
    }

    /// A short word in the status bar that goes away by itself.
    pub(super) fn say(&mut self, text: String, cx: &mut Context<Self>) {
        let clear = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_FOR).await;
            this.update(cx, |this, cx| {
                this.notice = None;
                cx.notify();
            })
            .ok();
        });
        self.notice = Some((text.into(), clear));
        cx.notify();
    }

    fn open_place(&mut self, place: &Location, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = &self.review else { return };
        let relative = review.read(cx).intel.read(cx).relative(&place.path);
        // A library outside the folder under review opens too, by its full path: read-only
        // like everything else, with nothing to compare it against.
        let path = match relative {
            Some(path) => path,
            None if place.path.is_file() => place.path.to_string_lossy().replace('\\', "/"),
            None => {
                return self.say(
                    format!("Defined outside this folder: {}", place.path.display()),
                    cx,
                )
            }
        };
        let view = self.open_file(&path, None, true, window, cx);
        let position = place.range.start;
        view.update(cx, |view, cx| {
            view.reveal_position(position);
            cx.notify();
        });
    }

    /// Several places: list them with their line of code and open the one chosen.
    fn choose_place(
        &mut self,
        title: &'static str,
        places: Vec<Location>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(review) = &self.review else { return };
        let intel = review.read(cx).intel.read(cx);
        let root = intel.root().to_path_buf();
        let inside: Vec<(String, u32)> = places
            .iter()
            .filter_map(|place| Some((intel.relative(&place.path)?, place.range.start.line + 1)))
            .collect();
        let outside = places.len() - inside.len();
        self.places_task = Some(cx.spawn_in(window, async move |this, cx| {
            let hits = cx
                .background_executor()
                .spawn(async move { project_search::lines(&root, &inside) })
                .await;
            this.update_in(cx, |this, window, cx| {
                if hits.is_empty() {
                    return this.say(
                        format!("{title}: all {outside} are outside this folder"),
                        cx,
                    );
                }
                this.choose_hit(title, hits, window, cx);
            })
            .ok();
        }));
    }

    fn choose_hit(
        &mut self,
        title: &'static str,
        hits: Vec<Hit>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = hits
            .iter()
            .map(|hit| PickerItem {
                label: format!("{}:{}", hit.path, hit.line).into(),
                detail: hit.text.clone().into(),
                key: "".into(),
            })
            .collect();
        let hits = Rc::new(RefCell::new(hits));
        self.open_modal(ModalKind::Search(hits), title, items, window, cx);
    }

    /// The commits that changed the open file, newest first, to choose from.
    pub(super) fn file_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(review), Some(tab)) = (
            &self.review,
            self.pane()
                .active_tab()
                .filter(|tab| tab.view.file().is_some()),
        ) else {
            return;
        };
        let (root, path) = (review.read(cx).root.clone(), tab.path.clone());
        self.places_task = Some(cx.spawn_in(window, async move |this, cx| {
            let (commits, remote) = cx
                .background_executor()
                .spawn(async move {
                    let remote = git::git(&root, &["remote", "get-url", "origin"]);
                    (git::history(&root, &path, HISTORY_LIMIT), remote)
                })
                .await;
            this.update_in(cx, |this, window, cx| {
                if commits.is_empty() {
                    return this.say("No commits touch this file yet".into(), cx);
                }
                let items = commits
                    .iter()
                    .map(|commit| PickerItem {
                        label: commit.summary.clone().into(),
                        detail: format!(
                            "{} · {}",
                            commit.author,
                            crate::review::ago(commit.time * 1000)
                        )
                        .into(),
                        key: commit.sha.chars().take(7).collect::<String>().into(),
                    })
                    .collect();
                let commits = commits
                    .into_iter()
                    .map(|commit| {
                        let link = remote
                            .as_deref()
                            .and_then(|remote| commit_link(remote, &commit.sha));
                        (commit.sha, link)
                    })
                    .collect();
                this.open_modal(
                    ModalKind::Commits(commits),
                    "File history",
                    items,
                    window,
                    cx,
                );
            })
            .ok();
        }));
    }

    /// Show a commit on its host; with no known host, put its sha on the clipboard.
    pub(super) fn open_commit(&mut self, sha: &str, link: Option<&str>, cx: &mut Context<Self>) {
        match link {
            Some(link) => cx.open_url(link),
            None => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(sha.to_string()));
                let short: String = sha.chars().take(7).collect();
                self.say(format!("No remote to open; copied {short}"), cx);
            }
        }
    }

    /// Every problem the language servers reported, to choose from.
    pub(super) fn show_problems(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = &self.review else { return };
        let intel = review.read(cx).intel.read(cx);
        let mut found: Vec<_> = intel.all_diagnostics().collect();
        found.sort_by_key(|(path, d)| (d.level, path.to_string(), d.range.start));
        let hits: Vec<Hit> = found
            .into_iter()
            .take(project_search::MAX_HITS)
            .map(|(path, d)| Hit {
                path: path.clone(),
                line: d.range.start.line + 1,
                text: d.message.lines().next().unwrap_or("").to_string(),
            })
            .collect();
        if hits.is_empty() {
            return self.say("No problems".into(), cx);
        }
        self.choose_hit("Problems", hits, window, cx);
    }

    /// Errors and warnings from the language servers, in the status bar.
    pub(super) fn render_problem_count(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = theme(cx).clone();
        let intel = self.review.as_ref()?.read(cx).intel.read(cx);
        let (errors, warnings) = intel.counts();
        if !intel.active() && errors + warnings == 0 {
            return None;
        }
        let count = |glyph: Icon, n: usize, tone: gpui::Hsla| {
            let color = if n > 0 {
                readable(tone, t.chrome, TEXT_MIN)
            } else {
                t.muted
            };
            h_flex().gap(px(4.)).child(icon(glyph, 12., color)).child(
                div()
                    .font_family(t.mono_font.clone())
                    .text_size(px(12.))
                    .text_color(color)
                    .child(n.to_string()),
            )
        };
        let hover = t.hover;
        let tip = format!(
            "{errors} error{}, {warnings} warning{}",
            if errors == 1 { "" } else { "s" },
            if warnings == 1 { "" } else { "s" }
        );
        Some(
            h_flex()
                .id("problems")
                .h(px(20.))
                .px(px(6.))
                .gap(px(8.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(move |d| d.bg(hover))
                .child(count(Icon::CircleX, errors, t.error))
                .child(count(Icon::AlertTriangle, warnings, t.warning))
                .tooltip(move |_, cx| tooltip(tip.clone(), cx))
                .on_click(cx.listener(|this, _, window, cx| this.show_problems(window, cx)))
                .into_any_element(),
        )
    }

    pub(super) fn trust_folder(&mut self, cx: &mut Context<Self>) {
        self.trust_prompt = false;
        if let Some(review) = &self.review {
            let intel = review.read(cx).intel.clone();
            intel.update(cx, |intel, cx| intel.trust(cx));
        }
        cx.notify();
    }

    /// "Trust Folder…": what trusting allows, before it is allowed.
    pub(super) fn render_trust_prompt(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.trust_prompt {
            return None;
        }
        let t = theme(cx).clone();
        let folder = self
            .review
            .as_ref()?
            .read(cx)
            .root
            .to_string_lossy()
            .to_string();
        let prompt = v_flex()
            .id("trust-prompt")
            .occlude()
            .w(px(460.))
            .p(px(16.))
            .gap(px(10.))
            .rounded(px(10.))
            .bg(t.elevated)
            .border_1()
            .border_color(readable(t.border, t.elevated, NON_TEXT_MIN))
            .shadow_lg()
            .font_family(t.ui_font.clone())
            .text_color(t.text)
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.trust_prompt = false;
                cx.notify();
            }))
            .child(label("Trust this folder?").font_weight(FontWeight::SEMIBOLD))
            .child(
                div()
                    .font_family(t.mono_font.clone())
                    .text_size(px(12.))
                    .text_color(t.muted)
                    .child(folder),
            )
            .child(
                small(
                    "Go to definition, references, hover info and diagnostics come from \
                     language servers. A language server runs code from the folder it reads: \
                     build scripts, plugins and whatever the project's configuration names. \
                     Trust a folder only if you would run its code.",
                )
                .text_color(t.muted),
            )
            .child(
                small("Reviewing, notes and asking your agent work the same either way.")
                    .text_color(t.muted),
            )
            .child(
                h_flex()
                    .pt(px(4.))
                    .gap(px(8.))
                    .justify_end()
                    .child(
                        button("trust-stay", "Stay in Restricted Mode")
                            .build(cx)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.trust_prompt = false;
                                cx.notify();
                            })),
                    )
                    .child(
                        button("trust-go", "Trust Folder")
                            .style(ButtonStyle::Outlined)
                            .build(cx)
                            .on_click(cx.listener(|this, _, _, cx| this.trust_folder(cx))),
                    ),
            );
        Some(
            deferred(
                div()
                    .absolute()
                    .top(px(TITLE_BAR_HEIGHT + 96.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(prompt),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}
