/**
 * Git-notes storage, git-appraise style: one JSON object per line so notes refs merge with
 * `git notes merge -s cat_sort_uniq`. Used for agent blame (keyed by commit) and for optional
 * sharing of the event log (events grouped by the commit their anchor/range refers to).
 *
 * Refs:
 *   refs/notes/reviewal/events  – review events (annotations, highlights, walkthroughs)
 *   refs/notes/reviewal/blame   – agent attribution records
 */
import { spawnSync } from 'node:child_process';
import { git, GitError, headSha, tryGit, type Repo } from './git.ts';
import { parseEvent, WORKTREE, type LdEvent } from './schema.ts';
import type { Workspace } from './workspace.ts';

export const EVENTS_REF = 'refs/notes/reviewal/events';
export const BLAME_REF = 'refs/notes/reviewal/blame';
export const NOTES_GLOB = 'refs/notes/reviewal/*';

export function readNote(repo: Repo, ref: string, commit: string): string[] {
  const out = tryGit(repo.root, ['notes', `--ref=${ref}`, 'show', commit]);
  return out === null ? [] : out.split('\n').filter((l) => l.trim());
}

/** Replace a note with the sorted union of its current lines and `lines`. Retries on ref-lock contention. */
export function mergeNoteLines(repo: Repo, ref: string, commit: string, lines: string[]): number {
  for (let attempt = 0; ; attempt++) {
    const existing = readNote(repo, ref, commit);
    const all = [...new Set([...existing, ...lines])].sort();
    if (all.length === existing.length) return 0;
    try {
      git(repo.root, ['notes', `--ref=${ref}`, 'add', '-f', '-F', '-', commit], all.join('\n') + '\n');
      return all.length - existing.length;
    } catch (err) {
      if (attempt >= 5 || !/lock/i.test((err as Error).message)) throw err;
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 20 * (attempt + 1));
    }
  }
}

/** All (commit, lines) pairs on a notes ref, read with a single `cat-file --batch`. */
export function listNotes(repo: Repo, ref: string): { commit: string; lines: string[] }[] {
  const list = tryGit(repo.root, ['notes', `--ref=${ref}`, 'list']);
  if (!list) return [];
  const pairs = list.trim().split('\n').map((l) => l.split(' ') as [string, string]);
  const batch = gitBuffer(repo, ['cat-file', '--batch'], pairs.map(([blob]) => blob).join('\n') + '\n');
  const out: { commit: string; lines: string[] }[] = [];
  let pos = 0;
  for (const [, commit] of pairs) {
    const nl = batch.indexOf(0x0a, pos);
    const size = Number(batch.subarray(pos, nl).toString('latin1').split(' ')[2]);
    const body = batch.subarray(nl + 1, nl + 1 + size).toString('utf8');
    pos = nl + 1 + size + 1;
    out.push({ commit, lines: body.split('\n').filter((l) => l.trim()) });
  }
  return out;
}

function gitBuffer(repo: Repo, args: string[], input: string): Buffer {
  const r = spawnSync('git', args, { cwd: repo.root, input, maxBuffer: 1 << 30 });
  if (r.status !== 0) throw new GitError(`git ${args.join(' ')} failed: ${r.stderr.toString()}`);
  return r.stdout;
}

/** Commit a review event is keyed under when exported: the anchor/range commit, else HEAD. */
function keyCommit(e: LdEvent, fallback: string, annotationKey: Map<string, string>): string {
  const p = e.payload as unknown as Record<string, unknown>;
  const anchorRev = (p.anchor as { rev?: string } | undefined)?.rev;
  const range = p.range as { to: string; from: string } | undefined;
  for (const c of [anchorRev, range?.to, range?.from]) if (c && c !== WORKTREE) return c;
  if (typeof p.annotationId === 'string' && annotationKey.has(p.annotationId)) return annotationKey.get(p.annotationId)!;
  return fallback;
}

export function exportNotes(ws: Workspace): { events: number; commits: number } {
  const head = headSha(ws.repo);
  if (!head) throw new Error('repository has no commits yet; nothing to key notes on');
  const { events } = ws.store.read();
  const annotationKey = new Map<string, string>();
  const byCommit = new Map<string, string[]>();
  for (const e of events) {
    const c = keyCommit(e, head, annotationKey);
    if (e.type === 'annotation.add') annotationKey.set(e.payload.annotationId, c);
    if (!byCommit.has(c)) byCommit.set(c, []);
    byCommit.get(c)!.push(JSON.stringify(e));
  }
  let added = 0;
  for (const [c, lines] of byCommit) {
    if (tryGit(ws.repo.root, ['cat-file', '-e', '--end-of-options', `${c}^{commit}`]) === null) continue; // commit gone (gc'd)
    added += mergeNoteLines(ws.repo, EVENTS_REF, c, lines);
  }
  return { events: added, commits: byCommit.size };
}

export function importNotes(ws: Workspace): { added: number } {
  const have = new Set(ws.store.read().events.map((e) => e.id));
  const fresh: LdEvent[] = [];
  for (const { lines } of listNotes(ws.repo, EVENTS_REF)) {
    for (const l of lines) {
      try {
        const e = parseEvent(JSON.parse(l));
        if (!have.has(e.id)) {
          have.add(e.id);
          fresh.push(e);
        }
      } catch { /* foreign / future-version line: ignore */ }
    }
  }
  ws.store.append(fresh);
  return { added: fresh.length };
}

/** Push notes refs. This is the only sharing mechanism and is always user-initiated. */
export function pushNotes(ws: Workspace, remote: string): void {
  exportNotes(ws);
  git(ws.repo.root, ['push', remote, `${NOTES_GLOB}:${NOTES_GLOB}`]);
}

/** Fetch remote notes into a staging namespace, merge with cat_sort_uniq, then import. */
export function pullNotes(ws: Workspace, remote: string): { added: number } {
  git(ws.repo.root, ['fetch', remote, `+${NOTES_GLOB}:refs/notes/reviewal-remote/${remote}/*`]);
  for (const ref of [EVENTS_REF, BLAME_REF]) {
    const remoteRef = ref.replace('refs/notes/reviewal/', `refs/notes/reviewal-remote/${remote}/`);
    if (tryGit(ws.repo.root, ['rev-parse', '--verify', remoteRef]) === null) continue;
    git(ws.repo.root, ['notes', `--ref=${ref}`, 'merge', '-q', '-s', 'cat_sort_uniq', remoteRef]);
  }
  return importNotes(ws);
}
