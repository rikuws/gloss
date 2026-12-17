//! The cursor and the selection of the file view, by character.
//!
//! Positions are (1-based line, byte offset into the line as displayed, tabs expanded). The
//! arithmetic lives here, away from the view, so it can be tested without a window.

use std::ops::Range;

/// A place in the file: 1-based line, and byte offset into the line as displayed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub line: u32,
    pub col: usize,
}

impl Pos {
    pub fn new(line: u32, col: usize) -> Self {
        Self { line, col }
    }
}

/// From `anchor` (where the selection began) to `head` (the cursor). Equal: just a cursor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Pos,
    pub head: Pos,
}

impl Selection {
    pub fn caret(pos: Pos) -> Self {
        Self {
            anchor: pos,
            head: pos,
        }
    }

    pub fn start(&self) -> Pos {
        self.anchor.min(self.head)
    }

    pub fn end(&self) -> Pos {
        self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }

    /// The lines the selection is about (inclusive). A selection that ends at the very start
    /// of a line does not count that line: nothing on it is selected.
    pub fn lines(&self) -> (u32, u32) {
        let (start, end) = (self.start(), self.end());
        if end.line > start.line && end.col == 0 {
            (start.line, end.line - 1)
        } else {
            (start.line, end.line)
        }
    }

    /// What is selected on `line`, whose displayed text is `len` bytes long: the byte range,
    /// and whether the selection carries on past the end of the line.
    pub fn on_line(&self, line: u32, len: usize) -> Option<(Range<usize>, bool)> {
        let (start, end) = (self.start(), self.end());
        if self.is_empty() || line < start.line || line > end.line {
            return None;
        }
        let from = if line == start.line {
            start.col.min(len)
        } else {
            0
        };
        let to = if line == end.line {
            end.col.min(len)
        } else {
            len
        };
        Some((from..to.max(from), line < end.line))
    }
}

fn line(lines: &[String], n: u32) -> &str {
    (n as usize)
        .checked_sub(1)
        .and_then(|ix| lines.get(ix))
        .map(String::as_str)
        .unwrap_or("")
}

/// `col` pulled back to a character boundary inside `text`.
fn floor(text: &str, col: usize) -> usize {
    let mut col = col.min(text.len());
    while !text.is_char_boundary(col) {
        col -= 1;
    }
    col
}

/// A position that exists in `lines`: a line of the file, a character boundary on it.
pub fn clamp(pos: Pos, lines: &[String]) -> Pos {
    let n = pos.line.clamp(1, (lines.len() as u32).max(1));
    Pos::new(n, floor(line(lines, n), pos.col))
}

pub fn left(pos: Pos, lines: &[String]) -> Pos {
    let text = line(lines, pos.line);
    match text[..floor(text, pos.col)].chars().next_back() {
        Some(ch) => Pos::new(pos.line, floor(text, pos.col) - ch.len_utf8()),
        None if pos.line > 1 => Pos::new(pos.line - 1, line(lines, pos.line - 1).len()),
        None => pos,
    }
}

