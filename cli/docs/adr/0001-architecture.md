# ADR-0001: Reviewal architecture, storage, anchoring and licensing

- Status: accepted (MVP)
- Date: 2026-12-10

## Context

We want Delta-style agent code review: threads, anchored comments and highlights, walkthroughs and
"agent blame". The constraint is that **no repository content leaves the developer's machine** except
through GitHub calls the user triggers. Delta stores messages, comments and file edits in DeltaDB. That
is a CRDT store hosted by Delta or self-hosted on request ([delta.dev/deltadb](https://delta.dev/deltadb)).
That rules it out for private or customer code.

## Decision 1: language is TypeScript on Node ≥ 22.18. Only the Zed glue is in Rust.

| | TypeScript | Rust |
|---|---|---|
| MCP server | official SDK, mature | community SDKs |
| LSP server | `vscode-languageserver` (reference implementation) | `tower-lsp` (good) |
| Web viewer | same language as the server | separate JS anyway |
| Zed extension | must be Rust → WASM either way | same |
| GPUI reuse | n/a | only pays off for a native viewer (out of MVP scope) |
| Distribution | needs Node | single static binary |

Zed extensions cannot draw custom UI (see Decision 5), so a GPUI viewer would mean a whole separate
desktop app. Everything Zed shows reaches it over LSP, and that can be written in any language. Node 24
runs `.ts` directly (type stripping), so there is no build step in development.

**The condition attached to this choice is performance.** That is enforced by `test/perf.test.ts`.
Measured on an M-series Mac:

| Path | Measured | Budget |
|---|---|---|
| LSP diagnostics after an edit (5k-line buffer, 200 notes) | 1.9 ms | 20 ms |
| Re-anchor 1,000 notes, unchanged / shifted | 1.5 / 8.7 ms | 50 / 150 ms |
| Re-anchor 100 notes, fuzzy | 75 ms | 400 ms |
| Read + reduce 10,000 events | 23 ms | 150 ms |
| Cold CLI process, 10k-event log | 140 ms | 600 ms |
| Viewer payload, 200-file change | 160 ms | 300 ms |

If a path misses its budget, we port that path (most likely `anchor.ts`) to Rust/WASM. We do not
rewrite the whole tool.

## Decision 2: the store is an append-only JSONL file in the git common dir. Git notes are for sharing.

- **Primary store:** `<git-common-dir>/reviewal/events.jsonl`.
  - Each line is one versioned event (`"v": 1`, see `src/schema.ts`).
  - Lines are only ever appended, under a lock file and with a single `write`.
  - A torn last line is skipped on read, not treated as fatal.
  - Using the *common* dir means all worktrees share one log.
  - Nothing in `.git/` is pushed by default.
- **Sharing (optional, always explicit):**
  - `reviewal notes push|pull` exports events to `refs/notes/reviewal/events`, git-appraise style:
    - one JSON object per line
    - keyed by the commit the anchor or range refers to
    - merged with `git notes merge -s cat_sort_uniq`
    - imports dedupe by event id
  - Prior art: git-appraise stores reviews under `refs/notes/devtools/*` as JSON lines so that
    `cat_sort_uniq` can merge them
    ([README](https://github.com/google/git-appraise#metadata),
    [comment schema](https://github.com/google/git-appraise/blob/master/schema/comment.json)).
- **Agent blame:** stored in `refs/notes/reviewal/blame` keyed by commit (requirement 6).
  - `hooks install` adds this ref to `notes.rewriteRef`, so attribution survives `--amend` and
    rebase. This is tested.

**Alternative considered: notes-only, like git-appraise.** We rejected it for the primary store
because:
- it cannot anchor uncommitted work
- every write becomes a ref update with lock contention between parallel agents
- notes keyed by a rebased-away commit become unreachable from the branch

The event log has none of these problems, and notes remain available as an interchange format.

## Decision 3: anchors are content snapshots that are re-located on read

An anchor stores:
- `(path, side old|new, rev|WORKTREE, startLine..endLine[, cols])`
- a **redacted snapshot**: the anchored lines plus 3 context lines on each side, and a sha256 hash of
  the normalized text

`resolveAnchor` (`src/anchor.ts`) runs against any version of the file: a commit, the working tree, or
an unsaved editor buffer. It tries these steps in order:

1. **Exact at the same position.** Comparison is whitespace-insensitive, and redaction is applied to
   both sides so secrets compare equal. Confidence 1.
2. **Exact elsewhere.** Candidates come from a line→positions index. Ties are broken by context
   similarity, then by distance from the original position. Confidence 0.95, reported as `moved`.
3. **Fuzzy.** Candidate windows are:
   - exact hits of any *informative* anchored or context line
   - ±40 lines around the original position

   Each window scores `0.6·sim(anchored lines) + 0.4·sim(context)`. Similarity is a multiset bigram
   Dice coefficient over cached sorted bigram arrays. Uninformative lines (blank lines, `}`) are
   ignored so that look-alike functions don't match. The threshold is 0.7, and confidence equals the
   score.
4. Otherwise the anchor is **outdated**. The UI shows it with its original snapshot.

This is what lets notes survive rebases, amends and unsaved edits (tests: `anchor.test.ts`,
`workspace.test.ts`, `viewer.test.ts`, `lsp.test.ts`). Known limitation: a block that was duplicated
*and* edited can re-anchor to the wrong copy. In that case the confidence shown is below 100%.

## Decision 4: one operations layer, four front-ends

`Workspace` (`src/workspace.ts`) is the only writer. It validates input, builds anchors, applies
redaction and appends events. The front-ends are thin layers over it:
- CLI (`src/cli.ts`)
- MCP stdio server (`src/mcp.ts`)
- 127.0.0.1 viewer (`src/viewer/`)
- LSP (`src/lsp.ts`)

The GitHub bridge (`src/github.ts`) shells out to `gh`. That is the only path to a remote service,
and the egress tests enforce it.

## Decision 5: editor integration is an LSP server plus a thin Zed extension

Details and citations are in [`docs/editor-integration.md`](../editor-integration.md). In short:
Zed's extension API has no surface for decorations, gutters or panels. Its LSP client does render
everything we need:
- diagnostics (push and pull)
- hover
- code actions with `executeCommand`
- code lens (opt-in)

So the extension only launches `reviewal lsp`, and the same server also covers VS Code, JetBrains
(through LSP4IJ) and Neovim.

## Decision 6: GitHub export creates a pending review only

`POST /repos/{o}/{r}/pulls/{n}/reviews` without `event` creates a review in state `PENDING`
([docs](https://docs.github.com/en/rest/pulls/reviews#create-a-review-for-a-pull-request)):
- The code asserts that `event` is absent, and verifies that the response says `PENDING`.
- Notes whose lines are not in the PR diff go into the review body. They are never dropped.
- The docs do not explicitly state that comments must be on diff lines, nor that there can be only
  one pending review per user. We handle both defensively.

## License analysis

| Source | License | Used how |
|---|---|---|
| Zed `crates/editor` | GPL-3.0-or-later ([Cargo.toml](https://github.com/zed-industries/zed/blob/9b1c33735d465c2e521d5a65199a9db3087d5cf5/crates/editor/Cargo.toml)) | **not used** |
| Zed `crates/collab` | GPL-3.0-or-later since [#57948](https://github.com/zed-industries/zed/pull/57948) (previously AGPL-3.0) | **not used** |
| `zed_extension_api` | Apache-2.0 ([Cargo.toml](https://github.com/zed-industries/zed/blob/9b1c33735d465c2e521d5a65199a9db3087d5cf5/crates/extension_api/Cargo.toml)) | dependency of `editors/zed` (crates.io 0.7.0) |
| GPUI | Apache-2.0, now at [zed-industries/gpui](https://github.com/zed-industries/gpui) | not used in the MVP |
| Delta | proprietary service | public docs only, for ideas; no code or assets |
| git-appraise | Apache-2.0 | storage *format idea* only; no code |
| Hunk ([modem-dev/hunk](https://github.com/modem-dev/hunk), MIT) | MIT | comment/session *model idea* only; no code |
| `@modelcontextprotocol/sdk` | MIT | runtime dependency |
| `vscode-languageserver(-textdocument)` | MIT | runtime dependency |
| `zod` | MIT | runtime dependency (required by the MCP SDK) |

No GPL or AGPL code is copied or linked. Reviewal is Apache-2.0.

## Prior art we borrowed ideas from

- **Hunk.** It uses a loopback daemon with `{appId, sessionId}` routing. Agents add comments with
  `--old-line`/`--new-line`, a summary, a rationale and an author. Notes "live in the Hunk window.
  Closing the window discards them"
  ([docs](https://hunk.dev/docs/agents/comments-and-annotations/)).
  We kept the same comment shape (old/new side, author, a `rationale`-like body) and the live updates.
  We made notes **persistent and re-anchorable**.
- **Delta Agent Blame.** It records "the thread, the person, and the time of each edit"
  ([docs](https://delta.dev/docs/agents/agent-blame)). Our version stores session, agent, model and a
  prompt summary per line range in git notes, with no conversation upload.

## Consequences

- Users need Node ≥ 22.18. A single-binary build (e.g. `node --experimental-sea-config`) is a possible
  follow-up.
- The event log grows without bound. Compaction (snapshot + truncate) is a follow-up, and the schema
  version allows it.
- Editor features depend on each editor's LSP support. In Zed, code lens and inlay hints are off by
  default, and the Project Diagnostics panel shows only errors and warnings.
