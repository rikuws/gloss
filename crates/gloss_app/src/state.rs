//! What the app remembers between launches that is not a setting: the review panel's width
//! after the reviewer dragged it, and the folders they trusted. One small JSON file in the
//! state folder.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::settings::{MAX_PANEL_WIDTH, MIN_PANEL_WIDTH};

/// `state.json` in `%LOCALAPPDATA%\Gloss`, `~/Library/Application Support/Gloss`, or
/// `$XDG_STATE_HOME/gloss` (default `~/.local/state/gloss`).
fn path() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty());
    let dir = if cfg!(windows) {
        PathBuf::from(var("LOCALAPPDATA")?).join("Gloss")
    } else if cfg!(target_os = "macos") {
        PathBuf::from(var("HOME")?).join("Library/Application Support/Gloss")
    } else if let Some(state) = var("XDG_STATE_HOME") {
        PathBuf::from(state).join("gloss")
    } else {
        PathBuf::from(var("HOME")?).join(".local/state/gloss")
    };
    Some(dir.join("state.json"))
}

/// Gloss was called Reviewal until 2026-12-18. Move the settings and state folders it left
/// behind to their new names, unless the new one already exists. Call before anything creates
/// those folders.
pub fn adopt_folders_from_old_name() {
    let folders = [crate::settings::path(), path()];
    for folder in folders.iter().flatten().filter_map(|file| file.parent()) {
        if let Err(err) = adopt_folder(folder) {
            log::warn!(
                "Gloss: could not move the old folder to {}: {err}",
                folder.display()
            );
        }
    }
}

fn adopt_folder(folder: &Path) -> std::io::Result<()> {
    let old = match folder.file_name().and_then(|name| name.to_str()) {
        Some("Gloss") => folder.with_file_name("Reviewal"),
        Some("gloss") => folder.with_file_name("reviewal"),
        _ => return Ok(()),
    };
    if folder.exists() || !old.is_dir() {
        return Ok(());
    }
    std::fs::rename(old, folder)
}

/// The file's fields; empty when there is no file or it is not ours.
fn parse(text: &str) -> Map<String, Value> {
    match serde_json::from_str(text) {
        Ok(Value::Object(fields)) => fields,
        _ => Map::new(),
    }
}

fn read() -> Map<String, Value> {
    path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|text| parse(&text))
        .unwrap_or_default()
}

/// Change the file's fields. Written to a temporary file and renamed, so a crash never
/// leaves half a file.
fn update(change: impl FnOnce(&mut Map<String, Value>)) -> std::io::Result<()> {
    let Some(path) = path() else {
        return Ok(());
    };
    let mut fields = read();
    change(&mut fields);
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let scratch = path.with_extension(format!("json.{}", std::process::id()));
    std::fs::write(&scratch, Value::Object(fields).to_string())?;
    std::fs::rename(&scratch, &path)
}

fn width_in(fields: &Map<String, Value>) -> Option<f32> {
    let width = fields.get("panel_width")?.as_f64()? as f32;
    width
        .is_finite()
        .then(|| width.clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH))
}

/// The width the panel was last dragged to, if any.
pub fn panel_width() -> Option<f32> {
    width_in(&read())
}

/// Remember `width` (`None`: forget it, the panel is back at the settings default).
pub fn save_panel_width(width: Option<f32>) -> std::io::Result<()> {
    update(|fields| match width {
        Some(width) => {
            fields.insert("panel_width".into(), json!(width));
        }
        None => {
            fields.remove("panel_width");
        }
    })
}

fn trusted_in(fields: &Map<String, Value>, folder: &Path) -> bool {
    let folder = folder.to_string_lossy();
    fields
        .get("trusted_folders")
        .and_then(Value::as_array)
        .is_some_and(|list| list.iter().any(|item| item.as_str() == Some(&*folder)))
}

/// Whether the reviewer said language servers may run for `folder` (exactly that folder:
/// trusting one says nothing about the ones inside or around it).
pub fn is_trusted(folder: &Path) -> bool {
    trusted_in(&read(), folder)
}

pub fn trust(folder: &Path) -> std::io::Result<()> {
    update(|fields| {
        if trusted_in(fields, folder) {
            return;
        }
        let list = fields.entry("trusted_folders").or_insert_with(|| json!([]));
        if !list.is_array() {
            *list = json!([]);
        }
        if let Some(list) = list.as_array_mut() {
            list.push(json!(folder.to_string_lossy()));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_width_and_nothing_else() {
        let width = |text| width_in(&parse(text));
        assert_eq!(width(r#"{"panel_width": 412.5}"#), Some(412.5));
        assert_eq!(width(r#"{"panel_width": 5}"#), Some(MIN_PANEL_WIDTH));
        assert_eq!(width(r#"{"panel_width": "wide"}"#), None);
        assert_eq!(width("{}"), None);
        assert_eq!(width("not json"), None);
        assert_eq!(width("[1]"), None);
    }

    #[test]
    fn trusts_exactly_the_folders_listed() {
        let fields = parse(r#"{"trusted_folders": ["/work/app", 7]}"#);
        assert!(trusted_in(&fields, Path::new("/work/app")));
        assert!(!trusted_in(&fields, Path::new("/work")));
        assert!(!trusted_in(&fields, Path::new("/work/app/inner")));
        assert!(!trusted_in(
            &parse(r#"{"trusted_folders": "/work/app"}"#),
            Path::new("/work/app")
        ));
    }
}
