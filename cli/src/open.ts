/**
 * `reviewal open [<path>[:<line>]]`: show the current repository in Reviewal.
 *
 * Opens the repo folder plus a file at a line in its own window. If the app is already running, the
 * request is handed to it (a second launch forwards and exits). With no path, it opens the first
 * walkthrough step, else the first open note. Local process spawn only; no network.
 */
import { spawn } from 'node:child_process';
import { existsSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { repoPath } from './git.ts';
import { WORKTREE } from './schema.ts';
import { UsageError, type Workspace } from './workspace.ts';

export function findIde(): string | null {
  // An explicit REVIEWAL_IDE is the only candidate: a wrong path is an error, not a silent fallback.
  const explicit = process.env.REVIEWAL_IDE;
  if (explicit) return existsSync(explicit) ? explicit : null;
  const exe = process.platform === 'win32' ? '.exe' : '';
  const candidates = [
    // In a checkout this package lives at `cli/`; from src/ or dist/ the repo root is ../../.
    // Installed elsewhere (npm install -g), these do not exist and the app's own place is used.
    fileURLToPath(new URL(`../../target/release/reviewal${exe}`, import.meta.url)),
    fileURLToPath(new URL(`../../target/debug/reviewal${exe}`, import.meta.url)),
    '/Applications/Reviewal.app/Contents/MacOS/reviewal',
  ];
  return candidates.find((c): c is string => !!c && existsSync(c)) ?? null;
}

export interface OpenResult {
  opened: boolean;
  ide: string | null;
  target: string;
  args: string[];
}

/** Where to land when no path is given: first walkthrough step, else the first open note. */
export function defaultTarget(ws: Workspace): string | null {
  const st = ws.state();
  const w = [...st.walkthroughs.values()].reverse().find((x) => x.steps.length);
  const anchor = w?.steps[0]?.anchor ?? [...st.annotations.values()].find((a) => a.status === 'open')?.anchor;
  if (!anchor) return null;
  // The app shows the working tree: the line there, not in the commit the note was made on.
  const [loc] = ws.locate([{ anchor }], WORKTREE);
  return `${anchor.path}:${loc?.at?.startLine ?? anchor.startLine}`;
}

export function openInIde(ws: Workspace, target?: string, o: { dryRun?: boolean } = {}): OpenResult {
  const ide = findIde();
  let rel = target ?? defaultTarget(ws) ?? '';
  let suffix = '';
  // path:line, path:line:column, or a range path:10-20 (the app lands on its first line).
  const m = rel.match(/^(.*?)(:\d+(?:-\d+|:\d+)?)$/);
  if (m) {
    rel = m[1]!;
    suffix = m[2]!;
  }
  if (rel) rel = repoPath(ws.repo, rel);
  const args = [ws.repo.root];
  if (rel) args.push(join(ws.repo.root, rel) + suffix);
  const result: OpenResult = { opened: false, ide, target: rel ? rel + suffix : '(repository)', args };
  if (!ide) {
    throw new UsageError('Reviewal not found. Build it (in the repo root: cargo build -p reviewal_app) or set REVIEWAL_IDE; or use `reviewal diff open <base>` for the web viewer.');
  }
  if (o.dryRun) return result;
  // A failed launch (missing or not executable) must not crash the CLI with an unhandled event.
  const child = spawn(ide, args, { detached: true, stdio: 'ignore', cwd: ws.repo.root });
  child.on('error', (err) => process.stderr.write(`reviewal: could not start ${ide}: ${err.message}\n`));
  child.unref();
  result.opened = true;
  return result;
}
