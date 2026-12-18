//! What the client needs from the protocol's JSON: positions, places, diagnostics, symbols
//! and hover text, read leniently (servers differ in what they send).

use serde_json::{json, Value};
use std::path::{Path, PathBuf};

/// A position as the protocol counts it: 0-based line, column in UTF-16 code units.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub line: u32,
    pub character: u32,
}

/// A span of a document, start to end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub start: Position,
    pub end: Position,
}

/// A span of a file.
#[derive(Clone, Debug, PartialEq)]
pub struct Location {
    pub path: PathBuf,
    pub range: Range,
}

/// A diagnostic's severity, most severe first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Error,
    Warning,
    Information,
    Hint,
}

/// A problem a language server reports on a span, and the tool it came from.
#[derive(Clone, Debug, PartialEq)]
pub struct Diagnostic {
    pub range: Range,
    pub level: Level,
    pub message: String,
    pub source: Option<String>,
}

/// A symbol of a file with the lines it spans, outermost first in a flattened list.
#[derive(Clone, Debug, PartialEq)]
pub struct Symbol {
    pub name: String,
    pub range: Range,
    pub depth: usize,
    /// The protocol's SymbolKind number.
    pub kind: u64,
}

impl Symbol {
    /// Something code lives in (a module, a type, a function), as opposed to a variable or
    /// a field: what a breadcrumb trail is made of.
    fn is_container(&self) -> bool {
        matches!(self.kind, 2..=6 | 9..=12 | 23)
    }
}

impl Position {
    pub fn to_json(self) -> Value {
        json!({ "line": self.line, "character": self.character })
    }

    fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            line: value.get("line")?.as_u64()? as u32,
            character: value.get("character")?.as_u64()? as u32,
        })
    }
}

impl Range {
    fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            start: Position::from_json(value.get("start")?)?,
            end: Position::from_json(value.get("end")?)?,
        })
    }

    pub fn contains_line(&self, line: u32) -> bool {
        self.start.line <= line && line <= self.end.line
    }
}

