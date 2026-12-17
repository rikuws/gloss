//! Find in project: every line of the repository's files that contains the query.
//!
//! Plain text, and smart about case: a query in lower case finds any case, one with a capital
//! letter finds exactly that. The files are the ones git knows (tracked, or new and not
//! ignored), read from the working tree.

use crate::file_view::find::{matcher, FindOptions};
use std::path::Path;

/// Enough to choose from; more is a sign the query should be longer.
pub const MAX_HITS: usize = 400;
/// Larger files are generated or data, not something to review line by line.
const MAX_FILE_BYTES: u64 = 1024 * 1024;
const MAX_SHOWN_CHARS: usize = 160;

#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub path: String,
    /// 1-based.
    pub line: u32,
    /// The line, without its indentation, cut to a readable length.
    pub text: String,
}

/// The hits for `query` in `files` (paths relative to `root`), in file order. Stops at
/// `MAX_HITS`, or as soon as `cancelled` says the answer is no longer wanted.
pub fn search(
    root: &Path,
    files: &[String],
    query: &str,
    options: FindOptions,
    cancelled: &dyn Fn() -> bool,
) -> Vec<Hit> {
    let mut hits = Vec::new();
    if query.trim().is_empty() {
        return hits;
    }
    // A pattern that does not parse (yet: it is being typed) finds nothing.
    let Ok(pattern) = matcher(query, options) else {
        return hits;
    };
    for path in files {
        if cancelled() || hits.len() >= MAX_HITS {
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
        search_text(path, &text, &pattern, &mut hits);
    }
    hits.truncate(MAX_HITS);
    hits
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

fn search_text(path: &str, text: &str, pattern: &regex::Regex, hits: &mut Vec<Hit>) {
    for (ix, line) in text.lines().enumerate() {
        let found = pattern.find_iter(line).any(|m| !m.is_empty());
        if found {
            hits.push(Hit {
                path: path.to_string(),
                line: ix as u32 + 1,
                text: line.trim().chars().take(MAX_SHOWN_CHARS).collect(),
            });
            if hits.len() >= MAX_HITS {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_lines_under_each_option() {
        let text = "const Mac = 1;\n  let mac = Mac;\nmachine\r\n";
        let find = |query, options| {
            let mut hits = Vec::new();
            search_text("a.ts", text, &matcher(query, options).unwrap(), &mut hits);
            hits.iter().map(|h| h.line).collect::<Vec<_>>()
        };
        let plain = FindOptions::default();
        assert_eq!(find("mac", plain), vec![1, 2, 3]);
        assert_eq!(find("let mac", plain), vec![2]);
        let case = FindOptions {
            case_sensitive: true,
            ..plain
        };
        assert_eq!(find("Mac", case), vec![1, 2]);
        let word = FindOptions {
            whole_word: true,
            ..plain
        };
        assert_eq!(find("mac", word), vec![1, 2]);
        let regex = FindOptions {
            regex: true,
            ..plain
        };
        assert_eq!(find("^mac", regex), vec![3]);
        assert_eq!(
            find("x*", regex),
            Vec::<u32>::new(),
            "empty matches do not count"
        );
        let mut hits = Vec::new();
        search_text("a.ts", text, &matcher("let", plain).unwrap(), &mut hits);
        assert_eq!(hits[0].text, "let mac = Mac;", "shown without indentation");
    }

    #[test]
    fn reads_text_files_under_the_root_only_while_wanted() {
        let dir = std::env::temp_dir().join(format!("reviewal-search-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.ts"), "one\ntwo needle\n").unwrap();
        std::fs::write(dir.join("b.bin"), b"needle\0").unwrap();
        let files = ["src/a.ts", "b.bin", "gone.ts"].map(String::from).to_vec();
        let hits = search(&dir, &files, "needle", FindOptions::default(), &|| false);
        assert_eq!(
            hits,
            vec![Hit {
                path: "src/a.ts".into(),
                line: 2,
                text: "two needle".into()
            }]
        );
        assert!(search(&dir, &files, "needle", FindOptions::default(), &|| true).is_empty());
        assert!(search(&dir, &files, "  ", FindOptions::default(), &|| false).is_empty());
        let places = [("src/a.ts".to_string(), 2), ("gone.ts".to_string(), 1)];
        let found = lines(&dir, &places);
        assert_eq!(found[0].text, "two needle");
        assert_eq!((found[1].line, found[1].text.as_str()), (1, ""));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
