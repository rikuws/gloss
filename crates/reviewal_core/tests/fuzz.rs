//! Differential fuzz against the TypeScript reference. Ignored by default: it needs a file of
//! random cases from `cli/scripts/fuzz-vectors.ts` (see there for how to run it).

use reviewal_core::anchor::*;
use reviewal_core::redact::{redact, redact_lines};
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
}
#[test]
#[ignore = "needs REVIEWAL_FUZZ_VECTORS, see cli/scripts/fuzz-vectors.ts"]
fn port_matches_the_reference_on_random_input() {
    let v: Vectors = serde_json::from_str(
        &std::fs::read_to_string(
            std::env::var("REVIEWAL_FUZZ_VECTORS").expect("REVIEWAL_FUZZ_VECTORS"),
        )
        .unwrap(),
    )
    .unwrap();
    let mut bad = [0usize; 7];
    let mut rep = |k: usize, msg: String| {
        bad[k] += 1;
        if bad[k] <= 4 {
            println!("MISMATCH[{k}] {msg}");
        }
    };
    for c in v.redact {
        let g = redact(&c.input);
        if g != c.expected {
            rep(
                0,
                format!("redact {:?}\n  rs {:?}\n  ts {:?}", c.input, g, c.expected),
            );
        }
    }
    for c in v.redact_lines {
        let g = redact_lines(&c.input);
        if g != c.expected {
            rep(
                1,
                format!(
                    "redact_lines {:?}\n  rs {:?}\n  ts {:?}",
                    c.input, g, c.expected
                ),
            );
        }
    }
    for c in v.normalize {
        let g = normalize(&c.input);
        if g != c.expected {
            rep(
                2,
                format!(
                    "normalize {:?}\n  rs {:?}\n  ts {:?}",
                    c.input, g, c.expected
                ),
            );
        }
    }
    for c in v.similarity {
        let g = line_similarity(&c.a, &c.b);
        if (g - c.expected).abs() > 1e-12 {
            rep(
                3,
                format!("sim {:?} {:?} rs {g} ts {}", c.a, c.b, c.expected),
            );
        }
    }
    for c in v.snapshot_hash {
        let g = snapshot_hash(&c.before, &c.lines, &c.after);
        if g != c.expected {
            rep(4, format!("hash {:?}", c.lines));
        }
    }
    for c in v.anchors {
        match make_anchor(
            "f",
            Side::New,
            "WORKTREE",
            c.start_line,
            Some(c.end_line),
            (c.start_col, c.end_col),
            &c.file_text,
        ) {
            Ok(a) if a == c.anchor => {}
            other => rep(
                5,
                format!(
                    "make_anchor {:?} {}-{}\n  rs {:?}\n  ts {:?}",
                    c.file_text,
                    c.start_line,
                    c.end_line,
                    other.ok(),
                    c.anchor
                ),
            ),
        }
        let g = resolve_anchor(&c.anchor, &PreparedText::new(&c.target));
        if g != c.expected {
            rep(
                6,
                format!(
                    "resolve {:?}\n target {:?}\n  rs {:?}\n  ts {:?}",
                    c.anchor, c.target, g, c.expected
                ),
            );
        }
    }
    assert_eq!(bad, [0; 7], "differences per function (redact, redact_lines, normalize, similarity, hash, make_anchor, resolve)");
}
