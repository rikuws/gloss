//! Find in project: every line of the repository's files that matches the query, with the
//! lines around it.
//!
//! The files are the ones git knows (tracked, or new and not ignored), read from the working
//! tree, narrowed by an optional path filter.

use crate::file_view::find::{matcher, FindOptions};
use std::ops::Range;
use std::path::Path;

/// Enough to choose from; more is a sign the query should be longer.
pub const MAX_HITS: usize = 400;
/// Larger files are generated or data, not something to review line by line.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MAX_SHOWN_CHARS: usize = 160;

/// One matching line.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub path: String,
    /// 1-based.
    pub line: u32,
    /// The line, without its indentation, cut to a readable length.
    pub text: String,
}

/// Lines shown above and below each hit.
const CONTEXT_LINES: usize = 2;

/// One line of an excerpt; `matches` are byte ranges of `text`, empty on a context line.
#[derive(Clone, Debug, PartialEq)]
pub struct ExcerptLine {
    pub text: String,
    pub matches: Vec<Range<usize>>,
}

/// A run of consecutive lines around one or more hits.
#[derive(Clone, Debug, PartialEq)]
pub struct Excerpt {
    /// 1-based line number of the first line.
    pub first_line: u32,
    pub lines: Vec<ExcerptLine>,
}

/// What the query found in one file.
#[derive(Clone, Debug, PartialEq)]
pub struct FileResult {
    pub path: String,
    /// Lines with at least one match.
    pub hits: usize,
    pub excerpts: Vec<Excerpt>,
}

/// Which files a search reads: comma-separated terms, `!term` to leave files out. A term
/// matches a path that contains it; `*` in a term stands for any run of characters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PathFilter {
    include: Vec<String>,
    exclude: Vec<String>,
}

impl PathFilter {
    pub fn parse(text: &str) -> Self {
        let mut filter = Self::default();
        for term in text.split(',').map(str::trim).filter(|t| !t.is_empty()) {
            match term.strip_prefix('!') {
                Some(term) if !term.trim().is_empty() => {
                    filter.exclude.push(term.trim().to_lowercase());
                }
                Some(_) => {}
                None => filter.include.push(term.to_lowercase()),
            }
        }
        filter
    }

    pub fn allows(&self, path: &str) -> bool {
        let path = path.to_lowercase();
        let matches = |term: &String| wildcard(term, &path);
        (self.include.is_empty() || self.include.iter().any(matches))
            && !self.exclude.iter().any(matches)
    }
}

/// Whether `path` contains `term`, where each `*` in `term` is any run of characters.
fn wildcard(term: &str, path: &str) -> bool {
    let mut rest = path;
    // Each piece in order; the first may sit anywhere, since a term is a "contains".
    for piece in term.split('*').filter(|piece| !piece.is_empty()) {
        match rest.find(piece) {
            Some(at) => rest = &rest[at + piece.len()..],
            None => return false,
        }
    }
    true
}

/// What `query` finds in `files` (paths relative to `root`), in file order, each hit with
/// the lines around it. Stops after `MAX_HITS` hit lines, or as soon as `cancelled` says the
/// answer is no longer wanted. The second value says whether it stopped at the limit.
pub fn search(
    root: &Path,
    files: &[String],
    query: &str,
    options: FindOptions,
    filter: &PathFilter,
    cancelled: &dyn Fn() -> bool,
) -> (Vec<FileResult>, bool) {
    let mut results = Vec::new();
    if query.trim().is_empty() {
        return (results, false);
    }
    // A pattern that does not parse (yet: it is being typed) finds nothing.
    let Ok(pattern) = matcher(query, options) else {
        return (results, false);
    };
    let mut hits = 0;
    for path in files.iter().filter(|path| filter.allows(path)) {
        if cancelled() {
            break;
        }
        let file = root.join(path);
        if std::fs::metadata(&file).map_or(true, |m| !m.is_file() || m.len() > MAX_FILE_BYTES) {
            continue;
        }
        let Ok(bytes) = std::fs::read(&file) else {
            continue;
        };
        // A NUL byte: not text.
        if bytes.contains(&0) {
            continue;
        }
        let text = String::from_utf8_lossy(&bytes);
        // At the limit the remaining files are still read, only to say "there is more" when
        // there is: the first hit line settles it.
        if hits >= MAX_HITS {
            if text
                .lines()
                .any(|line| pattern.find_iter(&shown(line)).any(|m| !m.is_empty()))
            {
                return (results, true);
            }
            continue;
        }
        let (excerpts, found, more) = excerpts(&text, &pattern, MAX_HITS - hits);
        if found > 0 {
            hits += found;
            results.push(FileResult {
                path: path.clone(),
                hits: found,
                excerpts,
            });
        }
        if more {
            return (results, true);
        }
    }
    (results, false)
}

