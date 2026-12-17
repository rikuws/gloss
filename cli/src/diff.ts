/** Unified diff via local git, parsed into a typed structure for the viewer, LSP and GitHub export. */
import { git, type Repo } from './git.ts';
import { WORKTREE } from './schema.ts';

export interface DiffLine {
  kind: 'ctx' | 'add' | 'del';
  old?: number;
  new?: number;
  text: string;
}

export interface Hunk {
  oldStart: number;
  oldLines: number;
  newStart: number;
  newLines: number;
  header: string;
  lines: DiffLine[];
}

export interface FileDiff {
  path: string;
  oldPath: string;
  status: 'modified' | 'added' | 'deleted' | 'renamed';
  binary: boolean;
  hunks: Hunk[];
}

/** Run `git diff` between two revisions (to may be WORKTREE) and parse it. */
export function gitDiff(repo: Repo, from: string, to: string, paths: string[] = [], context = 3): FileDiff[] {
  // The prefixes are spelled out: `diff.noprefix` and `diff.mnemonicPrefix` in a person's git
  // config would otherwise drop or rename the a/ and b/ that the parser strips.
  const args = ['diff', '--no-color', '--no-ext-diff', '--no-textconv', '--find-renames', '--src-prefix=a/', '--dst-prefix=b/', `-U${context}`, from];
  if (to !== WORKTREE) args.push(to);
  args.push('--', ...paths);
  return parseUnifiedDiff(git(repo.root, args));
}

function unquote(p: string): string {
  if (!p.startsWith('"')) return p;
  try {
    // git C-style quoting; JSON handles the common escapes. Octal escapes are decoded as bytes.
    const bytes: number[] = [];
    const s = p.slice(1, -1);
    for (let i = 0; i < s.length; i++) {
      if (s[i] === '\\') {
        const n = s[i + 1]!;
        if (/[0-7]/.test(n)) {
          bytes.push(parseInt(s.slice(i + 1, i + 4), 8));
          i += 3;
        } else {
          const map: Record<string, string> = { n: '\n', t: '\t', '"': '"', '\\': '\\' };
          for (const b of Buffer.from(map[n] ?? n)) bytes.push(b);
          i += 1;
        }
      } else {
        for (const b of Buffer.from(s[i]!)) bytes.push(b);
      }
    }
    return Buffer.from(bytes).toString('utf8');
  } catch {
    return p;
  }
}

function stripPrefix(p: string): string {
  const u = unquote(p.trim());
  return u.replace(/^[ab]\//, '');
}

export function parseUnifiedDiff(text: string): FileDiff[] {
  const files: FileDiff[] = [];
  let cur: FileDiff | null = null;
  let hunk: Hunk | null = null;
  let oldN = 0;
  let newN = 0;
  const lines = text.split('\n');
  if (lines[lines.length - 1] === '') lines.pop();
  for (const line of lines) {
    if (line.startsWith('diff --git ')) {
      const m = line.match(/^diff --git (.+?) (b\/.+|".+")$/);
      const a = m ? stripPrefix(m[1]!) : '';
      const b = m ? stripPrefix(m[2]!) : '';
      cur = { path: b, oldPath: a, status: 'modified', binary: false, hunks: [] };
      files.push(cur);
      hunk = null;
      continue;
    }
    if (!cur) continue;
    if (!hunk || line.startsWith('@@')) {
      if (line.startsWith('new file mode')) cur.status = 'added';
      else if (line.startsWith('deleted file mode')) cur.status = 'deleted';
      else if (line.startsWith('rename from ')) { cur.oldPath = unquote(line.slice(12)); cur.status = 'renamed'; }
      else if (line.startsWith('rename to ')) { cur.path = unquote(line.slice(10)); cur.status = 'renamed'; }
      else if (line.startsWith('Binary files ')) cur.binary = true;
      else if (line.startsWith('--- ') && line !== '--- /dev/null') cur.oldPath = stripPrefix(line.slice(4));
      else if (line.startsWith('+++ ') && line !== '+++ /dev/null') cur.path = stripPrefix(line.slice(4));
      else if (line.startsWith('@@')) {
        const m = line.match(/^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@ ?(.*)$/);
        if (!m) continue;
        hunk = {
          oldStart: Number(m[1]), oldLines: m[2] === undefined ? 1 : Number(m[2]),
          newStart: Number(m[3]), newLines: m[4] === undefined ? 1 : Number(m[4]),
          header: m[5] ?? '', lines: [],
        };
        oldN = hunk.oldStart;
        newN = hunk.newStart;
        cur.hunks.push(hunk);
      }
      continue;
    }
    const c = line[0];
    if (c === ' ') hunk.lines.push({ kind: 'ctx', old: oldN++, new: newN++, text: line.slice(1) });
    else if (c === '+') hunk.lines.push({ kind: 'add', new: newN++, text: line.slice(1) });
    else if (c === '-') hunk.lines.push({ kind: 'del', old: oldN++, text: line.slice(1) });
    else if (c === '\\') continue; // "\ No newline at end of file"
    else if (line === '') hunk.lines.push({ kind: 'ctx', old: oldN++, new: newN++, text: '' });
  }
  for (const f of files) {
    if (f.status === 'added') f.oldPath = f.path;
    if (f.status === 'deleted') f.path = f.oldPath;
  }
  return files;
}

/**
 * Can `start`-`end` on `side` carry one review comment? Both ends must be commentable, and in
 * the same hunk: GitHub refuses a multi-line comment that spans two hunks, and one refused
 * comment fails the whole review.
 */
export function rangeInDiff(f: FileDiff, side: 'old' | 'new', start: number, end: number): boolean {
  const has = (h: Hunk, line: number) => h.lines.some((l) => (side === 'new' ? l.new === line : l.old === line && l.kind === 'del'));
  return f.hunks.some((h) => has(h, start) && has(h, end));
}
