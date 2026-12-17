//! The text of an input and what is selected in it, without a window: every edit and
//! cursor move the field knows, on byte offsets that always sit on character boundaries.

use std::ops::Range;

/// The text and the selection in it, on byte offsets.
#[derive(Default)]
pub struct Model {
    text: String,
    /// Where the selection began, and where the cursor is. Equal: just a cursor.
    anchor: usize,
    head: usize,
    /// Text an input method is still composing (shown underlined, replaced as it goes).
    marked: Option<Range<usize>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Class {
    Space,
    Word,
    Other,
}

fn class(ch: char) -> Class {
    if ch.is_whitespace() {
        Class::Space
    } else if ch.is_alphanumeric() || ch == '_' {
        Class::Word
    } else {
        Class::Other
    }
}

impl Model {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn head(&self) -> usize {
        self.head
    }

    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn marked(&self) -> Option<Range<usize>> {
        self.marked.clone()
    }

    pub fn unmark(&mut self) {
        self.marked = None;
    }

    pub fn selected_text(&self) -> &str {
        &self.text[self.selection()]
    }

    /// Replace everything; the cursor goes to the end.
    pub fn set_text(&mut self, text: String) {
        self.text = text;
        self.anchor = self.text.len();
        self.head = self.text.len();
        self.marked = None;
    }

    /// `offset` pulled back to a character boundary inside the text.
    pub fn floor(&self, offset: usize) -> usize {
        let mut offset = offset.min(self.text.len());
        while !self.text.is_char_boundary(offset) {
            offset -= 1;
        }
        offset
    }

    fn clip(&self, range: Range<usize>) -> Range<usize> {
        let start = self.floor(range.start);
        start..self.floor(range.end).max(start)
    }

    /// Put the cursor at `offset`; with `extend` the selection stretches to it.
    pub fn move_to(&mut self, offset: usize, extend: bool) {
        self.head = self.floor(offset);
        if !extend {
            self.anchor = self.head;
        }
    }

    pub fn select(&mut self, range: Range<usize>) {
        let range = self.clip(range);
        self.anchor = range.start;
        self.head = range.end;
    }

    pub fn select_all(&mut self) {
        self.select(0..self.text.len());
    }

    /// Put `new` in place of `range` (or of the text being composed, or of the selection).
    /// The cursor ends up after it.
    pub fn replace(&mut self, range: Option<Range<usize>>, new: &str) {
        let range = self.clip(
            range
                .or_else(|| self.marked.clone())
                .unwrap_or_else(|| self.selection()),
        );
        self.text.replace_range(range.clone(), new);
        self.head = range.start + new.len();
        self.anchor = self.head;
        self.marked = None;
    }

    /// The same, for text an input method is still composing: it stays marked, and
    /// `selected` (relative to the new text) is what the input method has selected in it.
    pub fn replace_and_mark(
        &mut self,
        range: Option<Range<usize>>,
        new: &str,
        selected: Option<Range<usize>>,
    ) {
        let range = self.clip(
            range
                .or_else(|| self.marked.clone())
                .unwrap_or_else(|| self.selection()),
        );
        self.text.replace_range(range.clone(), new);
        self.marked = (!new.is_empty()).then(|| range.start..range.start + new.len());
        match selected {
            Some(selected) => self.select(range.start + selected.start..range.start + selected.end),
            None => self.move_to(range.start + new.len(), false),
        }
    }

    pub fn previous(&self, offset: usize) -> usize {
        self.text[..self.floor(offset)]
            .char_indices()
            .next_back()
            .map_or(0, |(at, _)| at)
    }

    pub fn next(&self, offset: usize) -> usize {
        let offset = self.floor(offset);
        self.text[offset..]
            .chars()
            .next()
            .map_or(self.text.len(), |ch| offset + ch.len_utf8())
    }

    /// The start of the word before `offset`.
    pub fn word_before(&self, offset: usize) -> usize {
        let offset = self.floor(offset);
        let mut chars = self.text[..offset].char_indices().rev().peekable();
        while chars
            .next_if(|(_, ch)| class(*ch) == Class::Space)
            .is_some()
        {}
        let Some(kind) = chars.peek().map(|(_, ch)| class(*ch)) else {
            return 0;
        };
        chars
            .find(|(_, ch)| class(*ch) != kind)
            .map_or(0, |(at, ch)| at + ch.len_utf8())
    }

    /// The end of the word after `offset`.
    pub fn word_after(&self, offset: usize) -> usize {
        let offset = self.floor(offset);
        let mut chars = self.text[offset..].char_indices().peekable();
        while chars
            .next_if(|(_, ch)| class(*ch) == Class::Space)
            .is_some()
        {}
        let Some(kind) = chars.peek().map(|(_, ch)| class(*ch)) else {
            return self.text.len();
        };
        chars
            .find(|(_, ch)| class(*ch) != kind)
            .map_or(self.text.len(), |(at, _)| offset + at)
    }

