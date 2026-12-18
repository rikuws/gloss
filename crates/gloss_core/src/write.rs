//! Creating events from the app (resolve, reopen, reply), in exactly the format the TypeScript tools
//! write: ids are `<prefix><9 base36 ms><3 base36 seq><8 hex>`, timestamps are JavaScript
//! `toISOString()` (UTC, milliseconds, `Z`).

use crate::redact::redact;
use crate::schema::{Actor, ActorKind, Event, EventBody, SCHEMA_VERSION};
use crate::store::EventStore;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::path::Path;
use std::process::Command;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static SEQ: Mutex<(u128, u32)> = Mutex::new((0, 0));

fn base36(mut n: u128, width: usize) -> String {
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut out = Vec::new();
    while n > 0 {
        out.push(digits[(n % 36) as usize]);
        n /= 36;
    }
    while out.len() < width {
        out.push(b'0');
    }
    out.reverse();
    String::from_utf8(out).unwrap_or_default()
}

/// Time-sortable unique id, same shape as the TypeScript `newId()`.
pub fn new_id(prefix: &str) -> String {
    // The clock is read under the lock and never runs backwards here, so ids from one process
    // sort in the order they were made, across threads too.
    let (ms, seq) = {
        let mut s = SEQ.lock().unwrap_or_else(|e| e.into_inner());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let ms = now.max(s.0);
        s.1 = if s.0 == ms { s.1 + 1 } else { 0 };
        s.0 = ms;
        (ms, s.1)
    };
    let mut h = RandomState::new().build_hasher();
    h.write_u128(ms);
    h.write_u32(seq);
    let rand = (h.finish() & 0xffff_ffff) as u32;
    format!(
        "{prefix}{}{}{rand:08x}",
        base36(ms, 9),
        base36(seq as u128, 3)
    )
}

/// `new Date().toISOString()`: `2026-12-11T09:05:03.123Z`.
pub fn now_iso() -> String {
    let d = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    iso_from_millis(d.as_millis() as i64)
}

/// Milliseconds since the Unix epoch as JavaScript's `toISOString()` writes them.
pub fn iso_from_millis(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let millis = ms.rem_euclid(1000);
    let days = secs.div_euclid(86_400);
    let sod = secs.rem_euclid(86_400);
    // Civil-from-days (Howard Hinnant).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{millis:03}Z",
        sod / 3600,
        sod % 3600 / 60,
        sod % 60
    )
}

/// The human reviewing in the app, as `git config user.name` (like the TS `resolveActor`).
pub fn human_actor(repo_root: &Path) -> Actor {
    let name = Command::new("git")
        .args(["config", "--get", "user.name"])
        .current_dir(repo_root)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| {
            // USER on Unix, USERNAME on Windows; an empty value is no name.
            ["USER", "USERNAME"]
                .into_iter()
                .filter_map(|var| std::env::var(var).ok())
                .map(|name| name.trim().to_string())
                .find(|name| !name.is_empty())
        })
        .unwrap_or_else(|| "unknown".into());
    Actor {
        kind: ActorKind::Human,
        name,
        session: None,
        model: None,
    }
}

/// A new event by `actor`, with a fresh id and the current time.
pub fn event(actor: &Actor, body: EventBody) -> Event {
    Event {
        v: SCHEMA_VERSION,
        id: new_id(""),
        ts: now_iso(),
        actor: actor.clone(),
        body,
    }
}

impl EventStore {
    /// Append an event that resolves the note.
    pub fn resolve(&self, actor: &Actor, annotation_id: &str) -> anyhow::Result<()> {
        self.append(&[event(
            actor,
            EventBody::AnnotationResolve {
                annotation_id: annotation_id.into(),
                note: None,
            },
        )])
    }

    /// Append an event that reopens the note.
    pub fn reopen(&self, actor: &Actor, annotation_id: &str) -> anyhow::Result<()> {
        self.append(&[event(
            actor,
            EventBody::AnnotationReopen {
                annotation_id: annotation_id.into(),
            },
        )])
    }

    /// Append a reply to the note's thread. An empty reply is an error.
    pub fn reply(&self, actor: &Actor, annotation_id: &str, body: &str) -> anyhow::Result<()> {
        anyhow::ensure!(!body.trim().is_empty(), "reply is empty");
        self.append(&[event(
            actor,
            EventBody::AnnotationReply {
                annotation_id: annotation_id.into(),
                body: redact(body),
                origin: None,
            },
        )])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iso_matches_javascript() {
        assert_eq!(iso_from_millis(0), "1970-01-01T00:00:00.000Z");
        assert_eq!(
            iso_from_millis(1_796_983_503_123),
            "2026-12-11T10:05:03.123Z"
        );
        assert_eq!(iso_from_millis(951_782_400_000), "2000-02-29T00:00:00.000Z");
    }

    #[test]
    fn ids_are_unique_and_sortable() {
        let a = new_id("a");
        let b = new_id("a");
        assert_ne!(a, b);
        assert_eq!(a.len(), 1 + 9 + 3 + 8);
        // Prefix, then milliseconds, then a counter within the millisecond: later ids sort later.
        assert!(a[..13] < b[..13], "{a} then {b}");
    }
}
