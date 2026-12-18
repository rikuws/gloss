# Gloss

A local-first code-review workspace for coding agents and the humans who supervise them.

With Gloss, agents (Claude Code, Copilot CLI, Codex, anything that speaks MCP or can run a CLI)
and humans can:
- leave **line-anchored comments and highlights** on a diff
- build **numbered walkthroughs** of a change
- record **agent blame**: which agent session, model and prompt produced which lines

You read all of it in the Gloss app (`gloss open`), in a local diff viewer in your browser, or
**inline in your editor** through LSP (VS Code, JetBrains, Neovim).

Everything is stored as plain JSON lines inside your repo's `.git` directory. There is no server, no
account and no telemetry. The only thing that can reach the network is a GitHub command you run
yourself, and it goes through your own `gh` CLI.

## Install

```sh
npm ci && npm run build && npm link   # puts `gloss` on PATH (Node >= 22.18)
```

## Quick tour

```sh
# An agent (or you) annotates the working tree. Line numbers refer to the working tree by default.
gloss --agent claude-code annotate add src/auth.ts:42-48 -m "Token is compared with ==; use timingSafeEqual" --severity blocker
gloss highlight add src/auth.ts:10 --label "entry point" --group tour
gloss annotate list                 # notes follow the code as it moves
gloss annotate resolve a0mxyz       # ids accept unique prefixes

# A walkthrough of a change
gloss walkthrough create main --title "Session refactor"        # main..working tree
gloss walkthrough step w0mxyz src/session.ts:12-30 -m "New store interface"
gloss diff open main --walkthrough w0mxyz                       # opens http://127.0.0.1:<port>

# Agent blame
gloss hooks install                 # opt-in post-commit hook; keeps blame across rebase/amend
gloss --agent claude-code --session $SID --model opus blame record --prompt "add rate limiting"
git commit -am "rate limiting"           # the hook attaches the record to the commit
gloss blame src/limiter.ts
```

### The app

`gloss open [<path>[:<line>]]` shows the current repository in the Gloss app, at that file and
line, or at the first walkthrough step when you name none. If the app is already running, the request
goes to it. The command looks for the app in this checkout's `target/release` and `target/debug`, then
in `/Applications`; set `GLOSS_IDE` to the binary's path to use another. `--dry-run` prints what
it would start.

### Viewer

`gloss diff [<from>] [<to>] [-- paths]` starts a viewer on `127.0.0.1` and prints its URL
(`<from>` defaults to `HEAD`, `<to>` to the working tree; `gloss diff open ...` is the same).
`<to>` defaults to the working tree. The viewer shows:
- annotations inline, with the author (🤖 for agents), severity, and re-anchoring confidence
- highlights
- walkthrough steps with Prev/Next

Click a line number to comment (Shift-click extends the range). Keys: `n`/`p` for walkthrough steps,
`j`/`k` for notes, `]`/`[` for files.

The viewer updates live when an agent writes a note or the working tree changes. Comments you make in
the viewer are attributed to you, even if an agent launched the viewer.

### Agents: MCP

```sh
claude mcp add gloss -- gloss mcp               # Claude Code
# Others: run `gloss mcp` as a stdio server.
```

| Tool | What it does |
|---|---|
| `annotate_add`, `annotate_list`, `annotate_reply`, `annotate_resolve` | review comments |
| `highlight_add`, `highlight_clear` | point at code without a comment |
| `walkthrough_create`, `walkthrough_step` | build a numbered tour of a change |
| `diff_open` | start the viewer and return its URL |
| `blame_record` | record that this session produced the current changes |

The agent's name comes from the MCP `clientInfo`. Set `GLOSS_SESSION` and `GLOSS_MODEL` in
the launcher to record the session and model too.

### Editors: LSP

`gloss lsp` shows agent notes **inline**:
- `💬 claude-code with opus: … · View thread ›` at the end of the line, with the full thread on hover
- **agent blame**, e.g. `🤖 claude-code · opus · 2 hours ago · "prompt"`, on lines an agent wrote
- underlines and status-bar messages through diagnostics
- **View thread** and **Resolve** as code actions and code lens

**View thread** opens the local viewer at that note. Some editors need inlay hints turned on first.

Notes are re-anchored against the **unsaved buffer**. Setup for VS Code, JetBrains, Neovim and other LSP editors is in [docs/editor-integration.md](docs/editor-integration.md).

### GitHub (uses `gh`, so your existing auth just works)

```sh
gloss gh import 123                 # PR review comments → local annotations (idempotent)
gloss gh export 123 --dry-run       # show exactly what would be sent
gloss gh export 123 [<id>...]       # create a PENDING review; you submit it on github.com
```

Export never submits:
- The request has no `event` field, and Gloss checks that GitHub answers `PENDING`.
- Notes on lines outside the PR diff go into the review body.
- Secrets are redacted.

### Sharing without a server (optional)

```sh
gloss notes push origin   # events + blame → refs/notes/gloss/* on your git remote
gloss notes pull origin   # fetch, merge (cat_sort_uniq), import
```

## Threat model: what leaves the machine

**Nothing leaves the machine unless you run one of the commands below.** Gloss has no analytics,
no update check and no other remote.

