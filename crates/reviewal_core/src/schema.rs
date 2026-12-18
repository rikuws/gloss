//! Event schema v1, shared with the TypeScript tools (`cli/src/schema.ts`).

use crate::anchor::Anchor;
use serde::{Deserialize, Serialize};

/// The version written into every event. Events with a later version are skipped on read.
pub const SCHEMA_VERSION: u32 = 1;
/// The revision name that stands for the working tree (uncommitted files).
pub const WORKTREE: &str = "WORKTREE";

/// What kind of author wrote an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActorKind {
    /// A coding agent, named by its CLI (`claude-code`, `copilot-cli`, `codex`).
    Agent,
    /// A person, named by `git config user.name`.
    Human,
    /// A GitHub user whose review comment was imported.
    Github,
}

/// Who wrote an event, and for an agent optionally which session and model.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actor {
    pub kind: ActorKind,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub model: Option<String>,
}

/// How much a note matters, least to most.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Context the reviewer should know.
    Info,
    /// An improvement that is not a problem.
    Suggestion,
    /// A likely problem.
    Warning,
    /// Must be fixed before the change lands.
    Blocker,
}

/// A pair of revisions a note or walkthrough was written against; either may be [`WORKTREE`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevRange {
    pub from: String,
    pub to: String,
}

/// What an event does. Serialised as `type` (for example `annotation.add`) and `payload`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum EventBody {
    /// A new note on the anchored lines. `origin` names the GitHub comment it was imported from,
    /// so the same comment is not imported twice.
    #[serde(rename = "annotation.add", rename_all = "camelCase")]
    AnnotationAdd {
        annotation_id: String,
        anchor: Anchor,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        range: Option<RevRange>,
        body: String,
        severity: Severity,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        origin: Option<String>,
    },
    /// A reply in a note's thread.
    #[serde(rename = "annotation.reply", rename_all = "camelCase")]
    AnnotationReply {
        annotation_id: String,
        body: String,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        origin: Option<String>,
    },
    /// Marks a note resolved.
    #[serde(rename = "annotation.resolve", rename_all = "camelCase")]
    AnnotationResolve {
        annotation_id: String,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        note: Option<String>,
    },
    /// Opens a resolved note again.
    #[serde(rename = "annotation.reopen", rename_all = "camelCase")]
    AnnotationReopen { annotation_id: String },
    /// Points at lines without a comment, optionally labelled and grouped.
    #[serde(rename = "highlight.add", rename_all = "camelCase")]
    HighlightAdd {
        highlight_id: String,
        anchor: Anchor,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        label: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        group: Option<String>,
    },
    /// Removes the listed highlights, a group's highlights, or (with neither) all of them.
    #[serde(rename = "highlight.clear", rename_all = "camelCase")]
    HighlightClear {
        #[serde(skip_serializing_if = "Option::is_none", default)]
        highlight_ids: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        group: Option<String>,
    },
    /// Starts a walkthrough of the changes in `range`, optionally limited to `paths`.
    #[serde(rename = "walkthrough.create", rename_all = "camelCase")]
    WalkthroughCreate {
        walkthrough_id: String,
        title: String,
        range: RevRange,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        paths: Option<Vec<String>>,
    },
    /// Adds the next step to a walkthrough.
    #[serde(rename = "walkthrough.step", rename_all = "camelCase")]
    WalkthroughStep {
        walkthrough_id: String,
        step_id: String,
        anchor: Anchor,
        body: String,
    },
}

/// One line of `events.jsonl`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Event {
    pub v: u32,
    pub id: String,
    pub ts: String,
    pub actor: Actor,
    #[serde(flatten)]
    pub body: EventBody,
}

impl Event {
    /// Parse and validate one JSONL line. Future schema versions are rejected, not guessed at.
    pub fn parse(line: &str) -> anyhow::Result<Self> {
        let e: Event = serde_json::from_str(line)?;
        e.validate()?;
        Ok(e)
    }

