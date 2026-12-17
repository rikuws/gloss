//! The append-only event log at `<git-common-dir>/reviewal/events.jsonl`, shared with the
//! `reviewal` CLI and MCP server. Same lock protocol as `src/store.ts`: an `events.lock` file
//! created with O_EXCL, stale after 10 s, and each batch written with a single append.

use crate::schema::Event;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

/// Reviewal was called LocalDelta until 2026-12-11. A repo reviewed before then keeps its notes in
/// `<git-common-dir>/localdelta` and `refs/notes/localdelta/*`: move them over once, on first use.
/// The CLI's `src/store.ts` does the same, so whichever runs first migrates.
fn migrate_legacy_store(cwd: &Path, common: &Path, dir: &Path) {
    let legacy = common.join("localdelta");
    if !dir.exists() && legacy.exists() {
        if let Err(err) = fs::rename(&legacy, dir) {
            if !dir.exists() {
                log::warn!(
                    "Reviewal: could not move {} to {}: {err}",
                    legacy.display(),
                    dir.display()
                );
                return;
            }
        }
    }
    // Only when the old refs are there to copy: this runs on every open.
    let packed = || {
        fs::read_to_string(common.join("packed-refs"))
            .is_ok_and(|refs| refs.contains("refs/notes/localdelta/"))
    };
    if common.join("refs/notes/localdelta").exists() || packed() {
        migrate_legacy_refs(cwd);
    }
}

/// Copy `refs/notes/localdelta/*` to `refs/notes/reviewal/*` where the new ref does not exist
/// yet. Run on every open, not only when the folder moves: the folder and the refs can be
/// migrated by different tools at different times.
fn migrate_legacy_refs(cwd: &Path) {
    let git = |args: &[&str]| {
        Command::new("git")
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    for name in ["events", "blame"] {
        let (old, new) = (
            format!("refs/notes/localdelta/{name}"),
            format!("refs/notes/reviewal/{name}"),
        );
        let rev = |r: &str| git(&["rev-parse", "--verify", "--quiet", r]);
        if let (Some(sha), None) = (rev(&old), rev(&new)) {
            // The zero old value makes git refuse if the ref appeared in the meantime.
            let zero = "0".repeat(sha.len());
            let _ = git(&["update-ref", &new, &sha, &zero]);
        }
    }
}

pub struct ReadResult {
    pub events: Vec<Event>,
    /// (1-based line, error) for lines that could not be parsed (torn writes, future versions).
    pub skipped: Vec<(usize, String)>,
}

#[derive(Clone, Debug)]
pub struct EventStore {
    dir: PathBuf,
}

impl EventStore {
    /// Locate the store for the repository containing `cwd` (worktrees share the common dir).
    pub fn for_repo(cwd: &Path) -> anyhow::Result<Self> {
        let out = Command::new("git")
            .args(["rev-parse", "--git-common-dir"])
            .current_dir(cwd)
            .env("GIT_OPTIONAL_LOCKS", "0")
            .output()?;
        anyhow::ensure!(
            out.status.success(),
            "not a git repository: {}",
            cwd.display()
        );
        let common = cwd.join(String::from_utf8(out.stdout)?.trim());
        let dir = common.join("reviewal");
        migrate_legacy_store(cwd, &common, &dir);
        Ok(Self::at(dir))
    }

    pub fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join("events.jsonl")
    }

    /// Cheap change token (mtime + size), the same idea as the TS `version()`.
    pub fn version(&self) -> (Option<SystemTime>, u64) {
        match fs::metadata(self.path()) {
            Ok(m) => (m.modified().ok(), m.len()),
            Err(_) => (None, 0),
        }
    }

    pub fn read(&self) -> anyhow::Result<ReadResult> {
        // Bytes, not a string: a write torn inside a multi-byte character spoils its own line
        // only, never the whole log.
        let bytes = match fs::read(self.path()) {
            Ok(b) => b,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(e.into()),
        };
        let mut events = Vec::new();
        let mut skipped = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (i, raw) in bytes.split(|b| *b == b'\n').enumerate() {
            let line = match std::str::from_utf8(raw) {
                Ok(line) => line,
                Err(err) => {
                    skipped.push((i + 1, format!("not UTF-8: {err}")));
                    continue;
                }
            };
            if line.trim().is_empty() {
                continue;
            }
            match Event::parse(line) {
                Ok(e) => {
                    if seen.insert(e.id.clone()) {
                        events.push(e);
                    }
                }
                Err(err) => skipped.push((i + 1, err.to_string())),
            }
        }
        Ok(ReadResult { events, skipped })
    }

    pub fn append(&self, events: &[Event]) -> anyhow::Result<()> {
        if events.is_empty() {
            return Ok(());
        }
        // Never write something that could not be read back.
        for e in events {
            e.validate()?;
        }
        fs::create_dir_all(&self.dir)?;
        let mut data = String::new();
        for e in events {
            data.push_str(&serde_json::to_string(e)?);
            data.push('\n');
        }
        let _lock = Lock::acquire(&self.dir.join("events.lock"))?;
        let mut options = OpenOptions::new();
        options.create(true).read(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            // Private from the moment it exists, whatever the umask.
            options.mode(0o600);
        }
        let mut f = options.open(self.path())?;
        let len = f.metadata()?.len();
        // A crashed writer can leave a last line without its newline. Start on a fresh line,
        // so the torn one stays the only casualty.
        let mut data = data.into_bytes();
        if len > 0 {
            let mut last = [0u8; 1];
            f.seek(SeekFrom::Start(len - 1))?;
            f.read_exact(&mut last)?;
            if last[0] != b'\n' {
                data.insert(0, b'\n');
            }
        }
        if let Err(err) = f.write_all(&data).and_then(|_| f.sync_data()) {
            // Leave no half-written batch behind.
            let _ = f.set_len(len);
            return Err(err.into());
        }
        Ok(())
    }
}

