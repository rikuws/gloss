//! Code intelligence in the file view: diagnostics under the code, what a name is on hover,
//! go to definition, find references, and the symbols around the cursor.
//!
//! All of it comes from the folder's language server and is there only once the folder is
//! trusted and a server for the language is installed.

use super::*;
use crate::intel::IntelEvent;
use crate::lsp::types::{byte_column, trail, utf16_column, Level, Position};

/// How long the pointer rests on a name before its hover opens, and how long it may be off
/// the name (on its way to the pop-over) before the hover closes.
const HOVER_AFTER: Duration = Duration::from_millis(450);
const HOVER_GRACE: Duration = Duration::from_millis(300);

/// A diagnostic on one displayed line.
pub(super) struct Problem {
    pub range: Range<usize>,
    pub level: Level,
    pub message: String,
}

/// The name the pointer rests on, and what is known about it.
pub(super) struct CodeHover {
    line: u32,
    word: Range<usize>,
    /// Where the pointer was when it came to rest.
    at: Point<Pixels>,
    /// The diagnostics on the name, and what the language server says the name is.
    problems: Vec<(Level, String)>,
    text: Option<String>,
    over_popover: bool,
    _close: Option<Task<()>>,
}

pub(super) fn level_color(level: Level, t: &Theme) -> gpui::Hsla {
    match level {
        Level::Error => t.error,
        Level::Warning => t.warning,
        Level::Information | Level::Hint => t.muted,
    }
}

impl FileView {
    pub(super) fn watch_intel(
        intel: &Entity<crate::intel::Intel>,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.subscribe(intel, |this, _, event: &IntelEvent, cx| match event {
            IntelEvent::Trusted => this.sync_document(cx),
            IntelEvent::Diagnostics => {
                this.rebuild_problems(cx);
                cx.notify();
            }
        })
    }

    /// Show the language server the file as loaded, and ask for its symbols.
    pub(super) fn sync_document(&mut self, cx: &mut Context<Self>) {
        let Some(doc) = self.doc.as_ref().filter(|doc| doc.exists) else {
            return;
        };
        let (path, text) = (self.path.clone(), doc.text.clone());
        let symbols = self.intel.update(cx, |intel, cx| {
            intel.open_document(&path, &text, cx);
            intel.symbols(&path, cx)
        });
        self.symbols_task = Some(cx.spawn(async move |this, cx| {
            let Some(symbols) = symbols.await else { return };
            this.update(cx, |this, cx| {
                this.symbols = symbols;
                cx.emit(FileViewEvent::TrailChanged);
            })
            .ok();
        }));
        self.rebuild_problems(cx);
    }

    /// The symbols around the cursor, outermost first: the end of the breadcrumbs.
    pub fn symbol_trail(&self) -> Vec<String> {
        match self.cursor_line() {
            Some(line) => trail(&self.symbols, line - 1),
            None => Vec::new(),
        }
    }

    /// The file's own line `line` (1-based), tabs intact.
    fn original_line(&self, line: u32) -> Option<&str> {
        let doc = self.doc.as_ref()?;
        let text = doc.text.split('\n').nth((line as usize).checked_sub(1)?)?;
        Some(text.trim_end_matches('\r'))
    }

    /// A place in the displayed text, as the protocol counts it.
    fn to_position(&self, pos: Pos) -> Option<Position> {
        let original = self.original_line(pos.line)?;
        let byte = selection::original_col(original, pos.col, TAB_WIDTH);
        Some(Position {
            line: pos.line - 1,
            character: utf16_column(original, byte),
        })
    }

    fn display_col(original: &str, character: u32) -> usize {
        expand_tabs(&original[..byte_column(original, character)]).len()
    }

    /// Put the cursor where the protocol says, once the file is loaded.
    pub fn reveal_position(&mut self, position: Position) {
        self.pending_character = Some(position.character);
        self.reveal_line(position.line + 1);
    }

    /// After `reveal_line`: move from the start of the line to the awaited column.
    pub(super) fn settle_revealed_column(&mut self) {
        let (Some(character), Some(line)) = (self.pending_character, self.cursor_line()) else {
            return;
        };
        if let Some(original) = self.original_line(line) {
            let col = Self::display_col(original, character);
            self.pending_character = None;
            self.set_cursor(Pos::new(line, col));
        }
    }

