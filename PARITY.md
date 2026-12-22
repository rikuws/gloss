# Parity with Reviewal

Gloss is Reviewal rebuilt without the editor fork: the same product and the same look, on GPUI
alone, with every line of app code our own. (The rebuild carried the Reviewal name until
2026-12-18; this repository began as Remiss.) This file is the scoreboard. Each round closes
gaps from the list below and re-measures.

- **Reference:** `rikuws/reviewal` at `d0e6b72` (a fork of the upstream editor at v1.32.0, plus
  `reviewal_core`, `reviewal_net`, `reviewal_ui`, the TypeScript CLI and the "Instrument" design
  in `DESIGN.md`).
- **Rebuild:** `crates/gloss_core` and `crates/gloss_app` in this repository. The old Remiss
  app that was at the repository root was removed in round 13 (see "Decisions").
- **Rule:** nothing is copied from the upstream editor. `gloss_core` is the reference's
  `reviewal_core`, our own crate, moved over as is. `reviewal_ui` was written against the fork's
  editor, workspace and component crates, so its behaviour is re-implemented here on plain GPUI
  elements; the copy, the layout numbers and the theme values are ours and are kept identical.

## Score

Round 13 (2026-12-17): **44 of 48 items match, 4 are partial, none is missing.**
Round 6 (2026-12-17): 32 of 48 match, 11 partial, 5 missing.
Round 5 (2026-12-17): 30 of 48 match, 12 partial, 6 missing.
Round 4 (2026-12-17): 28 of 48 match, 11 partial, 9 missing.
Scope set (2026-12-17): three essentials added, so 26 of 48 match, 11 partial, 11 missing.
Round 3 (2026-12-17): 26 of 45 match, 11 partial, 8 missing.
Round 2 (2026-12-17): 24 match, 11 partial, 10 missing.
Round 1 (2026-12-17): 24 match, 8 partial, 13 missing.

Counted from the table below. "Match" means the behaviour and the look agree with Gloss's code
and `DESIGN.md` on the demo repository (`scripts/gloss-demo-repo.sh`), checked by eye on
screenshots of the Linux build. Nothing has been compared side by side with a running Gloss on
macOS yet: that needs the Mac, and is the first thing to do there.

## Gap list

Status: ✓ match · ◐ partial · ✗ missing.

### Data and core

| # | Reviewal | Status | Notes |
| --- | --- | --- | --- |
| 1 | Event store, reducer, content anchors, redaction (schema v1) | ✓ | Same crate; the TypeScript test vectors pass. |
| 2 | Agent blame from `refs/notes/gloss/blame` | ✓ | Same crate. |
| 3 | LocalDelta → Reviewal → Gloss store migration | ✓ | In the core crate. |
| 4 | Live reload: event log and git state polled every 700 ms off the main thread | ✓ | Open files also reload when they change on disk. |
| 5 | Review base: walkthrough start, else merge base with the default branch, else HEAD | ✓ | |
| 6 | No telemetry, no updater | ✓ | The app has no network code at all, and nothing in the repository links a telemetry or update library. |
| 7 | `gloss` CLI, MCP server, LSP, web viewer, Copilot skills | ✓ | `cli/` moved over without the editor extension for the old fork or the docs about it. |
| 8 | `gloss open <path>:<line>` opens the app at a line | ✓ | A second launch hands its request to the running window over a local Unix socket. On Windows each launch opens its own window. |

### Window chrome