/// `file:///…` for an absolute path, with everything outside the unreserved set escaped.
pub fn path_to_uri(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let mut uri = String::from("file://");
    if !text.starts_with('/') {
        uri.push('/'); // C:/… on Windows
    }
    for byte in text.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' | b'/' | b':' => {
                uri.push(byte as char);
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

pub fn uri_to_path(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    // An authority other than empty or localhost is another machine.
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(rest.len());
    let mut input = rest.bytes();
    while let Some(byte) = input.next() {
        if byte == b'%' {
            let hex = [input.next()?, input.next()?];
            bytes.push(u8::from_str_radix(std::str::from_utf8(&hex).ok()?, 16).ok()?);
        } else {
            bytes.push(byte);
        }
    }
    let text = String::from_utf8(bytes).ok()?;
    // "/C:/x" is "C:/x" on Windows.
    let drive = text.as_bytes().get(2) == Some(&b':') && cfg!(windows);
    Some(PathBuf::from(if drive { &text[1..] } else { &text }))
}

/// The places in an answer to "definition" or "references": one location, a list of them, or
/// a list of links.
pub fn locations(value: &Value) -> Vec<Location> {
    let one = |item: &Value| {
        let (uri, range) = match item.get("targetUri") {
            Some(uri) => (
                uri,
                item.get("targetSelectionRange")
                    .or_else(|| item.get("targetRange"))?,
            ),
            None => (item.get("uri")?, item.get("range")?),
        };
        Some(Location {
            path: uri_to_path(uri.as_str()?)?,
            range: Range::from_json(range)?,
        })
    };
    match value {
        Value::Array(items) => items.iter().filter_map(one).collect(),
        Value::Object(_) => one(value).into_iter().collect(),
        _ => Vec::new(),
    }
}

/// The diagnostics of a `textDocument/publishDiagnostics` notification: (file, diagnostics).
pub fn published(params: &Value) -> Option<(PathBuf, Vec<Diagnostic>)> {
    let path = uri_to_path(params.get("uri")?.as_str()?)?;
    let diagnostics = params
        .get("diagnostics")?
        .as_array()?
        .iter()
        .filter_map(|item| {
            Some(Diagnostic {
                range: Range::from_json(item.get("range")?)?,
                level: match item.get("severity").and_then(Value::as_u64) {
                    Some(2) => Level::Warning,
                    Some(3) => Level::Information,
                    Some(4) => Level::Hint,
                    // The protocol leaves a missing severity to the client: take it seriously.
                    _ => Level::Error,
                },
                message: item.get("message")?.as_str()?.to_string(),
                source: item.get("source").and_then(Value::as_str).map(String::from),
            })
        })
        .collect();
    Some((path, diagnostics))
}

/// The text of a hover answer, as Markdown: a string, a `{language, value}` code block, a
/// `{kind, value}` content, or a list of those.
pub fn hover_text(value: &Value) -> Option<String> {
    fn part(value: &Value) -> Option<String> {
        match value {
            Value::String(text) => Some(text.clone()),
            Value::Object(fields) => {
                let text = fields.get("value")?.as_str()?;
                Some(match fields.get("language").and_then(Value::as_str) {
                    Some(language) => format!("```{language}\n{text}\n```"),
                    None => text.to_string(),
                })
            }
            _ => None,
        }
    }
    let contents = value.get("contents")?;
    let text = match contents {
        Value::Array(parts) => parts
            .iter()
            .filter_map(part)
            .collect::<Vec<_>>()
            .join("\n\n"),
        other => part(other)?,
    };
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// The symbols of a `textDocument/documentSymbol` answer, flattened in document order with
/// their nesting depth. Both shapes servers send are read: the nested one, and the flat one
/// that names each symbol's container.
pub fn symbols(value: &Value) -> Vec<Symbol> {
    fn nested(items: &[Value], depth: usize, out: &mut Vec<Symbol>) {
        for item in items {
            let (Some(name), Some(range)) = (
                item.get("name").and_then(Value::as_str),
                item.get("range").and_then(Range::from_json),
            ) else {
                continue;
            };
            out.push(Symbol {
                name: name.to_string(),
                range,
                depth,
                kind: item.get("kind").and_then(Value::as_u64).unwrap_or(0),
            });
            if let Some(children) = item.get("children").and_then(Value::as_array) {
                nested(children, depth + 1, out);
            }
        }
    }
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if items.iter().any(|item| item.get("location").is_some()) {
        for item in items {
            let (Some(name), Some(range)) = (
                item.get("name").and_then(Value::as_str),
                item.get("location")
                    .and_then(|l| l.get("range"))
                    .and_then(Range::from_json),
            ) else {
                continue;
            };
            out.push(Symbol {
                name: name.to_string(),
                range,
                depth: 0,
                kind: item.get("kind").and_then(Value::as_u64).unwrap_or(0),
            });
        }
        out.sort_by_key(|s| (s.range.start, std::cmp::Reverse(s.range.end)));
        // Depth from containment: a symbol inside the previous ones is their child.
        let mut open: Vec<Range> = Vec::new();
        for symbol in &mut out {
            while open.last().is_some_and(|r| r.end < symbol.range.end) {
                open.pop();
            }
            symbol.depth = open.len();
            open.push(symbol.range);
        }
    } else {
        nested(items, 0, &mut out);
    }
    out
}

/// The chain of containers (modules, types, functions) around `line` (0-based), outermost
/// first: the breadcrumb trail. The list is in document order, so each symbol that holds the
/// line is nested in the ones found before it.
pub fn trail(symbols: &[Symbol], line: u32) -> Vec<String> {
    let mut trail: Vec<&Symbol> = Vec::new();
    for symbol in symbols {
        if !symbol.range.contains_line(line) {
            continue;
        }
        while trail
            .last()
            .is_some_and(|outer| outer.depth >= symbol.depth)
        {
            trail.pop();
        }
        trail.push(symbol);
    }
    trail
        .into_iter()
        .filter(|s| s.is_container())
        .map(|s| s.name.clone())
        .collect()
}

/// The UTF-16 column of byte offset `col` in `line`, and back.
pub fn utf16_column(line: &str, col: usize) -> u32 {
    let mut col = col.min(line.len());
    while !line.is_char_boundary(col) {
        col -= 1;
    }
    line[..col].encode_utf16().count() as u32
}

pub fn byte_column(line: &str, utf16: u32) -> usize {
    let mut units = 0;
    for (at, ch) in line.char_indices() {
        if units >= utf16 {
            return at;
        }
        units += ch.len_utf16() as u32;
    }
    line.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(a: u32, b: u32, c: u32, d: u32) -> Value {
        json!({ "start": { "line": a, "character": b }, "end": { "line": c, "character": d } })
    }

    #[test]
    fn uris_round_trip() {
        let path = Path::new("/home/me/my repo/src/añ#.ts");
        let uri = path_to_uri(path);
        assert_eq!(uri, "file:///home/me/my%20repo/src/a%C3%B1%23.ts");
        assert_eq!(uri_to_path(&uri).as_deref(), Some(path));
        assert_eq!(
            uri_to_path("file://localhost/tmp/a.ts"),
            Some(PathBuf::from("/tmp/a.ts"))
        );
        assert_eq!(uri_to_path("file://other-host/tmp/a.ts"), None);
        assert_eq!(uri_to_path("https://example.com/a.ts"), None);
        assert_eq!(uri_to_path("file:///tmp/%zz"), None);
    }

    #[test]
    fn reads_locations_in_every_shape() {
        let plain = json!({ "uri": "file:///a.ts", "range": range(1, 2, 1, 5) });
        let link = json!({
            "targetUri": "file:///b.ts",
            "targetRange": range(0, 0, 9, 0),
            "targetSelectionRange": range(3, 4, 3, 8),
        });
        assert_eq!(locations(&plain).len(), 1);
        let both = locations(&json!([plain, link, { "uri": 7 }]));
        assert_eq!(both.len(), 2);
        assert_eq!(both[1].path, PathBuf::from("/b.ts"));
        assert_eq!(
            both[1].range.start,
            Position {
                line: 3,
                character: 4
            }
        );
        assert!(locations(&Value::Null).is_empty());
    }

    #[test]
    fn reads_published_diagnostics() {
        let params = json!({
            "uri": "file:///a.ts",
            "diagnostics": [
                { "range": range(1, 0, 1, 3), "severity": 2, "message": "unused", "source": "ts" },
                { "range": range(2, 0, 2, 1), "message": "broken" },
                { "message": "no range" },
            ],
        });
        let (path, found) = published(&params).unwrap();
        assert_eq!(path, PathBuf::from("/a.ts"));
        assert_eq!(found.len(), 2);
        assert_eq!(
            (found[0].level, found[0].source.as_deref()),
            (Level::Warning, Some("ts"))
        );
        assert_eq!(found[1].level, Level::Error);
        assert!(published(&json!({ "diagnostics": [] })).is_none());
    }

    #[test]
    fn reads_hover_text_in_every_shape() {
        let hover = |contents: Value| hover_text(&json!({ "contents": contents }));
        assert_eq!(hover(json!("plain")), Some("plain".into()));
        assert_eq!(
            hover(json!({ "kind": "markdown", "value": "**b**" })),
            Some("**b**".into())
        );
        assert_eq!(
            hover(json!([{ "language": "ts", "value": "let a" }, "doc"])),
            Some("```ts\nlet a\n```\n\ndoc".into())
        );
        assert_eq!(hover(json!("  ")), None);
        assert_eq!(hover_text(&Value::Null), None);
    }

    #[test]
    fn finds_the_symbol_trail() {
        let nested = json!([
            { "name": "Session", "kind": 11, "range": range(0, 0, 3, 1) },
            { "name": "Auth", "kind": 5, "range": range(5, 0, 20, 1), "children": [
                { "name": "verify", "kind": 6, "range": range(6, 2, 12, 3), "children": [
                    { "name": "inner", "kind": 12, "range": range(8, 4, 9, 5) },
                    { "name": "mac", "kind": 14, "range": range(10, 4, 10, 30) },
                ] },
                { "name": "sign", "kind": 6, "range": range(14, 2, 18, 3) },
            ] },
        ]);
        let all = symbols(&nested);
        assert_eq!(all.len(), 6);
        assert_eq!(trail(&all, 8), ["Auth", "verify", "inner"]);
        assert_eq!(
            trail(&all, 10),
            ["Auth", "verify"],
            "a constant is not a container"
        );
        assert_eq!(trail(&all, 15), ["Auth", "sign"]);
        assert_eq!(trail(&all, 4), Vec::<String>::new());
        // The flat shape, out of order: depth comes from containment.
        let flat = json!([
            { "name": "verify", "kind": 6, "location": { "uri": "file:///a", "range": range(6, 2, 12, 3) } },
            { "name": "Auth", "kind": 5, "location": { "uri": "file:///a", "range": range(5, 0, 20, 1) } },
            { "name": "sign", "kind": 6, "location": { "uri": "file:///a", "range": range(14, 2, 18, 3) } },
        ]);
        let all = symbols(&flat);
        assert_eq!(trail(&all, 7), ["Auth", "verify"]);
        assert_eq!(trail(&all, 16), ["Auth", "sign"]);
    }

    #[test]
    fn errors_sort_before_warnings() {
        let mut levels = [
            Level::Hint,
            Level::Warning,
            Level::Error,
            Level::Information,
        ];
        levels.sort();
        assert_eq!(
            levels,
            [
                Level::Error,
                Level::Warning,
                Level::Information,
                Level::Hint
            ]
        );
    }

    #[test]
    fn converts_columns() {
        let line = "a😀ñb";
        assert_eq!(utf16_column(line, 5), 3);
        assert_eq!(utf16_column(line, 3), 1, "inside the emoji: its start");
        assert_eq!(byte_column(line, 3), 5);
        assert_eq!(byte_column(line, 4), 7);
        assert_eq!(byte_column(line, 99), line.len());
    }
}
