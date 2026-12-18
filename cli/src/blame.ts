/**
 * Agent blame: which agent session produced which lines.
 *
 * - `record --commit <rev>`: attribute the lines a commit added (vs. its first parent) to the current actor.
 * - `record` (no commit): snapshot hashes of lines the working tree adds vs. HEAD (incl. untracked files)
 *   into `<git-common-dir>/gloss/blame-pending.jsonl`. Only hashes are stored, never code.
 * - `attach [rev]` (post-commit hook): match a commit's added lines against pending hashes and write
 *   attribution to `refs/notes/gloss/blame` keyed by the commit.
 * - `blame <file>`: `git blame --porcelain` + notes lookup per (commit, original line).
 */
import { createHash } from 'node:crypto';
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { normalize, splitLines } from './anchor.ts';
import { gitDiff } from './diff.ts';
import { git, headSha, readAt, repoPath, tryGit } from './git.ts';
import { BLAME_REF, mergeNoteLines, readNote } from './notes.ts';
import { redact } from './redact.ts';
import { WORKTREE, type Actor } from './schema.ts';
import { newId, storeDir } from './store.ts';
import { UsageError, type Workspace } from './workspace.ts';

/** The tree with nothing in it, to diff a first commit against. Asked of git: its name depends on the repository's hash. */
const emptyTree = (ws: Workspace) => git(ws.repo.root, ['hash-object', '-t', 'tree', '--stdin'], '').trim();

export interface BlameEntry {
  v: 1;
  agent: string;
  kind: Actor['kind'];
  session?: string;
  model?: string;
  prompt?: string;
  ts: string;
  path: string;
  /** 1-based inclusive line ranges in the commit's version of `path`. */
  ranges: [number, number][];
}

interface PendingRecord {
  v: 1;
  id: string;
  ts: string;
  actor: Actor;
  prompt?: string;
  base: string | null;
  files: Record<string, string[]>;
}

export const lineHash = (line: string) => createHash('sha256').update(normalize(line)).digest('hex').slice(0, 16);

function toRanges(lines: number[]): [number, number][] {
  const sorted = [...new Set(lines)].sort((a, b) => a - b);
  const out: [number, number][] = [];
  for (const l of sorted) {
    const last = out[out.length - 1];
    if (last && last[1] === l - 1) last[1] = l;
    else out.push([l, l]);
  }
  return out;
}

/** Lines added by `to` relative to `from` (`to` may be WORKTREE), per path, with new line numbers. */
function addedLines(ws: Workspace, from: string, to: string, paths: string[]): Map<string, { line: number; text: string }[]> {
  const out = new Map<string, { line: number; text: string }[]>();
  for (const f of gitDiff(ws.repo, from, to, paths, 0)) {
    if (f.binary) continue;
    const added = f.hunks.flatMap((h) => h.lines.filter((l) => l.kind === 'add').map((l) => ({ line: l.new!, text: l.text })));
    if (added.length) out.set(f.path, added);
  }
  if (to === WORKTREE) {
    // Untracked files are entirely new.
    const untracked = git(ws.repo.root, ['ls-files', '--others', '--exclude-standard', '-z', '--', ...paths]).split('\0').filter(Boolean);
    for (const p of untracked) {
      const text = readAt(ws.repo, WORKTREE, p);
      if (text === null || text.includes('\0')) continue;
      out.set(p, splitLines(text).map((t, i) => ({ line: i + 1, text: t })));
    }
  }
  return out;
}

function entryFor(actor: Actor, path: string, ranges: [number, number][], prompt?: string, ts = new Date().toISOString()): BlameEntry {
  const e: BlameEntry = { v: 1, agent: actor.name, kind: actor.kind, ts, path, ranges };
  if (actor.session) e.session = actor.session;
  if (actor.model) e.model = actor.model;
  if (prompt) e.prompt = redact(prompt).slice(0, 500);
  return e;
}

export type RecordResult =
  | { mode: 'commit'; commit: string; files: number; lines: number }
  | { mode: 'pending'; id: string; files: number; lines: number };

export function record(ws: Workspace, o: { commit?: string; promptSummary?: string; paths: string[] }): RecordResult {
  const paths = o.paths.map((p) => repoPath(ws.repo, p));
  if (o.commit) {
    const commit = ws.rev(o.commit);
    const parent = tryGit(ws.repo.root, ['rev-parse', '--verify', '--end-of-options', `${commit}^`])?.trim() ?? emptyTree(ws);
    const added = addedLines(ws, parent, commit, paths);
    let lines = 0;
    const entries = [...added].map(([path, ls]) => {
      lines += ls.length;
      return JSON.stringify(entryFor(ws.actor, path, toRanges(ls.map((l) => l.line)), o.promptSummary));
    });
    if (entries.length) mergeNoteLines(ws.repo, BLAME_REF, commit, entries);
    return { mode: 'commit', commit, files: entries.length, lines };
  }
  const base = headSha(ws.repo);
  const added = addedLines(ws, base ?? emptyTree(ws), WORKTREE, paths);
  const rec: PendingRecord = { v: 1, id: newId('b'), ts: new Date().toISOString(), actor: ws.actor, base, files: {} };
  if (o.promptSummary) rec.prompt = redact(o.promptSummary).slice(0, 500);
  let lines = 0;
  for (const [p, ls] of added) {
    rec.files[p] = [...new Set(ls.map((l) => lineHash(l.text)))];
    lines += ls.length;
  }
  const pending = readPending(ws);
  pending.push(rec);
  writePending(ws, pending);
  return { mode: 'pending', id: rec.id, files: added.size, lines };
}

