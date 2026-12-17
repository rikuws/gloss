//! Find in file: the bar, the matches and stepping through them.

use super::*;

/// Find in file: the query and where it matches, as (line, byte range in the displayed line).
pub(super) struct FindBar {
    input: Entity<TextInput>,
    matches: Vec<(u32, Range<usize>)>,
    active: usize,
    options: FindOptions,
    /// The query is a regular expression that does not parse.
    invalid: bool,
    _subscription: Subscription,
}

/// The find bar's toggles. All off: plain text, any case.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct FindOptions {
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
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

/// The pattern `query` stands for under `options`. `Err` when it is a regular expression
/// that does not parse.
pub(crate) fn matcher(query: &str, options: FindOptions) -> Result<regex::Regex, regex::Error> {
    let mut pattern = if options.regex {
        query.to_string()
    } else {
        regex::escape(query)
    };
    if options.whole_word {
        pattern = format!(r"\b(?:{pattern})\b");
    }
    regex::RegexBuilder::new(&pattern)
        .case_insensitive(!options.case_sensitive)
        .size_limit(1 << 20)
        .build()
}

/// Matches of `query` in `lines`, as byte ranges of each line. `Err` when the query is a
/// regular expression that does not parse. Empty matches (`x*`) are skipped.
pub(super) fn find_matches(
    lines: &[String],
    query: &str,
    options: FindOptions,
) -> Result<Vec<(u32, Range<usize>)>, regex::Error> {
    let mut out = Vec::new();
    if query.is_empty() {
        return Ok(out);
    }
    let re = matcher(query, options)?;
    for (ix, line) in lines.iter().enumerate() {
        out.extend(
            re.find_iter(line)
                .filter(|m| !m.is_empty())
                .map(|m| (ix as u32 + 1, m.range())),
        );
    }
    Ok(out)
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
            options: FindOptions::default(),
            invalid: false,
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
        // Start at the first match at or after the cursor line.
        let from = self.cursor_line().unwrap_or(1);
        let (Some(find), Some(doc)) = (self.find.as_mut(), self.doc.as_ref()) else {
            return;
        };
        let query = find.input.read(cx).text().to_string();
        let found = find_matches(&doc.lines, &query, find.options);
        find.invalid = found.is_err();
        find.matches = found.unwrap_or_default();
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
        let found = find_matches(&doc.lines, &query, find.options);
        find.invalid = found.is_err();
        find.matches = found.unwrap_or_default();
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
        let found = self
            .find
            .as_ref()
            .and_then(|f| f.matches.get(f.active))
            .cloned();
        if let Some((line, range)) = found {
            // The match becomes the selection, so Escape leaves the cursor on it.
            self.selection = Some(super::Selection {
                anchor: super::Pos::new(line, range.start),
                head: super::Pos::new(line, range.end),
            });
            self.goal_column = None;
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
            (_, false) if find.invalid => "Invalid pattern".to_string(),
            (0, false) => "No matches".to_string(),
            (n, false) => format!("{} / {n}", find.active + 1),
        };
        let options = find.options;
        // A toggle: mono label, outlined when on.
        let toggle = |id: &'static str,
                      text: &'static str,
                      hint: &'static str,
                      on: bool,
                      flip: fn(&mut FindOptions),
                      cx: &mut Context<Self>| {
            div()
                .id(id)
                .h(px(24.))
                .min_w(px(26.))
                .px(px(5.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .border_1()
                .border_color(if on {
                    readable(t.border_focused, t.editor, NON_TEXT_MIN)
                } else {
                    gpui::transparent_black()
                })
                .when(on, |d| d.bg(t.selected))
                .hover(|d| d.bg(t.hover))
                .cursor_pointer()
                .font_family(t.mono_font.clone())
                .text_size(px(12.))
                .text_color(if on { t.text } else { t.muted })
                .child(text)
                .tooltip(move |_, cx| tooltip(hint, cx))
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(find) = this.find.as_mut() {
                        flip(&mut find.options);
                        // Typing carries on in the field after a click on a toggle.
                        window.focus(&find.input.focus_handle(cx));
                    }
                    this.update_find(cx);
                }))
        };
        let toggles = h_flex()
            .gap(px(2.))
            .child(toggle(
                "find-case",
                "Aa",
                "Match case",
                options.case_sensitive,
                |o| o.case_sensitive = !o.case_sensitive,
                cx,
            ))
            .child(toggle(
                "find-word",
                "ab",
                "Match whole words",
                options.whole_word,
                |o| o.whole_word = !o.whole_word,
                cx,
            ))
            .child(toggle(
                "find-regex",
                ".*",
                "Regular expression",
                options.regex,
                |o| o.regex = !o.regex,
                cx,
            ));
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
                .child(toggles)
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
    fn finds_matches_with_each_option() {
        let lines: Vec<String> = ["const Mac = mac;", "none", "MAC machine a.c"]
            .map(String::from)
            .to_vec();
        let find = |q: &str, o: FindOptions| find_matches(&lines, q, o).unwrap();
        let plain = FindOptions::default();
        assert_eq!(
            find("mac", plain),
            vec![(1, 6..9), (1, 12..15), (3, 0..3), (3, 4..7)]
        );
        assert!(find("", plain).is_empty());
        let case = FindOptions {
            case_sensitive: true,
            ..plain
        };
        assert_eq!(find("mac", case), vec![(1, 12..15), (3, 4..7)]);
        let word = FindOptions {
            whole_word: true,
            ..plain
        };
        assert_eq!(find("mac", word), vec![(1, 6..9), (1, 12..15), (3, 0..3)]);
        // Plain text: a dot is a dot. As a pattern it matches any character.
        assert_eq!(find("a.c", plain), vec![(3, 12..15)]);
        let regex = FindOptions {
            regex: true,
            ..plain
        };
        assert_eq!(find("a.c", regex), vec![(3, 12..15)]);
        assert_eq!(find("m.c$", regex), vec![]);
        assert_eq!(find("^m.c", regex), vec![(3, 0..3)]);
        assert_eq!(find("m.c;", regex), vec![(1, 12..16)]);
        assert!(find("x*", regex).is_empty(), "empty matches are skipped");
        assert!(find_matches(&lines, "(", regex).is_err());
        assert_eq!(find("(", plain), vec![]);
    }
}
