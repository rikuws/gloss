/**
 * Versioned schema for Reviewal events. Every line in the event log is one `LdEvent`.
 * Bump SCHEMA_VERSION on any incompatible change and add a migration in `migrate()`.
 */
export const SCHEMA_VERSION = 1 as const;

/** The special rev used for anchors made against uncommitted working-tree content. */
export const WORKTREE = 'WORKTREE';

export type Side = 'old' | 'new';
export type Severity = 'info' | 'suggestion' | 'warning' | 'blocker';
export const SEVERITIES: readonly Severity[] = ['info', 'suggestion', 'warning', 'blocker'];

export interface Actor {
  kind: 'agent' | 'human' | 'github';
  /** e.g. "claude-code", "copilot-cli", a git user name or a GitHub login. */
  name: string;
  /** Agent session id, when known. */
  session?: string;
  model?: string;
}

/** Content snapshot used for re-anchoring. All text is already secret-redacted. */
export interface AnchorSnapshot {
  /** The anchored lines themselves. */
  lines: string[];
  /** Up to CONTEXT lines before / after the anchored range. */
  before: string[];
  after: string[];
  /** sha256 (hex, 16 chars) of normalized before+lines+after. */
  hash: string;
}

export interface Anchor {
  path: string;
  side: Side;
  /** Commit sha the anchor was made against, or WORKTREE. */
  rev: string;
  /** 1-based inclusive line range. */
  startLine: number;
  endLine: number;
  /** Optional 1-based columns (startCol on startLine, endCol on endLine, inclusive). */
  startCol?: number;
  endCol?: number;
  snapshot: AnchorSnapshot;
}

export interface RevRange {
  from: string;
  to: string;
}

interface Base<T extends string, P> {
  v: typeof SCHEMA_VERSION;
  /** Unique, time-sortable id. */
  id: string;
  /** ISO-8601 timestamp. */
  ts: string;
  actor: Actor;
  type: T;
  payload: P;
}

export type AnnotationAdd = Base<'annotation.add', {
  annotationId: string;
  anchor: Anchor;
  range?: RevRange;
  body: string;
  severity: Severity;
  /** Optional origin key used for idempotent imports, e.g. "github:comment:123". */
  origin?: string;
}>;
export type AnnotationReply = Base<'annotation.reply', { annotationId: string; body: string; origin?: string }>;
export type AnnotationResolve = Base<'annotation.resolve', { annotationId: string; note?: string }>;
export type AnnotationReopen = Base<'annotation.reopen', { annotationId: string }>;

export type HighlightAdd = Base<'highlight.add', {
  highlightId: string;
  anchor: Anchor;
  label?: string;
  /** Free-form group; `highlight clear --group` removes a whole group. */
  group?: string;
}>;
export type HighlightClear = Base<'highlight.clear', {
  /** Clear these ids, or everything in `group`, or everything when both are absent. */
  highlightIds?: string[];
  group?: string;
}>;

export type WalkthroughCreate = Base<'walkthrough.create', {
  walkthroughId: string;
  title: string;
  range: RevRange;
  paths?: string[];
}>;
export type WalkthroughStep = Base<'walkthrough.step', {
  walkthroughId: string;
  stepId: string;
  anchor: Anchor;
  body: string;
}>;

export type LdEvent =
  | AnnotationAdd
  | AnnotationReply
  | AnnotationResolve
  | AnnotationReopen
  | HighlightAdd
  | HighlightClear
  | WalkthroughCreate
  | WalkthroughStep;

export type EventType = LdEvent['type'];
export const EVENT_TYPES: readonly EventType[] = [
  'annotation.add', 'annotation.reply', 'annotation.resolve', 'annotation.reopen',
  'highlight.add', 'highlight.clear', 'walkthrough.create', 'walkthrough.step',
];

export class SchemaError extends Error {}

function isObj(x: unknown): x is Record<string, unknown> {
  return typeof x === 'object' && x !== null && !Array.isArray(x);
}

function req(cond: unknown, msg: string): asserts cond {
  if (!cond) throw new SchemaError(msg);
}

/** A path as the log stores it: relative to the repository, `/`-separated, never climbing out. */
export function isRepoRelativePath(path: string): boolean {
  if (path === '' || path.startsWith('/') || path[1] === ':' || /[\\\0]/.test(path)) return false;
  return path.split('/').every((part) => part !== '' && part !== '.' && part !== '..');
}

