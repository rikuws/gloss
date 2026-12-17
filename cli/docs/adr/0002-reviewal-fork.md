# ADR-0002: Reviewal, a review-first fork of Zed

- Status: proposed (2026-12-10)
- Supersedes: the "LSP + thin Zed extension" UI path of ADR-0001 Decision 5. The LSP stays for other
  editors.

## Context

We want Delta-style review UI:
- gutter annotation icons
- a hover card with author, model, body and "View thread"
- inline thread cards
- agent blame with an All / Threads / Commits pop-over

Zed's extension API cannot draw any of that (see `docs/editor-integration.md`), and the closest LSP
surfaces (inlay hints, diagnostics) fall short. The owner chose:
- a review-first product
- macOS only, for now
- a single user, for now

So we fork Zed v1.32.0 into `~/Dev/reviewal`.

## Decision

Fork Zed and keep the diff against upstream small:
- **New crates hold all of our code.**
  - `reviewal_core` reads and writes the Reviewal store (`.git/reviewal/events.jsonl`, schema
    v1) and the blame notes. It includes a Rust port of the anchor resolver.
  - `reviewal_ui` holds the review home, thread cards, gutter icons, pop-overs and the blame
    renderer.
- **Upstream code is touched only at hook points.**

| Need | Zed hook (v1.32.0) | Patch size |
|---|---|---|
| Agent blame inline + pop-over | `editor::git::blame::BlameRenderer` trait (`crates/editor/src/git/blame.rs:111`), installed globally like `git_ui::blame_ui` | none: new implementation |
| Inline thread cards between lines | `Editor::insert_blocks` + `BlockPlacement::Below` (`crates/editor/src/editor.rs:8894`) | none |
| Annotated-range highlight | `Editor::highlight_background` / `highlight_gutter` | none |
| Clickable gutter icon + hover card | `EditorElement::paint_gutter_indicators` (`crates/editor/src/element.rs:5648`) | small: one indicator source |
| Review home as the startup item | `workspace` item + `zed` crate startup | small |
| No phoning home | `telemetry`, `auto_update*`, `crashes`, `client`/`collab*` sign-in, `language_models_cloud`, `edit_prediction` | stub out / disable by default |
| Rebrand (trademark) | app name, bundle id, icons, URL scheme, data dirs | many small string/asset changes |

- **The data layer stays compatible with the TypeScript CLI and MCP server.** Agents keep writing
  through `reviewal` and MCP, and the IDE reads the same JSONL. Writes from the IDE (resolve, reply,
  comment) append events in the same schema, so either side can read the other's.
- **License:** the fork is GPL-3.0-or-later. Our new crates are GPL too, because they link the editor.
  Reviewal's TypeScript tools stay Apache-2.0 as a separate program. Internal use triggers no
  distribution duties.

## Phases (each ends with a build and a manual check in the app)

0. **Build.**
   - Install Rust 1.100.0 (`rust-toolchain.toml`) and cmake.
   - `cargo build -p zed`, then run it. Needs ~40–60 GB free disk.
1. **Neutralise and rebrand.**
   - **What "local" means.** Review data (notes, threads, agent blame) never goes to a vendor cloud
     like Delta's DB; it stays in `.git/reviewal`. The IDE is *not* offline: GitHub, git, extensions
     and language-server downloads work as in stock Zed (clarified by the owner, 2026-12-10).
   - **No telemetry, enforced in code.** `reviewal_net::TelemetryBlockingHttpClient` wraps the
     app's single HTTP client (`crates/zed/src/main.rs`). It blocks Zed's `/telemetry/events` and
     crash-reporting hosts, and logs every block; `REVIEWAL_BLOCK_HOSTS` adds more. Telemetry
     settings default to off as well. Crash uploads only exist when `ZED_MINIDUMP_ENDPOINT` is set
     at build time, and ours is not.
   - `auto_update: false`: Zed's updater would replace the fork with official Zed. Other defaults
     stay stock.
   - `script/reviewal-privacy-check` runs the app and fails if it touches stock Zed's files.
   - App name "Reviewal", its own bundle id and data dir, so it never shares state with the
     user's Zed.
   - Extend the egress test idea to the app: run it under `sandbox-exec` with no outbound network.
2. **`reviewal_core`.**
   - Read the event log, build the reducer state.
   - Port the anchor resolver to Rust, with tests that run the TypeScript test vectors.
   - Watch the store for live updates.
3. **Inline UI in the editor.**
   - gutter icons and the hover card
   - thread cards as blocks
   - resolve, reply and comment
4. **Agent blame.** A `BlameRenderer` that layers agent records over git blame, with the
   All / Threads / Commits pop-over.
5. **Review home.** The structure chosen on the impeccable decision page, built from GPUI components
   and Zed's theme tokens.
6. **GitHub export from the UI.** Shell out to `reviewal gh export --dry-run`, show the payload,
   then confirm.

## Risks

- **Upstream drift.** Zed ships weekly. We pin a tag and rebase deliberately. Hook-point patches are
  kept in one commit series so rebases stay cheap.
- **Build cost.** The first build is long (30–60 min) and the disk need is large.
- **Name and icon.** "Zed" can't be used. The final name is undecided.
