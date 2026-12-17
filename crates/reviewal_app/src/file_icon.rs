//! Which glyph stands for a file, by its name. The glyphs are Lucide's; the mapping is ours.

use crate::ui::Icon;

/// The glyph for the file called `name` (a bare name or a path).
pub fn file_icon(name: &str) -> Icon {
    let name = name.rsplit('/').next().unwrap_or(name);
    let lower = name.to_ascii_lowercase();
    match lower.as_str() {
        "cargo.lock" | "package-lock.json" | "yarn.lock" | "pnpm-lock.yaml" | "bun.lockb"
        | "poetry.lock" | "uv.lock" | "go.sum" | "gemfile.lock" => return Icon::FileLock,
        "cargo.toml" | "package.json" | "pyproject.toml" | "go.mod" | "gemfile" => {
            return Icon::Package
        }
        "dockerfile" | "containerfile" => return Icon::Container,
        "makefile" | "justfile" | "rakefile" => return Icon::FileTerminal,
        "license" | "licence" | "license.md" | "license.txt" | "copying" | "notice" => {
            return Icon::Scale
        }
        ".gitignore" | ".gitattributes" | ".gitmodules" | ".mailmap" => return Icon::GitBranch,
        _ => {}
    }
    if lower.starts_with("readme") {
        return Icon::BookOpen;
    }
    if lower.starts_with(".env") {
        return Icon::FileKey;
    }
    let extension = match lower.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => extension,
        // A dotfile with nothing after the name is configuration.
        Some(_) => return Icon::FileCog,
        None => return Icon::File,
    };
    match extension {
        "rs" | "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "py" | "go" | "c" | "h" | "cc"
        | "cpp" | "hpp" | "m" | "mm" | "swift" | "kt" | "kts" | "java" | "rb" | "php" | "cs"
        | "scala" | "ex" | "exs" | "erl" | "hs" | "ml" | "lua" | "zig" | "dart" | "r" | "jl"
        | "clj" | "vue" | "svelte" | "astro" => Icon::FileCode,
        "html" | "htm" | "xml" | "xhtml" | "plist" => Icon::FileCode2,
        "css" | "scss" | "sass" | "less" => Icon::Palette,
        "json" | "jsonc" | "json5" | "jsonl" | "ndjson" => Icon::FileBraces,
        "toml" | "yaml" | "yml" | "ini" | "conf" | "cfg" | "editorconfig" | "properties" => {
            Icon::FileCog
        }
        "md" | "mdx" | "markdown" | "txt" | "rst" | "adoc" | "org" | "log" => Icon::FileText,
        "sh" | "bash" | "zsh" | "fish" | "ps1" | "bat" | "cmd" => Icon::FileTerminal,
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "ico" | "icns" | "bmp" | "tiff"
        | "avif" => Icon::FileImage,
        "sql" | "db" | "sqlite" | "sqlite3" => Icon::Database,
        "csv" | "tsv" | "xlsx" | "xls" => Icon::FileSpreadsheet,
        "zip" | "tar" | "gz" | "tgz" | "bz2" | "xz" | "7z" | "dmg" | "jar" => Icon::FileArchive,
        "ttf" | "otf" | "woff" | "woff2" => Icon::FileType,
        "lock" => Icon::FileLock,
        "pem" | "key" | "crt" | "cer" | "p12" => Icon::FileKey,
        _ => Icon::File,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_win_over_extensions() {
        assert!(matches!(file_icon("crates/a/Cargo.toml"), Icon::Package));
        assert!(matches!(file_icon("Cargo.lock"), Icon::FileLock));
        assert!(matches!(file_icon("README.md"), Icon::BookOpen));
        assert!(matches!(file_icon(".env.local"), Icon::FileKey));
    }

    #[test]
    fn extensions_choose_the_family() {
        assert!(matches!(file_icon("src/main.rs"), Icon::FileCode));
        assert!(matches!(file_icon("a/b.JSON"), Icon::FileBraces));
        assert!(matches!(file_icon("notes.md"), Icon::FileText));
        assert!(matches!(file_icon("logo.svg"), Icon::FileImage));
    }

    #[test]
    fn unknown_names_get_the_plain_file() {
        assert!(matches!(file_icon("CODEOWNERS"), Icon::File));
        assert!(matches!(file_icon(".prettierrc"), Icon::FileCog));
        assert!(matches!(file_icon("data.bin"), Icon::File));
    }
}
