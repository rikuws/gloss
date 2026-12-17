//! Content-based anchors: a port of `cli/src/anchor.ts`. Results must match the TypeScript reference
//! exactly (see `tests/vectors.rs`), so string lengths, columns and bigrams are measured in UTF-16
//! code units like JavaScript, and iteration orders that break ties are preserved.

use crate::redact::{redact, redact_lines};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};

/// How many lines above and below the anchored lines a snapshot keeps.
pub const CONTEXT: usize = 3;
/// The lowest similarity (0 to 1) at which changed lines still count as the anchored ones.
pub const FUZZY_THRESHOLD: f64 = 0.7;
const NEIGHBORHOOD: i64 = 40;
const MAX_HITS_PER_LINE: usize = 200;

/// Which side of a diff an anchor points at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    /// The file as it was at the start of the range (removed lines live here).
    Old,
    /// The file as it is at the end of the range, or in the working tree.
    New,
}

/// The anchored lines and their surroundings as they were when the anchor was made, redacted.
/// This is what lets an anchor be found again after the file changes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AnchorSnapshot {
    pub lines: Vec<String>,
    pub before: Vec<String>,
    pub after: Vec<String>,
    pub hash: String,
}

/// Where a note, highlight or walkthrough step points: lines (and optionally columns) of a file
/// at a revision, with a snapshot of their content. Lines and columns are 1-based.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Anchor {
    pub path: String,
    pub side: Side,
    pub rev: String,
    pub start_line: u32,
    pub end_line: u32,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub start_col: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub end_col: Option<u32>,
    pub snapshot: AnchorSnapshot,
}

/// How [`resolve_anchor`] found the lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Method {
    /// Unchanged, at the line numbers the anchor recorded.
    Exact,
    /// Unchanged, but at other line numbers.
    Moved,
    /// Edited: the closest lines above [`FUZZY_THRESHOLD`].
    Fuzzy,
}

/// Where an anchor's lines are in the current text, and how sure that is (`confidence`, 0 to 1).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Resolved {
    pub start_line: u32,
    pub end_line: u32,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub start_col: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub end_col: Option<u32>,
    pub confidence: f64,
    pub method: Method,
}

/// Length in UTF-16 code units, like JavaScript's `String.prototype.length`.
pub fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// JavaScript `\s` (WhiteSpace + LineTerminator).
fn is_js_space(c: char) -> bool {
    matches!(
        c,
        '\t' | '\n' | '\u{0B}' | '\u{0C}' | '\r' | ' ' | '\u{A0}' | '\u{1680}' | '\u{2000}'
            ..='\u{200A}'
                | '\u{2028}'
                | '\u{2029}'
                | '\u{202F}'
                | '\u{205F}'
                | '\u{3000}'
                | '\u{FEFF}'
    )
}

/// `text.split(/\r?\n/)` minus a trailing empty element.
pub fn split_lines(text: &str) -> Vec<String> {
    if text.is_empty() {
        return Vec::new();
    }
    let pieces: Vec<&str> = text.split('\n').collect();
    let last = pieces.len() - 1;
    let mut out: Vec<String> = pieces
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if i < last {
                p.strip_suffix('\r').unwrap_or(p).to_string()
            } else {
                p.to_string()
            }
        })
        .collect();
    if out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    out
}

/// Whitespace-insensitive, redacted comparison key (TS `normalize`).
pub fn normalize(line: &str) -> String {
    let r = redact(line);
    let mut out = String::with_capacity(r.len());
    let mut in_space = false;
    for c in r.chars() {
        if is_js_space(c) {
            if !in_space {
                out.push(' ');
                in_space = true;
            }
        } else {
            out.push(c);
            in_space = false;
        }
    }
    out.trim_matches(is_js_space).to_string()
}

/// The hash stored in a snapshot: the first 16 hex digits of SHA-256 over the normalised
/// context and lines.
pub fn snapshot_hash(before: &[String], lines: &[String], after: &[String]) -> String {
    let mut h = Sha256::new();
    let sep = "\u{0}".to_string();
    for l in before
        .iter()
        .chain(std::iter::once(&sep))
        .chain(lines)
        .chain(std::iter::once(&sep))
        .chain(after)
    {
        h.update(normalize(l).as_bytes());
        h.update(b"\n");
    }
    let hex: String = h.finalize().iter().map(|b| format!("{b:02x}")).collect();
    hex[..16].to_string()
}