    /// Diagnostics, as ranges on the displayed lines.
    pub(super) fn rebuild_problems(&mut self, cx: &mut Context<Self>) {
        self.problems.clear();
        let Some(doc) = &self.doc else { return };
        let intel = self.intel.read(cx);
        let diagnostics = intel.diagnostics(&self.path);
        if diagnostics.is_empty() {
            return;
        }
        let original: Vec<&str> = doc
            .text
            .split('\n')
            .map(|line| line.trim_end_matches('\r'))
            .collect();
        for diagnostic in diagnostics {
            let (start, end) = (diagnostic.range.start, diagnostic.range.end);
            for line in start.line..=end.line.min(start.line + 200) {
                let (Some(source), Some(shown)) =
                    (original.get(line as usize), doc.lines.get(line as usize))
                else {
                    break;
                };
                let from = if line == start.line {
                    Self::display_col(source, start.character)
                } else {
                    0
                };
                let to = if line == end.line {
                    Self::display_col(source, end.character)
                } else {
                    shown.len()
                };
                // An empty range still has to be seen: mark the word it sits on.
                let range = if to > from {
                    from..to
                } else {
                    let word = selection::word_at(shown, from);
                    if word.is_empty() {
                        continue;
                    }
                    word
                };
                self.problems
                    .entry(line as usize)
                    .or_default()
                    .push(Problem {
                        range,
                        level: diagnostic.level,
                        message: diagnostic.message.clone(),
                    });
            }
        }
        for list in self.problems.values_mut() {
            list.sort_by_key(|p| (p.range.start, p.level));
        }
    }

    /// Underlines for line `ix`: sorted and not overlapping (the worse problem wins).
    pub(super) fn problem_marks(&self, ix: usize, t: &Theme) -> Vec<(Range<usize>, gpui::Hsla)> {
        let mut marks: Vec<(Range<usize>, gpui::Hsla)> = Vec::new();
        for problem in self.problems.get(&ix).into_iter().flatten() {
            let start = marks.last().map_or(problem.range.start, |(last, _)| {
                problem.range.start.max(last.end)
            });
            if start < problem.range.end {
                marks.push((start..problem.range.end, level_color(problem.level, t)));
            }
        }
        marks
    }

    fn cursor_position(&self) -> Option<Position> {
        self.to_position(self.selection?.head)
    }

    pub fn go_to_definition(&mut self, cx: &mut Context<Self>) {
        self.find_places("definition", cx);
    }

    pub fn find_references(&mut self, cx: &mut Context<Self>) {
        self.find_places("references", cx);
    }

    fn find_places(&mut self, what: &'static str, cx: &mut Context<Self>) {
        let Some(position) = self.cursor_position() else {
            return;
        };
        let path = self.path.clone();
        let asked = self.intel.update(cx, |intel, cx| match what {
            "definition" => intel.definition(&path, position, cx),
            _ => intel.references(&path, position, cx),
        });
        self.places_task = Some(cx.spawn(async move |this, cx| {
            let found = asked.await;
            this.update(cx, |_, cx| {
                cx.emit(match found {
                    None => {
                        FileViewEvent::Notice("No language server answers for this file".into())
                    }
                    Some(found) if found.is_empty() => {
                        FileViewEvent::Notice(format!("No {what} found"))
                    }
                    Some(mut found) if what == "definition" && found.len() == 1 => {
                        FileViewEvent::Open(found.remove(0))
                    }
                    Some(found) => FileViewEvent::Places {
                        title: if what == "definition" {
                            "Definitions"
                        } else {
                            "References"
                        },
                        places: found,
                    },
                });
            })
            .ok();
        }));
    }

    /// Whether the language server knows this file (so its menu items mean something).
    pub(super) fn has_intel(&self, cx: &App) -> bool {
        self.intel.read(cx).serves(&self.path)
    }

    // ------------------------------------------------------------------ hover

