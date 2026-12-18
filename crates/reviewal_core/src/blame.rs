//! Agent blame: port of `cli/src/blame.ts`. Which agent session produced each line of a file:
//!  - committed lines: `git blame --porcelain` (against unsaved text via `--contents -`),
//!    then `refs/notes/reviewal/blame` records on that commit (path + line ranges)
//!  - uncommitted lines: hashes in `<git-common-dir>/reviewal/blame-pending.jsonl`
//!    (`sha256(normalize(line))[..16]`, same as `lineHash` in TS)

use crate::anchor::{normalize, split_lines};
use crate::schema::ActorKind;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::Write as _;
use std::path::Path;
use std::process::{Command, Stdio};

/// The git notes ref that holds blame records, one note per commit.
pub const BLAME_REF: &str = "refs/notes/reviewal/blame";

/// One record from the blame notes (a JSON line written by `reviewal blame record/attach`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct BlameRecord {
    pub agent: String,
    pub kind: ActorKind,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub prompt: Option<String>,
    pub ts: String,
    pub path: String,
    pub ranges: Vec<(u32, u32)>,
}

/// The agent session a line is credited to.
#[derive(Clone, Debug, PartialEq)]
pub struct Attribution {
    pub agent: String,
    pub session: Option<String>,
    pub model: Option<String>,
    pub prompt: Option<String>,
    pub ts: Option<String>,
    /// None when the line is not committed yet (pending record).
    pub commit: Option<String>,
}

/// One line of a file: the commit it came from and, when an agent wrote it, which one.
#[derive(Clone, Debug, PartialEq)]
pub struct BlameLine {
    /// 1-based line in the given contents.
    pub line: u32,
    pub commit: Option<String>,
    pub orig_line: u32,
    pub orig_path: String,
    pub agent: Option<Attribution>,
}

#[derive(Deserialize)]
struct PendingRecord {
    ts: String,
    actor: crate::schema::Actor,
    #[serde(default)]
    prompt: Option<String>,
    files: HashMap<String, Vec<String>>,
}