/// Snapshot lines `start_line..=end_line` (1-based) of a file, with [`CONTEXT`] lines either
/// side. The whole file is redacted first. Fails when the range is outside the file.
pub fn make_snapshot(
    file_lines: &[String],
    start_line: u32,
    end_line: u32,
) -> anyhow::Result<AnchorSnapshot> {
    let (s, e) = (start_line as usize, end_line as usize);
    anyhow::ensure!(
        s >= 1 && e >= s && e <= file_lines.len(),
        "line range {s}-{e} outside file (1-{})",
        file_lines.len()
    );
    // Redact the file as a whole first: a private key spans lines, and its inner lines carry
    // no marker of their own.
    let safe = redact_lines(file_lines);
    let lines = safe[s - 1..e].to_vec();
    let before = safe[(s - 1).saturating_sub(CONTEXT)..s - 1].to_vec();
    let after = safe[e..(e + CONTEXT).min(safe.len())].to_vec();
    let hash = snapshot_hash(&before, &lines, &after);
    Ok(AnchorSnapshot {
        lines,
        before,
        after,
        hash,
    })
}

/// Build an anchor against `file_text` (the content at `rev`).
pub fn make_anchor(
    path: &str,
    side: Side,
    rev: &str,
    start_line: u32,
    end_line: Option<u32>,
    cols: (Option<u32>, Option<u32>),
    file_text: &str,
) -> anyhow::Result<Anchor> {
    let end_line = end_line.unwrap_or(start_line);
    let snapshot = make_snapshot(&split_lines(file_text), start_line, end_line)?;
    Ok(Anchor {
        path: path.into(),
        side,
        rev: rev.into(),
        start_line,
        end_line,
        start_col: cols.0,
        end_col: cols.1,
        snapshot,
    })
}

// ------------------------------------------------------------------ similarity

fn profile(line: &str) -> Vec<u32> {
    let u: Vec<u16> = line.encode_utf16().collect();
    let mut p: Vec<u32> = u
        .windows(2)
        .map(|w| ((w[0] as u32) << 16) | w[1] as u32)
        .collect();
    p.sort_unstable();
    p
}

/// Bigram (multiset) Dice coefficient over UTF-16 code units, like the TS reference.
pub fn line_similarity(a: &str, b: &str) -> f64 {
    if a == b {
        return 1.0;
    }
    if js_len(a) < 2 || js_len(b) < 2 {
        return 0.0;
    }
    let (x, y) = (profile(a), profile(b));
    let (mut i, mut j, mut hits) = (0, 0, 0usize);
    while i < x.len() && j < y.len() {
        if x[i] == y[j] {
            hits += 1;
            i += 1;
            j += 1;
        } else if x[i] < y[j] {
            i += 1;
        } else {
            j += 1;
        }
    }
    (2 * hits) as f64 / (x.len() + y.len()) as f64
}

/// Lines like "", "}", ");" carry no identity.
pub fn informative(norm_line: &str) -> bool {
    js_len(norm_line) >= 3 && norm_line.bytes().any(|b| b.is_ascii_alphanumeric())
}

fn seq_similarity(want: &[String], have: &[String]) -> f64 {
    let idx: Vec<usize> = (0..want.len()).filter(|&i| informative(&want[i])).collect();
    let used: Vec<usize> = if idx.is_empty() {
        (0..want.len()).collect()
    } else {
        idx
    };
    if used.is_empty() {
        return 1.0;
    }
    let mut s = 0.0;
    for i in &used {
        s += line_similarity(&want[*i], have.get(*i).map(String::as_str).unwrap_or(""));
    }
    s / used.len() as f64
}

fn side_score(want: &[String], have: &[String]) -> f64 {
    let w: Vec<&String> = want.iter().filter(|l| informative(l)).collect();
    if w.is_empty() {
        return 0.5;
    }
    let h: Vec<&String> = have.iter().filter(|l| informative(l)).collect();
    let mut s = 0.0;
    for line in &w {
        s += h
            .iter()
            .map(|x| line_similarity(line, x))
            .fold(0.0, f64::max);
    }
    s / w.len() as f64
}

fn context_score(
    snap_before: &[String],
    snap_after: &[String],
    norm: &[String],
    start: usize,
    len: usize,
) -> f64 {
    let before = &norm[start.saturating_sub(snap_before.len())..start];
    let after =
        &norm[(start + len).min(norm.len())..(start + len + snap_after.len()).min(norm.len())];
    (side_score(snap_before, before) + side_score(snap_after, after)) / 2.0
}

// ------------------------------------------------------------------ resolution

/// A file version prepared once and reused for every anchor resolved against it.
pub struct PreparedText {
    pub lines: Vec<String>,
    pub norm: Vec<String>,
    pub index: HashMap<String, Vec<usize>>,
}

impl PreparedText {
    /// Split `text` into lines and index their normalised forms.
    pub fn new(text: &str) -> Self {
        let lines = split_lines(text);
        // Compared as the snapshot was stored: with multi-line private keys redacted whole.
        let norm: Vec<String> = redact_lines(&lines).iter().map(|l| normalize(l)).collect();
        let mut index: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, l) in norm.iter().enumerate() {
            index.entry(l.clone()).or_default().push(i);
        }
        Self { lines, norm, index }
    }
}

