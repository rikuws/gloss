//! Everything the app asks git: the review base, changed files, file lists and per-file hunks.
//! All of it shells out to `git` with optional locks off, so a review never blocks the user's own
//! git commands.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

/// The revision the review compares against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewBase {
    /// e.g. "origin/main" or "walkthrough base 1a2b3c4"
    pub label: String,
    /// Full commit sha (a merge base with HEAD).
    pub sha: String,
}

/// How the label of a base taken from the walkthrough's first revision starts.
const WALKTHROUGH_BASE: &str = "walkthrough base";

impl ReviewBase {
    /// Whether this is where the walkthrough started, rather than a branch the reviewer knows.
    pub fn is_walkthrough_start(&self) -> bool {
        self.label.starts_with(WALKTHROUGH_BASE)
    }
}

/// A file that differs from the review base.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub path: String,
    /// 'M', 'A', 'D', 'R' or '?' (untracked)
    pub status: char,
    /// Lines added / removed against the review base (or HEAD).
    pub added: u32,
    pub removed: u32,
}

/// The first seven characters of a commit id, as git abbreviates it.
pub fn short_sha(sha: &str) -> &str {
    sha.get(..7).unwrap_or(sha)
}

/// The (host, owner/name) a git remote URL points at, for building web links. Understands
/// `git@host:owner/name.git` and `scheme://[user@]host/owner/name[.git]`.
pub fn remote_host_and_repo(remote: &str) -> Option<(&str, &str)> {
    let remote = remote.trim().trim_end_matches(".git");
    if let Some(rest) = remote.strip_prefix("git@") {
        rest.split_once(':')
    } else {
        let rest = remote.split_once("://")?.1;
        let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
        rest.split_once('/')
    }
}

fn command(root: &Path) -> Command {
    let mut c = Command::new("git");
    c.current_dir(root).env("GIT_OPTIONAL_LOCKS", "0");
    c
}

/// The web host and the `owner/repo` path of a git remote URL, for the usual hosts.
pub fn remote_host_and_repo(remote: &str) -> Option<(&str, &str)> {
    let remote = remote.trim().trim_end_matches(".git");
    if let Some(rest) = remote.strip_prefix("git@") {
        return rest.split_once(':');
    }
    let (scheme, rest) = remote.split_once("://")?;
    let rest = rest.rsplit_once('@').map_or(rest, |(_, r)| r);
    let (host, repo) = rest.split_once('/')?;
    // `ssh://git@host:22/…`: that port is the ssh server's, not the web site's. A port in
    // an http(s) remote is the web site's own.
    let host = match scheme {
        "http" | "https" => host,
        _ => host.split_once(':').map_or(host, |(name, _)| name),
    };
    Some((host, repo))
}

pub fn git(root: &Path, args: &[&str]) -> Option<String> {
    let out = command(root).args(args).output().ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
}

/// The commit a line was last changed in, as `git blame` tells it.
#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub sha: String,
    pub author: String,
    pub summary: String,
    /// Seconds since 1970.
    pub time: i64,
}

/// Who last committed each line of `path` as it is in the working tree (0-based; `None` for
/// lines not committed yet).
pub fn blame(root: &Path, path: &str) -> Vec<Option<Arc<Commit>>> {
    git(root, &["blame", "--porcelain", "--", path])
        .map(|out| parse_blame(&out))
        .unwrap_or_default()
}

/// The commits that changed `path`, newest first, following renames. At most `limit`.
pub fn history(root: &Path, path: &str, limit: usize) -> Vec<Commit> {
    let count = format!("-n{limit}");
    let args = [
        "log",
        "--follow",
        count.as_str(),
        "--format=%H%x1f%an%x1f%at%x1f%s",
        "--",
        path,
    ];
    git(root, &args)
        .map(|out| parse_history(&out))
        .unwrap_or_default()
}

fn parse_history(out: &str) -> Vec<Commit> {
    out.lines()
        .filter_map(|line| {
            let mut fields = line.splitn(4, '\u{1f}');
            Some(Commit {
                sha: fields.next().filter(|sha| !sha.is_empty())?.to_string(),
                author: fields.next()?.to_string(),
                time: fields.next()?.parse().ok()?,
                summary: fields.next().unwrap_or("").to_string(),
            })
        })
        .collect()
}

