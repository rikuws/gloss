# Architecture

Gloss has two halves that never talk to each other directly. Agents write a review with the
`gloss` command-line tool; the app reads the same files and shows the review on the code.

```
agent ──► cli/ (CLI, MCP server) ──► <git-common-dir>/gloss/events.jsonl ◄──► app
                                     refs/notes/gloss/*  (only if you share notes)
```

## The store

Everything a review holds (notes, replies, highlights, walkthroughs, resolutions) is an event
appended to `events.jsonl` in the repository's git directory. Nothing is edited in place: the
current state is what you get by replaying the log. Each write takes `events.lock` (created
exclusively, stale after 10 seconds) and appends its batch in one write, so the CLI, the MCP
server and the app can all write at once.

A note points at code by content, not by line number. Its anchor stores a redacted snapshot of
the lines and their surroundings, and is found again after the file changes. Secrets are
redacted before anything is written.

The event schema is version 1 and has two implementations that must agree byte for byte:

- `cli/src` (TypeScript) is the reference.
- `crates/gloss_core` (Rust) is a port of it.

`cli/scripts/gen-vectors.ts` writes test vectors from the TypeScript code into
`cli/test/vectors/core-v1.json`; `crates/gloss_core/tests/vectors.rs` replays them against
the Rust code. Change both sides together and regenerate the vectors.

`cli/scripts/fuzz-vectors.ts` writes random cases for the same functions, and the ignored test
`crates/gloss_core/tests/fuzz.rs` replays them. It is not part of CI: run it when redaction
or anchoring changes on either side (the script's header has the two commands).

## `crates/gloss_core`

No UI and no GPUI. One module per concern:

| Module | What it does |
| --- | --- |
| `schema` | The event types of schema v1. |
| `store` | Reading and appending the event log, the lock, and the one-time move of data written under the old names (Reviewal, LocalDelta). |
| `state` | The reducer: events in, the current review out. |
| `anchor` | Finding a note's lines again in a changed file. |
| `redact` | Secret redaction. |
| `blame` | Agent blame: which agent session wrote each line. |
| `write` | Creating events from the app (reply, resolve, reopen). |

## `crates/gloss_app`

The app, binary `gloss`. It is written against GPUI and nothing else from an editor: the
file view, text input, tabs, panes, pickers and scrollbars are this crate's own.

| Module | What it does |
| --- | --- |
| `main` | Arguments, the settings watcher, opening windows. |
| `keymap` | Every key binding and the menu bar. |
| `launch` | What a launch asks for, and handing it to an instance that is already running (a Unix socket only this user can reach). |
| `workspace` | The window: review bar, panel, panes of tabs, status bar. |
| `review` | The live review model. It polls the event log and the working tree, so an agent's new note shows up within a second. |
| `panel`, `tree` | The review panel: walkthrough steps, changed files, the file tree. |
| `file_view` | A read-only file with its diff inline and the review layer on it: cards in a rail beside the code with a band to their lines, blame, find, selection, the line menu. |
| `ask`, `agent_run` | Asking your own agent CLI about lines, and streaming its answer. |
| `git` | Every question the app asks git, by running `git`. |
| `intel`, `lsp` | Language servers for hover, definition, references and diagnostics. |
| `project_search`, `search_view` | Find in project, and its tab. |
| `picker` | The file finder and the command palette. |
| `input` | The text field behind the composer, the find bar and the pickers. |
| `markdown`, `syntax` | Rendering note text, and colouring code (TextMate grammars). |
| `theme`, `ui`, `file_icon` | Gloss Night and Day, the shared type scale and controls, file glyphs. |
| `settings`, `state` | The settings file, and what is remembered between launches. |

Logic that can be tested without a window (selection arithmetic, the input model, word diff,
settings parsing, launch requests) lives in plain functions with unit tests beside them.

## `cli/`

The TypeScript package behind the `gloss` command: the CLI, an MCP server (`gloss mcp`),
a language server that shows notes in other editors (`gloss lsp`), and a local web viewer
(`gloss diff open`). `gloss open` starts the app. See `cli/README.md`.

`cli/skills` holds agent skills that drive the CLI.

## What reaches the network

The app has no network code. It runs `git`, your agent CLI (for Ask) and, in a folder you have
trusted, language servers that are already on your PATH. The CLI reaches GitHub only through
`gh`, and a git remote only through `notes push` and `notes pull`; `cli/README.md` lists exactly
what each command sends and how that is tested.