| # | Reviewal | Status | Notes |
| --- | --- | --- | --- |
| 9 | Review bar: the mark (Gloss's bead where Reviewal has its Δ), title, `head → base`, 72×2 progress rule, `2 / 3`, ←, filled "Next step ⌥]" / "Start review" / "Last step" | ✓ | |
| 10 | Next drops to outlined while a question is being written | ✓ | |
| 11 | Status bar: open notes, blockers, warnings, "Claude answering · 12s", key readout | ✓ | |
| 12 | Diagnostics in the status bar | ✓ | Error and warning counts; a click lists every problem. |
| 13 | Tabs | ✓ | Preview tabs (italic), close on hover, ⌘W, reorder by dragging, pinned tabs, a right-click menu, split right (⌘\\) and down with tabs dragged between panes, and column edges that drag. Panes stacked in a column share its height equally. |
| 14 | Breadcrumbs | ✓ | Path, then the enclosing symbols when a language server runs. |
| 15 | Menus: File, Edit, View, Go, Review, Window, Help | ◐ | All seven exist; Window has Minimize and Zoom, Help has the command palette and settings (no telemetry or licence items). Not seen on macOS yet. |
| 16 | Gloss Night / Day following the system | ✓ | Same values as `gloss.json`; `GLOSS_THEME` overrides. |
| 17 | Geist and Geist Mono bundled | ✓ | |
| 18 | Scrollbars | ✓ | Our own thumbs, draggable in the file view and the file tree; added, removed and note marks on the file view's track. |
| 19 | Resizable panel, dock left or right | ✓ | Drag the panel's edge (200 to 640 px), double-click for the default. `review_panel.dock` puts it left or right; the dragged width is remembered between launches. |
| 20 | Restricted-mode notice with "Trust Folder…" | ✓ | Card in the panel and a confirmation; trusted folders are remembered. |

### Review panel

| # | Reviewal | Status | Notes |
| --- | --- | --- | --- |
| 21 | Overline "Walkthrough · N steps", byline with avatar, model and time readouts | ✓ | |
| 22 | Step rows: 20 px badge (done check, current author fill, ahead hairline), title, location | ✓ | |
| 23 | Files: Changed N \| All switch, "Compared with…" line | ✓ | |
| 24 | Tree rows: note count, +added, −removed, status letter, dirty-folder dot | ✓ | |
| 25 | File-type icons | ✓ | Our own mapping from names and extensions to Lucide glyphs, in the same quiet tone; not the upstream icon theme, so the shapes differ. |
| 26 | Keyboard: ↑ ↓ Home End, Enter / Space, ← →, F; focus ring on the selected row | ✓ | |

### Code view

| # | Reviewal | Status | Notes |
| --- | --- | --- | --- |
| 27 | Whole file, read-only, with the diff against the base inline | ✓ | Removed lines sit above what replaced them. |
| 28 | Word-level diff inside changed lines | ✓ | For hunks that replace up to five lines one for one; larger hunks stay whole lines. |
| 29 | Syntax colours in the Gloss palette | ◐ | Same palette, but TextMate grammars instead of tree-sitter, so some tokens differ. |
| 30 | Note and step cards: avatar, author, model, chips, time, Markdown body, replies | ✓ | The same cards, but in a rail beside the code and not between its lines: see "Decisions". In a view narrower than 900 px they sit between the lines as in Reviewal. |
| 31 | Severity bar and chip; current step outlined in the author colour | ✓ | In the rail the outlined card is the one whose lines are on screen (the current step while its lines show). |
| 32 | Long answers: lead plus "Show full answer · N lines" | ✓ | |
| 33 | Resolved strip with Reopen | ✓ | |
| 34 | Step marker row above the current step | ✓ | Deliberately different: no marker row. With the rail a band marks the step's lines. Where cards sit between the lines (a narrow view), a step's card sits above its first line instead of a one-line marker there and the card under its last line, so a long step's explanation is in view when you arrive. |
| 35 | Author ribbon from agent blame, falling back to note ranges | ✓ | |
| 36 | Language servers: go to definition, references, hover, diagnostics | ◐ | All four work with a server found on PATH (rust-analyzer, typescript-language-server, pyright, gopls, clangd); a definition in a library outside the folder opens too. Nothing is downloaded, so a server must already be installed. Checked with TypeScript only. |
| 37 | Inline blame on the cursor line, pop-over with All / Threads / Commits | ✓ | An agent's line names the agent, model and time; any other committed line names the commit's author. Resting on the hint opens the pop-over with All / Threads / Commits. "Open commit" opens the commit's page on the host, not an in-app commit view. |
| 38 | Ask: composer in a card or under the selection, Switch agent, streamed answer, Stop, Try again, Dismiss | ✓ | Agents run exactly as in Reviewal (read-only, non-interactive). |
| 39 | Composer input | ✓ | Wraps long questions; click, drag, double and triple click, Shift and word keys select; cut, copy, paste. Typing goes through the platform's text input, so dead keys and input methods compose in place (built to the interface, not yet tried with a real input method). No undo. |
| 40 | ⌥A, ⌥R, ⌥[ and ⌥] | ✓ | |
| 41 | Character-level cursor and selection, copy | ✓ | Click, drag, double click (word), triple click (line); arrows, ⌥ or Ctrl arrows by word, Home and End, ⌘↑ and ⌘↓, all with Shift to extend; select all; copy keeps the file's tabs. Removed lines cannot be selected. |
| 42 | Right-click menu: Ask, navigation, Copy, Copy Permalink, File History, Reveal | ✓ | Ask, Go to Definition, Find All References, Copy, Copy Path, Copy Permalink to Line, Find in File, File History, Reveal. File History lists the file's commits and opens the chosen one on its host (it does not show the diff in the app). |
| 43 | Find in file, find in project | ✓ | Find in file (⌘F, Enter and Shift-Enter, match count) and find in project (⌘⇧F) as a tab: every hit with two lines of context, grouped by file, opened by a click. Both have match case, whole word and regular expression toggles; the project search also filters by path (`src, *.ts, !test`). The results are a list to click, not a buffer to move a cursor in. |
| 44 | Soft wrap and horizontal scrolling for long lines | ✓ | Shift-wheel or a sideways swipe scrolls long lines; `soft_wrap: "editor_width"` wraps them instead. |

### Essentials

| # | Reviewal | Status | Notes |
| --- | --- | --- | --- |
| 46 | Command palette | ✓ | ⌘⇧P. Our own picker with fuzzy matching; lists every command the app has, with its key. |
| 47 | File finder (⌘P) | ✓ | Same picker over the repository's files (tracked and untracked, ignores respected). |
| 48 | Settings file (theme, fonts, preferred agent) | ✓ | `settings.json` in `~/.config/gloss` (JSON with comments): theme mode, code font and size, UI font, agent, panel width. Re-read on save; a wrong value is named in the status bar. ⌘, opens it in the system editor, since Gloss does not edit. |

### Shipping

| # | Reviewal | Status | Notes |
| --- | --- | --- | --- |
| 45 | App icon (the bead, black and white; the reference has the reticle), signed bundle, DMG release from the Mac | ◐ | `scripts/bundle-gloss`, `scripts/release-gloss`, the icon script and its icons are here, pointed at this crate (see `crates/gloss_app/RELEASING.md`). `.github/workflows/release.yml` runs the release script on GitHub and publishes the release, which differs from the reference (released from the Mac only). |

## Decisions

- **Scope** (Riku, 2026-12-17): the review surfaces plus the essentials Reviewal inherits from its
  editor base: command palette, file finder, find, and a settings file (items 43 and 46 to 48).
  The terminal, the git panel and extensions are left out.
- **The old Remiss app** (GitHub pull request queues, review briefs, structural diffs) is not part
  of Gloss. It was removed on 2026-12-17, with its Sentry and updater dependencies, its
  packaging scripts and its release workflows; the owner chose that on the same day.
- **Names** (Riku, 2026-12-18): the app is called Gloss: crates, binary, CLI, bundle, folders and
  the `GLOSS_*` variables. Data and commands under the Reviewal and LocalDelta names carry over.
  The icon is black and white. Renaming the repository is Riku's to do at the end.
- **Notes rail** (Riku, 2026-12-22): a deliberate difference from Reviewal. Step and note cards
  sit in a rail to the right of the code, so a long explanation no longer pushes away the code
  it explains. The rail follows the code: the card whose lines are on screen is outlined and
  brought to the top, and a curved band joins each card to its lines, as merge tools join the
  two sides of a change. A new question (⌥A) still opens under the selected lines.

## How to measure a round

```sh
cargo test -p gloss_core -p gloss_app
cargo clippy -p gloss_core -p gloss_app --all-targets -- -D warnings
(cd cli && npm ci && npm run build && npm run check)
scripts/gloss-demo-repo.sh /tmp/gloss-demo-repo
GLOSS_DEMO_STEP=1 cargo run -p gloss_app -- /tmp/gloss-demo-repo
```

Then walk the table: for each row, look at the same state in both apps and update the status.
Test hooks match Reviewal's (renamed): `GLOSS_DEMO_STEP=<n>`, `GLOSS_DEMO_ASK="<path>:<a>-<b>|<question>"`
(+ `GLOSS_DEMO_ASK_SUBMIT=1`), `GLOSS_AGENT=claude-code|copilot-cli|codex`, plus
`GLOSS_THEME=night|day` and `GLOSS_WINDOW_SIZE=<w>x<h>` for screenshots.
