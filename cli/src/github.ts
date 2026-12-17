/**
 * GitHub bridge. The ONLY module that talks to a remote service, and it does so exclusively by
 * running the user's `gh` CLI (their existing auth; Reviewal never sees or stores the token).
 *
 *   import: GET  repos/{owner}/{repo}/pulls/<n>/comments   → local annotations (idempotent)
 *   export: POST repos/{owner}/{repo}/pulls/<n>/reviews    → a PENDING review. `event` is never sent,
 *           so nothing is published until the user submits the review on GitHub.
 */
import { spawnSync } from 'node:child_process';
import { lineInDiff, gitDiff, type FileDiff } from './diff.ts';
import { tryGit } from './git.ts';
import { redact } from './redact.ts';
import type { Annotation } from './state.ts';
import { UsageError, Workspace } from './workspace.ts';

export class GhError extends Error {}

/** Every GitHub call goes through here (tests stub `gh` on PATH and assert on these calls). */
export function gh(ws: Workspace, args: string[], input?: string): unknown {
  const r = spawnSync(process.env.REVIEWAL_GH ?? 'gh', args, {
    cwd: ws.repo.root, input, encoding: 'utf8', maxBuffer: 256 * 1024 * 1024,
    env: { ...process.env, GH_PROMPT_DISABLED: '1', NO_COLOR: '1', GH_NO_UPDATE_NOTIFIER: '1' },
  });
  if (r.error) throw new GhError(`could not run gh (${r.error.message}). Install GitHub CLI and run \`gh auth login\`.`);
  if (r.status !== 0) throw new GhError(`gh ${args.slice(0, 3).join(' ')} failed: ${r.stderr.trim()}`);
  return r.stdout.trim() ? JSON.parse(r.stdout) : null;
}

interface PrInfo {
  number: number;
  url: string;
  baseRefOid: string;
  headRefOid: string;
}

function prInfo(ws: Workspace, pr: string): PrInfo {
  return gh(ws, ['pr', 'view', pr, '--json', 'number,url,baseRefOid,headRefOid']) as PrInfo;
}

function requireCommit(ws: Workspace, sha: string, pr: number): void {
  if (tryGit(ws.repo.root, ['cat-file', '-e', `${sha}^{commit}`]) === null) {
    throw new UsageError(`commit ${sha.slice(0, 8)} of PR #${pr} is not in this clone; run \`git fetch origin pull/${pr}/head\` (or \`gh pr checkout ${pr}\`) first`);
  }
}

function mergeBase(ws: Workspace, base: string, head: string): string {
  return tryGit(ws.repo.root, ['merge-base', base, head])?.trim() ?? base;
}

interface GhComment {
  id: number;
  in_reply_to_id?: number;
  path: string;
  line: number | null;
  start_line: number | null;
  original_line: number | null;
  original_start_line: number | null;
  side: 'LEFT' | 'RIGHT' | null;
  commit_id: string;
  original_commit_id: string;
  subject_type?: 'line' | 'file';
  body: string;
  user: { login: string } | null;
  created_at: string;
}

export interface ImportResult {
  pr: number;
  added: number;
  replies: number;
  skipped: number;
  failed: { id: number; reason: string }[];
}