/// Porcelain blame: a header per line ("<sha> <old line> <new line> [<count>]"), the commit's
/// fields the first time it appears, then the line itself after a tab.
fn parse_blame(out: &str) -> Vec<Option<Arc<Commit>>> {
    let mut commits: HashMap<String, Commit> = HashMap::new();
    let mut lines: Vec<(usize, String)> = Vec::new();
    let mut current: Option<String> = None;
    for line in out.lines() {
        if line.starts_with('\t') {
            continue;
        }
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        // SHA-1 or SHA-256 object names.
        if matches!(key.len(), 40 | 64) && key.bytes().all(|b| b.is_ascii_hexdigit()) {
            let at = value
                .split(' ')
                .nth(1)
                .and_then(|n| n.parse::<usize>().ok());
            if let Some(at) = at.filter(|at| *at > 0) {
                lines.push((at - 1, key.to_string()));
            }
            commits.entry(key.to_string()).or_insert_with(|| Commit {
                sha: key.to_string(),
                author: String::new(),
                summary: String::new(),
                time: 0,
            });
            current = Some(key.to_string());
            continue;
        }
        let Some(commit) = current.as_ref().and_then(|sha| commits.get_mut(sha)) else {
            continue;
        };
        match key {
            "author" => commit.author = value.to_string(),
            "author-time" => commit.time = value.parse().unwrap_or(0),
            "summary" => commit.summary = value.to_string(),
            _ => {}
        }
    }
    let shared: HashMap<String, Arc<Commit>> = commits
        .into_iter()
        // All zeros: the line is not committed yet.
        .filter(|(sha, _)| sha.bytes().any(|b| b != b'0'))
        .map(|(sha, commit)| (sha, Arc::new(commit)))
        .collect();
    let mut rows = vec![None; lines.iter().map(|(at, _)| at + 1).max().unwrap_or(0)];
    for (at, sha) in lines {
        rows[at] = shared.get(&sha).cloned();
    }
    rows
}

/// The repository that contains `dir`, found by walking up to the nearest `.git` without
/// running git: cheap enough for the main thread.
pub fn enclosing_repo(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf)
}

pub fn toplevel(dir: &Path) -> Option<PathBuf> {
    let out = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(dir)
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| PathBuf::from(String::from_utf8_lossy(&out.stdout).trim()))
}

pub fn head_label(root: &Path) -> Option<String> {
    git(root, &["rev-parse", "--abbrev-ref", "HEAD"])
        .filter(|b| b != "HEAD")
        .or_else(|| git(root, &["rev-parse", "--short", "HEAD"]))
}

/// Base for the review: the walkthrough's starting commit if it has one; otherwise the merge base
/// with the default branch, unless HEAD is the default branch itself (then: uncommitted only).
pub fn compute_base(root: &Path, walkthrough_from: Option<&str>) -> Option<ReviewBase> {
    if let Some(from) = walkthrough_from.filter(|f| *f != reviewal_core::schema::WORKTREE) {
        if let Some(sha) = git(root, &["merge-base", "--end-of-options", from, "HEAD"]) {
            let head = git(root, &["rev-parse", "HEAD"])?;
            if sha != head {
                return Some(ReviewBase {
                    label: format!("{WALKTHROUGH_BASE} {}", short_sha(&sha)),
                    sha,
                });
            }
        }
    }
    let default = git(root, &["rev-parse", "--abbrev-ref", "origin/HEAD"]).or_else(|| {
        ["main", "master"]
            .iter()
            .find(|b| git(root, &["rev-parse", "--verify", "--quiet", b]).is_some())
            .map(|b| b.to_string())
    })?;
    let sha = git(root, &["merge-base", &default, "HEAD"])?;
    let head = git(root, &["rev-parse", "HEAD"])?;
    (sha != head).then_some(ReviewBase {
        label: default,
        sha,
    })
}

/// `git diff --name-status <base>`: files differing between the base and the working tree.
pub fn diff_names(root: &Path, base: &str) -> Vec<(char, String)> {
    let Ok(out) = command(root)
        .args(["diff", "--name-status", "-z", "--no-renames", base])
        .output()
    else {
        return Vec::new();
    };
    let raw = String::from_utf8_lossy(&out.stdout).to_string();
    let mut it = raw.split('\0').filter(|s| !s.is_empty());
    let mut names = Vec::new();
    while let (Some(st), Some(path)) = (it.next(), it.next()) {
        names.push((st.chars().next().unwrap_or('M'), path.to_string()));
    }
    names
}

