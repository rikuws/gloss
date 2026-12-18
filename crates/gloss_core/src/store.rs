//! The append-only event log at `<git-common-dir>/gloss/events.jsonl`, shared with the
//! `gloss` CLI and MCP server. Same lock protocol as `cli/src/store.ts`: an `events.lock` file
//! created with O_EXCL, stale after 10 s, and each batch written with a single append.

use crate::schema::Event;
use std::fs::{self, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime};

/// Earlier names, newest first: Reviewal until 2026-12-18, LocalDelta until 2026-12-11.
const LEGACY_NAMES: [&str; 2] = ["reviewal", "localdelta"];

/// A repo reviewed under an earlier name keeps its notes in `<git-common-dir>/<old name>` and
/// `refs/notes/<old name>/*`: move them over once, on first use. Where two old names are
/// present, the newer one wins. The CLI's `src/store.ts` does the same, so whichever runs first
/// migrates.
fn migrate_legacy_store(cwd: &Path, common: &Path, dir: &Path) {
    let packed_refs = fs::read_to_string(common.join("packed-refs")).unwrap_or_default();
    for legacy_name in LEGACY_NAMES {
        let legacy = common.join(legacy_name);
        if !dir.exists() && legacy.exists() {
            if let Err(err) = fs::rename(&legacy, dir) {
                if !dir.exists() {
                    log::warn!(
                        "Gloss: could not move {} to {}: {err}",
                        legacy.display(),
                        dir.display()
                    );
                    return;
                }
            }
        }
        // Only when the old refs are there to copy: this runs on every open.
        if common.join("refs/notes").join(legacy_name).exists()
            || packed_refs.contains(&format!("refs/notes/{legacy_name}/"))
        {
            migrate_legacy_refs(cwd, legacy_name);
        }
    }
}

/// Copy `refs/notes/<old name>/*` to `refs/notes/gloss/*` where the new ref does not exist
/// yet. Run on every open, not only when the folder moves: the folder and the refs can be
/// migrated by different tools at different times.
fn migrate_legacy_refs(cwd: &Path, legacy_name: &str) {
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
            format!("refs/notes/{legacy_name}/{name}"),
            format!("refs/notes/gloss/{name}"),
        );
        let rev = |r: &str| git(&["rev-parse", "--verify", "--quiet", r]);
        if let (Some(sha), None) = (rev(&old), rev(&new)) {
            // The zero old value makes git refuse if the ref appeared in the meantime.
            let zero = "0".repeat(sha.len());
            let _ = git(&["update-ref", &new, &sha, &zero]);
        }
    }
}

/// What [`EventStore::read`] found in the log.
pub struct ReadResult {
    pub events: Vec<Event>,
    /// (1-based line, error) for lines that could not be parsed (torn writes, future versions).
    pub skipped: Vec<(usize, String)>,
}

/// The event log of one repository.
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
        let dir = common.join("gloss");
        migrate_legacy_store(cwd, &common, &dir);
        Ok(Self::at(dir))
    }

    /// The store in `dir` (a `gloss` folder), without looking for a repository or migrating.
    pub fn at(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The log file, `events.jsonl`. It may not exist yet.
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

    /// Read every event. A missing log is empty; lines that cannot be parsed are reported in
    /// `skipped`, and an event id seen twice is kept once.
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

    /// Validate `events` and append them under the lock, in one write.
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
        // Read and write, not append: Windows gives an append handle no right to truncate, so
        // the rollback below would fail there. The lock makes this the only writer.
        let mut options = OpenOptions::new();
        options.create(true).read(true).write(true).truncate(false);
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
        f.seek(SeekFrom::Start(len))?;
        if let Err(err) = f.write_all(&data).and_then(|_| f.sync_data()) {
            // Leave no half-written batch behind.
            let _ = f.set_len(len);
            return Err(err.into());
        }
        Ok(())
    }
}

