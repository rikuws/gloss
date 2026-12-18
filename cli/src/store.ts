/**
 * Append-only event log at `<git-common-dir>/gloss/events.jsonl`.
 * One JSON event per line; never rewritten, only appended (imports dedupe by event id).
 */
import { randomBytes } from 'node:crypto';
import {
  closeSync, existsSync, fstatSync, fsyncSync, ftruncateSync, lstatSync, mkdirSync, openSync, readFileSync, readSync,
  renameSync, statSync, unlinkSync, writeSync,
} from 'node:fs';
import { join } from 'node:path';
import { tryGit, type Repo } from './git.ts';
import { parseEvent, SCHEMA_VERSION, type Actor, type LdEvent } from './schema.ts';

export function storeDir(repo: Repo): string {
  const dir = join(repo.commonDir, 'gloss');
  migrateLegacyStore(repo, dir);
  return dir;
}

/** Earlier names, newest first: Reviewal until 2026-12-18, LocalDelta until 2026-12-11. */
const LEGACY_NAMES = ['reviewal', 'localdelta'];

/**
 * A repo reviewed under an earlier name keeps its notes in `<git-common-dir>/<old name>` and
 * `refs/notes/<old name>/*`: move them over (checked on every open; it costs a few `stat`
 * calls). Where two old names are present, the newer one wins. The Rust store in the app does
 * the same, so whichever runs first migrates. The folder and the refs are handled separately:
 * either can already be done (or, for fetched notes, never have existed).
 */
function migrateLegacyStore(repo: Repo, dir: string): void {
  const packed = packedRefs(repo);
  for (const legacyName of LEGACY_NAMES) {
    const legacy = join(repo.commonDir, legacyName);
    if (!existsSync(dir) && existsSync(legacy)) {
      try {
        renameSync(legacy, dir);
      } catch (err) {
        // Another process may have moved it first; otherwise carry on with an empty store.
        if (!existsSync(dir)) process.stderr.write(`gloss: could not move ${legacy} to ${dir}: ${(err as Error).message}\n`);
      }
    }
    const hasOldRefs = existsSync(join(repo.commonDir, 'refs/notes', legacyName)) || packed.includes(`refs/notes/${legacyName}/`);
    if (!hasOldRefs) continue;
    for (const name of ['events', 'blame']) {
      const old = tryGit(repo.root, ['rev-parse', '--verify', '--quiet', `refs/notes/${legacyName}/${name}`])?.trim();
      if (old && !tryGit(repo.root, ['rev-parse', '--verify', '--quiet', `refs/notes/gloss/${name}`])?.trim()) {
        // The zero old value makes git refuse if the ref appeared in the meantime.
        tryGit(repo.root, ['update-ref', `refs/notes/gloss/${name}`, old, '0'.repeat(old.length)]);
      }
    }
  }
}

function packedRefs(repo: Repo): string {
  try {
    return readFileSync(join(repo.commonDir, 'packed-refs'), 'utf8');
  } catch {
    return '';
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

  /** Append events atomically w.r.t. other Gloss writers (lock file + single write). */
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
 * Remove a lock whose writer died. Waiters must not each unlink (or rename away) what they
 * believe is the stale lock: the second would take the fresh lock the first had just created.
 * So breaking is itself exclusive: a waiter takes `events.lock.break` (O_EXCL), looks at the lock
 * again, and removes it only if it is still stale. While the breaker is held nobody else removes
 * a lock, so a lock seen stale inside it cannot have been replaced by a fresh one. A breaker left
 * behind by a crash is removed by age; that needs two crashes in a row to race.
 */
function breakStaleLock(lockPath: string): void {
  if (!lockIsStale(lockPath)) return;
  const breaker = `${lockPath}.break`;
  try {
    closeSync(openSync(breaker, 'wx'));
  } catch {
    if (lockIsStale(breaker)) try { unlinkSync(breaker); } catch { /* ignore */ }
    return;
  }
  try {
    if (lockIsStale(lockPath)) unlinkSync(lockPath);
  } catch { /* ignore */ } finally {
    try { unlinkSync(breaker); } catch { /* ignore */ }
  }
}

function withLock<T>(lockPath: string, fn: () => T): T {
  const deadline = Date.now() + 5000;
  // The lock holds its owner's token, so a writer only ever removes its own lock.
  const token = `${process.pid}-${randomBytes(8).toString('hex')}`;
  for (;;) {
    try {
      const fd = openSync(lockPath, 'wx');
      try { writeAll(fd, Buffer.from(token)); } finally { closeSync(fd); }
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
    try {
      if (readFileSync(lockPath, 'utf8') === token) unlinkSync(lockPath);
    } catch { /* ignore */ }
  }
}

/** `writeSync` may write less than it was given: keep going until every byte is out. */
function writeAll(fd: number, bytes: Buffer, position?: number): void {
  let done = 0;
  while (done < bytes.length) {
    done += writeSync(fd, bytes, done, bytes.length - done, position === undefined ? null : position + done);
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
      writeAll(fd, bytes);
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
