//! The settings file: `settings.json` in Reviewal's config folder.
//!
//! JSON with `//` and `/* */` comments and trailing commas allowed. Only a handful of keys mean
//! anything to a review-only app; unknown keys are ignored so a file shared with another editor
//! still loads. A key with a wrong value keeps its default and is reported in the status bar.
//! The file is re-read when it changes, so edits apply to open windows.

use std::path::PathBuf;
use std::time::SystemTime;

use gpui::{App, Global};
use serde_json::Value;

use crate::theme::{MONO_FONT, UI_FONT};

pub const MIN_FONT_SIZE: f32 = 6.;
pub const MAX_FONT_SIZE: f32 = 100.;
const DEFAULT_BUFFER_FONT_SIZE: f32 = 15.;
pub const MIN_PANEL_WIDTH: f32 = 200.;
pub const MAX_PANEL_WIDTH: f32 = 640.;
const DEFAULT_PANEL_WIDTH: f32 = 300.;

/// Which theme to use: the system's appearance, or always Day or Night.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ThemeMode {
    #[default]
    System,
    Day,
    Night,
}

/// The settings in effect: the file's values where it sets them, defaults elsewhere.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub theme: ThemeMode,
    pub buffer_font_family: String,
    pub buffer_font_size: f32,
    pub ui_font_family: String,
    /// The agent Ask prefers: an actor name such as `claude-code`, `copilot-cli` or `codex`.
    pub agent: Option<String>,
    /// The review panel's width until the reviewer drags its edge (that width is remembered).
    pub panel_width: f32,
    /// The side of the window the review panel sits on.
    pub panel_right: bool,
    /// Wrap long lines at the edge of the file view instead of scrolling sideways.
    pub soft_wrap: bool,
    /// What was wrong with the file, in words for the status bar. Empty when it loaded cleanly.
    pub problems: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            buffer_font_family: MONO_FONT.into(),
            buffer_font_size: DEFAULT_BUFFER_FONT_SIZE,
            ui_font_family: UI_FONT.into(),
            agent: None,
            panel_width: DEFAULT_PANEL_WIDTH,
            panel_right: false,
            soft_wrap: false,
            problems: Vec::new(),
        }
    }
}

impl Global for Settings {}

pub fn settings(cx: &App) -> &Settings {
    cx.global::<Settings>()
}

/// What a new settings file starts as: every key, commented out, at its default.
pub const TEMPLATE: &str = r#"// Reviewal settings. Changes apply when this file is saved.
{
  // "system" follows the system appearance; "light" is Reviewal Day, "dark" is Reviewal Night.
  // "theme": { "mode": "system" },

  // The code font and its size in pixels.
  // "buffer_font_family": "Geist Mono",
  // "buffer_font_size": 15,

  // The font of everything that is not code.
  // "ui_font_family": "Geist",

  // The agent that Ask uses: "claude-code", "copilot-cli" or "codex".
  // Unset, Ask uses the agent that wrote the review.
  // "agent": "claude-code",

  // Long lines: "none" scrolls sideways, "editor_width" wraps them.
  // "soft_wrap": "none",

  // The review panel: which side it sits on ("left" or "right") and its width in pixels
  // until you drag its edge.
  // "review_panel": { "dock": "left", "default_width": 300 }
}
"#;

/// `settings.json` in `$XDG_CONFIG_HOME/reviewal` or `~/.config/reviewal` (on Windows,
/// `%APPDATA%\Reviewal`). `None` when no home folder is known.
pub fn path() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let dir = if cfg!(windows) {
        PathBuf::from(var("APPDATA")?).join("Reviewal")
    } else if let Some(config) = var("XDG_CONFIG_HOME") {
        PathBuf::from(config).join("reviewal")
    } else {
        PathBuf::from(var("HOME")?).join(".config").join("reviewal")
    };
    Some(dir.join("settings.json"))
}