/// A line as the results show it, which is also what is searched.
fn shown(line: &str) -> String {
    let line = crate::file_view::expand_tabs(line);
    // A minified line would be one endless row.
    match line.char_indices().nth(MAX_SHOWN_CHARS * 2) {
        Some((cut, _)) => line[..cut].to_string(),
        None => line,
    }
}

/// The hit lines of `text` (at most `limit`) with their context, merged where they touch,
/// how many there are, and whether the text has more hit lines than the limit let in.
fn excerpts(text: &str, pattern: &regex::Regex, limit: usize) -> (Vec<Excerpt>, usize, bool) {
    let lines: Vec<String> = text.lines().map(shown).collect();
    let mut found: Vec<(usize, Vec<Range<usize>>)> = Vec::new();
    let mut more = false;
    for (ix, line) in lines.iter().enumerate() {
        let matches: Vec<Range<usize>> = pattern
            .find_iter(line)
            .filter(|m| !m.is_empty())
            .map(|m| m.range())
            .collect();
        if !matches.is_empty() {
            if found.len() >= limit {
                more = true;
                break;
            }
            found.push((ix, matches));
        }
    }
    let mut out: Vec<Excerpt> = Vec::new();
    let mut end = 0; // one past the last line already in an excerpt
    for (ix, _) in &found {
        let from = ix.saturating_sub(CONTEXT_LINES);
        let to = (ix + CONTEXT_LINES + 1).min(lines.len());
        let context = |range: Range<usize>| {
            lines[range].iter().map(|text| ExcerptLine {
                text: text.clone(),
                matches: Vec::new(),
            })
        };
        match out.last_mut() {
            Some(last) if from <= end => last.lines.extend(context(end..to.max(end))),
            _ => out.push(Excerpt {
                first_line: from as u32 + 1,
                lines: context(from..to).collect(),
            }),
        }
        end = end.max(to);
    }
    for (ix, matches) in &found {
        let excerpt = out
            .iter_mut()
            .rfind(|e| e.first_line as usize - 1 <= *ix)
            .expect("every hit has an excerpt");
        excerpt.lines[ix + 1 - excerpt.first_line as usize].matches = matches.clone();
    }
    (out, found.len(), more)
}

