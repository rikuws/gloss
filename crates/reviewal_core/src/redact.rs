//! Secret redaction. Byte-for-byte port of `cli/src/redact.ts` (the TypeScript reference); the shared
//! vectors in `cli/test/vectors/core-v1.json` keep the two in lockstep.
//!
//! The Rust `regex` crate has no look-around or back-references, so the two rules that use them in
//! TypeScript are expressed with alternation plus a check in the replacement closure.

use regex::{Captures, Regex};
use std::sync::LazyLock;

/// What a secret is replaced with.
pub const REDACTED: &str = "[REDACTED]";

const SECRET_NAME: &str = r"[A-Za-z0-9_]*(?:secret|passwd|password|api[_-]?key|access[_-]?key|auth[_-]?token|private[_-]?key)[A-Za-z0-9_]*";

/// Cheap pre-check: every rule needs one of these substrings.
static TRIGGER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)gh[pousr]_|github_pat_|sk-|AKIA|ASIA|xox|AIza|eyJ|bearer|token|secret|passw|api.?key|access.?key|private.?key|://|-----BEGIN").unwrap()
});

#[derive(Clone, Copy)]
enum Kind {
    Whole,
    Bearer,
    /// quoted assignment: groups name, sep, then either "value" (group 3) or 'value' (group 4)
    Quoted,
    /// unquoted assignment: groups name, sep, value (as long as it can be)
    Unquoted,
    UrlCredentials,
}

struct Rule {
    re: Regex,
    kind: Kind,
}

/// JavaScript's `\s` as the inside of a character class. Rust's `\s` is not the same set: it has
/// U+0085 and lacks U+FEFF.
const JS_SPACE: &str = r"\t\n\x0B\x0C\r \u{A0}\u{1680}\u{2000}-\u{200A}\u{2028}\u{2029}\u{202F}\u{205F}\u{3000}\u{FEFF}";

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    // Three things differ from JavaScript unless spelled out: `\b` is ASCII-only there (here
    // `(?-u:\b)`), `\s` is another set (`{s}`), and `/i` never matches a non-ASCII character to
    // an ASCII one (`ſ` to `s`, the Kelvin sign to `k`), so case is ignored with `(?i-u:…)`.
    let r = |p: &str, kind: Kind| Rule {
        re: Regex::new(&p.replace(r"\b", r"(?-u:\b)").replace("{s}", JS_SPACE)).unwrap(),
        kind,
    };
    vec![
        r(
            r"-----BEGIN [A-Z ]*PRIVATE KEY-----(?s:.*?)(?:-----END [A-Z ]*PRIVATE KEY-----|\z)",
            Kind::Whole,
        ),
        r(
            r"\b(?:gh[pousr]_[A-Za-z0-9]{36,}|github_pat_[A-Za-z0-9_]{22,})\b",
            Kind::Whole,
        ),
        r(r"\bsk-ant-[A-Za-z0-9_-]{20,}", Kind::Whole),
        r(r"\bsk-(?:proj-)?[A-Za-z0-9_-]{20,}", Kind::Whole),
        r(r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b", Kind::Whole),
        r(r"\bxox[abposr]-[A-Za-z0-9-]{10,}", Kind::Whole),
        r(r"\bAIza[0-9A-Za-z_-]{35}\b", Kind::Whole),
        r(
            r"\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
            Kind::Whole,
        ),
        r(
            r"(?i-u:\b(Bearer|token))[{s}]+[A-Za-z0-9._~+/-]{20,}=*",
            Kind::Bearer,
        ),
        r(
            &format!(
                r#"(?i-u:\b({SECRET_NAME}))([{{s}}]*[:=][{{s}}]*)(?:"([^{{s}}"']{{8,}})"|'([^{{s}}"']{{8,}})')"#
            ),
            Kind::Quoted,
        ),
        r(
            &format!(r"(?i-u:\b({SECRET_NAME}))([{{s}}]*[:=][{{s}}]*)([A-Za-z0-9_+/=-]{{12,}})"),
            Kind::Unquoted,
        ),
        r(
            r"(?i-u:\b([a-z][a-z0-9+.-]*://))[^{s}/:@]+:[^{s}/@]+@",
            Kind::UrlCredentials,
        ),
    ]
});

