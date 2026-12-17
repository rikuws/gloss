# Editor integration spike: findings

Researched 2026-12-10. Zed source links are pinned to `main` @ `9b1c337`
(Z = https://github.com/zed-industries/zed/blob/9b1c33735d465c2e521d5a65199a9db3087d5cf5).

## Zed extension API: can it draw inline notes?

**No.**
- Extensions can provide languages (grammars and language servers), debuggers, themes, icon themes,
  snippets and MCP servers ([docs](https://zed.dev/docs/extensions/developing-extensions)).
- Extension-provided slash commands have been removed (Z/docs/src/extensions/slash-commands.md).
- The `Extension` trait has hooks only for:
  - language servers
  - completion and symbol labels
  - context servers
  - docs indexing
  - DAP

  It has no API for decorations, gutter markers or panels (Z/crates/extension_api/src/extension_api.rs L69–283).
- Custom UI extensions would need "big changes"
  ([discussion #27163](https://github.com/zed-industries/zed/discussions/27163)). I found no roadmap
  date for them.

So the realistic route is **an LSP server, launched by a ~30-line Rust extension**.

## What Zed renders from an LSP server

| LSP feature | Zed support | How Reviewal uses it |
|---|---|---|
| `publishDiagnostics` | yes, incl. `relatedInformation` (Z/crates/lsp/src/lsp.rs L1062-1068) | open notes; severity map info/suggestion→Information, warning→Warning, blocker→Error. Highlights and walkthrough steps → Hint |
| Pull diagnostics | yes, on by default (default.json L1789) | not needed; push is enough |
| Hover | yes (lsp.rs L1032) | full thread for notes under the cursor |
| Code actions + `workspace/executeCommand` | yes (L954, L938) | "Resolve Reviewal note" |
| Code lens | inline since [#54100](https://github.com/zed-industries/zed/pull/54100) (Apr 2026); **default `"off"`** (default.json L456-461) | "💬 note · Resolve" lens per note |
| Inlay hints | yes, but **off by default** (default.json L859) | not used: diagnostics fit better |
| `window/showMessage` | yes (lsp_store.rs L1320-1338) | not used yet |

Caveats:
- Zed's **Project Diagnostics panel lists only errors and warnings**
  (Z/crates/diagnostics/src/diagnostics.rs L502-503). Info and hint notes still show in the editor,
  but only `warning` and `blocker` notes appear in that panel.
- Inline end-of-line diagnostics are off by default. Enable them with
  `"diagnostics": { "inline": { "enabled": true } }`.
- Change the severity mapping with LSP `initializationOptions`:
  `{"severity": {"info": "Warning"}}`.

## Inline agent messages (Delta-style) within Zed's limits

Delta draws a gutter icon and a pop-over card. Zed extensions cannot, so Reviewal uses the closest
standard surfaces:

| Delta UI | Reviewal in Zed |
|---|---|
| Inline message on the line | **Inlay hint** at end of line: `💬 claude-code with Claude Opus 5.5: <first line> · View thread ›` |
| Hover card (author, model, body, "View Thread") | The inlay hint's **tooltip** and the LSP **hover** show the full thread card (author, model, time, replies) |
| "View Thread" | Clicking `View thread ›` (inlay-hint label command), the **View Reviewal thread** code action, or the code lens runs `reviewal.openThread`. That starts the local viewer and sends `window/showDocument {external: true}`. Zed opens it in the browser via `cx.open_url` (Z/crates/editor/src/items.rs), scrolled to `#note-<id>` |
| Agent blame "1 thread • author, 2 hours ago" | **Inlay hint** on the first line of each agent-written range: `🤖 claude-code · Claude Opus 5.5 · 2 hours ago · 4d2387d · "prompt"`, from `git blame --contents -` on the unsaved buffer plus `refs/notes/reviewal/blame` |
| Code highlight | **Diagnostic** underline on the anchored range (annotations only). Walkthrough steps and highlights are inlay hints, not underlines |

Zed sends `label.tooltip` and `label.command` in its inlay-hint resolve capabilities
(Z/crates/lsp/src/lsp.rs L1035-1046).

**Required Zed setting.** Inlay hints are off by default. To get only "other" hints (Reviewal's)
without type or parameter hints from other servers, use:

```json
"inlay_hints": { "enabled": true, "show_type_hints": false, "show_parameter_hints": false, "show_other_hints": true }
```

Put this in `~/.config/zed/settings.json`, or in a project's `.zed/settings.json`.

Not possible without forking Zed:
- gutter icons
- a floating card anchored to the gutter
- a tabbed "All / Threads / Commits" pop-over
- an inline reply box

Server options (LSP `initializationOptions`): `blame` (default true), `steps` (true), `inlineWidth` (90)
and `severity`.

## Registering one server for many languages

- `extension.toml` uses `[language_servers.<id>] languages = [...]`, and each name must match a
  language's `config.toml` name.
- There is **no wildcard** (Z/crates/extension/src/extension_manifest.rs L250-265), so
  `editors/zed/extension.toml` lists the common languages.
- The default `"language_servers": ["..."]` includes every registered server that settings don't
  mention, so Reviewal starts automatically ([docs](https://zed.dev/docs/configuring-languages)).
  The exception is `opt_in_languages`, which we don't use.

## Status of the spike

**Verified by hand in Zed 1.32.0 (macOS), 2026-12-10.**
- The extension builds to `wasm32-wasip2`, loads as a dev extension, and finds `reviewal` on the
  login-shell PATH (nvm included).
- Opening an annotated file shows:
  - Reviewal's ranges underlined
  - the warning counted in the status bar
  - the note text in the status bar for the cursor line
- The editor screenshots for this check were taken on the demo repo used for the viewer.

Bugs and quirks found during the check:
- **Positions must fit in a u32.** The first version used `Number.MAX_SAFE_INTEGER` as "end of line".
  Zed rejects the *whole* `publishDiagnostics` message with
  `invalid value: integer 9007199254740991, expected u32`. Fixed: the end column is now the real line
  length, and `test/lsp.test.ts` asserts every position is a valid LSP `uinteger`.
- **Hot reload doesn't re-attach.** After re-linking a dev extension, Zed reloads it but does not
  restart its language server for projects that are already open. Reopen the project, or run
  `editor: restart language server`.
- **Walkthrough steps and highlights are noisy.** As Hint diagnostics, Zed underlines them, so a
  3-step walkthrough underlines a lot of code. Consider making these opt-in through
  `initializationOptions`.

Install (what `Install Dev Extension` does, done by hand here):
1. `npm i -g .` so `reviewal` is on PATH.
2. `rustup target add wasm32-wasip2`.
3. `cargo build --release --target wasm32-wasip2` in `editors/zed`, then copy
   `target/wasm32-wasip2/release/reviewal_zed.wasm` to `editors/zed/extension.wasm`.
4. `ln -s <repo>/editors/zed ~/Library/Application\ Support/Zed/extensions/installed/reviewal`.
   Zed watches this directory, marks a symlinked extension as `dev`, and loads it.

Or use Extensions → **Install Dev Extension** → `editors/zed`, which runs the same steps
(Z/crates/extension_host/src/extension_host.rs `install_dev_extension`; builder in
Z/crates/extension/src/extension_builder.rs).

## MCP in Zed

An extension could register a context server, but Zed plans to deprecate MCP extensions in favour of
the MCP registry ([docs](https://zed.dev/docs/extensions/mcp-extensions)). Use Zed settings directly:

```json
"context_servers": { "reviewal": { "command": "reviewal", "args": ["mcp"] } }
```

## Other editors (same `reviewal lsp`)

- **VS Code** needs a small client extension using `vscode-languageclient`, with `ServerOptions` set
  to `{command: "reviewal", args: ["lsp"]}`
  ([guide](https://code.visualstudio.com/api/language-extensions/language-server-extension-guide)).
  Not written yet.
- **JetBrains:**
  - [LSP4IJ](https://github.com/redhat-developer/lsp4ij) (all IDE flavours, 2025.3+) has a
    *User-defined language server* dialog where you enter `reviewal lsp`. No plugin is needed
    ([docs](https://github.com/redhat-developer/lsp4ij/blob/main/docs/UserDefinedLanguageServer.md)).
  - The native LSP API (commercial IDEs, 2023.2+) requires a plugin
    ([docs](https://plugins.jetbrains.com/docs/intellij/language-server-protocol.html)).
- **Neovim:** `vim.lsp.start({ name = 'reviewal', cmd = { 'reviewal', 'lsp' }, root_dir = vim.fs.root(0, '.git') })`.