/// `git diff --numstat <base>`: added/removed lines per tracked file against the working tree.
pub fn numstat(root: &Path, base: &str) -> HashMap<String, (u32, u32)> {
    let mut out = HashMap::new();
    // -z: paths arrive as they are, not C-quoted, so they match `status` and `diff_names`.
    if let Some(text) = git(root, &["diff", "--numstat", "-z", "--no-renames", base]) {
        for line in text.split('\0').filter(|l| !l.is_empty()) {
            let mut it = line.splitn(3, '\t');
            if let (Some(a), Some(r), Some(p)) = (it.next(), it.next(), it.next()) {
                out.insert(
                    p.to_string(),
                    (a.parse().unwrap_or(0), r.parse().unwrap_or(0)),
                );
            }
        }
    }
    out
}

/// `git status`: the raw porcelain text (a cheap fingerprint) and the files it lists.
pub fn status(root: &Path) -> (String, Vec<ChangedFile>) {
    let Ok(out) = command(root)
        .args(["status", "--porcelain=v1", "-z", "--untracked-files=all"])
        .output()
    else {
        return (String::new(), Vec::new());
    };
    let raw = String::from_utf8_lossy(&out.stdout).to_string();
    let mut files = Vec::new();
    let mut parts = raw.split('\0').filter(|s| !s.is_empty());
    while let Some(entry) = parts.next() {
        if entry.len() < 4 {
            continue;
        }
        let (x, y) = (entry.as_bytes()[0] as char, entry.as_bytes()[1] as char);
        let path = entry[3..].to_string();
        if x == 'R' || x == 'C' {
            parts.next(); // original path of a rename/copy
        }
        let status = match (x, y) {
            ('?', '?') => '?',
            ('A', _) => 'A',
            ('D', _) | (_, 'D') => 'D',
            ('R', _) => 'R',
            _ => 'M',
        };
        files.push(ChangedFile {
            path,
            status,
            added: 0,
            removed: 0,
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    (raw, files)
}

/// Every file git knows about or would add: tracked plus untracked, minus ignored.
pub fn list_files(root: &Path) -> Vec<String> {
    let Ok(out) = command(root)
        .args([
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--exclude-standard",
        ])
        .output()
    else {
        return Vec::new();
    };
    let mut files: Vec<String> = String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    files.sort();
    files.dedup();
    files
}

/// One hunk of a file's diff against the base, in new-file coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Hunk {
    /// 1-based first added line, or the line the removed text sat *after* when nothing was added.
    pub new_start: u32,
    pub new_count: u32,
    /// 1-based first removed line in the base.
    pub old_start: u32,
    pub removed: Vec<String>,
}

/// Hunks of `path` between `against` (a commit) and the working tree, with no context lines.
pub fn file_hunks(root: &Path, against: &str, path: &str) -> Vec<Hunk> {
    let Ok(out) = command(root)
        .args([
            "diff",
            "--no-color",
            "--no-ext-diff",
            // The file's own lines, not what a `textconv` filter makes of them.
            "--no-textconv",
            "--no-renames",
            "-U0",
            against,
            "--",
            path,
        ])
        .output()
    else {
        return Vec::new();
    };
    parse_hunks(&String::from_utf8_lossy(&out.stdout))
}

pub fn parse_hunks(diff: &str) -> Vec<Hunk> {
    let mut hunks: Vec<Hunk> = Vec::new();
    let mut in_hunk = false;
    for line in diff.lines() {
        if line.starts_with("diff --git ") {
            // A second file header (a type change is two diffs): its `---` line is not a removal.
            in_hunk = false;
        } else if let Some(rest) = line.strip_prefix("@@ -") {
            // "@@ -a[,b] +c[,d] @@"
            let Some((old, rest)) = rest.split_once(" +") else {
                continue;
            };
            let Some((new, _)) = rest.split_once(" @@") else {
                continue;
            };
            let pair = |s: &str| -> (u32, u32) {
                match s.split_once(',') {
                    Some((a, b)) => (a.parse().unwrap_or(0), b.parse().unwrap_or(0)),
                    None => (s.parse().unwrap_or(0), 1),
                }
            };
            let ((old_start, _), (new_start, new_count)) = (pair(old), pair(new));
            hunks.push(Hunk {
                new_start,
                new_count,
                old_start,
                removed: Vec::new(),
            });
            in_hunk = true;
        } else if in_hunk {
            if let Some(text) = line.strip_prefix('-') {
                if let Some(h) = hunks.last_mut() {
                    h.removed.push(text.to_string());
                }
            }
        }
    }
    hunks
}

/// The file's text at `rev`, if it exists there.
pub fn show(root: &Path, rev: &str, path: &str) -> Option<String> {
    let out = command(root)
        .args(["show", "--end-of-options", &format!("{rev}:{path}")])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).to_string())
}

