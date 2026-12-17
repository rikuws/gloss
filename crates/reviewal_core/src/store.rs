//! The append-only event log at `<git-common-dir>/reviewal/events.jsonl`, shared with the
//! `reviewal` CLI and MCP server. Same lock protocol as `src/store.ts`: an `events.lock` file
//! created with O_EXCL, stale after 10 s, and each batch written with a single append.

use crate::schema::Event;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, SystemTime};

/// Reviewal was called LocalDelta until 2026-12-11. A repo reviewed before then keeps its notes in
/// `<git-common-dir>/localdelta` and `refs/notes/localdelta/*`: move them over once, on first use.
/// The CLI's `src/store.ts` does the same, so whichever runs first migrates.
fn migrate_legacy_store(cwd: &Path, common: &Path, dir: &Path) {
    let legacy = common.join("localdelta");
    if dir.exists() || !legacy.exists() {
        return;
    }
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
    let rev = |r: &str| {
        Command::new("git")
            .args(["rev-parse", "--verify", "--quiet", r])
            .current_dir(cwd)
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
        if let (Some(sha), None) = (rev(&old), rev(&new)) {
            let _ = Command::new("git")
                .args(["update-ref", &new, &sha])
                .current_dir(cwd)
                .status();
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
        let text = match fs::read_to_string(self.path()) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e.into()),
        };
        let mut events = Vec::new();
        let mut skipped = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (i, line) in text.split('\n').enumerate() {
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
        fs::create_dir_all(&self.dir)?;
        let mut data = String::new();
        for e in events {
            data.push_str(&serde_json::to_string(e)?);
            data.push('\n');
        }
        let lock = self.dir.join("events.lock");
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            match OpenOptions::new().write(true).create_new(true).open(&lock) {
                Ok(_) => break,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                    let stale = fs::metadata(&lock)
                        .ok()
                        .and_then(|m| m.modified().ok())
                        .and_then(|t| t.elapsed().ok())
                        .is_some_and(|age| age > Duration::from_secs(10));
                    if stale {
                        let _ = fs::remove_file(&lock);
                    }
                    anyhow::ensure!(
                        Instant::now() < deadline,
                        "timed out waiting for {}",
                        lock.display()
                    );
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(e.into()),
            }
        }
        let result = (|| -> anyhow::Result<()> {
            let mut f = OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.path())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
            }
            f.write_all(data.as_bytes())?;
            Ok(())
        })();
        let _ = fs::remove_file(&lock);
        result
    }
}
