//! Syntax colours for code lines. Grammars come from the highlighter's built-in set; the colours
//! are Reviewal's own low-chroma palette, written out as a theme file the highlighter can load.

use crate::theme::Theme;
use giallo::{HighlightOptions, Registry, ThemeVariant};
use gpui::{Hsla, Rgba};
use std::ops::Range;
use std::sync::OnceLock;

/// Files larger than this are shown without colours.
pub const MAX_HIGHLIGHT_BYTES: usize = 512 * 1024;

/// Coloured byte ranges of one line.
pub type LineColors = Vec<(Range<usize>, Hsla)>;

fn hex(c: Hsla) -> String {
    let c: Rgba = c.into();
    format!(
        "#{:02x}{:02x}{:02x}",
        (c.r * 255.).round() as u8,
        (c.g * 255.).round() as u8,
        (c.b * 255.).round() as u8
    )
}

fn theme_json(name: &str, t: &Theme) -> String {
    let s = &t.syntax;
    let rules: [(&str, Hsla); 22] = [
        ("comment, punctuation.definition.comment", s.comment),
        ("keyword, storage, storage.type, storage.modifier, keyword.control", s.keyword),
        ("keyword.operator", s.operator),
        ("keyword.operator.new, keyword.operator.expression, keyword.operator.logical.python", s.keyword),
        ("punctuation, meta.brace, meta.delimiter", s.punctuation),
        ("variable, meta.definition.variable", t.text),
        ("variable.other.property, variable.other.object.property, meta.object-literal.key, support.type.property-name, variable.other.member", s.property),
        ("variable.language, variable.other.constant, variable.other.enummember", s.constant),
        ("entity.name.function, support.function, meta.function-call entity.name.function, variable.function", s.function),
        ("entity.name.type, entity.name.class, entity.name.namespace, support.type, support.class, entity.other.inherited-class, storage.type.primitive, support.type.primitive, support.type.builtin", s.type_),
        ("entity.name.tag", s.tag),
        ("entity.other.attribute-name", s.type_),
        ("string, string.quoted, string.template", s.string),
        ("punctuation.definition.string", s.string),
        ("constant.character.escape, string.regexp, constant.other.placeholder", s.special),
        ("punctuation.definition.template-expression, punctuation.section.embedded", s.special),
        ("constant.numeric, constant.language, constant.other, constant", s.constant),
        ("markup.heading, entity.name.section", t.text),
        ("markup.inline.raw, markup.fenced_code, markup.raw", s.string),
        ("markup.underline.link", s.special),
        ("markup.inserted", t.added),
        ("markup.deleted", t.deleted),
    ];
    let rules: Vec<String> = rules
        .iter()
        .map(|(scope, color)| {
            format!(
                "{{\"scope\":\"{scope}\",\"settings\":{{\"foreground\":\"{}\"}}}}",
                hex(*color)
            )
        })
        .collect();
    format!(
        "{{\"name\":\"{name}\",\"type\":\"{}\",\"colors\":{{\"editor.foreground\":\"{}\",\"editor.background\":\"{}\"}},\"tokenColors\":[{}]}}",
        if t.dark { "dark" } else { "light" },
        hex(t.text),
        hex(t.editor),
        rules.join(",")
    )
}

const NIGHT: &str = "reviewal-night";
const DAY: &str = "reviewal-day";

fn registry() -> Option<&'static Registry> {
    static REGISTRY: OnceLock<Option<Registry>> = OnceLock::new();
    REGISTRY
        .get_or_init(|| {
            let mut registry = Registry::builtin().ok()?;
            registry.link_grammars();
            // The highlighter only reads themes from files.
            let dir = std::env::temp_dir().join(format!("reviewal-syntax-{}", std::process::id()));
            std::fs::create_dir_all(&dir).ok()?;
            for (name, theme) in [(NIGHT, Theme::night()), (DAY, Theme::day())] {
                let path = dir.join(format!("{name}.json"));
                std::fs::write(&path, theme_json(name, &theme)).ok()?;
                if let Err(err) = registry.add_theme_from_path(&path) {
                    log::warn!("syntax theme {name} failed to load: {err}");
                    return None;
                }
            }
            let _ = std::fs::remove_dir_all(&dir);
            Some(registry)
        })
        .as_ref()
}

