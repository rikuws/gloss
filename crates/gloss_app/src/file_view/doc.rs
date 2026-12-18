//! Loading a file for the view: its lines, their colours and its diff against the review base.

use super::*;

/// The file as loaded: its lines, their colours and its diff against the review base.
pub(super) struct Doc {
    /// Exact text on disk (anchors resolve against this).
    pub(super) text: String,
    /// Lines for display, tabs expanded.
    pub(super) lines: Vec<String>,
    pub(super) colors: Vec<LineColors>,
    pub(super) added: Vec<bool>,
    pub(super) hunks: Vec<Hunk>,
    /// Colours of the base version's lines (0-based old line numbers), for removed lines.
    pub(super) base_colors: Vec<LineColors>,
    /// Characters in the longest line shown (current or removed), for sideways scrolling.
    pub(super) widest: usize,
    /// Word-level changes of small one-for-one hunks: per hunk, per removed line.
    pub(super) word_removed: Vec<word_diff::LineMarks>,
    /// The same for the lines that replaced them, by 0-based line.
    pub(super) word_added: HashMap<usize, Vec<std::ops::Range<usize>>>,
    pub(super) exists: bool,
}

pub(crate) fn expand_tabs(line: &str) -> String {
    if !line.contains('\t') {
        return line.to_string();
    }
    let mut out = String::with_capacity(line.len() + 8);
    let mut column = 0usize;
    for ch in line.chars() {
        if ch == '\t' {
            let width = TAB_WIDTH - column % TAB_WIDTH;
            out.extend(std::iter::repeat_n(' ', width));
            column += width;
        } else {
            out.push(ch);
            column += 1;
        }
    }
    out
}

/// A file's (modified time, size): changes whenever the file is rewritten.
pub(super) type FileStamp = Option<(Option<SystemTime>, u64)>;

pub(super) fn file_stamp(path: &std::path::Path) -> FileStamp {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.modified().ok(), meta.len()))
}

/// Read `path` and everything the view shows about it. Slow (git, highlighting): call it off
/// the main thread.
pub(super) fn load(root: std::path::PathBuf, path: String, against: String, dark: bool) -> Doc {
    let on_disk = std::fs::read(root.join(&path)).ok();
    let exists = on_disk.is_some();
    let text = on_disk
        .map(|bytes| String::from_utf8_lossy(&bytes).to_string())
        .unwrap_or_default();
    // A file outside the folder (a library a definition led to) has nothing to compare with.
    let outside = std::path::Path::new(&path).is_absolute();
    let base = (!outside)
        .then(|| git::show(&root, &against, &path))
        .flatten();
    let hunks = if base.is_some() {
        git::file_hunks(&root, &against, &path)
    } else {
        Vec::new()
    };
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|l| expand_tabs(l.trim_end_matches('\r')))
        .collect();
    if text.ends_with('\n') || text.is_empty() {
        lines.pop(); // no phantom line after the final newline
    }
    let mut added = vec![base.is_none() && exists && !outside; lines.len()];
    for h in &hunks {
        for n in h.new_start..h.new_start + h.new_count {
            if let Some(flag) = (n as usize).checked_sub(1).and_then(|ix| added.get_mut(ix)) {
                *flag = true;
            }
        }
    }
    let colors = syntax::highlight(&path, &lines.join("\n"), dark);
    let base_colors = match &base {
        Some(base) if hunks.iter().any(|h| !h.removed.is_empty()) => {
            let base_lines: Vec<String> = base
                .split('\n')
                .map(|l| expand_tabs(l.trim_end_matches('\r')))
                .collect();
            syntax::highlight(&path, &base_lines.join("\n"), dark)
        }
        _ => Vec::new(),
    };
    let widest = lines
        .iter()
        .map(|l| l.chars().count())
        .chain(
            hunks
                .iter()
                .flat_map(|h| h.removed.iter().map(|l| expand_tabs(l).chars().count())),
        )
        .max()
        .unwrap_or(0);
    let mut word_removed = vec![Vec::new(); hunks.len()];
    let mut word_added = HashMap::new();
    for (ix, h) in hunks.iter().enumerate() {
        let old: Vec<String> = h.removed.iter().map(|l| expand_tabs(l)).collect();
        let Some(first) = (h.new_start as usize).checked_sub(1) else {
            continue;
        };
        let Some(new) = lines.get(first..first + h.new_count as usize) else {
            continue;
        };
        if let Some((removed, added)) = word_diff::hunk_marks(&old, new) {
            word_removed[ix] = removed;
            word_added.extend(
                added
                    .into_iter()
                    .enumerate()
                    .map(|(i, marks)| (first + i, marks)),
            );
        }
    }
    Doc {
        text,
        lines,
        colors,
        added,
        hunks,
        base_colors,
        widest,
        word_removed,
        word_added,
        exists,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_expand_to_four_column_stops() {
        assert_eq!(expand_tabs("\tx"), "    x");
        assert_eq!(expand_tabs("ab\tx"), "ab  x");
        assert_eq!(expand_tabs("no tabs"), "no tabs");
    }
}