/// The text of the given (path, 1-based line) places, for lists of places found elsewhere
/// (references, definitions). A place whose file or line cannot be read keeps an empty text.
pub fn lines(root: &Path, places: &[(String, u32)]) -> Vec<Hit> {
    let mut files: std::collections::HashMap<&str, Option<String>> =
        std::collections::HashMap::new();
    places
        .iter()
        .take(MAX_HITS)
        .map(|(path, line)| {
            let text = files
                .entry(path)
                .or_insert_with(|| {
                    let file = root.join(path);
                    let small = std::fs::metadata(&file).is_ok_and(|m| m.len() <= MAX_FILE_BYTES);
                    small
                        .then(|| std::fs::read(&file).ok())
                        .flatten()
                        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
                })
                .as_deref()
                .and_then(|text| text.lines().nth((*line as usize).checked_sub(1)?))
                .unwrap_or("");
            Hit {
                path: path.clone(),
                line: *line,
                text: text.trim().chars().take(MAX_SHOWN_CHARS).collect(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit_lines(text: &str, query: &str, options: FindOptions) -> Vec<u32> {
        let (found, _, _) = excerpts(text, &matcher(query, options).unwrap(), MAX_HITS);
        found
            .iter()
            .flat_map(|e| {
                e.lines
                    .iter()
                    .enumerate()
                    .filter(|(_, line)| !line.matches.is_empty())
                    .map(|(ix, _)| e.first_line + ix as u32)
            })
            .collect()
    }

    #[test]
    fn finds_lines_under_each_option() {
        let text = "const Mac = 1;\n  let mac = Mac;\nmachine\r\n";
        let plain = FindOptions::default();
        assert_eq!(hit_lines(text, "mac", plain), vec![1, 2, 3]);
        assert_eq!(hit_lines(text, "let mac", plain), vec![2]);
        let case = FindOptions {
            case_sensitive: true,
            ..plain
        };
        assert_eq!(hit_lines(text, "Mac", case), vec![1, 2]);
        let word = FindOptions {
            whole_word: true,
            ..plain
        };
        assert_eq!(hit_lines(text, "mac", word), vec![1, 2]);
        let regex = FindOptions {
            regex: true,
            ..plain
        };
        assert_eq!(hit_lines(text, "^mac", regex), vec![3]);
        assert!(
            hit_lines(text, "x*", regex).is_empty(),
            "empty matches do not count"
        );
    }

    #[test]
    fn excerpts_carry_context_and_merge_when_they_touch() {
        let text = (1..=20).map(|n| format!("line {n}\n")).collect::<String>();
        let plain = FindOptions::default();
        let (found, hits, more) = excerpts(&text, &matcher("line 5", plain).unwrap(), MAX_HITS);
        assert!(!more);
        assert_eq!(hits, 1);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].first_line, 3);
        assert_eq!(found[0].lines.len(), 5);
        assert_eq!(found[0].lines[2].matches, vec![0..6]);
        // Hits on 5 and 8 share a line of context; 15 stands alone.
        let (found, hits, _) = excerpts(
            &text,
            &matcher(
                "line (5|8|15)$",
                FindOptions {
                    regex: true,
                    ..plain
                },
            )
            .unwrap(),
            MAX_HITS,
        );
        assert_eq!(hits, 3);
        assert_eq!(
            found
                .iter()
                .map(|e| (e.first_line, e.lines.len()))
                .collect::<Vec<_>>(),
            vec![(3, 8), (13, 5)]
        );
        assert!(!found[0].lines[5].matches.is_empty(), "line 8 is a hit");
        // The limit counts hit lines.
        let (_, hits, more) = excerpts(&text, &matcher("line", plain).unwrap(), 4);
        assert_eq!((hits, more), (4, true));
        // Exactly as many as fit: nothing was left out.
        let lines = text.lines().count();
        let (_, hits, more) = excerpts(&text, &matcher("line", plain).unwrap(), lines);
        assert_eq!((hits, more), (lines, false));
    }

    #[test]
    fn path_filters_include_and_exclude() {
        let all = PathFilter::parse("");
        assert!(all.allows("src/a.ts"));
        let filter = PathFilter::parse("src, *.md, !test, !");
        assert!(filter.allows("src/auth.ts"));
        assert!(filter.allows("docs/README.md"));
        assert!(!filter.allows("src/auth.test.ts"));
        assert!(!filter.allows("lib/b.rs"));
        let glob = PathFilter::parse("src/*.ts");
        assert!(glob.allows("src/util/time.ts"));
        assert!(!glob.allows("src/time.rs"));
        assert!(!glob.allows("lib/time.ts"));
    }

    #[test]
    fn reads_text_files_under_the_root_only_while_wanted() {
        let dir = std::env::temp_dir().join(format!("reviewal-search-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.ts"), "one\ntwo needle\n").unwrap();
        std::fs::write(dir.join("b.bin"), b"needle\0").unwrap();
        let files = ["src/a.ts", "b.bin", "gone.ts"].map(String::from).to_vec();
        let all = PathFilter::default();
        let plain = FindOptions::default();
        let (found, capped) = search(&dir, &files, "needle", plain, &all, &|| false);
        assert!(!capped);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].path.as_str(), found[0].hits), ("src/a.ts", 1));
        assert_eq!(found[0].excerpts[0].first_line, 1);
        assert_eq!(found[0].excerpts[0].lines[1].matches, vec![4..10]);
        assert!(search(&dir, &files, "needle", plain, &all, &|| true)
            .0
            .is_empty());
        assert!(search(&dir, &files, "  ", plain, &all, &|| false)
            .0
            .is_empty());
        let none = PathFilter::parse("!src");
        assert!(search(&dir, &files, "needle", plain, &none, &|| false)
            .0
            .is_empty());
        // The limit, reached inside the last file: said only when lines were left out.
        let many = |n: usize| "needle\n".repeat(n);
        std::fs::write(dir.join("src/a.ts"), many(MAX_HITS)).unwrap();
        let (found, capped) = search(&dir, &files, "needle", plain, &all, &|| false);
        assert_eq!((found[0].hits, capped), (MAX_HITS, false));
        std::fs::write(dir.join("src/a.ts"), many(MAX_HITS + 1)).unwrap();
        let (found, capped) = search(&dir, &files, "needle", plain, &all, &|| false);
        assert_eq!((found[0].hits, capped), (MAX_HITS, true));
        std::fs::write(dir.join("src/a.ts"), "one\ntwo needle\n").unwrap();
        let places = [("src/a.ts".to_string(), 2), ("gone.ts".to_string(), 1)];
        let found = lines(&dir, &places);
        assert_eq!(found[0].text, "two needle");
        assert_eq!((found[1].line, found[1].text.as_str()), (1, ""));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
