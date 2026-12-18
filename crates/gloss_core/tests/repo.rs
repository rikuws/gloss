//! The parts that talk to git, against a real scratch repository: where the store lives, the
//! move from the old LocalDelta names, agent blame, and the reviewer's own writes.

use gloss_core::blame::{blame_contents, line_hash, BLAME_REF};
use gloss_core::schema::{ActorKind, EventBody};
use gloss_core::state::{reduce, Status};
use gloss_core::write::human_actor;
use gloss_core::EventStore;
use std::path::Path;
use std::process::{Command, Stdio};

fn git(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(out.status.success(), "git {args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn repo() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    git(root, &["init", "-q", "-b", "main"]);
    git(root, &["config", "user.name", "Test Human"]);
    git(root, &["config", "user.email", "test@example.invalid"]);
    git(root, &["config", "commit.gpgsign", "false"]);
    git(root, &["config", "core.autocrlf", "false"]);
    dir
}

fn commit(root: &Path, message: &str) -> String {
    git(root, &["add", "-A"]);
    git(root, &["commit", "-q", "-m", message]);
    git(root, &["rev-parse", "HEAD"])
}

const ANNOTATION: &str = r#"{"v":1,"id":"e1","ts":"2026-01-01T00:00:01.000Z","actor":{"kind":"agent","name":"codex"},"type":"annotation.add","payload":{"annotationId":"a1","anchor":{"path":"a.ts","side":"new","rev":"WORKTREE","startLine":1,"endLine":1,"snapshot":{"lines":["one"],"before":[],"after":[],"hash":"x"}},"body":"first","severity":"info"}}"#;

#[test]
fn the_store_is_shared_by_worktrees_and_takes_over_the_old_names() {
    let dir = repo();
    let root = dir.path();
    std::fs::write(root.join("a.ts"), "one\n").unwrap();
    let sha = commit(root, "init");

    // A review made when the tool was called LocalDelta: its folder, and notes under its refs.
    let legacy = root.join(".git/localdelta");
    std::fs::create_dir_all(&legacy).unwrap();
    std::fs::write(legacy.join("events.jsonl"), format!("{ANNOTATION}\n")).unwrap();
    git(
        root,
        &[
            "notes",
            "--ref=refs/notes/localdelta/blame",
            "add",
            "-m",
            "{}",
            "HEAD",
        ],
    );
    let old_note = git(root, &["rev-parse", "refs/notes/localdelta/blame"]);

    let store = EventStore::for_repo(root).unwrap();
    let dir_of = |s: &EventStore| s.path().parent().unwrap().canonicalize().unwrap();
    assert_eq!(
        dir_of(&store),
        root.join(".git/gloss").canonicalize().unwrap()
    );
    assert!(!legacy.exists(), "the old folder moved");
    assert_eq!(store.read().unwrap().events.len(), 1);
    assert_eq!(git(root, &["rev-parse", BLAME_REF]), old_note);

    // A second open changes nothing, and a ref that already exists is never overwritten.
    git(
        root,
        &[
            "notes",
            &format!("--ref={BLAME_REF}"),
            "append",
            "-m",
            "more",
            &sha,
        ],
    );
    let new_note = git(root, &["rev-parse", BLAME_REF]);
    EventStore::for_repo(root).unwrap();
    assert_eq!(git(root, &["rev-parse", BLAME_REF]), new_note);

    // A review made when the tool was called Reviewal moves over the same way, and where both
    // old names left data behind, the newer name's is the one kept.
    let both = repo();
    let root2 = both.path();
    std::fs::write(root2.join("a.ts"), "one\n").unwrap();
    commit(root2, "init");
    for (name, lines) in [("localdelta", 1), ("reviewal", 2)] {
        let legacy = root2.join(".git").join(name);
        std::fs::create_dir_all(&legacy).unwrap();
        std::fs::write(
            legacy.join("events.jsonl"),
            format!("{ANNOTATION}\n").repeat(lines),
        )
        .unwrap();
        let note_ref = format!("--ref=refs/notes/{name}/blame");
        git(root2, &["notes", &note_ref, "add", "-m", name, "HEAD"]);
    }
    let newer_note = git(root2, &["rev-parse", "refs/notes/reviewal/blame"]);
    let store2 = EventStore::for_repo(root2).unwrap();
    assert!(
        !root2.join(".git/reviewal").exists(),
        "the old folder moved"
    );
    assert_eq!(
        std::fs::read_to_string(store2.path())
            .unwrap()
            .lines()
            .count(),
        2
    );
    assert_eq!(git(root2, &["rev-parse", BLAME_REF]), newer_note);

    // A linked worktree, and a folder inside it, read and write the same log.
    let other = dir.path().join("wt");
    git(
        root,
        &[
            "worktree",
            "add",
            "-q",
            other.to_str().unwrap(),
            "-b",
            "side",
        ],
    );
    std::fs::create_dir_all(other.join("deep/er")).unwrap();
    let from_worktree = EventStore::for_repo(&other.join("deep/er")).unwrap();
    assert_eq!(dir_of(&from_worktree), dir_of(&store));
    let me = human_actor(&other);
    assert_eq!(
        (me.kind, me.name.as_str()),
        (ActorKind::Human, "Test Human")
    );
    from_worktree.resolve(&me, "a1").unwrap();
    assert_eq!(store.read().unwrap().events.len(), 2);

    assert!(
        EventStore::for_repo(std::env::temp_dir().join("no-such-gloss-dir").as_path()).is_err()
    );
}

#[test]
fn the_reviewers_writes_read_back() {
    let dir = repo();
    let root = dir.path();
    let store = EventStore::for_repo(root).unwrap();
    std::fs::create_dir_all(store.path().parent().unwrap()).unwrap();
    std::fs::write(store.path(), format!("{ANNOTATION}\n")).unwrap();
    let me = human_actor(root);

    let before = store.version();
    store.resolve(&me, "a1").unwrap();
    assert_ne!(store.version(), before, "a write changes the version token");
    let state = reduce(&store.read().unwrap().events);
    let note = state.annotation("a1").unwrap();
    assert_eq!(note.status, Status::Resolved);
    assert_eq!(note.resolved_by.as_ref().unwrap().name, "Test Human");

    store.reopen(&me, "a1").unwrap();
    let secret = format!("see ghp_{}", "a".repeat(36));
    store.reply(&me, "a1", &secret).unwrap();
    assert!(
        store.reply(&me, "a1", " \n ").is_err(),
        "an empty reply is refused"
    );
    assert!(
        store.resolve(&me, "not an id").is_err(),
        "a bad id is never written"
    );

    let read = store.read().unwrap();
    assert!(read.skipped.is_empty());
    let state = reduce(&read.events);
    let note = state.annotation("a1").unwrap();
    assert_eq!(note.status, Status::Open);
    assert_eq!(note.resolved_by, None);
    assert_eq!(note.replies.len(), 1);
    assert_eq!(note.replies[0].body, "see [REDACTED]");
    assert_eq!(state.open_annotations().count(), 1);
    // Written as the TypeScript tools write: ids sort by time, replies carry no origin key.
    let text = std::fs::read_to_string(store.path()).unwrap();
    assert!(
        !text.contains("ghp_") && !text.contains("\"origin\""),
        "{text}"
    );
    let ids: Vec<&str> = read.events.iter().map(|e| e.id.as_str()).collect();
    let mut sorted = ids[1..].to_vec();
    sorted.sort();
    assert_eq!(&ids[1..], sorted);
    assert!(matches!(
        read.events[3].body,
        EventBody::AnnotationReply { .. }
    ));
}

#[test]
fn blame_names_the_agent_of_committed_and_pending_lines() {
    let dir = repo();
    let root = dir.path();
    let name = "src/ünï cödé.ts";
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join(name), "human one\nhuman two\n").unwrap();
    commit(root, "human");
    std::fs::write(
        root.join(name),
        "human one\nagent line\nhuman two\nlater line\n",
    )
    .unwrap();
    let agent_commit = commit(root, "agent");
    // What `gloss blame record --commit` writes: one JSON line per file, twice here (the
    // newer record wins), with a line for another file and a line that is not JSON.
    let record = |ts: &str, session: &str, path: &str, ranges: &str| {
        format!(
            r#"{{"v":1,"agent":"codex","kind":"agent","session":"{session}","ts":"{ts}","path":"{path}","ranges":{ranges}}}"#
        )
    };
    let note = [
        record("2026-01-01T00:00:00.000Z", "old", name, "[[2,2]]"),
        record("2026-01-02T00:00:00.000Z", "new", name, "[[2,2]]"),
        record(
            "2026-01-03T00:00:00.000Z",
            "other",
            "elsewhere.ts",
            "[[1,9]]",
        ),
        "not json".to_string(),
    ]
    .join("\n");
    git(
        root,
        &[
            "notes",
            &format!("--ref={BLAME_REF}"),
            "add",
            "-m",
            &note,
            "HEAD",
        ],
    );

    let store = EventStore::for_repo(root).unwrap();
    let store_dir = store.path().parent().unwrap().to_path_buf();
    std::fs::create_dir_all(&store_dir).unwrap();
    let pending = format!(
        r#"{{"v":1,"id":"b1","ts":"2026-01-04T00:00:00.000Z","actor":{{"kind":"agent","name":"claude-code","model":"opus"}},"prompt":"add a line","base":null,"files":{{"{name}":["{}"]}}}}"#,
        line_hash("  pending   line")
    );
    std::fs::write(
        store_dir.join("blame-pending.jsonl"),
        format!("garbage\n{pending}\n"),
    )
    .unwrap();

    // The buffer, not the file on disk: one more line, indented differently from its record.
    let buffer = "human one\nagent line\nhuman two\nlater line\npending line\nunknown line\n";
    let lines = blame_contents(root, &store_dir, name, buffer);
    assert_eq!(lines.len(), 6);
    let seen: Vec<(u32, bool, Option<&str>)> = lines
        .iter()
        .map(|l| {
            (
                l.line,
                l.commit.is_some(),
                l.agent.as_ref().map(|a| a.agent.as_str()),
            )
        })
        .collect();
    assert_eq!(
        seen,
        [
            (1, true, None),
            (2, true, Some("codex")),
            (3, true, None),
            (4, true, None),
            (5, false, Some("claude-code")),
            (6, false, None),
        ]
    );
    let committed = lines[1].agent.as_ref().unwrap();
    assert_eq!(committed.session.as_deref(), Some("new"));
    assert_eq!(committed.commit.as_deref(), Some(agent_commit.as_str()));
    assert_eq!(lines[1].orig_path, name);
    let waiting = lines[4].agent.as_ref().unwrap();
    assert_eq!(waiting.commit, None);
    assert_eq!(waiting.model.as_deref(), Some("opus"));
    assert_eq!(waiting.prompt.as_deref(), Some("add a line"));

    // A file git has never seen: every line is uncommitted, and still matched to its record.
    let fresh = blame_contents(root, &store_dir, "new.ts", "x\r\ny\n");
    assert_eq!(fresh.len(), 2);
    assert!(fresh
        .iter()
        .all(|l| l.commit.is_none() && l.agent.is_none()));
}