/// Replace secrets in `text` with `[REDACTED]`, exactly as the TypeScript `redact()` does.
pub fn redact(text: &str) -> String {
    if !TRIGGER.is_match(text) {
        return text.to_string();
    }
    let mut out = text.to_string();
    for rule in RULES.iter() {
        let haystack = out;
        out = match rule.kind {
            Kind::Unquoted => redact_unquoted(&rule.re, &haystack),
            kind => rule
                .re
                .replace_all(&haystack, |c: &Captures| match kind {
                    Kind::Whole | Kind::Unquoted => REDACTED.to_string(),
                    Kind::Bearer => format!("{} {REDACTED}", &c[1]),
                    Kind::Quoted => {
                        let q = if c.get(3).is_some() { "\"" } else { "'" };
                        format!("{}{}{q}{REDACTED}{q}", &c[1], &c[2])
                    }
                    Kind::UrlCredentials => format!("{}{REDACTED}@", &c[1]),
                })
                .into_owned(),
        };
    }
    out
}

/// `name = value` with an unquoted value. The TypeScript rule has `(?=[A-Za-z0-9_+/=-]*\d)` before
/// the value and `(?![A-Za-z0-9_(.])` after it, which this regex engine cannot express, so the
/// scan is done by hand the way a backtracking engine does it: a candidate that fails is retried
/// one character later (never skipped whole, or a later assignment inside it would be missed),
/// and a value is shortened to the longest prefix that an allowed character follows.
fn redact_unquoted(re: &Regex, haystack: &str) -> String {
    let blocked = |next: Option<char>| {
        next.is_some_and(|ch| ch.is_ascii_alphanumeric() || "_(.".contains(ch))
    };
    let mut out = String::with_capacity(haystack.len());
    let (mut copied, mut at) = (0, 0);
    while at <= haystack.len() {
        let Some(c) = re.captures_at(haystack, at) else {
            break;
        };
        let (whole, value) = (c.get(0).unwrap(), c.get(3).unwrap());
        let text = value.as_str();
        let length = (12..=text.len())
            .rev()
            .find(|len| !blocked(haystack[value.start() + len..].chars().next()))
            .filter(|_| text.bytes().any(|b| b.is_ascii_digit()));
        match length {
            Some(len) => {
                out.push_str(&haystack[copied..value.start()]);
                out.push_str(REDACTED);
                copied = value.start() + len;
                at = copied;
            }
            None => {
                let step = haystack[whole.start()..]
                    .chars()
                    .next()
                    .map_or(1, char::len_utf8);
                at = whole.start() + step;
            }
        }
    }
    out.push_str(&haystack[copied..]);
    out
}

static PEM_BEGIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-----BEGIN [A-Z ]*PRIVATE KEY-----").unwrap());
static PEM_END: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-----END [A-Z ]*PRIVATE KEY-----").unwrap());

/// Whether `text` ends inside a private key block: its last BEGIN marker has no END after it.
fn leaves_key_open(text: &str) -> bool {
    let Some(begin) = PEM_BEGIN.find_iter(text).last() else {
        return false;
    };
    PEM_END
        .find_iter(text)
        .last()
        .is_none_or(|end| end.start() < begin.start())
}

/// Redact a file's lines, one output line per input line (TS `redactLines`). Unlike `redact` on
/// each line alone, a multi-line private key is redacted whole: every line between its BEGIN and
/// END markers becomes `[REDACTED]`, so no key material survives in a snapshot.
pub fn redact_lines<S: AsRef<str>>(lines: &[S]) -> Vec<String> {
    let mut in_key = false;
    lines
        .iter()
        .map(|line| {
            let line = line.as_ref();
            if !in_key {
                in_key = leaves_key_open(line);
                return redact(line);
            }
            match PEM_END.find(line) {
                None => REDACTED.to_string(),
                Some(end) => {
                    let rest = &line[end.end()..];
                    in_key = leaves_key_open(rest);
                    format!("{REDACTED}{}", redact(rest))
                }
            }
        })
        .collect()
}

/// Whether [`redact`] would change `text`.
pub fn contains_secret(text: &str) -> bool {
    redact(text) != text
}