pub fn right(pos: Pos, lines: &[String]) -> Pos {
    let text = line(lines, pos.line);
    match text[floor(text, pos.col)..].chars().next() {
        Some(ch) => Pos::new(pos.line, floor(text, pos.col) + ch.len_utf8()),
        None if (pos.line as usize) < lines.len() => Pos::new(pos.line + 1, 0),
        None => pos,
    }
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

/// The start of the word before the cursor (⌥←).
pub fn word_left(pos: Pos, lines: &[String]) -> Pos {
    let text = line(lines, pos.line);
    let col = floor(text, pos.col);
    if col == 0 {
        return left(pos, lines);
    }
    let mut chars = text[..col].char_indices().rev().peekable();
    while chars
        .next_if(|(_, ch)| class(*ch) == Class::Space)
        .is_some()
    {}
    let Some(kind) = chars.peek().map(|(_, ch)| class(*ch)) else {
        return Pos::new(pos.line, 0);
    };
    let mut start = 0;
    for (at, ch) in chars {
        if class(ch) != kind {
            start = at + ch.len_utf8();
            break;
        }
    }
    Pos::new(pos.line, start)
}

/// The end of the word after the cursor (⌥→).
pub fn word_right(pos: Pos, lines: &[String]) -> Pos {
    let text = line(lines, pos.line);
    let col = floor(text, pos.col);
    if col == text.len() {
        return right(pos, lines);
    }
    let mut chars = text[col..].char_indices().peekable();
    while chars
        .next_if(|(_, ch)| class(*ch) == Class::Space)
        .is_some()
    {}
    let Some(kind) = chars.peek().map(|(_, ch)| class(*ch)) else {
        return Pos::new(pos.line, text.len());
    };
    let mut end = text.len();
    for (at, ch) in chars {
        if class(ch) != kind {
            end = col + at;
            break;
        }
    }
    Pos::new(pos.line, end)
}

/// Home: the first character that is not indentation, or column 0 when already there.
pub fn line_start(pos: Pos, lines: &[String]) -> Pos {
    let text = line(lines, pos.line);
    let indent = text.len() - text.trim_start().len();
    Pos::new(pos.line, if pos.col == indent { 0 } else { indent })
}

pub fn line_end(pos: Pos, lines: &[String]) -> Pos {
    Pos::new(pos.line, line(lines, pos.line).len())
}

/// The column of `pos` counted in characters: what Up and Down try to keep.
pub fn column(pos: Pos, lines: &[String]) -> usize {
    let text = line(lines, pos.line);
    text[..floor(text, pos.col)].chars().count()
}

/// `delta` lines up or down, at character column `goal` or the end of a shorter line. Past
/// the first or last line the cursor goes to the start or the end of the file.
pub fn vertical(pos: Pos, delta: i32, goal: usize, lines: &[String]) -> Pos {
    let last = (lines.len() as i64).max(1);
    let target = pos.line as i64 + delta as i64;
    if target < 1 {
        return Pos::new(1, 0);
    }
    if target > last {
        return Pos::new(last as u32, line(lines, last as u32).len());
    }
    let text = line(lines, target as u32);
    let col = text
        .char_indices()
        .nth(goal)
        .map(|(at, _)| at)
        .unwrap_or(text.len());
    Pos::new(target as u32, col)
}

/// The word (or run of spaces, or of punctuation) around `col`, for a double click.
pub fn word_at(text: &str, col: usize) -> Range<usize> {
    let col = floor(text, col);
    // At the end of the line: take what is before the cursor.
    let kind = match (text[col..].chars().next(), text[..col].chars().next_back()) {
        (Some(next), _) => class(next),
        (None, Some(before)) => class(before),
        (None, None) => return 0..0,
    };
    let start = text[..col]
        .char_indices()
        .rev()
        .take_while(|(_, ch)| class(*ch) == kind)
        .last()
        .map(|(at, _)| at)
        .unwrap_or(col);
    let end = text[col..]
        .char_indices()
        .find(|(_, ch)| class(*ch) != kind)
        .map(|(at, _)| col + at)
        .unwrap_or(text.len());
    start..end
}

/// The byte offset in `original` (tabs intact) that is shown at byte offset `col` of its
/// tab-expanded form. A position inside a tab's blank run maps to the tab itself.
pub fn original_col(original: &str, col: usize, tab: usize) -> usize {
    let (mut shown, mut column) = (0, 0);
    for (at, ch) in original.char_indices() {
        let (bytes, width) = if ch == '\t' {
            let width = tab - column % tab;
            (width, width)
        } else {
            (ch.len_utf8(), 1)
        };
        if col < shown + bytes {
            return at;
        }
        shown += bytes;
        column += width;
    }
    original.len()
}

/// The selected text, taken from the file's own lines (`original`, tabs intact, no line
/// ends). An empty selection copies its whole line.
pub fn text(selection: &Selection, original: &[&str], tab: usize) -> String {
    let (start, end) = (selection.start(), selection.end());
    let at = |n: u32| {
        (n as usize)
            .checked_sub(1)
            .and_then(|ix| original.get(ix))
            .copied()
            .unwrap_or("")
    };
    if selection.is_empty() {
        return at(start.line).to_string();
    }
    let mut out = String::new();
    for n in start.line..=end.line {
        let source = at(n);
        let from = if n == start.line {
            original_col(source, start.col, tab)
        } else {
            0
        };
        let to = if n == end.line {
            original_col(source, end.col, tab)
        } else {
            source.len()
        };
        out.push_str(source.get(from..to.max(from)).unwrap_or(""));
        if n < end.line {
            out.push('\n');
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines() -> Vec<String> {
        ["fn añb(x: u32) {", "    let y = x_1 + 2;", "", "}"]
            .map(String::from)
            .to_vec()
    }

    #[test]
    fn moves_by_character_across_lines() {
        let l = lines();
        assert_eq!(left(Pos::new(1, 0), &l), Pos::new(1, 0));
        assert_eq!(left(Pos::new(2, 0), &l), Pos::new(1, l[0].len()));
        // ñ is two bytes: one step each way.
        assert_eq!(right(Pos::new(1, 4), &l), Pos::new(1, 6));
        assert_eq!(left(Pos::new(1, 6), &l), Pos::new(1, 4));
        assert_eq!(right(Pos::new(3, 0), &l), Pos::new(4, 0));
        assert_eq!(right(Pos::new(4, 1), &l), Pos::new(4, 1));
        // A position inside a character is pulled back first.
        assert_eq!(clamp(Pos::new(1, 5), &l), Pos::new(1, 4));
        assert_eq!(clamp(Pos::new(9, 9), &l), Pos::new(4, 1));
        assert_eq!(clamp(Pos::new(0, 3), &[]), Pos::new(1, 0));
    }

    #[test]
    fn moves_by_word_and_line() {
        let l = lines();
        assert_eq!(word_right(Pos::new(2, 0), &l), Pos::new(2, 7));
        assert_eq!(word_right(Pos::new(2, 7), &l), Pos::new(2, 9));
        assert_eq!(word_right(Pos::new(2, 11), &l), Pos::new(2, 15));
        assert_eq!(word_right(Pos::new(2, 19), &l), Pos::new(2, 20));
        assert_eq!(word_right(Pos::new(2, 20), &l), Pos::new(3, 0));
        assert_eq!(word_left(Pos::new(2, 15), &l), Pos::new(2, 12));
        assert_eq!(word_left(Pos::new(2, 4), &l), Pos::new(2, 0));
        assert_eq!(word_left(Pos::new(2, 0), &l), Pos::new(1, l[0].len()));
        assert_eq!(line_start(Pos::new(2, 9), &l), Pos::new(2, 4));
        assert_eq!(line_start(Pos::new(2, 4), &l), Pos::new(2, 0));
        assert_eq!(line_end(Pos::new(2, 0), &l), Pos::new(2, 20));
    }

    #[test]
    fn keeps_the_column_going_up_and_down() {
        let l = lines();
        let from = Pos::new(2, 10);
        let goal = column(from, &l);
        assert_eq!(vertical(from, 1, goal, &l), Pos::new(3, 0));
        assert_eq!(vertical(Pos::new(3, 0), 1, goal, &l), Pos::new(4, 1));
        // Column 10 on line 1 is past the two-byte ñ.
        assert_eq!(vertical(from, -1, goal, &l), Pos::new(1, 11));
        assert_eq!(vertical(from, -5, goal, &l), Pos::new(1, 0));
        assert_eq!(vertical(from, 9, goal, &l), Pos::new(4, 1));
    }

    #[test]
    fn picks_the_word_under_a_double_click() {
        let text = "let y = x_1 + 2;";
        assert_eq!(word_at(text, 9), 8..11);
        assert_eq!(word_at(text, 8), 8..11);
        assert_eq!(word_at(text, 11), 11..12);
        assert_eq!(word_at(text, 12), 12..13);
        assert_eq!(word_at(text, 16), 15..16);
        assert_eq!(word_at(text, 3), 3..4);
        assert_eq!(word_at("", 0), 0..0);
    }

    #[test]
    fn says_what_is_selected_on_each_line() {
        let s = Selection {
            anchor: Pos::new(3, 0),
            head: Pos::new(1, 3),
        };
        assert_eq!(s.start(), Pos::new(1, 3));
        assert_eq!(s.lines(), (1, 2), "nothing on line 3 is selected");
        assert_eq!(s.on_line(1, 16), Some((3..16, true)));
        assert_eq!(s.on_line(2, 19), Some((0..19, true)));
        assert_eq!(s.on_line(3, 0), Some((0..0, false)));
        assert_eq!(s.on_line(4, 1), None);
        assert_eq!(Selection::caret(Pos::new(2, 2)).on_line(2, 19), None);
        assert_eq!(Selection::caret(Pos::new(2, 0)).lines(), (2, 2));
    }

    #[test]
    fn copies_the_files_own_text() {
        // Shown as "    a   b" (tabs to 4): the copy has the tabs back.
        let original = ["\ta\tb", "second"];
        assert_eq!(original_col(original[0], 0, 4), 0);
        assert_eq!(original_col(original[0], 2, 4), 0, "inside the tab");
        assert_eq!(original_col(original[0], 4, 4), 1);
        assert_eq!(original_col(original[0], 5, 4), 2);
        assert_eq!(original_col(original[0], 8, 4), 3);
        assert_eq!(original_col(original[0], 99, 4), 4);
        let select = |a: (u32, usize), b: (u32, usize)| Selection {
            anchor: Pos::new(a.0, a.1),
            head: Pos::new(b.0, b.1),
        };
        assert_eq!(text(&select((1, 4), (1, 9)), &original, 4), "a\tb");
        assert_eq!(text(&select((2, 3), (1, 8)), &original, 4), "b\nsec");
        assert_eq!(text(&select((1, 0), (2, 0)), &original, 4), "\ta\tb\n");
        assert_eq!(
            text(&Selection::caret(Pos::new(2, 3)), &original, 4),
            "second"
        );
    }
}
