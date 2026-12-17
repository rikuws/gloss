/** Thin, typed wrappers around the local `git` binary. Never touches the network. */
import { execFileSync, spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { isAbsolute, join, relative, resolve } from 'node:path';
import { WORKTREE } from './schema.ts';

export class GitError extends Error {}

export interface Repo {
  /** Absolute worktree root. */
  root: string;
  /** Absolute git common dir (shared by all worktrees). */
  commonDir: string;
}

export function git(cwd: string, args: string[], input?: string): string {
  const r = spawnSync('git', args, {
    cwd,
    input,
    encoding: 'utf8',
    maxBuffer: 256 * 1024 * 1024,
    // Make sure git never prompts or contacts a remote implicitly.
    env: { ...process.env, GIT_TERMINAL_PROMPT: '0', GIT_OPTIONAL_LOCKS: '0' },
  });
  if (r.error) throw new GitError(`git ${args[0]}: ${r.error.message}`);
  if (r.status !== 0) throw new GitError(`git ${args.join(' ')} failed: ${r.stderr.trim()}`);
  return r.stdout;
}

export function tryGit(cwd: string, args: string[], input?: string): string | null {
  try {
    return git(cwd, args, input);
  } catch {
    return null;
  }
}

export function openRepo(cwd: string = process.cwd()): Repo {
  const out = tryGit(cwd, ['rev-parse', '--show-toplevel', '--git-common-dir']);
  if (out === null) throw new GitError(`not a git repository: ${cwd}`);
  const [root, common] = out.trim().split('\n');
  return { root: root!, commonDir: resolve(cwd, common!) };
}

/** Resolve a revision to a full sha. WORKTREE passes through. */
export function revParse(repo: Repo, rev: string): string {
  if (rev === WORKTREE) return WORKTREE;
  return git(repo.root, ['rev-parse', '--verify', '--end-of-options', `${rev}^{commit}`]).trim();
}

/** Repo-relative, forward-slash path for a user-supplied path. */
export function repoPath(repo: Repo, p: string): string {
  const abs = isAbsolute(p) ? p : resolve(process.cwd(), p);
  const rel = relative(repo.root, abs);
  if (rel.startsWith('..') || isAbsolute(rel)) {
    // Already repo-relative?
    if (!isAbsolute(p) && !p.startsWith('..')) return p.split('\\').join('/');
    throw new GitError(`path outside repository: ${p}`);
  }
  return rel.split('\\').join('/');
}

/** File content at a revision (or the working tree). Returns null if the file does not exist there. */
export function readAt(repo: Repo, rev: string, path: string): string | null {
  if (rev === WORKTREE) {
    try {
      return readFileSync(join(repo.root, path), 'utf8');
    } catch {
      return null;
    }
  }
  return tryGit(repo.root, ['show', `${rev}:${path}`]);
}

/**
 * Read many (rev, path) blobs with one `git cat-file --batch` process. WORKTREE reads the file system.
 * Returns a map keyed by `${rev}\0${path}`; missing files map to null.
 */
export function readManyAt(repo: Repo, pairs: { rev: string; path: string }[]): Map<string, string | null> {
  const out = new Map<string, string | null>();
  const committed: { rev: string; path: string }[] = [];
  for (const p of pairs) {
    const k = `${p.rev}\0${p.path}`;
    if (out.has(k)) continue;
    if (p.rev === WORKTREE) out.set(k, readAt(repo, WORKTREE, p.path));
    else {
      out.set(k, null);
      committed.push(p);
    }
  }
  if (committed.length === 0) return out;
  // Paths containing newlines cannot be expressed in batch input; fall back to one-by-one for those.
  const batchable = committed.filter((p) => !p.path.includes('\n'));
  for (const p of committed) if (p.path.includes('\n')) out.set(`${p.rev}\0${p.path}`, readAt(repo, p.rev, p.path));
  const r = spawnSync('git', ['cat-file', '--batch'], {
    cwd: repo.root, input: batchable.map((p) => `${p.rev}:${p.path}`).join('\n') + '\n', maxBuffer: 1 << 30,
  });
  if (r.status !== 0) throw new GitError(`git cat-file --batch failed: ${r.stderr.toString()}`);
  const buf = r.stdout;
  let pos = 0;
  for (const p of batchable) {
    const nl = buf.indexOf(0x0a, pos);
    const header = buf.subarray(pos, nl).toString('utf8');
    pos = nl + 1;
    if (header.endsWith(' missing') || header.endsWith(' ambiguous')) continue;
    const parts = header.split(' ');
    const size = Number(parts[2]);
    if (parts[1] === 'blob') out.set(`${p.rev}\0${p.path}`, buf.subarray(pos, pos + size).toString('utf8'));
    pos += size + 1;
  }
  return out;
}

export function configGet(repo: Repo, key: string): string | null {
  const v = tryGit(repo.root, ['config', '--get', key]);
  return v === null ? null : v.trim();
}

export function headSha(repo: Repo): string | null {
  const v = tryGit(repo.root, ['rev-parse', '--verify', 'HEAD']);
  return v === null ? null : v.trim();
}

export function shortSha(sha: string): string {
  return sha === WORKTREE ? 'worktree' : sha.slice(0, 8);
}

export function remoteUrl(repo: Repo, remote = 'origin'): string | null {
  return configGet(repo, `remote.${remote}.url`);
}

export function isAncestor(repo: Repo, a: string, b: string): boolean {
  try {
    execFileSync('git', ['merge-base', '--is-ancestor', a, b], { cwd: repo.root, stdio: 'ignore' });
    return true;
  } catch {
    return false;
  }
}
