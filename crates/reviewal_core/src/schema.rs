//! Event schema v1, shared with the TypeScript tools (`src/schema.ts` in Reviewal).

use crate::anchor::Anchor;
use serde::{Deserialize, Serialize};

pub const SCHEMA_VERSION: u32 = 1;
pub const WORKTREE: &str = "WORKTREE";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ActorKind {
    Agent,
    Human,
    Github,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Actor {
    pub kind: ActorKind,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub session: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub model: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Suggestion,
    Warning,
    Blocker,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevRange {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "payload")]
pub enum EventBody {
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
    #[serde(rename = "annotation.reply", rename_all = "camelCase")]
    AnnotationReply {
        annotation_id: String,
        body: String,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        origin: Option<String>,
    },
    #[serde(rename = "annotation.resolve", rename_all = "camelCase")]
    AnnotationResolve {
        annotation_id: String,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        note: Option<String>,
    },
    #[serde(rename = "annotation.reopen", rename_all = "camelCase")]
    AnnotationReopen { annotation_id: String },
    #[serde(rename = "highlight.add", rename_all = "camelCase")]
    HighlightAdd {
        highlight_id: String,
        anchor: Anchor,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        label: Option<String>,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        group: Option<String>,
    },
    #[serde(rename = "highlight.clear", rename_all = "camelCase")]
    HighlightClear {
        #[serde(skip_serializing_if = "Option::is_none", default)]
        highlight_ids: Option<Vec<String>>,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        group: Option<String>,
    },
    #[serde(rename = "walkthrough.create", rename_all = "camelCase")]
    WalkthroughCreate {
        walkthrough_id: String,
        title: String,
        range: RevRange,
        #[serde(skip_serializing_if = "Option::is_none", default)]
        paths: Option<Vec<String>>,
    },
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
        anyhow::ensure!(e.v == SCHEMA_VERSION, "unsupported schema version {}", e.v);
        anyhow::ensure!(!e.id.is_empty(), "event.id required");
        if let EventBody::AnnotationAdd { anchor, .. }
        | EventBody::HighlightAdd { anchor, .. }
        | EventBody::WalkthroughStep { anchor, .. } = &e.body
        {
            anyhow::ensure!(
                anchor.start_line >= 1 && anchor.end_line >= anchor.start_line,
                "anchor line range invalid"
            );
        }
        Ok(e)
    }
}
