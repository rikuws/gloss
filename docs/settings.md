# Settings and keys

## The settings file

`settings.json` lives in `~/.config/reviewal` (or `$XDG_CONFIG_HOME/reviewal`); on Windows,
`%APPDATA%\Reviewal`. ⌘, (Ctrl-, elsewhere) creates it with every key commented out and opens
it in your system's editor, because Reviewal does not edit files.

The file is JSON with `//` and `/* */` comments and trailing commas allowed. It is re-read when
you save it, and open windows follow. A key with a wrong value keeps its default and is named
in the status bar; unknown keys are ignored.

| Key | Values | Default |
| --- | --- | --- |
| `theme` | `"system"`, `"light"` (Reviewal Day) or `"dark"` (Reviewal Night); also as `{ "mode": … }` | `"system"` |
| `buffer_font_family` | The code font's name | `"Geist Mono"` |
| `buffer_font_size` | Code size in pixels, 6 to 100 | `15` |
| `ui_font_family` | The font of everything that is not code | `"Geist"` |
| `agent` | The agent Ask uses: `"claude-code"`, `"copilot-cli"` or `"codex"` | the agent that wrote the review |
| `soft_wrap` | `"none"` scrolls long lines sideways, `"editor_width"` wraps them | `"none"` |
| `review_panel.dock` | `"left"` or `"right"` | `"left"` |
| `review_panel.default_width` | Width in pixels, 200 to 640, until you drag the panel's edge | `300` |

```jsonc
{
  "theme": { "mode": "dark" },
  "buffer_font_size": 14,
  "agent": "claude-code",
  "review_panel": { "dock": "right" }
}
```

Ask picks its agent in this order: the `REVIEWAL_AGENT` environment variable, the `agent`
setting, the agent that wrote the review's walkthrough or latest note, then the first agent CLI
found on your machine.

## What else is remembered

The panel width you dragged to and the folders you trusted are kept in `state.json`, in
`~/Library/Application Support/Reviewal` on macOS, `$XDG_STATE_HOME/reviewal` (default
`~/.local/state/reviewal`) on Linux and `%LOCALAPPDATA%\Reviewal` on Windows. Deleting the file
resets both.

## Language servers

Hover, go to definition, references and diagnostics come from a language server. Reviewal
never downloads one: it uses what is already on your PATH, and only after you trust the folder
(a server runs code from the folder it serves).

| Files | Server looked for |
| --- | --- |
| Rust | `rust-analyzer` |
| TypeScript, JavaScript | `typescript-language-server` |
| Python | `pyright-langserver`, then `basedpyright-langserver`, then `pylsp` |
| Go | `gopls` |
| C, C++ | `clangd` |

## Keys

On Linux and Windows, ⌘ below is Ctrl, ⌥ is Alt, ⇧ is Shift and ⌃ is Ctrl. The command palette lists every command with its key.

| Key | Does |
| --- | --- |
| ⌥] / ⌥[ | Next / previous walkthrough step |
| ⌥A | Ask the agent about the selection |
| ⌥R | Resolve the note at the cursor |
| ⌘B | Show or hide the review panel |
| ⌘P | Go to file |
| ⌘⇧P | Command palette |
| ⌘F | Find in file |
| ⌘⇧F | Find in project |
| F12 | Go to definition |
| ⇧F12 | Find all references |
| ⌘\ | Split right |
| ⌘K then ⌘→ / ⌘← | Next / previous pane |
| ⌃Tab / ⌃⇧Tab | Next / previous tab |
| ⌘W | Close tab |
| ⌘O | Open a folder |
| ⌘, | Open the settings file |

In the review panel: ↑ and ↓ move, Enter or Space opens, ← and → collapse and expand a folder,
and F switches the tree between changed files and every file.
