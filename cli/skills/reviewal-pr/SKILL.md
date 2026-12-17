---
name: reviewal-pr
description: Open a GitHub PR in a repository the user names (a path, a folder name under ~/Dev, or owner/repo), then explain the change with Reviewal. Reviewal gives line-anchored agent notes, agent blame, and a pending PR review that the human submits. Use when the user asks you to open, create, explain, annotate or walk through a PR or change, or mentions Reviewal.
---

# Open a PR in a named repository and explain it with Reviewal

The user names a repository and says what the PR is for, for example "open a PR in my-app for
the login timeout fix" or "PR my current changes in ~/Dev/foo". You:
1. find the repo
2. follow its conventions
3. open a **draft** PR with `gh`
4. explain it with Reviewal notes, which go to GitHub as a **pending** review the human submits

Put `--agent copilot-cli --model <your model>` on **every** `reviewal` command, so notes and blame
are credited to you and not to the human. `reviewal` and `gh` must be on PATH. If either is
missing, or `gh auth status` fails, stop and tell the user. Don't install or log in yourself.

## 1. Find the repository

Resolve what the user said into a local path, in this order:
- an absolute or `~` path
- `~/Dev/<name>`
- a folder matching `<name>` one level under `~/Dev`
- for `owner/repo`, a local clone whose `origin` points at it:
  `git -C <dir> remote get-url origin` under `~/Dev`

If nothing matches, or more than one does, **ask**. Never guess between candidates. If the repo
isn't cloned, ask before cloning it into `~/Dev/<repo>`.

Then, in that repo, use `git -C <repo> …` or `cd` into it once and stay there:

```sh
git status --short                                   # what is already changed?
gh repo view --json nameWithOwner,defaultBranchRef -q '.nameWithOwner + " " + .defaultBranchRef.name'
git fetch origin
```

- The default branch from `gh` is the PR base, unless the user named another base.
- If the working tree has changes the user did **not** ask for, stop and ask what to include. Never
  commit unrelated files, and never stash, reset or discard the user's work.

## 2. Learn the repo's conventions (read, don't invent)

- **PR template:**
  - `.github/pull_request_template.md`, `.github/PULL_REQUEST_TEMPLATE/*`, or
    `docs/pull_request_template.md`
  - If one exists, fill in every section, and keep its checkboxes.
- **Branch names:** `git branch -r --sort=-committerdate | head -20`. Copy the pattern you see
  (e.g. `feature/ABC-123-short-name`, `fix/...`). Use a ticket key if the user gave one.
- **Commit style:** `git log --oneline -15`. Match it, e.g. Conventional Commits or a ticket prefix.
- **Contributor rules:** `CONTRIBUTING.md`, `AGENTS.md`, `.github/copilot-instructions.md`. Follow
  them.
- **Checks:** if the repo has an obvious check command (`npm test`, `npm run lint`, `cargo test`,
  `make check`), run it before pushing. Report failures; never push code you know is broken without
  saying so.

## 3. Branch, commit, record blame, push, open a draft PR

```sh
# Changes not made yet: branch from the fresh base, then do the work.
git switch -c <branch> origin/<base>
# Changes already in the working tree (and confirmed as the PR's content): branch from here.
git switch -c <branch>

#    ...make the change (if not already made)...
reviewal --agent copilot-cli --model <m> blame record --prompt "<one-line summary of the task>"
git add <only the files for this PR>
git commit -m "<message in the repo's style>"
reviewal blame attach                     # harmless if the post-commit hook already did it
git push -u origin HEAD
gh pr create --draft --base <base> --title "<title in the repo's style>" --body-file <body.md>
```

The PR body follows the template if there is one. Otherwise use:
- **Why:** the problem or ticket
- **What:** the change, in 2–5 bullets
- **How to test:** exact commands or steps
- **Risks / follow-ups**

Don't paste secrets, tokens or customer data. Note the PR number `<pr>` and URL.

## 4. Explain the change with Reviewal notes

Add one note per point, numbered, on lines of the PR diff (the new code):

```sh
reviewal --agent copilot-cli --model <m> annotate add src/foo.ts:12-30 --rev HEAD -m "Step 1/3: why this changed…"
reviewal --agent copilot-cli --model <m> annotate add src/bar.ts:5 --rev HEAD -m "Step 2/3: …" --severity suggestion
#    each command prints "added <id>"; keep the ids
#    severity: info (default) | suggestion | warning | blocker. Use warning/blocker only for real risks.
```

Writing good notes:
- Explain *why*, not what the diff already shows. Cover intent, trade-offs, risks, and what to check
  in review.
- Keep it to 2–4 sentences per note, anchored on the smallest line range that makes the point.
- Number them `Step n/N` in reading order, so they read like a walkthrough on GitHub.
- Put one note on each non-obvious decision. Leave out notes that only repeat the code.

## 5. Put the notes on the PR as a pending review

```sh
reviewal gh export <pr> <id1> <id2> <id3> --dry-run     # check the payload first
reviewal gh export <pr> <id1> <id2> <id3>
```

Finish with a short report for the user:
- the repo and branch
- the PR URL (draft)
- what was committed, and which checks ran with their result
- "The explanation is a **pending** review on PR #<pr>. Submit it on GitHub to publish, and mark the
  PR ready when you are."

## Rules

- Draft PR only. Never mark it ready, merge, approve, or submit the review. The human does that.
- Never force-push, rewrite history on shared branches, or push to the default branch.
- Always pass the note ids to `gh export`. Without ids it exports *every* open local note in that
  repo, including other people's.
- Notes on lines outside the PR diff end up in the review body, not inline.
- If `gh export` fails because a pending review already exists on the PR, tell the user. Don't
  delete their review.
- Don't run `reviewal notes push` unless the user asks.
- Optional local tour for the human:
  1. `reviewal --agent copilot-cli walkthrough create origin/<base> HEAD --title "…"`
  2. `reviewal --agent copilot-cli walkthrough step <wid> path:lines -m "…"`

  It shows in Reviewal and `reviewal diff open`. Walkthroughs are not exported to GitHub.
