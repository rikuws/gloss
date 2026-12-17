//! Secret redaction. Byte-for-byte port of `src/redact.ts` (the TypeScript reference); the shared
//! vectors in `tests/fixtures/core-v1.json` keep the two in lockstep.
//!
//! The Rust `regex` crate has no look-around or back-references, so the two rules that use them in
//! TypeScript are expressed with alternation plus a check in the replacement closure.

use regex::{Captures, Regex};
use std::sync::LazyLock;

pub const REDACTED: &str = "[REDACTED]";

const SECRET_NAME: &str = r"[A-Za-z0-9_]*(?:secret|passwd|password|api[_-]?key|access[_-]?key|auth[_-]?token|private[_-]?key)[A-Za-z0-9_]*";

/// Cheap pre-check: every rule needs one of these substrings.
static TRIGGER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)gh[pousr]_|github_pat_|sk-|AKIA|ASIA|xox|AIza|eyJ|bearer|token|secret|passw|api.?key|access.?key|private.?key|://|-----BEGIN").unwrap()
});

enum Kind {
    Whole,
    Bearer,
    /// quoted assignment: groups name, sep, then either "value" (group 3) or 'value' (group 4)
    Quoted,
    /// unquoted assignment: groups name, sep, value, following char
    Unquoted,
    UrlCredentials,
}

struct Rule {
    re: Regex,
    kind: Kind,
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    // JavaScript's `\b` is ASCII-only; Rust's is Unicode-aware unless written `(?-u:\b)`.
    let r = |p: &str, kind: Kind| Rule {
        re: Regex::new(&p.replace(r"\b", r"(?-u:\b)")).unwrap(),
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
            r"(?i)\b(Bearer|token)\s+[A-Za-z0-9._~+/-]{20,}=*",
            Kind::Bearer,
        ),
        r(
            &format!(r#"(?i)\b({SECRET_NAME})(\s*[:=]\s*)(?:"([^\s"']{{8,}})"|'([^\s"']{{8,}})')"#),
            Kind::Quoted,
        ),
        r(
            &format!(r"(?i)\b({SECRET_NAME})(\s*[:=]\s*)([A-Za-z0-9_+/=-]{{12,}})([(.]?)"),
            Kind::Unquoted,
        ),
        r(
            r"(?i)\b([a-z][a-z0-9+.-]*://)[^\s/:@]+:[^\s/@]+@",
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
        out = rule
            .re
            .replace_all(&out, |c: &Captures| match rule.kind {
                Kind::Whole => REDACTED.to_string(),
                Kind::Bearer => format!("{} {REDACTED}", &c[1]),
                Kind::Quoted => {
                    let q = if c.get(3).is_some() { "\"" } else { "'" };
                    format!("{}{}{q}{REDACTED}{q}", &c[1], &c[2])
                }
                Kind::Unquoted => {
                    let value = &c[3];
                    // TS: (?=[A-Za-z0-9_+/=-]*\d) and (?![A-Za-z0-9_(.]) after the greedy value.
                    if !value.bytes().any(|b| b.is_ascii_digit()) || !c[4].is_empty() {
                        c[0].to_string()
                    } else {
                        format!("{}{}{REDACTED}", &c[1], &c[2])
                    }
                }
                Kind::UrlCredentials => format!("{}{REDACTED}@", &c[1]),
            })
            .into_owned();
    }
    out
}

pub fn contains_secret(text: &str) -> bool {
    redact(text) != text
}
