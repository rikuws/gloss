//! What the app remembers between launches that is not a setting: today, the review panel's
//! width after the reviewer dragged it. One small JSON file in the state folder.

use std::path::PathBuf;

use serde_json::{json, Value};

use crate::settings::{MAX_PANEL_WIDTH, MIN_PANEL_WIDTH};

/// `state.json` in `%LOCALAPPDATA%\Reviewal`, `~/Library/Application Support/Reviewal`, or
/// `$XDG_STATE_HOME/reviewal` (default `~/.local/state/reviewal`).
fn path() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let dir = if cfg!(windows) {
        PathBuf::from(var("LOCALAPPDATA")?).join("Reviewal")
    } else if cfg!(target_os = "macos") {
        PathBuf::from(var("HOME")?).join("Library/Application Support/Reviewal")
    } else if let Some(state) = var("XDG_STATE_HOME") {
        PathBuf::from(state).join("reviewal")
    } else {
        PathBuf::from(var("HOME")?).join(".local/state/reviewal")
    };
    Some(dir.join("state.json"))
}

fn parse_panel_width(text: &str) -> Option<f32> {
    let value: Value = serde_json::from_str(text).ok()?;
    let width = value.get("panel_width")?.as_f64()? as f32;
    width
        .is_finite()
        .then(|| width.clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH))
}

/// The width the panel was last dragged to, if any.
pub fn panel_width() -> Option<f32> {
    parse_panel_width(&std::fs::read_to_string(path()?).ok()?)
}

/// Remember `width` (`None`: forget it, the panel is back at the settings default). Written
/// to a temporary file and renamed, so a crash never leaves half a file.
pub fn save_panel_width(width: Option<f32>) -> std::io::Result<()> {
    let Some(path) = path() else {
        return Ok(());
    };
    let Some(width) = width else {
        return match std::fs::remove_file(&path) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err),
            _ => Ok(()),
        };
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let scratch = path.with_extension(format!("json.{}", std::process::id()));
    std::fs::write(&scratch, json!({ "panel_width": width }).to_string())?;
    std::fs::rename(&scratch, &path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_width_and_nothing_else() {
        assert_eq!(parse_panel_width(r#"{"panel_width": 412.5}"#), Some(412.5));
        assert_eq!(
            parse_panel_width(r#"{"panel_width": 5}"#),
            Some(MIN_PANEL_WIDTH)
        );
        assert_eq!(parse_panel_width(r#"{"panel_width": "wide"}"#), None);
        assert_eq!(parse_panel_width("{}"), None);
        assert_eq!(parse_panel_width("not json"), None);
    }
}