const pendingPath = (ws: Workspace) => join(storeDir(ws.repo), 'blame-pending.jsonl');

function readPending(ws: Workspace): PendingRecord[] {
  const p = pendingPath(ws);
  if (!existsSync(p)) return [];
  return readFileSync(p, 'utf8').split('\n').filter((l) => l.trim()).flatMap((l) => {
    try { return [JSON.parse(l) as PendingRecord]; } catch { return []; }
  });
}

function writePending(ws: Workspace, recs: PendingRecord[]): void {
  mkdirSync(storeDir(ws.repo), { recursive: true });
  writeFileSync(pendingPath(ws), recs.map((r) => JSON.stringify(r)).join('\n') + (recs.length ? '\n' : ''), { mode: 0o600 });
}

/** Attach pending agent records to `rev` by matching added-line hashes. Newest record wins. */
export function attach(ws: Workspace, rev: string): { commit: string; records: number; lines: number } {
  const commit = ws.rev(rev);
  const parent = tryGit(ws.repo.root, ['rev-parse', '--verify', '--end-of-options', `${commit}^`])?.trim() ?? emptyTree(ws);
  const pending = readPending(ws).sort((a, b) => (a.ts < b.ts ? 1 : -1));
  if (!pending.length) return { commit, records: 0, lines: 0 };
  const added = addedLines(ws, parent, commit, []);
  const hits = new Map<PendingRecord, Map<string, number[]>>();
  const used = new Map<PendingRecord, Set<string>>();
  let lines = 0;
  for (const [path, ls] of added) {
    for (const l of ls) {
      const h = lineHash(l.text);
      const rec = pending.find((r) => r.files[path]?.includes(h));
      if (!rec) continue;
      lines++;
      if (!hits.has(rec)) hits.set(rec, new Map());
      const m = hits.get(rec)!;
      if (!m.has(path)) m.set(path, []);
      m.get(path)!.push(l.line);
      if (!used.has(rec)) used.set(rec, new Set());
      used.get(rec)!.add(`${path}\0${h}`);
    }
  }
  const entries: string[] = [];
  for (const [rec, m] of hits) {
    for (const [path, ls] of m) entries.push(JSON.stringify(entryFor(rec.actor, path, toRanges(ls), rec.prompt, rec.ts)));
  }
  if (entries.length) mergeNoteLines(ws.repo, BLAME_REF, commit, entries);
  // Consume matched hashes; keep the rest for later commits.
  const remaining = pending.map((r) => {
    const u = used.get(r);
    if (!u) return r;
    const files: Record<string, string[]> = {};
    for (const [p, hs] of Object.entries(r.files)) {
      const left = hs.filter((h) => !u.has(`${p}\0${h}`));
      if (left.length) files[p] = left;
    }
    return { ...r, files };
  }).filter((r) => Object.keys(r.files).length);
  writePending(ws, remaining);
  return { commit, records: hits.size, lines };
}

export interface BlameLine {
  line: number;
  text: string;
  commit: string | null;
  origLine: number;
  origPath: string;
  agent?: BlameEntry;
  pending?: { agent: string; session?: string; model?: string; prompt?: string; ts?: string };
}

/**
 * Per-line attribution for `file`. With `contents` (e.g. an unsaved editor buffer) git blames that text
 * via `--contents -`, so line numbers match the buffer. Untracked files are all "uncommitted".
 */
