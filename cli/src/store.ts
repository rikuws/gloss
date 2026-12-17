/**
 * Append-only event log at `<git-common-dir>/reviewal/events.jsonl`.
 * One JSON event per line; never rewritten, only appended (imports dedupe by event id).
 */
import { randomBytes } from 'node:crypto';
import {
  closeSync, existsSync, fstatSync, fsyncSync, ftruncateSync, linkSync, lstatSync, mkdirSync, openSync, readFileSync, readSync,
  renameSync, statSync, unlinkSync, writeSync,
} from 'node:fs';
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
    withLock(join(storeDir(this.repo), 'events.lock'), () => appendDurably(this.path, data));
  }
}

const LOCK_STALE_MS = 10_000;

function lockIsStale(path: string): boolean {
  try {
    // The lock file itself, not what a symlink in its place points at.
    return Date.now() - lstatSync(path).mtimeMs > LOCK_STALE_MS;
  } catch {
    return false;
  }
}

/**
 * Remove a lock whose writer died. Two waiters can both see a stale lock; if each simply
 * unlinked it, the second would delete the lock the first had just taken. So a waiter first
 * renames the lock to a name of its own (only one rename of a given file succeeds) and deletes
 * it only if what it got really is the stale one; a fresh lock caught by mistake goes back.
 */
function breakStaleLock(lockPath: string): void {
  if (!lockIsStale(lockPath)) return;
  const mine = `${lockPath}.stale-${process.pid}-${randomBytes(4).toString('hex')}`;
  try {
    renameSync(lockPath, mine);
  } catch {
    return; // someone else got there first
  }
  if (!lockIsStale(mine)) {
    try { linkSync(mine, lockPath); } catch { /* its place was taken meanwhile */ }
  }
  try { unlinkSync(mine); } catch { /* ignore */ }
}

function withLock<T>(lockPath: string, fn: () => T): T {
  const deadline = Date.now() + 5000;
  for (;;) {
    try {
      closeSync(openSync(lockPath, 'wx'));
      break;
    } catch (err) {
      if ((err as NodeJS.ErrnoException).code !== 'EEXIST') throw err;
      breakStaleLock(lockPath);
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

/**
 * Append `data` to the log. A crashed writer can leave a last line without its newline: start on
 * a fresh line so the torn one stays the only casualty, flush to disk, and leave no half-written
 * batch behind.
 */
function appendDurably(path: string, data: string): void {
  const fd = openSync(path, 'a+', 0o600);
  try {
    const size = fstatSync(fd).size;
    let bytes = Buffer.from(data, 'utf8');
    if (size > 0) {
      const last = Buffer.alloc(1);
      readSync(fd, last, 0, 1, size - 1);
      if (last[0] !== 0x0a) bytes = Buffer.concat([Buffer.from('\n'), bytes]);
    }
    try {
      writeSync(fd, bytes);
      fsyncSync(fd);
    } catch (err) {
      try { ftruncateSync(fd, size); } catch { /* ignore */ }
      throw err;
    }
  } finally {
    closeSync(fd);
  }
}

export function makeEvent<T extends LdEvent['type']>(
  type: T,
  actor: Actor,
  payload: Extract<LdEvent, { type: T }>['payload'],
): Extract<LdEvent, { type: T }> {
  return { v: SCHEMA_VERSION, id: newId(), ts: new Date().toISOString(), actor, type, payload } as Extract<LdEvent, { type: T }>;
}