export async function importPr(ws: Workspace, pr: string): Promise<ImportResult> {
  const info = prInfo(ws, pr);
  requireCommit(ws, info.headRefOid, info.number);
  requireCommit(ws, info.baseRefOid, info.number);
  const base = mergeBase(ws, info.baseRefOid, info.headRefOid);
  const pages = gh(ws, ['api', '--paginate', '--slurp', `repos/{owner}/{repo}/pulls/${info.number}/comments`]) as GhComment[][];
  const comments = pages.flat().sort((a, b) => a.id - b.id);
  const key = (id: number) => `github:${info.url}#comment-${id}`;
  const origins = ws.state().origins;
  const res: ImportResult = { pr: info.number, added: 0, replies: 0, skipped: 0, failed: [] };
  const rootOf = new Map<number, string>(); // github id → local annotation id
  for (const a of ws.state().annotations.values()) {
    const m = a.origin?.match(/#comment-(\d+)$/);
    if (m) rootOf.set(Number(m[1]), a.id);
  }
  for (const c of comments) {
    const as = new Workspace(ws.repo, { kind: 'github', name: c.user?.login ?? 'ghost' });
    if (origins.has(key(c.id))) {
      res.skipped++;
      continue;
    }
    try {
      if (c.in_reply_to_id !== undefined) {
        const parent = rootOf.get(c.in_reply_to_id);
        if (!parent) throw new Error('parent comment not imported');
        as.reply(parent, c.body, key(c.id));
        res.replies++;
        continue;
      }
      const current = c.line !== null;
      const side = c.side === 'LEFT' ? 'old' : 'new';
      const end = (current ? c.line : c.original_line) ?? 1;
      const start = (current ? c.start_line : c.original_start_line) ?? end;
      const rev = side === 'old' ? base : current ? c.commit_id : c.original_commit_id;
      if (tryGit(ws.repo.root, ['cat-file', '-e', '--end-of-options', `${rev}^{commit}`]) === null) throw new Error(`commit ${rev.slice(0, 8)} not available locally`);
      const body = c.subject_type === 'file' || (c.line === null && c.original_line === null) ? `(file comment) ${c.body}` : c.body;
      const a = as.addAnnotation({
        path: c.path, side, rev, startLine: start, endLine: end, body, severity: 'info',
        range: { from: base, to: info.headRefOid }, origin: key(c.id),
      });
      rootOf.set(c.id, a.id);
      res.added++;
    } catch (err) {
      res.failed.push({ id: c.id, reason: (err as Error).message });
    }
  }
  return res;
}

export interface ReviewComment {
  path: string;
  body: string;
  line: number;
  side: 'LEFT' | 'RIGHT';
  start_line?: number;
  start_side?: 'LEFT' | 'RIGHT';
}

export interface ReviewPayload {
  commit_id: string;
  body: string;
  comments: ReviewComment[];
}

export interface ExportResult {
  pr: number;
  dryRun: boolean;
  payload: ReviewPayload;
  inline: string[];
  inBody: string[];
  review?: { id: number; state: string; html_url: string };
}

function signature(a: Annotation): string {
  const who = a.actor.kind === 'agent' ? `🤖 ${a.actor.name}${a.actor.model ? ` (${a.actor.model})` : ''}` : a.actor.name;
  return `\n\n<sub>${a.severity !== 'info' ? `**${a.severity}** · ` : ''}${who} · via Reviewal</sub>`;
}

function commentBody(a: Annotation): string {
  const replies = a.replies.map((r) => `\n\n> **${r.actor.name}:** ${r.body.replace(/\n/g, '\n> ')}`).join('');
  return redact(a.body + replies + signature(a));
}

/** Build the pending-review payload. Pure apart from reading git; no network. */
export function buildReviewPayload(ws: Workspace, info: PrInfo, ids: string[]): Omit<ExportResult, 'dryRun' | 'pr'> {
  const base = mergeBase(ws, info.baseRefOid, info.headRefOid);
  const st = ws.state();
  const chosen = ids.length
    ? ids.map((id) => ws.getAnnotation(id))
    : [...st.annotations.values()].filter((a) => a.status === 'open' && !a.origin?.startsWith('github:'));
  if (!chosen.length) throw new UsageError('no annotations to export (open, not imported from GitHub)');
  const files = new Map<string, FileDiff>(gitDiff(ws.repo, base, info.headRefOid, [], 3).map((f) => [f.path, f]));
  const byOld = new Map<string, FileDiff>([...files.values()].map((f) => [f.oldPath, f]));
  const comments: ReviewComment[] = [];
  const inline: string[] = [];
  const inBody: string[] = [];
  const outside: string[] = [];
  for (const side of ['new', 'old'] as const) {
    const items = chosen.filter((a) => a.anchor.side === side);
    for (const { item: a, at } of ws.locate(items, side === 'new' ? info.headRefOid : base)) {
      const f = side === 'new' ? files.get(a.anchor.path) : byOld.get(a.anchor.path);
      const ok = at && f && lineInDiff(f, side, at.startLine) && lineInDiff(f, side, at.endLine);
      if (ok) {
        const gside = side === 'new' ? 'RIGHT' : 'LEFT';
        const c: ReviewComment = { path: f.path, body: commentBody(a), line: at.endLine, side: gside };
        if (at.startLine !== at.endLine) {
          c.start_line = at.startLine;
          c.start_side = gside;
        }
        comments.push(c);
        inline.push(a.id);
      } else {
        const loc = at ? `${a.anchor.path}:${at.startLine}${at.endLine !== at.startLine ? `-${at.endLine}` : ''}` : `${a.anchor.path} (outdated)`;
        outside.push(`- \`${loc}\`: ${commentBody(a).replace(/\n/g, '\n  ')}`);
        inBody.push(a.id);
      }
    }
  }
  const body = redact(outside.length ? `Notes on lines outside this diff:\n\n${outside.join('\n')}` : '');
  return { payload: { commit_id: info.headRefOid, body, comments }, inline, inBody };
}

export async function exportPendingReview(ws: Workspace, pr: string, o: { ids: string[]; dryRun: boolean }): Promise<ExportResult> {
  const info = prInfo(ws, pr);
  requireCommit(ws, info.headRefOid, info.number);
  const built = buildReviewPayload(ws, info, o.ids);
  // Invariant: never publish. A review without `event` stays PENDING until the user submits it.
  if ('event' in built.payload) throw new Error('refusing to send a review event');
  const result: ExportResult = { pr: info.number, dryRun: o.dryRun, ...built };
  if (o.dryRun) return result;
  const review = gh(ws, ['api', '--method', 'POST', `repos/{owner}/{repo}/pulls/${info.number}/reviews`, '--input', '-'],
    JSON.stringify(built.payload)) as { id: number; state: string; html_url: string };
  if (review.state !== 'PENDING') {
    throw new GhError(`GitHub returned review state ${review.state}, expected PENDING`);
  }
  result.review = { id: review.id, state: review.state, html_url: review.html_url };
  return result;
}

export function describeExport(r: ExportResult): string {
  const head = r.dryRun ? `DRY RUN: would create a pending review on PR #${r.pr}` : `Created PENDING review on PR #${r.pr}: ${r.review?.html_url}`;
  return [
    head,
    `  ${r.inline.length} inline comment(s), ${r.inBody.length} note(s) in the review body`,
    r.dryRun ? JSON.stringify(r.payload, null, 2) : '  Nothing is visible to others until you submit the review on GitHub.',
  ].join('\n');
}
