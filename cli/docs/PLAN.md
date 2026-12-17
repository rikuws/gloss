# Reviewal — implementation plan

## Vertical slices (each ends with `npm run check` green)

| # | Slice | Delivers |
|---|-------|----------|
| 0 | Scaffold + ADR-0001 | TypeScript/Node package, ADR with architecture, storage, anchors, licensing |
| 1 | Core model | versioned event schema, append-only store in `<git-common-dir>/reviewal/`, reducer, redaction, anchor + re-anchor algorithm, `annotate` / `highlight` / `walkthrough` CLI |
| 2 | MCP server | `reviewal mcp` (stdio) exposing the same operations as tools |
| 3 | Viewer | `reviewal diff open <from> <to> [-- paths]` → local web UI on 127.0.0.1 (token, Host check, CSP, no external assets) with inline notes and numbered walkthrough steps |
| 4 | Editor integration | `reviewal lsp` (diagnostics, hover, code actions → resolve) + Zed extension spike + findings |
| 5 | GitHub bridge | `gh import <pr>`, `gh export <pr>` → **pending** review only (no `event`), secret redaction |
| 6 | Agent blame | `blame record` / `blame attach` (post-commit hook) / `blame <file>`, git notes keyed by commit |
| 7 | Sharing | `notes push/pull`: events ⇄ `refs/notes/reviewal/events` (git-appraise style, `cat_sort_uniq`) |
| 8 | Egress test + README threat model | test harness that fails on any non-loopback socket/DNS/fetch and on `gh` spawns outside the GitHub module |

## Open questions (defaults chosen so work can proceed — revisit any of them)

1. **Primary store: files vs. notes?** Default: append-only `events.jsonl` under the git common dir
   (works for uncommitted work, survives rebases, never pushed by accident); git notes are the
   *sharing* format. Alternative: notes-only (git-appraise). Trade-off in ADR-0001.
2. **Anchor default for uncommitted work.** Default: `rev: "WORKTREE"`; re-anchored on read.
3. **Who is the actor?** Default: MCP `clientInfo.name` / `--agent` flag / `REVIEWAL_AGENT` env, else
   `git config user.name` as human.
4. **Severity vocabulary.** Default: `info | suggestion | warning | blocker` mapped to LSP severities.
5. **Export of notes that fall outside the PR diff.** Default: listed in the pending review's body, not dropped.
6. **Viewer: TUI or web?** Default: web on 127.0.0.1 (richer, zero-install); TUI deferred.
7. **Zed integration depth.** Depends on research: if the extension API has no inline-decoration
   surface, ship an LSP + thin Zed extension that launches it.
8. **Agent blame for uncommitted edits.** Default: record pending hunks (content hashes), attach on
   commit via an opt-in `post-commit` hook installed by `reviewal hooks install`.
9. **License of Reviewal itself.** Default Apache-2.0 (no Zed code is copied; see ADR).
