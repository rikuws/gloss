---
name: reviewal-review
description: Review a GitHub pull request into Reviewal notes and a walkthrough, then open it in Reviewal. Use when the user asks you to review a PR (by number or URL, optionally in a repo they name) "in Reviewal", "locally", or to "open it in Reviewal".
---

# Review a pull request into Reviewal and open it in Reviewal

The user names a PR and optionally a repository, e.g. "review PR 42 in my-app and open it in
Reviewal". You:
1. check out the PR in its **own git worktree**, so the user's working tree is never touched
2. review it
3. write your findings as Reviewal notes plus a numbered walkthrough
4. open it with `reviewal open`

Nothing is posted to GitHub unless the user asks afterwards.

Put `--agent copilot-cli --model <your model>` on **every** `reviewal` command, so your notes are
credited to you. `reviewal` and `gh` must be on PATH. If `gh auth status` fails, stop and tell the
user. Don't install or log in yourself.

## 1. Find the repository and the PR

- **Repository:** take it from what the user said:
  - an absolute or `~` path
  - `~/Dev/<name>`
  - a folder under `~/Dev` matching the name
  - for `owner/repo`, a clone whose `origin` matches

  If the user didn't name one, use the current repo. If nothing matches or several do, ask. Never
  guess.
- **PR details:** in that repo, run:

  ```sh
  gh pr view <pr> --json number,title,url,baseRefName,headRefName,author
  ```

## 2. Check the PR out in its own worktree

```sh
git fetch origin "pull/<n>/head:reviewal/pr-<n>" "<base>"   # re-run to update an existing review
git worktree add "../<repo-folder>-pr-<n>" "reviewal/pr-<n>" # skip if that folder already exists
cd "../<repo-folder>-pr-<n>"
```

- If the worktree already exists, `cd` into it and run
  `git merge --ff-only reviewal/pr-<n>` (or `git reset --hard reviewal/pr-<n>` if it holds no
  local work of yours).
- Never switch branches, stash or reset in the user's original checkout.
- Reviewal notes live in the shared `.git` dir, so the original checkout sees them too.

## 3. Review

```sh
git diff --stat "origin/<base>...HEAD"
git diff "origin/<base>...HEAD"
```

- Read the whole change, not just the diff: open surrounding code, callers and tests.
- If the repo has an obvious, fast, local check (`npm test`, `cargo test`, `./gradlew test`,
  `make check`), you may run it and report the result. Never change the PR's code during a review.
- Look for correctness bugs, missed edge cases, security problems (auth, injection, secrets,
  timing), data loss, concurrency, error handling, API or contract changes, missing tests,
  performance, and readability that hides bugs.

## 4. Write the review into Reviewal

**Walkthrough first.** It is the tour the human follows: 3–8 steps in reading order, each saying what
changed and why it matters.

```sh
W=$(reviewal --json --agent copilot-cli --model <m> walkthrough create "origin/<base>" HEAD --title "PR #<n>: <title>" | jq -r .id)
reviewal --agent copilot-cli --model <m> walkthrough step "$W" path/to/file.ts:12-30 -m "<what changed here and why>"
```

**Then one note per finding**, on the exact lines (new code, `--rev HEAD`):

```sh
reviewal --agent copilot-cli --model <m> annotate add path/to/file.ts:42-47 --rev HEAD --severity warning -m "<problem, why it matters, suggested fix>"
```

- **Severity:**
  - `blocker`: must fix before merge (bug, security, data loss)
  - `warning`: likely problem or risk
  - `suggestion`: an improvement
  - `info`: context the reviewer should know
- Be specific and actionable, in 2–5 sentences. Quote the risky expression, explain the failure case,
  and propose a fix.
- Don't make notes that only restate the diff, and don't nitpick style unless it hides a bug.
- Never put secrets, tokens or customer data in notes.

## 5. Open it in Reviewal

```sh
reviewal open          # this worktree in its own window, at walkthrough step 1
```

- If Reviewal is already running, the request is handed to it and opens in a new window, or in the
  existing window for this worktree.
- If `reviewal open` says Reviewal is not found, tell the user, and offer
  `reviewal diff open "origin/<base>"` (the web viewer) instead.

## 6. Report back

Give the user a short summary:
- the PR title and URL
- the worktree path
- notes by severity, plus the 1–3 most important findings in one line each
- that it's open in Reviewal, with `⌥]` / `⌥[` (or the Step buttons) to walk through it

## Optional, only when the user asks

- **Send your notes to GitHub as a pending review that the user submits:**
  `reviewal gh export <n> <id1> <id2> … --dry-run`, then run it without `--dry-run`. Always pass
  the note ids.
- **Clean up after the review:** `git worktree remove "../<repo-folder>-pr-<n>"` and
  `git branch -D reviewal/pr-<n>`. Ask first.

## Rules

- **Never** approve, request changes, comment or submit a review on GitHub yourself, and never merge,
  push or force-push.
- Never modify code during a review. Put suggestions in notes.
- Don't run `reviewal notes push` unless the user asks.