#[cfg(test)]
mod tests {
    #[test]
    fn short_sha_is_seven_characters_at_most() {
        assert_eq!(super::short_sha("0123456789abcdef"), "0123456");
        assert_eq!(super::short_sha("abc"), "abc");
        assert_eq!(super::short_sha(""), "");
    }

    #[test]
    fn reads_a_file_history() {
        let out = "abc123\u{1f}Ada\u{1f}1700000000\u{1f}Fix: the thing\nnot a commit\ndef456\u{1f}Bo\u{1f}1690000000\u{1f}\n";
        let commits = parse_history(out);
        assert_eq!(commits.len(), 2);
        assert_eq!(commits[0].sha, "abc123");
        assert_eq!(commits[0].summary, "Fix: the thing");
        assert_eq!(commits[1].author, "Bo");
        assert_eq!(commits[1].summary, "");
    }

    #[test]
    fn reads_porcelain_blame() {
        let a = "a".repeat(40);
        let zero = "0".repeat(40);
        let out = format!(
            "{a} 1 1 2\nauthor Dana\nauthor-mail <d@example.com>\nauthor-time 1700000000\n\
             summary Harden tokens\nfilename a.ts\n\tauthor not a field\n{a} 2 2\n\tsecond\n\
             {zero} 3 3 1\nauthor Not Committed Yet\nauthor-time 1700000001\nsummary x\n\tthird\n"
        );
        let rows = super::parse_blame(&out);
        assert_eq!(rows.len(), 3);
        let first = rows[0].as_ref().unwrap();
        assert_eq!(
            (first.author.as_str(), first.summary.as_str(), first.time),
            ("Dana", "Harden tokens", 1_700_000_000)
        );
        assert!(std::sync::Arc::ptr_eq(first, rows[1].as_ref().unwrap()));
        assert!(rows[2].is_none(), "not committed yet");
        assert!(super::parse_blame("").is_empty());
        // A SHA-256 repository names its commits with 64 digits.
        let long = "b".repeat(64);
        let rows = super::parse_blame(&format!("{long} 1 1 1\nauthor Eve\n\tline\n"));
        assert_eq!(rows[0].as_ref().unwrap().author, "Eve");
    }

    use super::*;

