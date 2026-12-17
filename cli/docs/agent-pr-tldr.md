# TL;DR for agents: open a PR and explain it with Reviewal

Reviewal (`reviewal` on PATH) keeps review notes in `.git/reviewal/`. Nothing leaves the machine
except the `gh` call in step 4. You open the PR with `gh`. Reviewal adds your explanation to it as a
**pending** review, which the human reads and submits.

Put `--agent <your-name> --model <model>` on every `reviewal` command, so notes and blame are
credited to you and not to the human.

```sh
# 1. Branch, change, and record authorship before committing
git switch -c <branch>
#    ...make the change...
reviewal --agent <you> --model <m> blame record --prompt "<one-line summary of the task>"
git add -A && git commit -m "<message>"
reviewal blame attach                     # skip this if `reviewal hooks install` was run

# 2. Open the PR
git push -u origin HEAD
gh pr create --draft --fill                 # note the PR number, <pr>

# 3. Explain it: one note per point, numbered, on lines of the PR diff
reviewal --agent <you> annotate add src/foo.ts:12-30 --rev HEAD -m "Step 1/3: why this changed…"
reviewal --agent <you> annotate add src/bar.ts:5     --rev HEAD -m "Step 2/3: …" --severity suggestion
#    each command prints "added <id>"; keep the ids

# 4. Put the notes on the PR as a pending review (always dry-run first)
reviewal gh export <pr> <id1> <id2> <id3> --dry-run
reviewal gh export <pr> <id1> <id2> <id3>
```

Then tell the human: "Explanation is in a pending review on PR #<pr>. Submit it on GitHub to publish."

**Rules**
- Always pass the note ids to `gh export`. Without ids it exports *every* open local note in the repo.
- Notes on lines outside the PR diff end up in the review body, not inline.
- You can't publish the review, and shouldn't try. Only the human submits it.
- Don't run `reviewal notes push` unless asked.
- Never paste secrets into notes. They are redacted, but don't rely on that.
- Optional local tour for the human:
  `reviewal walkthrough create origin/main HEAD --title "…"`, then
  `reviewal walkthrough step <wid> path:lines -m "…"`, then
  `reviewal diff open origin/main HEAD --walkthrough <wid>`.
  Walkthroughs are **not** exported to GitHub yet.
- Using MCP instead of the CLI? The tools are `annotate_add`, `walkthrough_create`,
  `walkthrough_step`, `blame_record` and `diff_open`. There is no MCP tool for `gh export`, so run
  that from the CLI.