fn with_cols(
    anchor: &Anchor,
    start: usize,
    len: usize,
    confidence: f64,
    method: Method,
    lines: &[String],
) -> Resolved {
    let line_len = |n: usize| lines.get(n).map(|l| js_len(l)).unwrap_or(0) as u32;
    Resolved {
        start_line: (start + 1) as u32,
        end_line: (start + len) as u32,
        start_col: anchor.start_col.map(|c| c.min(line_len(start) + 1)),
        end_col: anchor.end_col.map(|c| c.min(line_len(start + len - 1) + 1)),
        confidence,
        method,
    }
}

fn add_hits(
    index: &HashMap<String, Vec<usize>>,
    line: &str,
    offset: i64,
    starts: &mut Vec<i64>,
    seen: &mut HashSet<i64>,
) {
    if !informative(line) {
        return;
    }
    if let Some(hits) = index.get(line) {
        if hits.len() <= MAX_HITS_PER_LINE {
            for &p in hits {
                let s = p as i64 - offset;
                if seen.insert(s) {
                    starts.push(s);
                }
            }
        }
    }
}

/// Locate `anchor` in a prepared file version. `None` means orphaned (outdated).
pub fn resolve_anchor(anchor: &Anchor, text: &PreparedText) -> Option<Resolved> {
    let (lines, norm, index) = (&text.lines, &text.norm, &text.index);
    let want: Vec<String> = anchor.snapshot.lines.iter().map(|l| normalize(l)).collect();
    let len = want.len();
    if len == 0 || len > norm.len() {
        return None;
    }
    let orig = anchor.start_line as i64 - 1;
    let max_start = (norm.len() - len) as i64;
    let matches_at = |s: i64| -> bool {
        if s < 0 || s > max_start {
            return false;
        }
        (0..len).all(|i| norm[s as usize + i] == want[i])
    };
    let before: Vec<String> = anchor
        .snapshot
        .before
        .iter()
        .map(|l| normalize(l))
        .collect();
    let after: Vec<String> = anchor.snapshot.after.iter().map(|l| normalize(l)).collect();

    // 1. same position
    if matches_at(orig) {
        return Some(with_cols(
            anchor,
            orig as usize,
            len,
            1.0,
            Method::Exact,
            lines,
        ));
    }

    // 2. exact match elsewhere
    let candidates: Vec<i64> = index
        .get(&want[0])
        .map(|v| {
            v.iter()
                .map(|&p| p as i64)
                .filter(|&s| matches_at(s))
                .collect()
        })
        .unwrap_or_default();
    if let Some(&first) = candidates.first() {
        let (mut best, mut best_key) = (first, f64::NEG_INFINITY);
        for &s in &candidates {
            let key = context_score(&before, &after, norm, s as usize, len) * 1000.0
                - ((s - orig).abs() as f64) / 1000.0;
            if key > best_key {
                best_key = key;
                best = s;
            }
        }
        return Some(with_cols(
            anchor,
            best as usize,
            len,
            0.95,
            Method::Moved,
            lines,
        ));
    }

    // 3. fuzzy, over candidate starts in the same insertion order as the TS Set.
    let mut starts: Vec<i64> = Vec::new();
    let mut seen: HashSet<i64> = HashSet::new();
    for (i, l) in want.iter().enumerate() {
        add_hits(index, l, i as i64, &mut starts, &mut seen);
    }
    for (j, l) in before.iter().enumerate() {
        add_hits(
            index,
            l,
            j as i64 - before.len() as i64,
            &mut starts,
            &mut seen,
        );
    }
    for (m, l) in after.iter().enumerate() {
        add_hits(index, l, (len + m) as i64, &mut starts, &mut seen);
    }
    for d in -NEIGHBORHOOD..=NEIGHBORHOOD {
        if seen.insert(orig + d) {
            starts.push(orig + d);
        }
    }

    let (mut best, mut best_score) = (-1i64, 0.0f64);
    for s in starts {
        if s < 0 || s > max_start {
            continue;
        }
        let su = s as usize;
        let core = seq_similarity(&want, &norm[su..su + len]);
        if core < FUZZY_THRESHOLD {
            continue;
        }
        let ctx = context_score(&before, &after, norm, su, len);
        let score = 0.6 * core + 0.4 * ctx - f64::min(0.02, (s - orig).abs() as f64 / 50000.0);
        if score > best_score || (score == best_score && (s - orig).abs() < (best - orig).abs()) {
            best_score = score;
            best = s;
        }
    }
    if best >= 0 && best_score >= FUZZY_THRESHOLD {
        let confidence = (best_score * 100.0).round() / 100.0;
        return Some(with_cols(
            anchor,
            best as usize,
            len,
            confidence,
            Method::Fuzzy,
            lines,
        ));
    }
    None
}
