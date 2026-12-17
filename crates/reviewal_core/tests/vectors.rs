//! Parity with the TypeScript reference: every vector in `cli/test/vectors/core-v1.json` was
//! produced by `cli/scripts/gen-vectors.ts`; this port must reproduce each output exactly. The
//! file is read from the CLI's folder, so there is one copy to keep current.

use reviewal_core::anchor::{
    line_similarity, make_anchor, normalize, resolve_anchor, snapshot_hash, Anchor, PreparedText,
    Resolved, Side,
};
use reviewal_core::redact::{redact, redact_lines};
use reviewal_core::schema::Event;
use reviewal_core::state::{reduce, Status};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AnchorCase {
    file_text: String,
    start_line: u32,
    end_line: u32,
    start_col: Option<u32>,
    end_col: Option<u32>,
    anchor: Anchor,
    target: String,
    expected: Option<Resolved>,
}

#[derive(Deserialize)]
struct Io {
    input: String,
    expected: String,
}

#[derive(Deserialize)]
struct Lines {
    input: Vec<String>,
    expected: Vec<String>,
}

#[derive(Deserialize)]
struct Sim {
    a: String,
    b: String,
    expected: f64,
}

#[derive(Deserialize)]
struct Hash {
    before: Vec<String>,
    lines: Vec<String>,
    after: Vec<String>,
    expected: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Vectors {
    redact: Vec<Io>,
    redact_lines: Vec<Lines>,
    normalize: Vec<Io>,
    similarity: Vec<Sim>,
    snapshot_hash: Vec<Hash>,
    anchors: Vec<AnchorCase>,
    reducer: serde_json::Value,
}

fn vectors() -> Vectors {
    serde_json::from_str(include_str!("../../../cli/test/vectors/core-v1.json"))
        .expect("fixture parses")
}

#[test]
fn redact_matches_reference() {
    for c in vectors().redact {
        assert_eq!(redact(&c.input), c.expected, "input: {:?}", c.input);
    }
}

#[test]
fn redact_lines_matches_reference() {
    let cases = vectors().redact_lines;
    assert!(!cases.is_empty());
    for c in cases {
        let got = redact_lines(&c.input);
        assert_eq!(got, c.expected, "input: {:?}", c.input);
    }
}

#[test]
fn normalize_matches_reference() {
    for c in vectors().normalize {
        assert_eq!(normalize(&c.input), c.expected, "input: {:?}", c.input);
    }
}

#[test]
fn similarity_and_hash_match_reference() {
    let v = vectors();
    for c in v.similarity {
        assert_eq!(
            line_similarity(&c.a, &c.b),
            c.expected,
            "{:?} vs {:?}",
            c.a,
            c.b
        );
    }
    for c in v.snapshot_hash {
        assert_eq!(snapshot_hash(&c.before, &c.lines, &c.after), c.expected);
    }
}

#[test]
fn anchors_are_built_identically() {
    for (i, c) in vectors().anchors.into_iter().enumerate() {
        let a = make_anchor(
            "f",
            Side::New,
            "WORKTREE",
            c.start_line,
            Some(c.end_line),
            (c.start_col, c.end_col),
            &c.file_text,
        )
        .unwrap();
        assert_eq!(a, c.anchor, "case {i}");
    }
}

#[test]
fn anchors_resolve_identically() {
    let cases = vectors().anchors;
    let mut by_method = std::collections::BTreeMap::new();
    for (i, c) in cases.iter().enumerate() {
        let got = resolve_anchor(&c.anchor, &PreparedText::new(&c.target));
        assert_eq!(
            got, c.expected,
            "case {i}: anchor lines {}-{}",
            c.anchor.start_line, c.anchor.end_line
        );
        *by_method
            .entry(
                got.map(|r| format!("{:?}", r.method))
                    .unwrap_or("orphan".into()),
            )
            .or_insert(0) += 1;
    }
    // The fixture must keep exercising every branch.
    for m in ["Exact", "Moved", "Fuzzy", "orphan"] {
        assert!(
            by_method.get(m).copied().unwrap_or(0) > 0,
            "no {m} cases: {by_method:?}"
        );
    }
}

#[test]
fn reducer_matches_reference() {
    let r = vectors().reducer;
    let events: Vec<Event> = r["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| Event::parse(&e.to_string()).unwrap())
        .collect();
    let st = reduce(&events);
    let exp = &r["expected"];
    let anns: Vec<serde_json::Value> = st
        .annotations
        .iter()
        .map(|a| {
            serde_json::json!({
                "id": a.id,
                "status": if a.status == Status::Open { "open" } else { "resolved" },
                "replies": a.replies.iter().map(|r| r.body.clone()).collect::<Vec<_>>(),
                "resolvedBy": a.resolved_by.as_ref().map(|x| x.name.clone()),
            })
        })
        .collect();
    assert_eq!(serde_json::Value::Array(anns), exp["annotations"]);
    let hl: Vec<&str> = st.highlights.iter().map(|h| h.id.as_str()).collect();
    assert_eq!(serde_json::json!(hl), exp["highlights"]);
    let wts: Vec<serde_json::Value> = st
        .walkthroughs
        .iter()
        .map(|w| serde_json::json!({ "id": w.id, "steps": w.steps.iter().map(|s| serde_json::json!([s.n, s.body])).collect::<Vec<_>>() }))
        .collect();
    assert_eq!(serde_json::Value::Array(wts), exp["walkthroughs"]);
    assert_eq!(
        serde_json::json!(st.origins.iter().collect::<Vec<_>>()),
        exp["origins"]
    );
}

#[test]
fn events_round_trip_through_the_store() {
    let dir = tempfile::tempdir().unwrap();
    let store = reviewal_core::EventStore::at(dir.path().join("reviewal"));
    let r = vectors().reducer;
    let events: Vec<Event> = r["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| Event::parse(&e.to_string()).unwrap())
        .collect();
    store.append(&events).unwrap();
    std::fs::OpenOptions::new()
        .append(true)
        .open(store.path())
        .and_then(|mut f| std::io::Write::write_all(&mut f, b"{\"v\":1,\"id\":\"torn"))
        .unwrap();
    let read = store.read().unwrap();
    assert_eq!(read.events, events);
    assert_eq!(
        read.skipped.len(),
        1,
        "torn final line is skipped, not fatal"
    );
}
