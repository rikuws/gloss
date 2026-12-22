//! Who wrote the cursor line: a quiet hint after the code, and a pop-over on hover.
//!
//! An agent's line names the agent and its model; any other committed line names the
//! commit's author. The pop-over lists the threads on the line and the commit, under
//! All / Threads / Commits.

use super::*;
use crate::review::{ago, relative_time};
use gpui::Div;

/// How long the pointer rests on the hint before the pop-over opens, and how long it may be
/// away (on its way from the hint to the pop-over) before it closes.
const OPEN_AFTER: Duration = Duration::from_millis(350);
const CLOSE_AFTER: Duration = Duration::from_millis(250);
const POPOVER_WIDTH: f32 = 440.;

/// Which rows the blame pop-over lists.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Tab {
    All,
    Threads,
    Commits,
}

/// The pointer is over the hint (`0`) or the pop-over (`1`).
#[derive(Clone, Copy)]
pub(super) enum Part {
    Hint = 0,
    Popover = 1,
}

/// The blame hint under the pointer and whether its pop-over is open.
pub(super) struct BlameHover {
    line: u32,
    over: [bool; 2],
    open: bool,
    tab: Tab,
    _timer: Option<Task<()>>,
}

fn agent_slot(name: &str) -> usize {
    color_slot(&Actor {
        kind: ActorKind::Agent,
        name: name.into(),
        session: None,
        model: None,
    })
}

/// "claude-code with Opus, 2 hours ago"
fn agent_line(a: &Attribution) -> String {
    let who = match &a.model {
        Some(model) => format!("{} with {model}", a.agent),
        None => a.agent.clone(),
    };
    match a.ts.as_deref().map(relative_time) {
        Some(when) if !when.is_empty() => format!("{who}, {when}"),
        _ => who,
    }
}

/// The web page of commit `sha` for the usual hosts, from a git remote URL.
pub(crate) fn commit_link(remote: &str, sha: &str) -> Option<String> {
    let (host, repo) = git::remote_host_and_repo(remote)?;
    Some(format!("https://{host}/{repo}/commit/{sha}"))
}

impl FileView {
    /// Ask git who committed each line, off the main thread.
    pub(super) fn schedule_commits(&mut self, cx: &mut Context<Self>) {
        let (root, path) = (self.review.read(cx).root.clone(), self.path.clone());
        self.commits_task = Some(cx.spawn(async move |this, cx| {
            let (commits, remote) = cx
                .background_executor()
                .spawn(async move {
                    let remote = git::git(&root, &["remote", "get-url", "origin"]);
                    (git::blame(&root, &path), remote)
                })
                .await;
            this.update(cx, |this, cx| {
                this.commits = commits;
                this.remote = remote;
                cx.notify();
            })
            .ok();
        }));
    }

    /// The open threads whose lines include `line`.
    fn threads_on(&self, line: u32) -> Vec<usize> {
        (0..self.cards.len())
            .filter(|ix| {
                let card = &self.cards[*ix];
                !card.resolved
                    && card.step.is_none()
                    && card.seed.start_line <= line
                    && line <= card.seed.end_line
            })
            .collect()
    }

