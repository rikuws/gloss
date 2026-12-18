//! The file tree's rows: a depth-first walk over repository paths that only descends into
//! expanded folders. Folders sort before files; names sort case-insensitively.

use std::collections::{BTreeMap, HashMap, HashSet};

/// One visible row of the file tree.
#[derive(Clone, Debug, PartialEq)]
pub struct TreeRow {
    /// Repo-relative path with unix separators.
    pub path: String,
    pub name: String,
    pub depth: usize,
    pub is_dir: bool,
    pub expanded: bool,
    /// 'M', 'A', 'D', 'R' or '?'
    pub status: Option<char>,
    /// Open notes on this file.
    pub notes: usize,
    /// A folder that leads to a changed or annotated file.
    pub dirty: bool,
    pub added: u32,
    pub removed: u32,
}

#[derive(Default)]
struct Node {
    dirs: BTreeMap<String, Node>,
    files: Vec<String>,
}

/// The last component of a repo-relative path (unix separators).
pub fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// Every folder that leads to one of `paths`.
pub fn parents<'a>(paths: impl IntoIterator<Item = &'a str>) -> HashSet<String> {
    let mut out = HashSet::new();
    for p in paths {
        let mut d = p;
        while let Some((parent, _)) = d.rsplit_once('/') {
            if !out.insert(parent.to_string()) {
                break;
            }
            d = parent;
        }
    }
    out
}

/// Rows for `files` (repo-relative paths). `changed` maps a path to (status, added, removed).
pub fn build_rows(
    files: &[String],
    expanded: &HashSet<String>,
    changed: &HashMap<String, (char, u32, u32)>,
    notes: &HashMap<String, usize>,
) -> Vec<TreeRow> {
    let mut root = Node::default();
    for path in files {
        let mut node = &mut root;
        let mut parts = path.split('/').peekable();
        while let Some(part) = parts.next() {
            if parts.peek().is_some() {
                node = node.dirs.entry(part.to_string()).or_default();
            } else {
                node.files.push(part.to_string());
            }
        }
    }
    let marks = Marks {
        expanded,
        changed,
        notes,
        dirty: &parents(changed.keys().chain(notes.keys()).map(String::as_str)),
    };
    let mut rows = Vec::new();
    walk(&root, "", 0, &marks, &mut rows);
    rows
}

/// What a row shows besides its name, looked up by path.
struct Marks<'a> {
    expanded: &'a HashSet<String>,
    changed: &'a HashMap<String, (char, u32, u32)>,
    notes: &'a HashMap<String, usize>,
    /// Folders with a changed or annotated file somewhere inside.
    dirty: &'a HashSet<String>,
}

fn walk(node: &Node, prefix: &str, depth: usize, marks: &Marks, rows: &mut Vec<TreeRow>) {
    let join = |name: &str| {
        if prefix.is_empty() {
            name.to_string()
        } else {
            format!("{prefix}/{name}")
        }
    };
    let mut dirs: Vec<(&String, &Node)> = node.dirs.iter().collect();
    dirs.sort_by_key(|(name, _)| name.to_lowercase());
    for (name, child) in dirs {
        let path = join(name);
        let is_expanded = marks.expanded.contains(&path);
        rows.push(TreeRow {
            name: name.clone(),
            depth,
            is_dir: true,
            expanded: is_expanded,
            status: None,
            notes: 0,
            dirty: marks.dirty.contains(&path),
            added: 0,
            removed: 0,
            path: path.clone(),
        });
        if is_expanded {
            walk(child, &path, depth + 1, marks, rows);
        }
    }
    let mut files: Vec<&String> = node.files.iter().collect();
    files.sort_by_key(|name| name.to_lowercase());
    files.dedup();
    for name in files {
        let path = join(name);
        let change = marks.changed.get(&path);
        rows.push(TreeRow {
            name: name.clone(),
            depth,
            is_dir: false,
            expanded: false,
            status: change.map(|c| c.0),
            notes: marks.notes.get(&path).copied().unwrap_or(0),
            dirty: false,
            added: change.map_or(0, |c| c.1),
            removed: change.map_or(0, |c| c.2),
            path,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn walks_only_expanded_folders_dirs_first() {
        let files: Vec<String> = ["README.md", "src/auth.ts", "src/util/hash.ts", "Zeta.md"]
            .map(String::from)
            .to_vec();
        let changed = HashMap::from([("src/auth.ts".to_string(), ('M', 4, 1))]);
        let notes = HashMap::from([("src/util/hash.ts".to_string(), 2usize)]);
        let mut expanded = HashSet::new();
        let rows = build_rows(&files, &expanded, &changed, &notes);
        assert_eq!(
            rows.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(),
            ["src", "README.md", "Zeta.md"]
        );
        assert!(rows[0].is_dir && rows[0].dirty && !rows[0].expanded);

        expanded.extend(parents(
            changed.keys().chain(notes.keys()).map(String::as_str),
        ));
        let rows = build_rows(&files, &expanded, &changed, &notes);
        assert_eq!(
            rows.iter()
                .map(|r| (r.path.as_str(), r.depth))
                .collect::<Vec<_>>(),
            [
                ("src", 0),
                ("src/util", 1),
                ("src/util/hash.ts", 2),
                ("src/auth.ts", 1),
                ("README.md", 0),
                ("Zeta.md", 0)
            ]
        );
        let auth = rows.iter().find(|r| r.path == "src/auth.ts").unwrap();
        assert_eq!((auth.status, auth.added, auth.removed), (Some('M'), 4, 1));
        assert_eq!(
            rows.iter()
                .find(|r| r.path == "src/util/hash.ts")
                .unwrap()
                .notes,
            2
        );
    }
}