/// The `events.lock` file: created with O_EXCL and holding its owner's token, removed when
/// dropped (also on a panic or an early return) if it is still the owner's. Shared with the
/// TypeScript writer, so it stays a plain file.
struct Lock {
    path: PathBuf,
    token: String,
}

const LOCK_STALE: Duration = Duration::from_secs(10);
const LOCK_WAIT: Duration = Duration::from_secs(5);

impl Lock {
    fn acquire(path: &Path) -> anyhow::Result<Self> {
        let deadline = Instant::now() + LOCK_WAIT;
        let token = format!("{}-{}", std::process::id(), crate::write::new_id(""));
        loop {
            match OpenOptions::new().write(true).create_new(true).open(path) {
                Ok(mut file) => {
                    let lock = Self {
                        path: path.to_path_buf(),
                        token,
                    };
                    file.write_all(lock.token.as_bytes())?;
                    return Ok(lock);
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
        // Only our own lock: if we were so slow that it was declared stale and taken over,
        // the file there now belongs to someone else.
        if fs::read_to_string(&self.path).is_ok_and(|held| held == self.token) {
            let _ = fs::remove_file(&self.path);
        }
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

/// Remove a lock whose writer died. Waiters must not each unlink (or rename away) what they
/// believe is the stale lock: the second would take the fresh lock the first had just created.
/// So breaking is itself exclusive: a waiter takes `events.lock.break` (O_EXCL), looks at the
/// lock again, and removes it only if it is still stale. While the breaker is held nobody else
/// removes a lock, so a lock seen stale inside it cannot have been replaced by a fresh one.
/// A breaker left behind by a crash is removed by age; that needs two crashes in a row to race.
fn break_stale_lock(path: &Path) {
    let stale = |p: &Path| lock_age(p).is_some_and(|age| age > LOCK_STALE);
    if !stale(path) {
        return;
    }
    let mut breaker = path.as_os_str().to_owned();
    breaker.push(".break");
    let breaker = PathBuf::from(breaker);
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&breaker)
    {
        Ok(_) => {
            if stale(path) {
                let _ = fs::remove_file(path);
            }
            let _ = fs::remove_file(&breaker);
        }
        Err(_) if stale(&breaker) => {
            let _ = fs::remove_file(&breaker);
        }
        Err(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::schema::{Actor, ActorKind, EventBody};

    fn store(name: &str) -> EventStore {
        let dir = std::env::temp_dir().join(format!("gloss-store-{name}-{}", std::process::id()));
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
        // While someone else is breaking it, we keep out.
        let breaker = s.dir.join("events.lock.break");
        fs::write(&breaker, b"").unwrap();
        break_stale_lock(&lock);
        assert!(lock.exists() && breaker.exists());
        fs::remove_file(&breaker).unwrap();
        break_stale_lock(&lock);
        assert!(!lock.exists() && !breaker.exists());
        s.append(&[reopen("e1")]).unwrap();
        assert_eq!(s.read().unwrap().events.len(), 1);
        let _ = fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn a_lock_taken_over_by_someone_else_is_not_removed() {
        let s = store("owner");
        fs::create_dir_all(&s.dir).unwrap();
        let path = s.dir.join("events.lock");
        let lock = Lock::acquire(&path).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), lock.token);
        // Declared stale and re-taken by another writer while we were slow.
        fs::write(&path, b"someone-else").unwrap();
        drop(lock);
        assert!(path.exists());
        fs::remove_file(&path).unwrap();
        drop(Lock::acquire(&path).unwrap());
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn a_failed_append_can_follow_existing_events() {
        let s = store("seek");
        s.append(&[reopen("e1")]).unwrap();
        s.append(&[reopen("e2"), reopen("e3")]).unwrap();
        let ids: Vec<String> = s.read().unwrap().events.into_iter().map(|e| e.id).collect();
        assert_eq!(ids, ["e1", "e2", "e3"]);
        let _ = fs::remove_dir_all(&s.dir);
    }
}
