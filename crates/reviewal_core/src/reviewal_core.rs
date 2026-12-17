//! Reviewal core for Reviewal: the review store, reducer and content-based anchors.
//!
//! This is a port of the TypeScript reference in `cli/src` in this repo (schema v1). Both read and
//! write the same `<git-common-dir>/reviewal/events.jsonl`, so agents can keep using the
//! `reviewal` CLI and MCP server while the IDE shows and edits the same notes.
//! `tests/vectors.rs` checks this crate against vectors generated from the TypeScript code.

pub mod anchor;
pub mod blame;
pub mod redact;
pub mod schema;
pub mod state;
pub mod store;
pub mod write;

pub use anchor::{resolve_anchor, Anchor, PreparedText, Resolved};
pub use schema::{Actor, ActorKind, Event, EventBody, Severity};
pub use state::{reduce, Annotation, State};
pub use store::EventStore;