    fn blame_hovered(&mut self, line: u32, part: Part, over: bool, cx: &mut Context<Self>) {
        let hover = match &mut self.blame_hover {
            Some(hover) if hover.line == line => hover,
            _ if over && matches!(part, Part::Hint) => self.blame_hover.insert(BlameHover {
                line,
                over: [false; 2],
                open: false,
                tab: Tab::All,
                _timer: None,
            }),
            _ => return,
        };
        hover.over[part as usize] = over;
        let (wanted, open) = (hover.over.contains(&true), hover.open);
        if wanted == open {
            hover._timer = None;
            return;
        }
        // Open after a rest on the hint; close once the pointer has been away a moment.
        let wait = if wanted { OPEN_AFTER } else { CLOSE_AFTER };
        hover._timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(wait).await;
            this.update(cx, |this, cx| {
                match &mut this.blame_hover {
                    Some(hover) if hover.over.contains(&true) => hover.open = true,
                    _ => this.blame_hover = None,
                }
                cx.notify();
            })
            .ok();
        }));
    }

    /// The hint after the cursor line's code, with its pop-over when the pointer rests on it.
    pub(super) fn render_blame_hint(
        &self,
        line: u32,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> Option<gpui::Stateful<gpui::Div>> {
        let ix = (line as usize).checked_sub(1)?;
        let attribution = self.blame.get(ix).and_then(Option::as_ref);
        let commit = self.commits.get(ix).and_then(Option::as_deref);
        let (mark, who) = match (attribution, commit) {
            (Some(a), _) => (
                div()
                    .size(px(7.))
                    .flex_none()
                    .rounded_full()
                    .bg(t.player(agent_slot(&a.agent))),
                agent_line(a),
            ),
            (None, Some(commit)) => (icon(Icon::GitCommit, 12., t.muted), commit.author.clone()),
            (None, None) => return None,
        };
        let popover = self
            .blame_hover
            .as_ref()
            .filter(|hover| hover.line == line && hover.open)
            .map(|hover| self.render_blame_popover(line, hover.tab, attribution, commit, t, cx));
        Some(
            h_flex()
                .id("blame-hint")
                .relative()
                .ml(px(32.))
                .gap(px(6.))
                .flex_none()
                .child(mark)
                .child(
                    small(who)
                        .font_family(t.ui_font.clone())
                        .text_color(t.muted),
                )
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    this.blame_hovered(line, Part::Hint, *over, cx);
                }))
                // A click on the hint is not a click on the code.
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .children(popover.map(|popover| {
                    div().absolute().left_0().top(px(t.code_line_height)).child(
                        deferred(anchored().snap_to_window_with_margin(px(8.)).child(popover))
                            .with_priority(1),
                    )
                })),
        )
    }

    fn render_blame_popover(
        &self,
        line: u32,
        tab: Tab,
        attribution: Option<&Attribution>,
        commit: Option<&git::Commit>,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let threads = self.threads_on(line);
        let commits = usize::from(commit.is_some() || attribution.is_some());
        let tabs = Self::render_blame_tabs(tab, threads.len(), commits, t, cx);
        let thread_rows: Vec<AnyElement> = threads
            .iter()
            .map(|&ix| self.render_blame_thread(ix, t, cx))
            .collect();
        let commit_row = (commits > 0).then(|| self.render_blame_commit(commit, attribution, t));
        let mut list = v_flex().gap(px(4.));
        list = match tab {
            Tab::Threads => list.children(thread_rows),
            Tab::Commits => list.children(commit_row),
            Tab::All => list
                .child(div().px(px(8.)).child(quiet(t, "Recent".to_string())))
                .children(thread_rows)
                .children(commit_row),
        };
        v_flex()
            .id("blame-popover")
            .occlude()
            .w(px(POPOVER_WIDTH))
            .max_h(px(380.))
            .overflow_y_scroll()
            .p(px(8.))
            .gap(px(8.))
            .rounded(px(8.))
            .bg(t.elevated)
            .border_1()
            .border_color(readable(t.border, t.elevated, NON_TEXT_MIN))
            .shadow_lg()
            .font_family(t.ui_font.clone())
            .text_size(px(13.))
            .line_height(px(18.))
            .text_color(t.text)
            .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                this.blame_hovered(line, Part::Popover, *over, cx);
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(tabs)
            .child(list)
            .into_any_element()
    }

    /// All, Threads, Commits: what the pop-over lists, with how many of each.
    fn render_blame_tabs(
        tab: Tab,
        threads: usize,
        commits: usize,
        t: &Theme,
        cx: &Context<Self>,
    ) -> Div {
        let tab_button = |id: &'static str, label: String, glyph: Icon, to: Tab| {
            let on = tab == to;
            let color = if on { t.text } else { t.muted };
            h_flex()
                .id(id)
                .flex_1()
                .justify_center()
                .gap(px(5.))
                .h(px(26.))
                .rounded(px(5.))
                .cursor_pointer()
                .when(on, |d| d.bg(t.selected))
                .hover(|d| d.bg(t.hover))
                .child(icon(glyph, 13., color))
                .child(small(label).text_color(color))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(hover) = this.blame_hover.as_mut() {
                        hover.tab = to;
                    }
                    cx.notify();
                }))
        };
        h_flex()
            .gap(px(2.))
            .p(px(2.))
            .rounded(px(6.))
            .bg(t.editor)
            .child(tab_button(
                "blame-all",
                format!("All {}", threads + commits),
                Icon::List,
                Tab::All,
            ))
            .child(tab_button(
                "blame-threads",
                format!("Threads {threads}"),
                Icon::MessageSquare,
                Tab::Threads,
            ))
            .child(tab_button(
                "blame-commits",
                format!("Commits {commits}"),
                Icon::GitCommit,
                Tab::Commits,
            ))
    }

    /// A note or step on the line; a click brings its card into view.
    fn render_blame_thread(&self, ix: usize, t: &Theme, cx: &Context<Self>) -> AnyElement {
        let card = &self.cards[ix];
        let heading = card
            .body
            .lines()
            .find(|l| !l.trim().is_empty())
            .unwrap_or("")
            .trim()
            .to_string();
        let who = match &card.model {
            Some(model) => format!("{} · {model}", card.author),
            None => card.author.clone(),
        };
        let replies = card.replies.len();
        v_flex()
            .id(("blame-thread", ix))
            .gap(px(2.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(6.))
            .cursor_pointer()
            .hover(|d| d.bg(t.hover))
            .child(title(t, Icon::MessageSquare, heading))
            .child(
                h_flex()
                    .pl(px(21.))
                    .gap(px(6.))
                    .child(dot(t, card.slot))
                    .child(quiet(t, who))
                    .child(quiet(t, format!("· {}", relative_time(&card.created_at))))
                    .when(replies > 0, |d| {
                        d.child(quiet(
                            t,
                            format!("· {replies} repl{}", if replies == 1 { "y" } else { "ies" }),
                        ))
                    }),
            )
            // The thread is a card under these lines: bring it into view.
            .on_click(cx.listener(move |this, _, _, cx| {
                if this.has_rail() {
                    this.rail.scroll_to_reveal_item(ix);
                } else if let Some(row) = this.rows.iter().position(|r| *r == Row::Card(ix)) {
                    this.list.scroll_to_reveal_item(row);
                }
                this.blame_hover = None;
                cx.notify();
            }))
            .into_any_element()
    }

    /// The commit that last touched the line, and the agent session that wrote it when known.
    fn render_blame_commit(
        &self,
        commit: Option<&git::Commit>,
        attribution: Option<&Attribution>,
        t: &Theme,
    ) -> AnyElement {
        let mut row = v_flex()
            .gap(px(2.))
            .px(px(8.))
            .py(px(6.))
            .rounded(px(6.))
            .bg(t.hover.opacity(0.4));
        row = match commit {
            Some(commit) => {
                let short = git::short_sha(&commit.sha);
                let link = self
                    .remote
                    .as_deref()
                    .and_then(|remote| commit_link(remote, &commit.sha));
                row.child(title(t, Icon::GitCommit, commit.summary.clone()))
                    .child(
                        h_flex()
                            .pl(px(21.))
                            .gap(px(6.))
                            .child(quiet(t, format!("{} • {short}", commit.author)))
                            .child(quiet(t, format!("· {}", ago(commit.time * 1000))))
                            .child(div().flex_1())
                            .children(link.map(|link| {
                                h_flex()
                                    .id("blame-open-commit")
                                    .gap(px(4.))
                                    .cursor_pointer()
                                    .child(small("Open commit"))
                                    .child(icon(Icon::ArrowRight, 12., t.text))
                                    .on_click(move |_, _, cx| cx.open_url(&link))
                            })),
                    )
            }
            None => row.child(title(t, Icon::GitCommit, "Not committed yet".to_string())),
        };
        if let Some(a) = attribution {
            row = row.child(
                h_flex()
                    .pl(px(21.))
                    .pt(px(4.))
                    .gap(px(6.))
                    .child(dot(t, agent_slot(&a.agent)))
                    .child(small(agent_line(a)))
                    .children(a.session.as_ref().map(|session| {
                        let short: String = session.chars().take(8).collect();
                        quiet(t, format!("· session {short}"))
                    })),
            );
            if let Some(prompt) = &a.prompt {
                row = row.child(
                    div()
                        .pl(px(21.))
                        .italic()
                        .child(quiet(t, format!("“{prompt}”"))),
                );
            }
        }
        row.into_any_element()
    }
}