    /// What every event must satisfy, read or about to be written (TS `parseEvent`).
    pub fn validate(&self) -> anyhow::Result<()> {
        anyhow::ensure!(
            self.v == SCHEMA_VERSION,
            "unsupported schema version {}",
            self.v
        );
        anyhow::ensure!(!self.id.is_empty(), "event.id required");
        match &self.body {
            EventBody::AnnotationAdd {
                annotation_id,
                anchor,
                range,
                ..
            } => {
                validate_id(annotation_id, "annotationId")?;
                validate_anchor(anchor)?;
                if let Some(range) = range {
                    validate_range(range, "annotation.range")?;
                }
            }
            EventBody::AnnotationReply { annotation_id, .. }
            | EventBody::AnnotationResolve { annotation_id, .. }
            | EventBody::AnnotationReopen { annotation_id } => {
                validate_id(annotation_id, "annotationId")?;
            }
            EventBody::HighlightAdd { anchor, .. } | EventBody::WalkthroughStep { anchor, .. } => {
                validate_anchor(anchor)?;
            }
            EventBody::WalkthroughCreate { range, .. } => {
                validate_range(range, "walkthrough.range")?;
            }
            EventBody::HighlightClear { .. } => {}
        }
        Ok(())
    }
}

/// Ids end up in URLs and on command lines: letters, digits, `_`, `-`, `.` and `:` only.
pub fn validate_id(id: &str, what: &str) -> anyhow::Result<()> {
    let ok = !id.is_empty()
        && id.len() <= 200
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_-.:".contains(&b));
    anyhow::ensure!(ok, "{what} has characters outside [A-Za-z0-9_.:-]");
    Ok(())
}

/// A path as the log stores it: relative to the repository, `/`-separated, and never climbing
/// out of it. Events arrive from other machines (`notes pull`, imports), so this is checked on
/// every read as well as on write.
pub fn is_repo_relative(path: &str) -> bool {
    let absolute = path.starts_with('/') || path.as_bytes().get(1) == Some(&b':');
    if path.is_empty() || absolute || path.contains(['\\', '\0']) {
        return false;
    }
    path.split('/')
        .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// A revision as the log stores it: `WORKTREE`, a sha, or a ref expression such as `HEAD~1`.
/// Revisions are handed to git, so one may not look like an option (leading `-`), hold
/// whitespace or control characters, or contain `:` (which would turn `<rev>:<path>` into a
/// different object name).
pub fn is_safe_rev(rev: &str) -> bool {
    !rev.is_empty()
        && rev.chars().count() <= 255
        && !rev.starts_with('-')
        && !rev
            .chars()
            .any(|c| c == ':' || c == '\u{feff}' || c.is_whitespace() || c.is_control())
}

fn validate_range(range: &RevRange, what: &str) -> anyhow::Result<()> {
    anyhow::ensure!(
        is_safe_rev(&range.from) && is_safe_rev(&range.to),
        "{what} must hold plain revisions"
    );
    Ok(())
}

fn validate_anchor(anchor: &Anchor) -> anyhow::Result<()> {
    anyhow::ensure!(
        is_repo_relative(&anchor.path),
        "anchor.path must be a normalized repository-relative path"
    );
    anyhow::ensure!(
        is_safe_rev(&anchor.rev),
        "anchor.rev must be a plain revision"
    );
    anyhow::ensure!(
        anchor.start_line >= 1 && anchor.end_line >= anchor.start_line,
        "anchor line range invalid"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_must_stay_inside_the_repository() {
        for ok in ["a.ts", "src/a.ts", "a b/c.d", "..a/b", "a../b"] {
            assert!(is_repo_relative(ok), "{ok}");
        }
        for bad in [
            "",
            "/etc/passwd",
            "../a",
            "a/../../etc/passwd",
            "a/./b",
            "a//b",
            "a/",
            "a\\b",
            "C:/x",
        ] {
            assert!(!is_repo_relative(bad), "{bad}");
        }
    }

    #[test]
    fn revisions_are_plain() {
        for ok in ["WORKTREE", "HEAD", "HEAD~1", "main", "origin/main", "@{u}"] {
            assert!(is_safe_rev(ok), "{ok}");
        }
        let long = "x".repeat(300);
        for bad in [
            "",
            "-x",
            "--output=/tmp/evil",
            "a b",
            "a\nb",
            "a\rb",
            "HEAD:x",
            "a\0b",
            &long,
        ] {
            assert!(!is_safe_rev(bad), "{bad:?}");
        }
    }

    #[test]
    fn ids_are_plain() {
        assert!(validate_id("a0k3x9q2c000deadbeef", "id").is_ok());
        assert!(validate_id("github:x.y-1", "id").is_ok());
        for bad in ["", "a b", "a&calc", "a|b", "%PATH%", "a^b", "a\"b"] {
            assert!(validate_id(bad, "id").is_err(), "{bad}");
        }
    }
}