    /// The word around `offset`, for a double click.
    pub fn word_at(&self, offset: usize) -> Range<usize> {
        let offset = self.floor(offset);
        let Some(kind) = self.text[offset..]
            .chars()
            .next()
            .or_else(|| self.text[..offset].chars().next_back())
            .map(class)
        else {
            return 0..0;
        };
        let start = self.text[..offset]
            .char_indices()
            .rev()
            .take_while(|(_, ch)| class(*ch) == kind)
            .last()
            .map_or(offset, |(at, _)| at);
        let end = self.text[offset..]
            .char_indices()
            .find(|(_, ch)| class(*ch) != kind)
            .map_or(self.text.len(), |(at, _)| offset + at);
        start..end
    }

    /// The line (between line breaks) `offset` is on.
    pub fn line_at(&self, offset: usize) -> Range<usize> {
        let offset = self.floor(offset);
        let start = self.text[..offset].rfind('\n').map_or(0, |at| at + 1);
        let end = self.text[offset..]
            .find('\n')
            .map_or(self.text.len(), |at| offset + at);
        start..end
    }

    /// Delete the selection, or else from the cursor to `to` (Backspace, Delete and their
    /// word and line forms). Returns whether anything went.
    pub fn delete_to(&mut self, to: usize) -> bool {
        let range = if self.selection().is_empty() {
            let to = self.floor(to);
            self.head.min(to)..self.head.max(to)
        } else {
            self.selection()
        };
        let changed = !range.is_empty();
        self.replace(Some(range), "");
        changed
    }

    // Input methods count in UTF-16 code units.

    pub fn to_utf16(&self, offset: usize) -> usize {
        self.text[..self.floor(offset)].encode_utf16().count()
    }

    pub fn bytes_of_utf16(&self, offset: usize) -> usize {
        let mut units = 0;
        for (at, ch) in self.text.char_indices() {
            if units >= offset {
                return at;
            }
            units += ch.len_utf16();
        }
        self.text.len()
    }

    pub fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.to_utf16(range.start)..self.to_utf16(range.end)
    }

    pub fn bytes_of_utf16_range(&self, range: &Range<usize>) -> Range<usize> {
        self.bytes_of_utf16(range.start)..self.bytes_of_utf16(range.end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(text: &str) -> Model {
        let mut m = Model::default();
        m.set_text(text.into());
        m
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut m = model("hello world");
        m.select(0..5);
        assert_eq!(m.selected_text(), "hello");
        m.replace(None, "bye");
        assert_eq!((m.text(), m.selection()), ("bye world", 3..3));
        m.replace(Some(4..9), "now");
        assert_eq!((m.text(), m.head()), ("bye now", 7));
        // A range that ends inside a character is pulled back, never split.
        let mut m = model("añb");
        m.replace(Some(0..2), "x");
        assert_eq!(m.text(), "xñb");
    }

    #[test]
    fn moves_and_extends() {
        let mut m = model("añ b_c  d.");
        m.move_to(0, false);
        m.move_to(m.next(m.next(0)), true);
        assert_eq!(m.selection(), 0..3);
        assert_eq!(m.previous(3), 1);
        assert_eq!(m.word_after(0), 3);
        assert_eq!(m.word_after(3), 7);
        assert_eq!(m.word_after(7), 10);
        assert_eq!(m.word_after(10), 11);
        assert_eq!(m.word_before(11), 10);
        assert_eq!(m.word_before(9), 4);
        assert_eq!(m.word_before(4), 0);
        assert_eq!(m.word_at(5), 4..7);
        assert_eq!(m.word_at(11), 10..11);
        assert_eq!(model("").word_at(0), 0..0);
        let m = model("one\ntwo\n");
        assert_eq!(m.line_at(5), 4..7);
        assert_eq!(m.line_at(8), 8..8);
    }

    #[test]
    fn deletes_the_selection_first() {
        let mut m = model("one two");
        m.move_to(7, false);
        assert!(m.delete_to(m.word_before(7)));
        assert_eq!(m.text(), "one ");
        m.select(0..2);
        assert!(m.delete_to(4));
        assert_eq!((m.text(), m.head()), ("e ", 0));
        assert!(!m.delete_to(0));
    }

    #[test]
    fn composes_with_an_input_method() {
        let mut m = model("ab");
        m.move_to(1, false);
        m.replace_and_mark(None, "か", Some(3..3));
        assert_eq!((m.text(), m.marked(), m.head()), ("aかb", Some(1..4), 4));
        // The next step of the composition replaces what is marked.
        m.replace_and_mark(None, "かな", None);
        assert_eq!((m.text(), m.marked()), ("aかなb", Some(1..7)));
        m.replace(None, "仮名");
        assert_eq!((m.text(), m.marked(), m.head()), ("a仮名b", None, 7));
        m.replace_and_mark(None, "", None);
        assert_eq!(m.marked(), None);
    }

    #[test]
    fn counts_in_utf16_for_input_methods() {
        let m = model("a😀b");
        assert_eq!(m.to_utf16(5), 3);
        assert_eq!(m.bytes_of_utf16(3), 5);
        assert_eq!(m.bytes_of_utf16(2), 5, "inside the pair: the next boundary");
        assert_eq!(m.range_to_utf16(&(1..6)), 1..4);
        assert_eq!(m.bytes_of_utf16_range(&(0..9)), 0..6);
    }
}
