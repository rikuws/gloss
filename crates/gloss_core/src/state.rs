//! Materialised view of the event log: a port of `cli/src/state.ts`.

use crate::anchor::Anchor;
use crate::schema::{Actor, Event, EventBody, RevRange, Severity};
use std::collections::{BTreeSet, HashSet};

/// A reply in a note's thread.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub id: String,
    pub ts: String,
    pub actor: Actor,
    pub body: String,
}

/// Whether a note still needs attention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    /// Not resolved yet, or reopened.
    Open,
    /// Resolved by `resolved_by`.
    Resolved,
}

/// A note: its anchor, text, severity, status and thread.
#[derive(Clone, Debug, PartialEq)]
pub struct Annotation {
    pub id: String,
    pub created_at: String,
    pub actor: Actor,
    pub anchor: Anchor,
    pub range: Option<RevRange>,
    pub body: String,
    pub severity: Severity,
    pub status: Status,
    pub resolved_by: Option<Actor>,
    pub replies: Vec<Reply>,
    pub origin: Option<String>,
}

/// Lines pointed at without a comment.
#[derive(Clone, Debug, PartialEq)]
pub struct Highlight {
    pub id: String,
    pub created_at: String,
    pub actor: Actor,
    pub anchor: Anchor,
    pub label: Option<String>,
    pub group: Option<String>,
}

/// One step of a walkthrough; `n` counts from 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub id: String,
    pub n: usize,
    pub anchor: Anchor,
    pub body: String,
    pub actor: Actor,
}

/// A numbered tour of a change, in the order its steps were added.
#[derive(Clone, Debug, PartialEq)]
pub struct Walkthrough {
    pub id: String,
    pub title: String,
    pub range: RevRange,
    pub paths: Option<Vec<String>>,
    pub actor: Actor,
    pub created_at: String,
    pub steps: Vec<Step>,
}

/// Insertion-ordered collections, matching the iteration order of JavaScript `Map`s in the reference.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub annotations: Vec<Annotation>,
    pub highlights: Vec<Highlight>,
    pub walkthroughs: Vec<Walkthrough>,
    pub origins: BTreeSet<String>,
}

impl State {
    /// The note with exactly this id.
    pub fn annotation(&self, id: &str) -> Option<&Annotation> {
        self.annotations.iter().find(|a| a.id == id)
    }
    /// The notes that are not resolved, in the order they were added.
    pub fn open_annotations(&self) -> impl Iterator<Item = &Annotation> {
        self.annotations.iter().filter(|a| a.status == Status::Open)
    }
}

/// Replay `events` into the current review. Events are applied in timestamp order (then id),
/// whatever order the log holds them in, and ones that refer to something unknown are ignored.
pub fn reduce(events: &[Event]) -> State {
    let mut sorted: Vec<&Event> = events.iter().collect();
    // Same order as TS: timestamp, then id (ids are time-sortable and unique).
    sorted.sort_by(|a, b| a.ts.cmp(&b.ts).then_with(|| a.id.cmp(&b.id)));
    let mut s = State::default();
    let mut seen_annotations: HashSet<String> = HashSet::new();
    for e in sorted {
        apply(&mut s, e, &mut seen_annotations);
    }
    s
}

fn apply(s: &mut State, e: &Event, seen: &mut HashSet<String>) {
    match &e.body {
        EventBody::AnnotationAdd {
            annotation_id,
            anchor,
            range,
            body,
            severity,
            origin,
        } => {
            if !seen.insert(annotation_id.clone()) {
                return;
            }
            if let Some(o) = origin {
                s.origins.insert(o.clone());
            }
            s.annotations.push(Annotation {
                id: annotation_id.clone(),
                created_at: e.ts.clone(),
                actor: e.actor.clone(),
                anchor: anchor.clone(),
                range: range.clone(),
                body: body.clone(),
                severity: *severity,
                status: Status::Open,
                resolved_by: None,
                replies: Vec::new(),
                origin: origin.clone(),
            });
        }
        EventBody::AnnotationReply {
            annotation_id,
            body,
            origin,
        } => {
            if let Some(a) = s.annotations.iter_mut().find(|a| &a.id == annotation_id) {
                a.replies.push(Reply {
                    id: e.id.clone(),
                    ts: e.ts.clone(),
                    actor: e.actor.clone(),
                    body: body.clone(),
                });
                if let Some(o) = origin {
                    s.origins.insert(o.clone());
                }
            }
        }
        EventBody::AnnotationResolve { annotation_id, .. } => {
            if let Some(a) = s.annotations.iter_mut().find(|a| &a.id == annotation_id) {
                a.status = Status::Resolved;
                a.resolved_by = Some(e.actor.clone());
            }
        }
        EventBody::AnnotationReopen { annotation_id } => {
            if let Some(a) = s.annotations.iter_mut().find(|a| &a.id == annotation_id) {
                a.status = Status::Open;
                a.resolved_by = None;
            }
        }
        EventBody::HighlightAdd {
            highlight_id,
            anchor,
            label,
            group,
        } => {
            let h = Highlight {
                id: highlight_id.clone(),
                created_at: e.ts.clone(),
                actor: e.actor.clone(),
                anchor: anchor.clone(),
                label: label.clone(),
                group: group.clone(),
            };
            // JS Map.set on an existing key keeps its position and replaces the value.
            match s.highlights.iter_mut().find(|x| &x.id == highlight_id) {
                Some(existing) => *existing = h,
                None => s.highlights.push(h),
            }
        }
        EventBody::HighlightClear {
            highlight_ids,
            group,
        } => {
            let all = highlight_ids.is_none() && group.is_none();
            s.highlights.retain(|h| {
                let by_id = highlight_ids
                    .as_ref()
                    .is_some_and(|ids| ids.contains(&h.id));
                let by_group = group.is_some() && h.group == *group;
                !(by_id || by_group || all)
            });
        }
        EventBody::WalkthroughCreate {
            walkthrough_id,
            title,
            range,
            paths,
        } => {
            if s.walkthroughs.iter().any(|w| &w.id == walkthrough_id) {
                return;
            }
            s.walkthroughs.push(Walkthrough {
                id: walkthrough_id.clone(),
                title: title.clone(),
                range: range.clone(),
                paths: paths.clone(),
                actor: e.actor.clone(),
                created_at: e.ts.clone(),
                steps: Vec::new(),
            });
        }
        EventBody::WalkthroughStep {
            walkthrough_id,
            step_id,
            anchor,
            body,
        } => {
            if let Some(w) = s.walkthroughs.iter_mut().find(|w| &w.id == walkthrough_id) {
                let n = w.steps.len() + 1;
                w.steps.push(Step {
                    id: step_id.clone(),
                    n,
                    anchor: anchor.clone(),
                    body: body.clone(),
                    actor: e.actor.clone(),
                });
            }
        }
    }
}
