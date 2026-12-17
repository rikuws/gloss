//! Find in file: the bar, the matches and stepping through them.

use super::*;

/// Find in file: the query and where it matches, as (line, byte range in the displayed line).
pub(super) struct FindBar {
    input: Entity<TextInput>,
    matches: Vec<(u32, Range<usize>)>,
    active: usize,
    _subscription: Subscription,
}

impl FindBar {
    /// Highlights for line `n` (matches are sorted by line); the active match is stronger.
    pub(super) fn marks_on(&self, n: u32, signal: gpui::Hsla) -> Vec<(Range<usize>, gpui::Hsla)> {
        let from = self.matches.partition_point(|(line, _)| *line < n);
        self.matches[from..]
            .iter()
            .enumerate()
            .take_while(|(_, (line, _))| *line == n)
            .map(|(i, (_, range))| {
                let alpha = if from + i == self.active { 0.42 } else { 0.22 };
                (range.clone(), signal.opacity(alpha))
            })
            .collect()
    }
}

/// Case-insensitive matches of `query` in `lines` (ASCII case folding keeps byte offsets stable).
pub(super) fn find_matches(lines: &[String], query: &str) -> Vec<(u32, Range<usize>)> {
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

impl FileView {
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

    pub(super) fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.find = None;
        window.focus(&self.focus);
        cx.notify();
    }

    pub(super) fn update_find(&mut self, cx: &mut Context<Self>) {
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

    /// The text changed under an open find bar: search again, staying near the same match.
    pub(super) fn refresh_find(&mut self, cx: &mut Context<Self>) {
        let (Some(find), Some(doc)) = (self.find.as_mut(), self.doc.as_ref()) else {
            return;
        };
        let line = find.matches.get(find.active).map(|(line, _)| *line);
        let query = find.input.read(cx).text().to_string();
        find.matches = find_matches(&doc.lines, &query);
        find.active = line
            .map(|line| find.matches.partition_point(|(l, _)| *l < line))
            .unwrap_or(0)
            .min(find.matches.len().saturating_sub(1));
    }

    pub(super) fn step_find(&mut self, delta: isize, cx: &mut Context<Self>) {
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

    pub(super) fn show_active_match(&mut self, cx: &mut Context<Self>) {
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

    pub(super) fn render_find_bar(&self, t: &Theme, cx: &mut Context<Self>) -> Option<gpui::Div> {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_matches_case_insensitively() {
        let lines: Vec<String> = ["const Mac = mac;", "none", "MAC"]
            .map(String::from)
            .to_vec();
        let found = find_matches(&lines, "mac");
        assert_eq!(found, vec![(1, 6..9), (1, 12..15), (3, 0..3)]);
        assert!(find_matches(&lines, "").is_empty());
    }
}
