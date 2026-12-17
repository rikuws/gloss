/**
 * Append-only event log at `<git-common-dir>/reviewal/events.jsonl`.
 * One JSON event per line; never rewritten, only appended (imports dedupe by event id).
 */
import { randomBytes } from 'node:crypto';
import { appendFileSync, closeSync, existsSync, mkdirSync, openSync, readFileSync, renameSync, statSync, unlinkSync } from 'node:fs';
import { join } from 'node:path';
import { tryGit, type Repo } from './git.ts';
import { parseEvent, SCHEMA_VERSION, type Actor, type LdEvent } from './schema.ts';

export function storeDir(repo: Repo): string {
  const dir = join(repo.commonDir, 'reviewal');
  if (!existsSync(dir)) migrateLegacyStore(repo, dir);
  return dir;
}

/**
 * Reviewal was called LocalDelta until 2026-12-11. A repo reviewed before then keeps its notes in
 * `<git-common-dir>/localdelta` and `refs/notes/localdelta/*`: move them over once, on first use.
 * The Rust store in the IDE does the same, so whichever runs first migrates.
 */
function migrateLegacyStore(repo: Repo, dir: string): void {
  const legacy = join(repo.commonDir, 'localdelta');
  if (!existsSync(legacy)) return;
  try {
    renameSync(legacy, dir);
  } catch (err) {
    if (!existsSync(dir)) throw err; // another process migrated it first
  }
  for (const name of ['events', 'blame']) {
    const old = tryGit(repo.root, ['rev-parse', '--verify', '--quiet', `refs/notes/localdelta/${name}`])?.trim();
    if (old && !tryGit(repo.root, ['rev-parse', '--verify', '--quiet', `refs/notes/reviewal/${name}`])?.trim()) {
      tryGit(repo.root, ['update-ref', `refs/notes/reviewal/${name}`, old]);
    }
  }
}

export function eventsPath(repo: Repo): string {
  return join(storeDir(repo), 'events.jsonl');
}

let lastMs = 0;
let seq = 0;
/** Time-sortable unique id: 9 chars base36 ms + 3 chars sequence + 8 chars random. */
export function newId(prefix = ''): string {
  const now = Date.now();
  seq = now === lastMs ? seq + 1 : 0;
  lastMs = now;
  return prefix + now.toString(36).padStart(9, '0') + seq.toString(36).padStart(3, '0') + randomBytes(4).toString('hex');
}

export interface ReadResult {
  events: LdEvent[];
  /** Lines that failed to parse (e.g. a torn final line or a future schema version). */
  skipped: { line: number; error: string }[];
}

export class EventStore {
  readonly repo: Repo;

  constructor(repo: Repo) {
    this.repo = repo;
  }

  get path(): string {
    return eventsPath(this.repo);
  }

  /** mtime+size, cheap change detection for watchers. */
  version(): string {
    try {
      const s = statSync(this.path);
      return `${s.mtimeMs}:${s.size}`;
    } catch {
      return '0:0';
    }
  }

  read(): ReadResult {
    if (!existsSync(this.path)) return { events: [], skipped: [] };
    const text = readFileSync(this.path, 'utf8');
    const events: LdEvent[] = [];
    const skipped: ReadResult['skipped'] = [];
    const seen = new Set<string>();
    text.split('\n').forEach((line, i) => {
      if (!line.trim()) return;
      try {
        const e = parseEvent(JSON.parse(line));
        if (seen.has(e.id)) return;
        seen.add(e.id);
        events.push(e);
      } catch (err) {
        skipped.push({ line: i + 1, error: (err as Error).message });
      }
    });
    return { events, skipped };
  }

  /** Append events atomically w.r.t. other Reviewal writers (lock file + single write). */
  append(events: LdEvent[]): void {
    if (events.length === 0) return;
    for (const e of events) parseEvent(e); // never write something we could not read back
    mkdirSync(storeDir(this.repo), { recursive: true });
    const data = events.map((e) => JSON.stringify(e)).join('\n') + '\n';
    withLock(join(storeDir(this.repo), 'events.lock'), () => appendFileSync(this.path, data, { encoding: 'utf8', mode: 0o600 }));
  }
}

function withLock<T>(lockPath: string, fn: () => T): T {
  const deadline = Date.now() + 5000;
  for (;;) {
    try {
      closeSync(openSync(lockPath, 'wx'));
      break;
    } catch (err) {
      if ((err as NodeJS.ErrnoException).code !== 'EEXIST') throw err;
      // Break stale locks (writer crashed) after 10s.
      try {
        if (Date.now() - statSync(lockPath).mtimeMs > 10_000) unlinkSync(lockPath);
      } catch { /* raced with another process */ }
      if (Date.now() > deadline) throw new Error(`timed out waiting for ${lockPath}`);
      Atomics.wait(new Int32Array(new SharedArrayBuffer(4)), 0, 0, 10);
    }
  }
  try {
    return fn();
  } finally {
    try { unlinkSync(lockPath); } catch { /* ignore */ }
  }
}

export function makeEvent<T extends LdEvent['type']>(
  type: T,
  actor: Actor,
  payload: Extract<LdEvent, { type: T }>['payload'],
): Extract<LdEvent, { type: T }> {
  return { v: SCHEMA_VERSION, id: newId(), ts: new Date().toISOString(), actor, type, payload } as Extract<LdEvent, { type: T }>;
}
