//! The window's chrome: the title bar with the review's progress, the breadcrumbs over a file,
//! the empty state, the review panel's resize edge and the status bar.

use super::*;

impl Workspace {
    /// Left: Δ, the review's title (click: the review panel), head → base. Right: progress and steps.
    pub(super) fn render_title_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
        let title = review.walkthrough().map_or(repo, |w| w.title.clone());
        let head = review.head_label.clone().unwrap_or_else(|| "HEAD".into());
        let base = match &review.base {
            Some(b) if b.label.starts_with("walkthrough base") => {
                git::short_sha(&b.sha).to_string()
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
            let progress = current.map_or(0., |c| (c + 1) as f32 / total.max(1) as f32);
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

    /// The path of the open file, as a quiet line under the tabs.
    pub(super) fn render_breadcrumbs(
        &self,
        path: &str,
        view: &Entity<FileView>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = theme(cx).clone();
        let mut row = h_flex()
            .h(px(28.))
            .w_full()
            .flex_none()
            .px(px(12.))
            .gap(px(4.))
            .bg(t.editor);
        let parts: Vec<&str> = path.split('/').filter(|part| !part.is_empty()).collect();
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
        let trail = view.read(cx).symbol_trail();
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

    pub(super) fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
    pub(super) fn render_panel_handle(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
    pub(super) fn remember_panel_width(&self, width: Option<f32>, cx: &mut Context<Self>) {
        cx.background_executor()
            .spawn(async move {
                if let Err(err) = crate::state::save_panel_width(width) {
                    log::warn!("could not remember the panel width: {err}");
                }
            })
            .detach();
    }

    pub(super) fn drag_panel_edge(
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

    pub(super) fn release_panel_edge(
        &mut self,
        _: &MouseUpEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.resizing_panel {
            self.resizing_panel = false;
            self.remember_panel_width(Some(self.panel_width), cx);
            cx.notify();
        }
    }

    pub(super) fn render_status_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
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
