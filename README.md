# Gloss

Gloss is a local-first workspace for reviewing agent-written code. An agent (Copilot CLI,
Claude Code, Codex) writes a walkthrough and notes anchored to the code; you read them in a
calm, review-only native app, ask the agent about any line, resolve notes, and export a
pending GitHub review.

This repository began as Remiss, a pull request review app. That app is gone; what is here is
Gloss built on GPUI alone, with no editor fork underneath. Gloss was called Reviewal until
2026-12-18 (and LocalDelta before that): review data in `.git/reviewal` and
`refs/notes/reviewal/*`, the app's settings and state folders, and post-commit hooks move to the
new name on first use, and the `reviewal` command stays as an alias.

## Layout

- `crates/gloss_core`: the review store, reducer, content anchors, redaction and agent
  blame (schema v1).
- `crates/gloss_app` (binary `gloss`): the app. Review bar, review panel, a read-only
  file view with the diff inline, note and step cards, Ask, tabs and split panes, find, project
  search, and language servers found on your PATH.
- `cli/`: the TypeScript `gloss` CLI, MCP server, LSP and web viewer that agents write
  reviews with, and the agent skills in `cli/skills`.
- `PARITY.md`: how close the app is to the Gloss it replaces, row by row.

## Build and run

```sh
(cd cli && npm ci && npm run build)
scripts/gloss-demo-repo.sh /tmp/gloss-demo-repo    # a scratch repository with a review
cargo run -p gloss_app -- /tmp/gloss-demo-repo
```

```sh
cargo test --workspace
cargo clippy --workspace --all-targets --all-features -- -D warnings
(cd cli && npm run check)
```

Settings live in `~/.config/gloss/settings.json` (`%APPDATA%\Gloss` on Windows); ⌘,
creates the file with every key commented out and opens it.

## Documentation

- `docs/building.md`: what to install on macOS, Linux and Windows, the checks CI runs, and how
  to set up a state to look at.
- `docs/architecture.md`: the event log, the two crates and the CLI, and how they stay in step.
- `docs/settings.md`: every setting, the keys, and which language servers are used.
- `cli/README.md`: the `gloss` command, its MCP and language servers, and what leaves the
  machine.
- `crates/gloss_app/RELEASING.md`: building, signing and publishing a release, from GitHub Actions or a Mac.

## Privacy

The app has no network code: no telemetry, no crash upload, no updater. Language servers run
only after you trust a folder, and none is downloaded. Review data stays in the repository's
`.git/gloss`.

## Licence

MIT, see `LICENSE`. Third-party software is listed in `THIRD_PARTY_NOTICES.md`.