export function blameFile(ws: Workspace, file: string, contents?: string): BlameLine[] {
  const path = repoPath(ws.repo, file);
  // quotePath off: a non-ASCII file name arrives as it is, and so matches the path in the notes.
  const args = ['-c', 'core.quotePath=false', 'blame', '--porcelain', ...(contents !== undefined ? ['--contents', '-'] : []), '--', path];
  const out = tryGit(ws.repo.root, args, contents);
  const result: BlameLine[] = [];
  if (out === null) {
    // Not in HEAD (new file) or no commits yet: every line is uncommitted.
    const text = contents ?? readAt(ws.repo, WORKTREE, path);
    if (text === null) throw new UsageError(`${path} does not exist in the working tree`);
    splitLines(text).forEach((t, i) => result.push({ line: i + 1, text: t, commit: null, origLine: i + 1, origPath: path }));
  }
  const filenames = new Map<string, string>();
  let cur: { sha: string; orig: number; final: number } | null = null;
  for (const l of (out ?? '').split('\n')) {
    const h = l.match(/^([0-9a-f]{40}|[0-9a-f]{64}) (\d+) (\d+)/); // SHA-1 or SHA-256
    if (h) {
      cur = { sha: h[1]!, orig: Number(h[2]), final: Number(h[3]) };
      continue;
    }
    if (!cur) continue;
    if (l.startsWith('filename ')) filenames.set(cur.sha, l.slice(9));
    else if (l.startsWith('\t')) {
      const uncommitted = /^0+$/.test(cur.sha);
      result.push({
        line: cur.final, text: l.slice(1), commit: uncommitted ? null : cur.sha, origLine: cur.orig,
        origPath: filenames.get(cur.sha) ?? path,
      });
    }
  }
  const notes = new Map<string, BlameEntry[]>();
  const entriesFor = (sha: string) => {
    if (!notes.has(sha)) {
      notes.set(sha, readNote(ws.repo, BLAME_REF, sha).flatMap((l) => {
        try { return [JSON.parse(l) as BlameEntry]; } catch { return []; }
      }));
    }
    return notes.get(sha)!;
  };
  const pending = readPending(ws).sort((a, b) => (a.ts < b.ts ? 1 : -1));
  for (const r of result) {
    if (r.commit) {
      const e = entriesFor(r.commit)
        .filter((x) => x.path === r.origPath && x.ranges.some(([s, t]) => r.origLine >= s && r.origLine <= t))
        .sort((a, b) => (a.ts < b.ts ? 1 : -1))[0];
      if (e) r.agent = e;
    } else {
      const h = lineHash(r.text);
      const rec = pending.find((p) => p.files[path]?.includes(h));
      if (rec) {
        r.pending = { agent: rec.actor.name, ts: rec.ts };
        if (rec.actor.session) r.pending.session = rec.actor.session;
        if (rec.actor.model) r.pending.model = rec.actor.model;
        if (rec.prompt) r.pending.prompt = rec.prompt;
      }
    }
  }
  return result;
}

export function formatBlame(lines: BlameLine[]): string {
  const label = (l: BlameLine) => {
    const a = l.agent ?? l.pending;
    if (!a) return '';
    const s = 'agent' in a ? a.agent : '';
    return `${s}${a.model ? ` (${a.model})` : ''}${a.session ? ` #${a.session.slice(0, 8)}` : ''}`;
  };
  const labels = lines.map(label);
  const w = Math.min(40, Math.max(4, ...labels.map((x) => x.length)));
  const nw = String(lines.length).length;
  const out: string[] = [];
  let lastPrompt: string | undefined;
  lines.forEach((l, i) => {
    const prompt = l.agent?.prompt ?? l.pending?.prompt;
    if (prompt && prompt !== lastPrompt) out.push(`${' '.repeat(9)}${' '.repeat(w)}   ↳ "${prompt}"`);
    lastPrompt = prompt;
    const sha = l.commit ? l.commit.slice(0, 8) : 'worktree';
    out.push(`${sha.padEnd(8)} ${(labels[i] || '—').padEnd(w)} ${String(l.line).padStart(nw)} │ ${l.text}`);
  });
  return out.join('\n');
}

export function describeRecord(r: RecordResult): string {
  return r.mode === 'commit'
    ? `recorded ${r.lines} line(s) in ${r.files} file(s) for ${r.commit.slice(0, 8)}`
    : `recorded ${r.lines} pending line(s) in ${r.files} file(s) (${r.id}); they attach on commit via the post-commit hook or \`gloss blame attach\``;
}

/** Install the opt-in post-commit hook and keep blame notes across rebase/amend. */
export function installHooks(ws: Workspace): string {
  const hooksDir = resolve(ws.repo.root, git(ws.repo.root, ['rev-parse', '--git-path', 'hooks']).trim());
  mkdirSync(hooksDir, { recursive: true });
  const hook = join(hooksDir, 'post-commit');
  const line = 'command -v gloss >/dev/null 2>&1 && gloss blame attach HEAD >/dev/null 2>&1 || true # gloss';
  const before = existsSync(hook) ? readFileSync(hook, 'utf8') : '#!/bin/sh\n';
  // Drop the line installed under an old name (Reviewal until 2026-12-18, LocalDelta before that).
  let text = before.split('\n').filter((l) => !l.endsWith('# localdelta') && !l.endsWith('# reviewal')).join('\n');
  let msg = `post-commit hook already present: ${hook}`;
  if (!text.includes('# gloss')) text = text.replace(/\n?$/, '\n') + line + '\n';
  if (text !== before) {
    writeFileSync(hook, text);
    chmodSync(hook, 0o755);
    msg = `installed post-commit hook: ${hook}`;
  }
  const refs = tryGit(ws.repo.root, ['config', '--get-all', 'notes.rewriteRef']) ?? '';
  if (!refs.split('\n').includes(BLAME_REF)) git(ws.repo.root, ['config', '--add', 'notes.rewriteRef', BLAME_REF]);
  return `${msg}\nnotes.rewriteRef includes ${BLAME_REF} (blame survives rebase/amend)`;
}
