//! The question input in the Ask composer: a small multi-line text field.
//! Enter submits, Shift-Enter starts a new line, Esc cancels.

use crate::theme::theme;
use crate::ui::{h_flex, v_flex};
use gpui::prelude::*;
use gpui::{
    div, px, App, ClipboardItem, Context, EventEmitter, FocusHandle, Focusable, KeyDownEvent,
    MouseButton, SharedString, Window,
};

pub enum InputEvent {
    Submit,
    /// Shift-Enter in a single-line input (e.g. "previous match").
    SubmitBack,
    Cancel,
    Changed,
}

pub struct TextInput {
    text: String,
    /// Byte offset of the caret.
    cursor: usize,
    placeholder: SharedString,
    /// Single-line inputs never take a newline: Shift-Enter is reported instead.
    single_line: bool,
    focus: FocusHandle,
}

impl EventEmitter<InputEvent> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            placeholder: placeholder.into(),
            single_line: false,
            focus: cx.focus_handle(),
        }
    }

    pub fn single_line(mut self) -> Self {
        self.single_line = true;
        self
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_text(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.text = text.into();
        self.cursor = self.text.len();
        cx.notify();
    }

    fn insert(&mut self, s: &str) {
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    fn prev_boundary(&self) -> usize {
        self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map(|(i, _)| i)
            .unwrap_or(0)
    }

    fn next_boundary(&self) -> usize {
        self.text[self.cursor..]
            .chars()
            .next()
            .map(|c| self.cursor + c.len_utf8())
            .unwrap_or(self.text.len())
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor]
            .rfind('\n')
            .map(|i| i + 1)
            .unwrap_or(0)
    }

    fn line_end(&self) -> usize {
        self.text[self.cursor..]
            .find('\n')
            .map(|i| self.cursor + i)
            .unwrap_or(self.text.len())
    }

    /// Move the caret one line up or down, keeping its column (in characters).
    fn move_vertically(&mut self, down: bool) {
        let start = self.line_start();
        let column = self.text[start..self.cursor].chars().count();
        let target_start = if down {
            let end = self.line_end();
            if end == self.text.len() {
                self.cursor = end;
                return;
            }
            end + 1
        } else {
            if start == 0 {
                self.cursor = 0;
                return;
            }
            self.text[..start - 1]
                .rfind('\n')
                .map(|i| i + 1)
                .unwrap_or(0)
        };
        let line = self.text[target_start..].split('\n').next().unwrap_or("");
        let offset: usize = line.chars().take(column).map(char::len_utf8).sum();
        self.cursor = target_start + offset;
    }

    fn key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let m = k.modifiers;
        let command = m.platform || m.control;
        let before = self.text.len();
        let before_text = (self.text.len() < 256).then(|| self.text.clone());
        match k.key.as_str() {
            "enter" if m.shift && self.single_line => {
                cx.emit(InputEvent::SubmitBack);
                cx.stop_propagation();
                return;
            }
            "enter" if m.shift => self.insert("\n"),
            "enter" => {
                cx.emit(InputEvent::Submit);
                cx.stop_propagation();
                return;
            }
            "escape" => {
                cx.emit(InputEvent::Cancel);
                cx.stop_propagation();
                return;
            }
            "backspace" => {
                let from = if command {
                    self.line_start()
                } else {
                    self.prev_boundary()
                };
                self.text.replace_range(from..self.cursor, "");
                self.cursor = from;
            }
            "delete" => {
                let to = self.next_boundary();
                self.text.replace_range(self.cursor..to, "");
            }
            "left" => {
                self.cursor = if command {
                    self.line_start()
                } else {
                    self.prev_boundary()
                }
            }
            "right" => {
                self.cursor = if command {
                    self.line_end()
                } else {
                    self.next_boundary()
                }
            }
            "up" => self.move_vertically(false),
            "down" => self.move_vertically(true),
            "home" => self.cursor = self.line_start(),
            "end" => self.cursor = self.line_end(),
            "v" if command => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    let text = text.replace("\r\n", "\n");
                    self.insert(&if self.single_line {
                        text.replace('\n', " ")
                    } else {
                        text
                    });
                }
            }
            "c" if command => cx.write_to_clipboard(ClipboardItem::new_string(self.text.clone())),
            "a" if command => self.cursor = self.text.len(),
            _ => match k.key_char.as_deref() {
                // Leave shortcuts (⌘W, ⌥A, …) to the window.
                Some(typed)
                    if !m.platform && !m.control && !typed.chars().any(char::is_control) =>
                {
                    self.insert(typed)
                }
                _ => return,
            },
        }
        if before != self.text.len() || before_text.is_some_and(|t| t != self.text) {
            cx.emit(InputEvent::Changed);
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme(cx);
        let focused = self.focus.is_focused(window);
        let caret = || div().w(px(1.5)).h(px(16.)).flex_none().bg(t.text);
        let mut lines = v_flex().min_h(px(20.));
        if self.text.is_empty() {
            lines = lines.child(
                h_flex()
                    .h(px(20.))
                    .when(focused, |d| d.child(caret()))
                    .child(
                        div()
                            .text_color(t.placeholder)
                            .child(self.placeholder.clone()),
                    ),
            );
        } else {
            let mut start = 0usize;
            for line in self.text.split('\n') {
                let end = start + line.len();
                let mut row = h_flex().h(px(20.)).whitespace_nowrap();
                if focused && self.cursor >= start && self.cursor <= end {
                    let (before, after) = line.split_at(self.cursor - start);
                    row = row
                        .child(before.to_string())
                        .child(caret())
                        .child(after.to_string());
                } else {
                    row = row.child(line.to_string());
                }
                lines = lines.child(row);
                start = end + 1;
            }
        }
        div()
            .id(("text-input", cx.entity_id()))
            .track_focus(&self.focus)
            .key_context("TextInput")
            .on_key_down(cx.listener(Self::key_down))
            // Focus is not taken by tracking it: a click has to ask for it.
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    window.focus(&this.focus);
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .w_full()
            .cursor_text()
            .overflow_hidden()
            .font_family(theme(cx).ui_font.clone())
            .text_size(px(14.))
            .line_height(px(20.))
            .text_color(t.text)
            .child(lines)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn caret_columns_are_counted_in_characters() {
        // The vertical-move arithmetic relies on char counts, not bytes.
        let line = "añb";
        let offset: usize = line.chars().take(2).map(char::len_utf8).sum();
        assert_eq!(&line[..offset], "añ");
    }
}