/// The settings file's path, after writing [`TEMPLATE`] there if it does not exist yet.
pub fn ensure_file() -> std::io::Result<PathBuf> {
    let path = path().ok_or_else(|| std::io::Error::other("no home folder is set"))?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
    {
        Ok(mut file) => std::io::Write::write_all(&mut file, TEMPLATE.as_bytes())?,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(err) => return Err(err),
    }
    Ok(path)
}

/// When the file last changed (`None`: it does not exist), for noticing an edit.
pub fn stamp() -> Option<(SystemTime, u64)> {
    let meta = std::fs::metadata(path()?).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// The settings on disk. A missing file is the defaults; an unreadable one is the defaults
/// with a problem.
pub fn load() -> Settings {
    let Some(path) = path() else {
        return Settings::default();
    };
    match std::fs::read_to_string(&path) {
        Ok(text) => parse(&text),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(err) => Settings {
            problems: vec![format!("could not be read ({err})")],
            ..Settings::default()
        },
    }
}

pub fn parse(text: &str) -> Settings {
    let mut settings = Settings::default();
    if text.trim().is_empty() {
        return settings;
    }
    let stripped = match strip_jsonc(text) {
        Ok(stripped) => stripped,
        Err(problem) => {
            settings.problems.push(problem.into());
            return settings;
        }
    };
    if stripped.trim().is_empty() {
        return settings; // nothing but comments
    }
    let value: Value = match serde_json::from_str(&stripped) {
        Ok(value) => value,
        Err(err) => {
            settings.problems.push(format!(
                "is not valid JSON (line {}, column {})",
                err.line(),
                err.column()
            ));
            return settings;
        }
    };
    let Value::Object(map) = value else {
        settings.problems.push("must be a JSON object".into());
        return settings;
    };
    let mut problems = Vec::new();
    let mut bad = |key: &str, want: &str| problems.push(format!("\"{key}\" must be {want}"));

    // `"theme": "dark"` or `"theme": { "mode": "dark" }`; null or no mode means the default.
    let mode = match map.get("theme") {
        Some(Value::Object(theme)) => theme.get("mode"),
        other => other,
    };
    match mode {
        None | Some(Value::Null) => {}
        Some(mode) => match mode.as_str().map(str::to_ascii_lowercase).as_deref() {
            Some("system") => settings.theme = ThemeMode::System,
            Some("light" | "day" | "reviewal day") => settings.theme = ThemeMode::Day,
            Some("dark" | "night" | "reviewal night") => settings.theme = ThemeMode::Night,
            _ => bad("theme", "\"system\", \"light\" or \"dark\""),
        },
    }
    for (key, slot) in [
        ("buffer_font_family", &mut settings.buffer_font_family),
        ("ui_font_family", &mut settings.ui_font_family),
    ] {
        match map.get(key) {
            None | Some(Value::Null) => {}
            Some(Value::String(family)) if !family.trim().is_empty() => {
                *slot = family.trim().to_string();
            }
            Some(_) => bad(key, "a font name"),
        }
    }
    match map.get("buffer_font_size") {
        None | Some(Value::Null) => {}
        Some(size) => match size.as_f64().filter(|s| s.is_finite()) {
            Some(size) => {
                settings.buffer_font_size = (size as f32).clamp(MIN_FONT_SIZE, MAX_FONT_SIZE);
            }
            None => bad("buffer_font_size", "a number"),
        },
    }
    match map.get("agent") {
        None | Some(Value::Null) => {}
        // A name Ask would not recognise is a typo to point out, not a preference to ignore.
        Some(Value::String(agent)) if crate::ask::AgentKind::of_actor(agent).is_some() => {
            settings.agent = Some(agent.trim().to_string());
        }
        Some(_) => bad("agent", "\"claude-code\", \"copilot-cli\" or \"codex\""),
    }
    match map.get("soft_wrap") {
        None | Some(Value::Null) => {}
        Some(Value::Bool(wrap)) => settings.soft_wrap = *wrap,
        Some(Value::String(mode)) if mode == "none" => settings.soft_wrap = false,
        Some(Value::String(mode)) if mode == "editor_width" => settings.soft_wrap = true,
        Some(_) => bad("soft_wrap", "\"none\" or \"editor_width\""),
    }
    match map.get("review_panel") {
        None | Some(Value::Null) => {}
        Some(Value::Object(panel)) => {
            match panel.get("default_width") {
                None | Some(Value::Null) => {}
                Some(width) => match width.as_f64().filter(|w| w.is_finite()) {
                    Some(width) => {
                        settings.panel_width =
                            (width as f32).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
                    }
                    None => bad("review_panel.default_width", "a number"),
                },
            }
            match panel.get("dock") {
                None | Some(Value::Null) => {}
                Some(Value::String(side)) if side == "left" => settings.panel_right = false,
                Some(Value::String(side)) if side == "right" => settings.panel_right = true,
                Some(_) => bad("review_panel.dock", "\"left\" or \"right\""),
            }
        }
        Some(_) => bad("review_panel", "an object"),
    }
    settings.problems = problems;
    settings
}

/// `text` with comments blanked out and trailing commas removed, so a strict JSON parser reads
/// it. Line and column numbers are kept: every removed character becomes a space. A byte-order
/// mark at the start (Windows editors write one) is dropped. A block comment that never closes
/// is an error, not a silently empty file.
fn strip_jsonc(text: &str) -> Result<String, &'static str> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    #[derive(PartialEq)]
    enum In {
        Code,
        String,
        Escape,
        Line,
        Block,
    }
    let mut out: Vec<char> = Vec::with_capacity(text.len());
    let mut state = In::Code;
    let mut chars = text.chars().peekable();
    // Where the last comma outside a string sits in `out`, while only blanks followed it.
    let mut comma: Option<usize> = None;
    while let Some(c) = chars.next() {
        match state {
            In::Code => match c {
                '"' => {
                    state = In::String;
                    comma = None;
                    out.push(c);
                }
                '/' if chars.peek() == Some(&'/') => {
                    chars.next();
                    state = In::Line;
                    out.extend([' ', ' ']);
                }
                '/' if chars.peek() == Some(&'*') => {
                    chars.next();
                    state = In::Block;
                    out.extend([' ', ' ']);
                }
                ',' => {
                    comma = Some(out.len());
                    out.push(c);
                }
                '}' | ']' => {
                    if let Some(at) = comma.take() {
                        out[at] = ' ';
                    }
                    out.push(c);
                }
                c if c.is_whitespace() => out.push(c),
                c => {
                    comma = None;
                    out.push(c);
                }
            },
            In::String => {
                match c {
                    '\\' => state = In::Escape,
                    '"' => state = In::Code,
                    _ => {}
                }
                out.push(c);
            }
            In::Escape => {
                state = In::String;
                out.push(c);
            }
            In::Line => {
                if c == '\n' {
                    state = In::Code;
                    out.push(c);
                } else {
                    out.push(' ');
                }
            }
            In::Block => {
                if c == '*' && chars.peek() == Some(&'/') {
                    chars.next();
                    state = In::Code;
                    out.extend([' ', ' ']);
                } else if c == '\n' {
                    out.push(c);
                } else {
                    out.push(' ');
                }
            }
        }
    }
    if state == In::Block {
        return Err("has a /* comment that is never closed");
    }
    Ok(out.into_iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    impl Settings {
        /// The defaults, plus the agent when `text` names one.
        fn default_with_agent(text: &str) -> Settings {
            Settings {
                agent: text.contains("Claude-Code").then(|| "Claude-Code".into()),
                ..Settings::default()
            }
        }
    }

    #[test]
    fn the_template_is_the_defaults() {
        assert_eq!(parse(TEMPLATE), Settings::default());
        assert_eq!(parse(""), Settings::default());
        assert_eq!(parse("{}"), Settings::default());
    }

    #[test]
    fn reads_every_key_with_comments_and_trailing_commas() {
        let settings = parse(
            r#"{
              // a comment with "quotes" and a , comma
              "theme": { "mode": "dark", "light": "Reviewal Day", },
              "buffer_font_family": "JetBrains Mono", /* block
              comment */ "buffer_font_size": 13.5,
              "ui_font_family": "Inter",
              "agent": "codex",
              "review_panel": { "default_width": 360, "dock": "right" },
              "url": "http://example.com/*not a comment*/",
              "unknown": [1, 2, 3,],
            }"#,
        );
        assert_eq!(settings.problems, Vec::<String>::new());
        assert_eq!(settings.theme, ThemeMode::Night);
        assert_eq!(settings.buffer_font_family, "JetBrains Mono");
        assert_eq!(settings.buffer_font_size, 13.5);
        assert_eq!(settings.ui_font_family, "Inter");
        assert_eq!(settings.agent.as_deref(), Some("codex"));
        assert_eq!(settings.panel_width, 360.);
        assert!(settings.panel_right);
        assert!(parse(r#"{"soft_wrap": "editor_width"}"#).soft_wrap);
        assert!(!parse(r#"{"soft_wrap": "none"}"#).soft_wrap);
        assert_eq!(parse(r#"{"soft_wrap": "sometimes"}"#).problems.len(), 1);
        assert_eq!(
            parse(r#"{"review_panel": {"dock": "top"}}"#).problems.len(),
            1
        );
        assert_eq!(parse(r#"{"theme": "light"}"#).theme, ThemeMode::Day);
    }

    #[test]
    fn wrong_values_keep_defaults_and_are_reported() {
        let settings = parse(
            r#"{"theme": "plaid", "buffer_font_size": "big", "agent": 3, "ui_font_family": ""}"#,
        );
        assert_eq!(settings.problems.len(), 4);
        assert_eq!(
            Settings {
                problems: Vec::new(),
                ..settings
            },
            Settings::default()
        );
        assert_eq!(parse(r#"{"buffer_font_size": 2}"#).buffer_font_size, 6.);
        assert_eq!(parse(r#"{"buffer_font_size": 1e9}"#).buffer_font_size, 100.);

        let broken = parse("{\n  \"theme\": \n}");
        assert_eq!(broken.problems.len(), 1);
        assert!(
            broken.problems[0].contains("line 3"),
            "{:?}",
            broken.problems
        );
        assert_eq!(parse("[1]").problems, vec!["must be a JSON object"]);

        for wrong in [
            r#"{"theme": {"mode": 123}}"#,
            r#"{"theme": {"mode": true}}"#,
            r#"{"theme": 7}"#,
            r#"{"agent": "claud"}"#,
        ] {
            assert_eq!(parse(wrong).problems.len(), 1, "{wrong}");
        }
        for fine in [
            r#"{"theme": null}"#,
            r#"{"theme": {"mode": null}}"#,
            r#"{"theme": {"light": "Reviewal Day"}}"#,
            r#"{"agent": "Claude-Code"}"#,
            "// only a comment",
        ] {
            assert_eq!(parse(fine), Settings::default_with_agent(fine), "{fine}");
        }
        assert_eq!(
            parse("\u{feff}{\"theme\": \"dark\"}").theme,
            ThemeMode::Night
        );
        let unclosed = parse("{ /* never closed \n \"theme\": \"dark\" }");
        assert_eq!(unclosed.problems.len(), 1);
        assert!(unclosed.problems[0].contains("never closed"));
        assert_eq!(unclosed.theme, ThemeMode::System);
    }

    #[test]
    fn stripping_keeps_strings_and_positions() {
        let text = "{\"a\": \"x // y\", // gone\n \"b\": \"q\\\",}\",\n}";
        let stripped = strip_jsonc(text).unwrap();
        assert_eq!(stripped.chars().count(), text.chars().count());
        let value: Value = serde_json::from_str(&stripped).unwrap();
        assert_eq!(value["a"], "x // y");
        assert_eq!(value["b"], "q\",}");
    }
}