/// The `events.lock` file: created with O_EXCL, removed when dropped (also on a panic or an
/// early return). Shared with the TypeScript writer, so it stays a plain file.
struct Lock {
    path: PathBuf,
}

const LOCK_STALE: Duration = Duration::from_secs(10);
const LOCK_WAIT: Duration = Duration::from_secs(5);

impl Lock {
    fn acquire(path: &Path) -> anyhow::Result<Self> {
        let deadline = Instant::now() + LOCK_WAIT;
        loop {
            match OpenOptions::new().write(true).create_new(true).open(path) {
                Ok(_) => {
                    return Ok(Self {
                        path: path.to_path_buf(),
                    })
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    break_stale_lock(path);
                    anyhow::ensure!(
                        Instant::now() < deadline,
                        "timed out waiting for {}",
                        path.display()
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn lock_age(path: &Path) -> Option<Duration> {
    // The lock file itself, not what a symlink in its place points at.
    fs::symlink_metadata(path)
        .ok()?
        .modified()
        .ok()?
        .elapsed()
        .ok()
}

/// Remove a lock whose writer died. Two waiters can both see a stale lock; if each simply
/// unlinked it, the second would delete the lock the first had just taken. So a waiter first
/// renames the lock to a name of its own (only one rename of a given file succeeds) and deletes
/// it only if what it got really is the stale one; a fresh lock caught by mistake goes back.
fn break_stale_lock(path: &Path) {
    let stale = |p: &Path| lock_age(p).is_some_and(|age| age > LOCK_STALE);
    if !stale(path) {
        return;
    }
    let mine = path.with_extension(format!(
        "stale-{}-{}",
        std::process::id(),
        crate::write::new_id("")
    ));
    if fs::rename(path, &mine).is_err() {
        return; // someone else got there first
    }
    if !stale(&mine) {
        // Fresh after all: put it back, unless someone has taken its place meanwhile.
        let _ = fs::hard_link(&mine, path);
    }
    let _ = fs::remove_file(&mine);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Actor, ActorKind, EventBody};

    fn store(name: &str) -> EventStore {
        let dir =
            std::env::temp_dir().join(format!("reviewal-store-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        EventStore::at(dir)
    }

    fn reopen(id: &str) -> Event {
        Event {
            v: crate::schema::SCHEMA_VERSION,
            id: id.into(),
            ts: "2026-01-01T00:00:00Z".into(),
            actor: Actor {
                kind: ActorKind::Human,
                name: "Dev".into(),
                session: None,
                model: None,
            },
            body: EventBody::AnnotationReopen {
                annotation_id: "a1".into(),
            },
        }
    }

    #[test]
    fn an_append_after_a_torn_line_starts_on_its_own_line() {
        let s = store("torn");
        s.append(&[reopen("e1")]).unwrap();
        // A crashed writer: half an event, cut inside a multi-byte character, no newline.
        let mut f = OpenOptions::new().append(true).open(s.path()).unwrap();
        f.write_all(b"{\"v\":1,\"id\":\"torn\",\"note\":\"caf\xc3")
            .unwrap();
        drop(f);
        s.append(&[reopen("e2")]).unwrap();
        let read = s.read().unwrap();
        let ids: Vec<&str> = read.events.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["e1", "e2"]);
        assert_eq!(read.skipped.len(), 1);
        assert_eq!(read.skipped[0].0, 2);
        let _ = fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn invalid_events_are_not_written() {
        let s = store("invalid");
        let mut bad = reopen("e1");
        bad.body = EventBody::AnnotationReopen {
            annotation_id: "a1 & calc".into(),
        };
        assert!(s.append(&[reopen("ok"), bad]).is_err());
        assert!(s.read().unwrap().events.is_empty());
        let _ = fs::remove_dir_all(&s.dir);
    }

    #[cfg(unix)]
    #[test]
    fn the_log_is_private_and_the_lock_is_released() {
        use std::os::unix::fs::PermissionsExt;
        let s = store("mode");
        s.append(&[reopen("e1")]).unwrap();
        let mode = fs::metadata(s.path()).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert!(!s.dir.join("events.lock").exists());
        let _ = fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn a_stale_lock_is_broken_and_a_fresh_one_is_respected() {
        let s = store("lock");
        fs::create_dir_all(&s.dir).unwrap();
        let lock = s.dir.join("events.lock");
        // Fresh: left alone.
        fs::write(&lock, b"").unwrap();
        break_stale_lock(&lock);
        assert!(lock.exists());
        // Stale: an old modification time.
        let old = SystemTime::now() - Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(&lock)
            .unwrap()
            .set_modified(old)
            .unwrap();
        break_stale_lock(&lock);
        assert!(!lock.exists());
        s.append(&[reopen("e1")]).unwrap();
        assert_eq!(s.read().unwrap().events.len(), 1);
        let _ = fs::remove_dir_all(&s.dir);
    }
}