fn quiet(t: &Theme, text: String) -> Div {
    small(text).text_color(t.muted)
}

/// A dot in an author's colour.
fn dot(t: &Theme, slot: usize) -> Div {
    div()
        .size(px(8.))
        .flex_none()
        .rounded_full()
        .bg(t.player(slot))
}

/// The first line of a pop-over row: a glyph and one line of text, cut short if it is long.
fn title(t: &Theme, glyph: Icon, text: String) -> Div {
    h_flex().gap(px(8.)).child(icon(glyph, 13., t.muted)).child(
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .text_size(px(13.))
            .child(text),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_to_the_commit_on_the_usual_hosts() {
        let want = Some("https://github.com/acme/app/commit/abc".to_string());
        assert_eq!(commit_link("git@github.com:acme/app.git", "abc"), want);
        assert_eq!(commit_link("https://u@github.com/acme/app\n", "abc"), want);
        let ssh = "ssh://git@github.com:22/acme/app.git";
        assert_eq!(commit_link(ssh, "abc"), want);
        assert_eq!(
            commit_link("https://gitea.internal:8443/acme/app.git", "abc"),
            Some("https://gitea.internal:8443/acme/app/commit/abc".to_string()),
            "a web port stays"
        );
        assert_eq!(commit_link("/local/path", "abc"), None);
    }

    #[test]
    fn says_who_and_when() {
        let mut a = Attribution {
            agent: "claude-code".into(),
            session: None,
            model: Some("opus".into()),
            prompt: None,
            ts: None,
            commit: None,
        };
        assert_eq!(agent_line(&a), "claude-code with opus");
        a.ts = Some("not a time".into());
        assert_eq!(agent_line(&a), "claude-code with opus");
        a.model = None;
        a.ts = Some("2000-01-01T00:00:00.000Z".into());
        assert!(agent_line(&a).starts_with("claude-code, 2"));
    }
}