/**
 * A revision as the log stores it: `WORKTREE`, a sha, or a ref expression such as `HEAD~1`.
 * Revisions are handed to git, so one may not look like an option (leading `-`), hold
 * whitespace or control characters (it is also a line of `cat-file --batch` input), or
 * contain `:` (which would turn `<rev>:<path>` into a different object name).
 */
export function isSafeRev(rev: unknown): rev is string {
  return typeof rev === 'string' && rev.length > 0 && rev.length <= 255 && !rev.startsWith('-') && !/[\s:\p{Cc}]/u.test(rev);
}

function isStrings(x: unknown): x is string[] {
  return Array.isArray(x) && x.every((item) => typeof item === 'string');
}

function isRevRange(x: unknown): boolean {
  return isObj(x) && isSafeRev(x.from) && isSafeRev(x.to);
}

/** Ids end up in URLs and on command lines: letters, digits, `_`, `-`, `.` and `:` only. */
export function isPlainId(id: unknown): id is string {
  return typeof id === 'string' && id.length <= 200 && /^[A-Za-z0-9_.:-]+$/.test(id);
}

export function validateAnchor(a: unknown): asserts a is Anchor {
  req(isObj(a), 'anchor must be an object');
  req(typeof a.path === 'string' && a.path.length > 0, 'anchor.path required');
  req(isRepoRelativePath(a.path), 'anchor.path must be a normalized repository-relative path');
  req(a.side === 'old' || a.side === 'new', 'anchor.side must be old|new');
  req(isSafeRev(a.rev), 'anchor.rev must be a plain revision');
  req(Number.isInteger(a.startLine) && (a.startLine as number) >= 1, 'anchor.startLine must be >= 1');
  req(Number.isInteger(a.endLine) && (a.endLine as number) >= (a.startLine as number), 'anchor.endLine must be >= startLine');
  const s = a.snapshot;
  req(isObj(s) && isStrings(s.lines) && isStrings(s.before) && isStrings(s.after) && typeof s.hash === 'string',
    'anchor.snapshot malformed');
}

/** Parse and validate one event (e.g. a JSONL line). Unknown future versions are rejected, older ones migrated. */
export function parseEvent(raw: unknown): LdEvent {
  const e = migrate(raw);
  req(isObj(e), 'event must be an object');
  req(e.v === SCHEMA_VERSION, `unsupported schema version ${String(e.v)}`);
  req(typeof e.id === 'string' && e.id.length > 0, 'event.id required');
  req(typeof e.ts === 'string', 'event.ts required');
  req(isObj(e.actor) && typeof e.actor.name === 'string' &&
      ['agent', 'human', 'github'].includes(e.actor.kind as string), 'event.actor malformed');
  req(EVENT_TYPES.includes(e.type as EventType), `unknown event type ${String(e.type)}`);
  const p = e.payload;
  req(isObj(p), 'event.payload required');
  switch (e.type) {
    case 'annotation.add':
      req(isPlainId(p.annotationId), 'annotationId has characters outside [A-Za-z0-9_.:-]');
      validateAnchor(p.anchor);
      req(typeof p.body === 'string', 'body required');
      req(SEVERITIES.includes(p.severity as Severity), 'severity invalid');
      req(p.range === undefined || isRevRange(p.range), 'annotation.range must hold plain revisions');
      break;
    case 'annotation.reply':
      req(isPlainId(p.annotationId) && typeof p.body === 'string', 'reply malformed');
      break;
    case 'annotation.resolve':
    case 'annotation.reopen':
      req(isPlainId(p.annotationId), 'annotationId has characters outside [A-Za-z0-9_.:-]');
      break;
    case 'highlight.add':
      req(typeof p.highlightId === 'string', 'highlightId required');
      validateAnchor(p.anchor);
      break;
    case 'highlight.clear':
      break;
    case 'walkthrough.create':
      req(typeof p.walkthroughId === 'string' && typeof p.title === 'string', 'walkthrough malformed');
      req(isRevRange(p.range), 'walkthrough.range must hold plain revisions');
      break;
    case 'walkthrough.step':
      req(typeof p.walkthroughId === 'string' && typeof p.stepId === 'string' && typeof p.body === 'string', 'step malformed');
      validateAnchor(p.anchor);
      break;
  }
  return e as unknown as LdEvent;
}

/** Hook for upgrading older schema versions. v1 is the first version, so this is the identity. */
export function migrate(raw: unknown): unknown {
  return raw;
}