/// The key a pending (uncommitted) blame record stores for a line: the first 16 hex digits of
/// SHA-256 over the normalised line. Never the line itself.
pub fn line_hash(line: &str) -> String {
    let digest = Sha256::digest(normalize(line).as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn git_with_input(root: &Path, args: &[&str], input: Option<&str>) -> Option<String> {
    let mut child = Command::new("git")
        .args(args)
        .current_dir(root)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        let text = text.to_string();
        std::thread::spawn(move || {
            let _ = stdin.write_all(text.as_bytes());
        });
    }
    let out = child.wait_with_output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

/// Blame records stored on `commit` (empty when there is no note).
pub fn records_for_commit(root: &Path, commit: &str) -> Vec<BlameRecord> {
    git_with_input(
        root,
        &["notes", &format!("--ref={BLAME_REF}"), "show", commit],
        None,
    )
    .map(|s| {
        s.lines()
            .filter(|l| !l.trim().is_empty())
            .filter_map(|l| serde_json::from_str(l).ok())
            .collect()
    })
    .unwrap_or_default()
}

fn pending_records(common_dir_store: &Path) -> Vec<PendingRecord> {
    let mut recs: Vec<PendingRecord> =
        std::fs::read_to_string(common_dir_store.join("blame-pending.jsonl"))
            .map(|s| {
                s.lines()
                    .filter_map(|l| serde_json::from_str(l).ok())
                    .collect()
            })
            .unwrap_or_default();
    recs.sort_by(|a, b| b.ts.cmp(&a.ts)); // newest first, like TS
    recs
}

/// Attribute every line of `contents` (the current text of `path`, repo-relative).
/// `store_dir` is `<git-common-dir>/reviewal` (for pending records).
pub fn blame_contents(root: &Path, store_dir: &Path, path: &str, contents: &str) -> Vec<BlameLine> {
    let mut result: Vec<BlameLine> = Vec::new();
    match git_with_input(
        root,
        // quotePath off: non-ASCII file names arrive as they are, not as octal escapes.
        &[
            "-c",
            "core.quotePath=false",
            "blame",
            "--porcelain",
            "--contents",
            "-",
            "--",
            path,
        ],
        Some(contents),
    ) {
        Some(out) => {
            let mut filenames: HashMap<String, String> = HashMap::new();
            let mut cur: Option<(String, u32, u32)> = None;
            for l in out.split('\n') {
                let mut parts = l.split(' ');
                if let (Some(sha), Some(orig), Some(fin)) =
                    (parts.next(), parts.next(), parts.next())
                {
                    // SHA-1 or SHA-256 object names.
                    if matches!(sha.len(), 40 | 64) && sha.bytes().all(|b| b.is_ascii_hexdigit()) {
                        if let (Ok(o), Ok(f)) = (orig.parse(), fin.parse()) {
                            cur = Some((sha.to_string(), o, f));
                            continue;
                        }
                    }
                }
                let Some((sha, orig, fin)) = &cur else {
                    continue;
                };
                if let Some(name) = l.strip_prefix("filename ") {
                    filenames.insert(sha.clone(), name.to_string());
                } else if l.starts_with('\t') {
                    let uncommitted = sha.bytes().all(|b| b == b'0');
                    result.push(BlameLine {
                        line: *fin,
                        commit: (!uncommitted).then(|| sha.clone()),
                        orig_line: *orig,
                        orig_path: filenames
                            .get(sha)
                            .cloned()
                            .unwrap_or_else(|| path.to_string()),
                        agent: None,
                    });
                }
            }
        }
        // Not in HEAD (new file) or no commits: every line is uncommitted.
        None => {
            for (i, _) in split_lines(contents).iter().enumerate() {
                result.push(BlameLine {
                    line: i as u32 + 1,
                    commit: None,
                    orig_line: i as u32 + 1,
                    orig_path: path.to_string(),
                    agent: None,
                });
            }
        }
    }

    let lines = split_lines(contents);
    let pending = pending_records(store_dir);
    let mut notes: HashMap<String, Vec<BlameRecord>> = HashMap::new();
    for b in result.iter_mut() {
        if let Some(commit) = &b.commit {
            let recs = notes
                .entry(commit.clone())
                .or_insert_with(|| records_for_commit(root, commit));
            let best = recs
                .iter()
                .filter(|r| {
                    r.path == b.orig_path
                        && r.ranges
                            .iter()
                            .any(|(s, e)| b.orig_line >= *s && b.orig_line <= *e)
                })
                .max_by(|x, y| x.ts.cmp(&y.ts));
            if let Some(r) = best {
                b.agent = Some(Attribution {
                    agent: r.agent.clone(),
                    session: r.session.clone(),
                    model: r.model.clone(),
                    prompt: r.prompt.clone(),
                    ts: Some(r.ts.clone()),
                    commit: Some(commit.clone()),
                });
            }
        } else if let Some(text) = (b.line as usize)
            .checked_sub(1)
            .and_then(|ix| lines.get(ix))
        {
            let h = line_hash(text);
            if let Some(rec) = pending
                .iter()
                .find(|p| p.files.get(path).is_some_and(|hs| hs.contains(&h)))
            {
                b.agent = Some(Attribution {
                    agent: rec.actor.name.clone(),
                    session: rec.actor.session.clone(),
                    model: rec.actor.model.clone(),
                    prompt: rec.prompt.clone(),
                    ts: Some(rec.ts.clone()),
                    commit: None,
                });
            }
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_hash_matches_typescript() {
        // node -e 'const {createHash}=require("crypto");console.log(createHash("sha256").update("return a * b;").digest("hex").slice(0,16))'
        assert_eq!(line_hash("  return   a * b;  "), line_hash("return a * b;"));
        assert_eq!(line_hash("return a * b;"), "d968b292496d430e");
    }
}
