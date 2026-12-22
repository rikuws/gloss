//! Note cards, step cards, running answers and the composer.

use super::*;
use gpui::{Div, Hsla};

impl FileView {
    /// The agent answering in a thread: progress and Stop, the streamed answer, or what went wrong.
    pub(super) fn render_run(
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
                                    retry_review.update(cx, |r, cx| r.retry(&retry_id, cx));
                                }),
                        )
                        .child(
                            button(format!("dismiss-{thread}"), "Dismiss")
                                .build(cx)
                                .on_click(move |_, _, cx| {
                                    review.update(cx, |r, cx| r.stop(&id, cx));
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
    pub(super) fn render_composer(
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
        let file = crate::tree::file_name(&c.seed.path);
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
    pub(super) fn render_composer_block(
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

    pub(super) fn render_card(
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
        // In the rail the lit card is the one whose lines are on screen.
        let rail = self.has_rail();
        let lit = if rail {
            self.in_view == Some(card_ix)
        } else {
            card.is_current
        };
        let border = match (lit, rail) {
            (true, _) => accent,
            (false, true) => t.border_variant,
            (false, false) => t.border,
        };
        let has_composer = self
            .composer
            .as_ref()
            .is_some_and(|c| c.host_card.as_deref() == Some(card.id.as_str()));

        let header = Self::render_card_header(card, rail, t, cx);
        let severity_bar = severity_look(card.severity, t).map(|(_, tone, _)| tone);

        let mut body = v_flex().gap(px(8.)).child(markdown(&card.body, cx));
        for reply in &card.replies {
            body = body.child(Self::render_reply(reply, t, cx));
        }
        if let (Some(run), Some(thread)) = (&card.run, &card.thread) {
            body = body.child(self.render_run(thread, run, t, cx));
        }
        if has_composer {
            body = body.child(self.render_composer(true, t, window, cx));
        }

        let actions = self.render_card_actions(card, has_composer, t, cx);

        self.card_frame()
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

    /// Who, with what model, what kind of note, when: one line, metadata as mono readouts.
    /// In a narrow pane the line wraps instead of running out of the card.
    fn render_card_header(card: &Card, rail: bool, t: &Theme, cx: &App) -> Div {
        let accent = t.player(card.slot);
        let surface = t.elevated;
        let (ago, exact) = when(&card.created_at);
        let mut header = h_flex()
            .flex_wrap()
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
        if let Some((text, tone, glyph)) = severity_look(card.severity, t) {
            header = header.child(chip(text, tone, Some(glyph), surface, true, cx));
        }
        // Beside the code a card is no longer under its lines: its second line says which
        // they are, and the rail is too narrow to keep the time on the first.
        let lines = match (card.seed.start_line, card.seed.end_line) {
            (a, b) if a == b => format!("line {a}"),
            (a, b) => format!("lines {a}–{b}"),
        };
        header = if rail {
            header.child(div().w_full()).child(readout(lines, cx))
        } else {
            header.child(div().flex_1())
        };
        header = header.child(
            div()
                .id(gpui::SharedString::from(format!("when-{}", card.id)))
                .child(readout(ago, cx))
                .tooltip(move |_, cx| tooltip(exact.clone(), cx)),
        );
        header
    }

    /// A reply in a note's thread; a long answer shows its lead and a way to see the rest.
    fn render_reply(reply: &ReplyView, t: &Theme, cx: &Context<Self>) -> Div {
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
            )
    }

    /// One clear action per card: the next step on a walkthrough card, Resolve on a note.
    fn render_card_actions(
        &self,
        card: &Card,
        has_composer: bool,
        t: &Theme,
        cx: &Context<Self>,
    ) -> Div {
        let mut actions = h_flex().gap(px(4.)).child(div().flex_1());
        let agent = ask::preferred(&self.review.read(cx).state, settings(cx).agent.as_deref());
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
                    this.open_composer(
                        seed.clone(),
                        thread.clone(),
                        Some(host.clone()),
                        window,
                        cx,
                    );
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
                            cx.emit(FileViewEvent::GoToStep(prev.clone()));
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
                        cx.emit(FileViewEvent::GoToStep(next.clone()));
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
        actions
    }

    /// A note resolved this session: one quiet line that keeps the decision undoable.
    pub(super) fn render_resolved(
        &self,
        card: &Card,
        t: &Theme,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let first = card.body.lines().next().unwrap_or("").to_string();
        let (review, id) = (self.review.clone(), card.id.clone());
        self.card_frame()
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

/// The word, colour and glyph a note's severity shows; plain notes show none.
fn severity_look(severity: Option<Severity>, t: &Theme) -> Option<(&'static str, Hsla, Icon)> {
    match severity {
        Some(Severity::Blocker) => Some(("Blocker", t.error, Icon::AlertTriangle)),
        Some(Severity::Warning) => Some(("Warning", t.warning, Icon::AlertTriangle)),
        Some(Severity::Suggestion) => Some(("Suggestion", t.info, Icon::Info)),
        _ => None,
    }
}