fn language_for(registry: &Registry, path: &str) -> Option<String> {
    let file = path.rsplit('/').next().unwrap_or(path);
    let lower = file.to_ascii_lowercase();
    let ext = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    let alias = match ext {
        "tsx" | "mts" | "cts" => Some(if ext == "tsx" { "tsx" } else { "typescript" }),
        "jsx" | "mjs" | "cjs" => Some(if ext == "jsx" { "jsx" } else { "javascript" }),
        "yml" => Some("yaml"),
        "htm" => Some("html"),
        "h" => Some("c"),
        "hpp" | "cc" | "cxx" => Some("cpp"),
        "jsonl" | "jsonc" => Some("json"),
        "zsh" | "bash" => Some("shellscript"),
        _ => None,
    };
    let by_name = match lower.as_str() {
        "dockerfile" => Some("dockerfile"),
        "makefile" => Some("makefile"),
        "cargo.lock" => Some("toml"),
        _ => None,
    };
    let found = [by_name, alias, Some(ext), Some(lower.as_str())]
        .into_iter()
        .flatten()
        .filter(|c| !c.is_empty())
        .find(|c| registry.contains_grammar(c))
        .map(str::to_string);
    found
}

/// Colours for every line of `text`, in order. Lines without colours come back empty and are
/// drawn in the plain text colour.
pub fn highlight(path: &str, text: &str, dark: bool) -> Vec<LineColors> {
    let line_count = text.split('\n').count();
    let plain = || vec![LineColors::new(); line_count];
    if text.len() > MAX_HIGHLIGHT_BYTES {
        return plain();
    }
    let Some(registry) = registry() else {
        return plain();
    };
    let Some(language) = language_for(registry, path) else {
        return plain();
    };
    let options = HighlightOptions::new(
        language.as_str(),
        ThemeVariant::Single(if dark { NIGHT } else { DAY }),
    )
    .merge_whitespace(false);
    let Ok(highlighted) = registry.highlight(text, &options) else {
        return plain();
    };
    let mut out: Vec<LineColors> = highlighted
        .tokens
        .into_iter()
        .map(|line| {
            let mut at = 0usize;
            let mut colors = LineColors::new();
            for token in line {
                let len = token.text.len();
                let ThemeVariant::Single(style) = token.style else {
                    at += len;
                    continue;
                };
                if let Some(color) = parse_hex(&style.foreground.as_hex()) {
                    match colors.last_mut() {
                        Some((range, last)) if *last == color && range.end == at => {
                            range.end = at + len
                        }
                        _ => colors.push((at..at + len, color)),
                    }
                }
                at += len;
            }
            colors
        })
        .collect();
    out.resize(line_count, LineColors::new());
    out
}

fn parse_hex(hex: &str) -> Option<Hsla> {
    let h = hex.trim_start_matches('#');
    let n = u32::from_str_radix(h.get(..6)?, 16).ok()?;
    Some(gpui::rgb(n).into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_typescript_with_our_palette() {
        let lines = highlight("src/auth.ts", "const answer: number = 42;\n// done", true);
        assert_eq!(lines.len(), 2);
        assert!(!lines[0].is_empty(), "expected colours for TypeScript");
        let comment = Theme::night().syntax.comment;
        assert!(
            lines[1].iter().any(|(_, c)| hex(*c) == hex(comment)),
            "comments use the theme's comment colour"
        );
        // Ranges stay inside the line.
        assert!(lines[0]
            .iter()
            .all(|(r, _)| r.end <= "const answer: number = 42;".len()));
    }

    #[test]
    fn unknown_files_are_plain() {
        let lines = highlight("notes.unknownext", "a\nb\nc", false);
        assert_eq!(lines, vec![LineColors::new(); 3]);
    }
}