    /// The pointer moved over line `line`: `over` is the character under it, if any.
    pub(super) fn pointer_over_code(
        &mut self,
        line: u32,
        over: Option<usize>,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        if self.menu.is_some() {
            return;
        }
        if let Some(hover) = &mut self.hover {
            if hover.line == line && over.is_some_and(|col| hover.word.contains(&col)) {
                hover._close = None;
                return;
            }
        }
        self.leave_hover(cx);
        let word = over.and_then(|col| {
            let text = self
                .doc
                .as_ref()?
                .lines
                .get((line as usize).checked_sub(1)?)?;
            let word = selection::word_at(text, col);
            let named = text[word.clone()]
                .chars()
                .any(|ch| ch.is_alphanumeric() || ch == '_');
            (named || self.problems.contains_key(&(line as usize - 1))).then_some(word)
        });
        let Some(word) = word else {
            self.resting = None;
            return;
        };
        if self
            .resting
            .as_ref()
            .is_some_and(|(l, w, _)| *l == line && *w == word)
        {
            return;
        }
        let (rest_line, rest_word) = (line, word.clone());
        let timer = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_AFTER).await;
            let asked = this.update(cx, |this, cx| {
                let col = rest_word.start;
                let problems: Vec<(Level, String)> = this
                    .problems
                    .get(&(rest_line as usize - 1))
                    .into_iter()
                    .flatten()
                    .filter(|p| p.range.start < rest_word.end && rest_word.start < p.range.end)
                    .map(|p| (p.level, p.message.clone()))
                    .collect();
                let position = this.to_position(Pos::new(rest_line, col));
                let path = this.path.clone();
                let hover = position.map(|position| {
                    this.intel
                        .update(cx, |intel, cx| intel.hover(&path, position, cx))
                });
                (problems, hover)
            });
            let Ok((problems, hover)) = asked else { return };
            let text = match hover {
                Some(hover) => hover.await,
                None => None,
            };
            this.update(cx, |this, cx| {
                // Still resting on the same word?
                let Some((line, word, at)) = this.resting.take() else {
                    return;
                };
                if problems.is_empty() && text.is_none() {
                    return;
                }
                this.hover = Some(CodeHover {
                    line,
                    word,
                    at,
                    problems,
                    text,
                    over_popover: false,
                    _close: None,
                });
                cx.notify();
            })
            .ok();
        });
        self.resting = Some((line, word, at));
        self.resting_task = Some(timer);
    }

    /// The pointer is no longer on the hovered name: close soon, unless it reaches the
    /// pop-over first.
    pub(super) fn leave_hover(&mut self, cx: &mut Context<Self>) {
        let Some(hover) = &mut self.hover else { return };
        if hover.over_popover || hover._close.is_some() {
            return;
        }
        hover._close = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(HOVER_GRACE).await;
            this.update(cx, |this, cx| {
                if this.hover.as_ref().is_some_and(|h| !h.over_popover) {
                    this.hover = None;
                    cx.notify();
                }
            })
            .ok();
        }));
    }

    /// Anything that moves the text under the pointer ends the hover at once.
    pub(super) fn end_hover(&mut self) {
        self.hover = None;
        self.resting = None;
        self.resting_task = None;
    }

    pub(super) fn render_hover(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        // The menu is what the reviewer asked for; nothing covers it.
        let hover = self.hover.as_ref().filter(|_| self.menu.is_none())?;
        let (problems, text) = (&hover.problems, &hover.text);
        let mut body = v_flex().gap(px(8.));
        for (level, message) in problems {
            body = body.child(
                h_flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .mt(px(6.))
                            .size(px(7.))
                            .flex_none()
                            .rounded_full()
                            .bg(level_color(*level, t)),
                    )
                    .child(div().min_w_0().child(message.clone())),
            );
        }
        if let Some(text) = text {
            if !problems.is_empty() {
                body = body.child(div().h(px(1.)).bg(t.border_variant));
            }
            body = body.child(markdown(text, cx).text_size(px(13.)).line_height(px(19.)));
        }
        let popover = div()
            .id("code-hover")
            .occlude()
            .max_w(px(560.))
            .max_h(px(320.))
            .overflow_y_scroll()
            .px(px(10.))
            .py(px(8.))
            .rounded(px(8.))
            .bg(t.elevated)
            .border_1()
            .border_color(readable(t.border, t.elevated, NON_TEXT_MIN))
            .shadow_lg()
            .font_family(t.ui_font.clone())
            .text_size(px(13.))
            .line_height(px(19.))
            .text_color(t.text)
            .on_hover(cx.listener(|this, over: &bool, _, cx| {
                if let Some(hover) = &mut this.hover {
                    hover.over_popover = *over;
                    hover._close = None;
                }
                if !*over {
                    this.leave_hover(cx);
                }
            }))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(body);
        // Just under the pointer's line, so the pointer can walk into it.
        let at = point(hover.at.x, hover.at.y + px(t.code_line_height * 0.6));
        Some(
            deferred(
                anchored()
                    .position(at)
                    .snap_to_window_with_margin(px(8.))
                    .child(popover),
            )
            .with_priority(1)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_columns_account_for_tabs_and_wide_characters() {
        // "\ta😀b": the tab shows as four columns, the emoji is two UTF-16 units.
        let original = "\ta😀b";
        assert_eq!(FileView::display_col(original, 0), 0);
        assert_eq!(FileView::display_col(original, 1), 4);
        assert_eq!(FileView::display_col(original, 2), 5);
        assert_eq!(FileView::display_col(original, 4), 9);
        assert_eq!(FileView::display_col(original, 99), 10);
    }
}
