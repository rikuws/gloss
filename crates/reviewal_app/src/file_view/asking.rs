//! Asking the agent about lines and resolving notes.

use super::*;

impl FileView {
    pub fn open_composer(
        &mut self,
        seed: AskSeed,
        thread: Option<String>,
        host_card: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(agent) =
            ask::preferred(&self.review.read(cx).state, settings(cx).agent.as_deref())
        else {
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
        let id = cx.entity_id();
        self.review
            .update(cx, |r, cx| r.set_composing(id, true, cx));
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

    pub(super) fn close_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.take().is_some() {
            let id = cx.entity_id();
            self.review
                .update(cx, |r, cx| r.set_composing(id, false, cx));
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
        let id = cx.entity_id();
        self.review.update(cx, |r, cx| {
            r.set_composing(id, false, cx);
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

    pub(super) fn cycle_agent(&mut self, cx: &mut Context<Self>) {
        let agents = ask::available(&self.review.read(cx).state);
        if let Some(c) = self.composer.as_mut() {
            if let Some(ix) = agents.iter().position(|a| a.kind == c.agent.kind) {
                c.agent = agents[(ix + 1) % agents.len()].clone();
                cx.notify();
            }
        }
    }

    pub(super) fn toggle_reply(&mut self, key: &str, cx: &mut Context<Self>) {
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
}