| Command | Network | Destination | What is sent |
|---|---|---|---|
| `gh import <pr>` | via `gh` | GitHub API (your `gh` host) | `gh pr view` (reads PR number, URL, base/head SHAs) and `GET pulls/<n>/comments` |
| `gh export <pr>` | via `gh` | GitHub API | `gh pr view`, then **one** `POST pulls/<n>/reviews` with the selected notes: body, path, line, side. No `event`, so the review stays pending. `--dry-run` skips the POST |
| `notes push [remote]` | via `git push` | your git remote | `refs/notes/gloss/*`: review events (incl. redacted code snapshots used for anchoring) and blame records |
| `notes pull [remote]` | via `git fetch` | your git remote | fetches the same refs |

Everything else makes **no outbound connection**:
- `annotate`, `highlight`, `walkthrough`, `blame`, `notes export|import`, `hooks`, `mcp`, `lsp`
- `open`: starts the app on this machine, or hands the request to the one that is running
- `diff open`: the viewer binds `127.0.0.1` only

| Data | Where it lives |
|---|---|
| Event log | `.git/gloss/events.jsonl` (mode 0600) |
| Pending blame | `.git/gloss/blame-pending.jsonl`. Line *hashes* only, never code |
| Shared notes | `refs/notes/gloss/*`. Never pushed unless you run `notes push` |

**How this is tested** (`test/egress.test.ts`):
1. **Runtime guard.** A full session runs under a `node --import` guard that blocks and logs any
   non-loopback socket, DNS lookup, `fetch`, or network-capable subprocess (`gh`, `curl`,
   `git push/fetch/clone/…`). The guard is inherited by the MCP and LSP child processes. The session:
   - uses the CLI, viewer, MCP and LSP
   - covers blame, notes export and import, and hooks

   The test asserts **zero** violations. A canary test proves the guard catches each kind of attempt.
2. **Only GitHub commands reach out.** `gh export` under the guard is asserted to attempt only a
   `gh …` subprocess.
3. **Static checks.**
   - No `http(s)/net/tls/dns` imports, `fetch` or WebSocket outside the loopback viewer server.
   - The browser code only requests relative, same-origin URLs.
   - `gh` is spawned only from `src/github.ts`, and git network verbs only from `src/notes.ts`.
4. **OS sandbox (macOS).** The same session passes under `sandbox-exec` with all outbound network
   denied except loopback.

**Other protections**

- **Secrets.** Comment text, labels, prompt summaries *and the code snapshots stored for anchoring*
  are redacted before anything is written. Text is redacted again on GitHub export. Covered:
  - GitHub, OpenAI, Anthropic, AWS, Slack and Google keys
  - JWTs, bearer tokens and private key blocks
  - URL credentials and `password=`-style assignments

  Redaction is pattern-based. It reduces risk but is not a guarantee.
- **Viewer.**
  - Binds to 127.0.0.1 only.
  - Requires a random per-launch token, exchanged for an `HttpOnly; SameSite=Strict` cookie.
  - Rejects a `Host` header that isn't loopback (DNS rebinding).
  - Requires a custom header on POSTs (CSRF).
  - Sends a strict CSP. The page loads no external assets, and agent text is never inserted as HTML.
- **GitHub auth.** Gloss never reads or stores your token. `gh` does auth.
- **Out of scope.** Other software running as your user can read `.git/gloss`, as with any
  file in your repo.

## Development

```sh
npm run check        # typecheck + all tests (unit, integration, egress, perf budgets)
LD_PERF_FACTOR=3 npm test   # loosen perf budgets on slow CI machines
npm run dev -- annotate list   # run from source (Node strips types; no build step)
```

| Path | What it is |
|---|---|
| `src/schema.ts` | versioned event schema |
| `src/store.ts` | append-only log |
| `src/state.ts` | reducer |
| `src/anchor.ts` | re-anchoring |
| `src/redact.ts` | secret redaction |
| `src/workspace.ts` | operations layer |
| `src/cli.ts`, `src/mcp.ts`, `src/lsp.ts`, `src/viewer/` | front-ends |
| `src/open.ts` | starting the app |
| `src/github.ts` | the only remote access |
| `src/blame.ts`, `src/notes.ts` | git notes |
| `scripts/gen-vectors.ts` | writes `test/vectors/core-v1.json`, which the Rust port in `crates/gloss_core` is tested against |

The Rust crate must give the same answers as this code. After a change to anchoring, redaction, the
reducer or the schema, regenerate the vectors (`node scripts/gen-vectors.ts > test/vectors/core-v1.json`)
and make the same change in the crate.

The package also installs the command as `reviewal` and `localdelta`, Gloss's names until
2026-12-18 and 2026-12-11, so post-commit hooks installed under those names keep working. Review
data written under either name (`.git/<old name>`, `refs/notes/<old name>/*`) moves to the
`gloss` names on first use. `gloss hooks install` replaces them.

Runtime dependencies:
- `@modelcontextprotocol/sdk`
- `vscode-languageserver` and `vscode-languageserver-textdocument`
- `zod`

All are MIT. The MCP SDK pulls in about 100 transitive packages, mostly for HTTP transports we don't
use. A hand-written stdio MCP layer would remove them.

## License

MIT. See `LICENSE`.
