//! Find in project: every line of the repository's files that contains the query.
//!
//! Plain text, and smart about case: a query in lower case finds any case, one with a capital
//! letter finds exactly that. The files are the ones git knows (tracked, or new and not
//! ignored), read from the working tree.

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
    cancelled: &dyn Fn() -> bool,
) -> Vec<Hit> {
    let mut hits = Vec::new();
    if query.trim().is_empty() {
        return hits;
    }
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
        search_text(path, &text, query, &mut hits);
    }
    hits.truncate(MAX_HITS);
    hits
}

fn search_text(path: &str, text: &str, query: &str, hits: &mut Vec<Hit>) {
    let exact = query.chars().any(char::is_uppercase);
    let needle = if exact {
        query.to_string()
    } else {
        query.to_lowercase()
    };
    for (ix, line) in text.lines().enumerate() {
        let found = if exact {
            line.contains(&needle)
        } else {
            line.to_lowercase().contains(&needle)
        };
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
    fn finds_lines_with_smart_case() {
        let text = "const Mac = 1;\n  let mac = Mac;\nnone\r\n";
        let find = |query| {
            let mut hits = Vec::new();
            search_text("a.ts", text, query, &mut hits);
            hits.iter().map(|h| h.line).collect::<Vec<_>>()
        };
        assert_eq!(find("mac"), vec![1, 2]);
        assert_eq!(find("Mac"), vec![1, 2]);
        assert_eq!(find("let mac"), vec![2]);
        assert_eq!(find("MAC"), Vec::<u32>::new());
        let mut hits = Vec::new();
        search_text("a.ts", text, "let", &mut hits);
        assert_eq!(hits[0].text, "let mac = Mac;", "shown without indentation");
    }

    #[test]
    fn reads_text_files_under_the_root_only_while_wanted() {
        let dir = std::env::temp_dir().join(format!("reviewal-search-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.ts"), "one\ntwo needle\n").unwrap();
        std::fs::write(dir.join("b.bin"), b"needle\0").unwrap();
        let files = ["src/a.ts", "b.bin", "gone.ts"].map(String::from).to_vec();
        let hits = search(&dir, &files, "needle", &|| false);
        assert_eq!(
            hits,
            vec![Hit {
                path: "src/a.ts".into(),
                line: 2,
                text: "two needle".into()
            }]
        );
        assert!(search(&dir, &files, "needle", &|| true).is_empty());
        assert!(search(&dir, &files, "  ", &|| false).is_empty());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
