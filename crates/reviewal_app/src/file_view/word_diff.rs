//! Word-level diff inside a changed hunk: which parts of a line actually changed.
//!
//! Only for small hunks that replace lines one for one (the same number removed as added, at
//! most [`MAX_LINES`]); anything larger reads better as whole lines.

use std::ops::Range;

const MAX_LINES: usize = 5;
/// Lines with more tokens than this are left as whole-line changes (the comparison is O(n·m)).
const MAX_TOKENS: usize = 400;

/// Changed byte ranges per line, for the removed lines and for the lines that replaced them.
pub(super) type LineMarks = Vec<Marks>;
type Marks = Vec<Range<usize>>;

/// Words, runs of whitespace, and single punctuation characters, as byte ranges of `line`.
fn tokens(line: &str) -> Vec<Range<usize>> {
    #[derive(PartialEq, Clone, Copy)]
    enum Kind {
        Word,
        Space,
        Other,
    }
    let kind = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            Kind::Word
        } else if c.is_whitespace() {
            Kind::Space
        } else {
            Kind::Other
        }
    };
    let mut out: Vec<Range<usize>> = Vec::new();
    let mut last = None;
    for (at, c) in line.char_indices() {
        let k = kind(c);
        match out.last_mut() {
            Some(range) if last == Some(k) && k != Kind::Other => range.end = at + c.len_utf8(),
            _ => out.push(at..at + c.len_utf8()),
        }
        last = Some(k);
    }
    out
}

/// The tokens of `old` and `new` that are not part of their longest common subsequence,
/// merged into ranges. `None` when the lines share nothing but whitespace, or are too long.
fn line_marks(old: &str, new: &str) -> Option<(Marks, Marks)> {
    let (a, b) = (tokens(old), tokens(new));
    if a.len() > MAX_TOKENS || b.len() > MAX_TOKENS {
        return None;
    }
    let (n, m) = (a.len(), b.len());
    let same = |i: usize, j: usize| old[a[i].clone()] == new[b[j].clone()];
    // lcs(i, j): length of the longest common subsequence of a[i..] and b[j..].
    // One flat table, row by row.
    let width = m + 1;
    let mut table = vec![0u16; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            table[i * width + j] = if same(i, j) {
                table[(i + 1) * width + j + 1] + 1
            } else {
                table[(i + 1) * width + j].max(table[i * width + j + 1])
            };
        }
    }
    let lcs = |i: usize, j: usize| table[i * width + j];
    // Marks that only whitespace separates join, so an inserted `, word` reads as one change.
    let push = |marks: &mut Marks, line: &str, range: &Range<usize>| match marks.last_mut() {
        Some(last) if line[last.end..range.start].trim().is_empty() => last.end = range.end,
        _ => marks.push(range.clone()),
    };
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    let (mut i, mut j) = (0, 0);
    let mut common_text = false;
    while i < n || j < m {
        if i < n && j < m && same(i, j) {
            common_text |= !old[a[i].clone()].trim().is_empty();
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs(i, j + 1) >= lcs(i + 1, j)) {
            push(&mut added, new, &b[j]);
            j += 1;
        } else {
            push(&mut removed, old, &a[i]);
            i += 1;
        }
    }
    common_text.then_some((removed, added))
}

/// Marks for a hunk that replaces `old` with `new`, or `None` when it is not a small
/// one-for-one replacement.
pub(super) fn hunk_marks(old: &[String], new: &[String]) -> Option<(LineMarks, LineMarks)> {
    if old.is_empty() || old.len() != new.len() || old.len() > MAX_LINES {
        return None;
    }
    let (mut removed, mut added) = (Vec::new(), Vec::new());
    for (o, n) in old.iter().zip(new) {
        let (r, a) = line_marks(o, n).unwrap_or_default();
        removed.push(r);
        added.push(a);
    }
    Some((removed, added))
}

/// `under` and `over` as one sorted, non-overlapping list: where they overlap, `over` wins.
pub(super) fn overlay<T: Clone>(
    under: Vec<(Range<usize>, T)>,
    over: Vec<(Range<usize>, T)>,
) -> Vec<(Range<usize>, T)> {
    if over.is_empty() {
        return under;
    }
    let mut out = Vec::with_capacity(under.len() + over.len());
    for (range, value) in under {
        let mut start = range.start;
        for (top, _) in &over {
            if top.end <= start || top.start >= range.end {
                continue;
            }
            if top.start > start {
                out.push((start..top.start, value.clone()));
            }
            start = start.max(top.end);
        }
        if start < range.end {
            out.push((start..range.end, value));
        }
    }
    out.extend(over);
    out.sort_by_key(|(range, _)| range.start);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn texts<'a>(line: &'a str, marks: &[Range<usize>]) -> Vec<&'a str> {
        marks.iter().map(|r| &line[r.clone()]).collect()
    }

    #[test]
    fn marks_only_what_changed() {
        let (old, new) = ("  timeout: 30_000, // ms", "  timeout: 45_000, // ms");
        let (removed, added) = line_marks(old, new).unwrap();
        assert_eq!(texts(old, &removed), ["30_000"]);
        assert_eq!(texts(new, &added), ["45_000"]);

        let (old, new) = ("let naïve = a.b(c);", "let naïve = a.b(c, d)?;");
        let (removed, added) = line_marks(old, new).unwrap();
        assert!(removed.is_empty());
        assert_eq!(texts(new, &added), [", d", "?"]);

        let (old, new) = ("import { a } from \"x\";", "import { a, b } from \"x\";");
        let (_, added) = line_marks(old, new).unwrap();
        assert_eq!(added.len(), 1, "one mark, not two with a gap: {added:?}");
    }

    #[test]
    fn unrelated_lines_and_big_hunks_stay_whole() {
        assert!(line_marks("foo bar", "baz qux").is_none());
        let one = |s: &str| vec![s.to_string()];
        assert!(hunk_marks(&one("a b"), &[]).is_none());
        assert!(hunk_marks(&[], &one("a b")).is_none());
        let six = vec!["x = 1".to_string(); 6];
        assert!(hunk_marks(&six, &six).is_none());
        let (removed, added) = hunk_marks(&one("x = 1"), &one("x = 2")).unwrap();
        assert_eq!((removed, added), (vec![vec![4..5]], vec![vec![4..5]]));
    }

    #[test]
    fn overlay_cuts_the_lower_marks() {
        let merged = overlay(
            vec![(0..10, 'u'), (12..14, 'u')],
            vec![(2..4, 'o'), (9..13, 'o')],
        );
        assert_eq!(
            merged,
            vec![
                (0..2, 'u'),
                (2..4, 'o'),
                (4..9, 'u'),
                (9..13, 'o'),
                (13..14, 'u')
            ]
        );
        assert_eq!(overlay(vec![(1..2, 'u')], Vec::new()), vec![(1..2, 'u')]);
    }
}