    /// A scratch repository with one commit on `main`, then a `work` branch.
    fn repo() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let run = |args: &[&str]| {
            let out = command(root).args(args).output().unwrap();
            assert!(out.status.success(), "git {args:?}: {out:?}");
        };
        run(&["init", "-q", "-b", "main"]);
        run(&["config", "user.name", "Test"]);
        run(&["config", "user.email", "test@example.invalid"]);
        run(&["config", "commit.gpgsign", "false"]);
        run(&["config", "core.autocrlf", "false"]);
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("src/a.ts"), "one\ntwo\nthree\n").unwrap();
        std::fs::write(root.join("gone.ts"), "bye\n").unwrap();
        std::fs::write(root.join(".gitignore"), "ignored/\n").unwrap();
        run(&["add", "-A"]);
        run(&["commit", "-q", "-m", "base"]);
        run(&["checkout", "-q", "-b", "work"]);
        dir
    }

    #[test]
    fn reads_a_real_repository() {
        let dir = repo();
        let root = dir.path();
        // On the default branch's own commit there is nothing to compare with.
        assert_eq!(compute_base(root, None), None);
        std::fs::write(root.join("src/a.ts"), "one\nTWO\nthree\n").unwrap();
        std::fs::write(root.join("src/sp ace é.ts"), "new\n").unwrap();
        std::fs::remove_file(root.join("gone.ts")).unwrap();
        std::fs::create_dir_all(root.join("ignored")).unwrap();
        std::fs::write(root.join("ignored/x"), "x\n").unwrap();
        let committed = command(root)
            .args(["commit", "-q", "-m", "change", "src/a.ts"])
            .status()
            .unwrap();
        assert!(committed.success());
        std::fs::write(root.join("src/a.ts"), "one\nTWO\nthree\nFIVE\n").unwrap();

        let base = compute_base(root, None).expect("a branch ahead of main has a base");
        assert_eq!(base.label, "main");
        assert_eq!(Some(base.sha.clone()), git(root, &["rev-parse", "main"]));
        assert_eq!(head_label(root).as_deref(), Some("work"));

        let (_, files) = status(root);
        let seen: Vec<(&str, char)> = files.iter().map(|f| (f.path.as_str(), f.status)).collect();
        assert_eq!(
            seen,
            [
                ("gone.ts", 'D'),
                ("src/a.ts", 'M'),
                ("src/sp ace é.ts", '?')
            ]
        );
        assert_eq!(
            diff_names(root, &base.sha),
            [('D', "gone.ts".to_string()), ('M', "src/a.ts".to_string())]
        );
        let stat = numstat(root, &base.sha);
        assert_eq!(stat.get("src/a.ts"), Some(&(2, 1)));
        assert_eq!(stat.get("gone.ts"), Some(&(0, 1)));
        assert_eq!(
            list_files(root),
            [".gitignore", "gone.ts", "src/a.ts", "src/sp ace é.ts"]
        );
        assert_eq!(
            file_hunks(root, &base.sha, "src/a.ts"),
            [
                Hunk {
                    new_start: 2,
                    new_count: 1,
                    old_start: 2,
                    removed: vec!["two".into()],
                },
                Hunk {
                    new_start: 4,
                    new_count: 1,
                    old_start: 3,
                    removed: Vec::new(),
                }
            ]
        );
        assert_eq!(
            show(root, &base.sha, "src/a.ts").as_deref(),
            Some("one\ntwo\nthree\n")
        );
        assert_eq!(show(root, &base.sha, "src/nope.ts"), None);
        let rows = blame(root, "src/a.ts");
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].as_ref().unwrap().summary, "base");
        assert_eq!(rows[1].as_ref().unwrap().summary, "change");
        assert!(rows[3].is_none(), "the added line is not committed");
        let log = history(root, "src/a.ts", 10);
        let summaries: Vec<&str> = log.iter().map(|c| c.summary.as_str()).collect();
        assert_eq!(summaries, ["change", "base"]);
    }

    #[cfg(unix)]
    #[test]
    fn hunks_are_of_the_file_itself_whatever_filters_git_is_set_up_with() {
        let dir = repo();
        let root = dir.path();
        std::fs::write(root.join(".gitattributes"), "*.ts diff=upper\n").unwrap();
        for (key, value) in [
            ("diff.upper.textconv", "tr a-z A-Z <"),
            ("diff.mnemonicPrefix", "true"),
        ] {
            let set = command(root).args(["config", key, value]).status().unwrap();
            assert!(set.success());
        }
        std::fs::write(root.join("src/a.ts"), "one\nthree\n").unwrap();
        let hunks = file_hunks(root, "HEAD", "src/a.ts");
        assert_eq!(hunks.len(), 1);
        assert_eq!(hunks[0].removed, ["two"]);
    }

    #[test]
    fn a_second_file_header_is_not_a_removed_line() {
        // A type change (file to symlink) is two diffs for one path.
        let diff = "diff --git a/l b/l\ndeleted file mode 100644\n--- a/l\n+++ /dev/null\n@@ -1 +0,0 @@\n-text\ndiff --git a/l b/l\nnew file mode 120000\n--- /dev/null\n+++ b/l\n@@ -0,0 +1 @@\n+target\n";
        let hunks = parse_hunks(diff);
        assert_eq!(hunks.len(), 2);
        assert_eq!(hunks[0].removed, ["text"]);
        assert!(hunks[1].removed.is_empty());
    }

    #[test]
    fn parses_zero_context_hunks() {
        let diff = "diff --git a/a.ts b/a.ts\n--- a/a.ts\n+++ b/a.ts\n@@ -2 +2,2 @@ fn x\n-old\n+new\n+more\n@@ -9,2 +8,0 @@\n-gone\n-too\n";
        let hunks = parse_hunks(diff);
        assert_eq!(hunks.len(), 2);
        assert_eq!(
            hunks[0],
            Hunk {
                new_start: 2,
                new_count: 2,
                old_start: 2,
                removed: vec!["old".into()]
            }
        );
        assert_eq!(
            hunks[1],
            Hunk {
                new_start: 8,
                new_count: 0,
                old_start: 9,
                removed: vec!["gone".into(), "too".into()]
            }
        );
    }
}
