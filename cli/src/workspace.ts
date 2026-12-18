/**
 * The operations layer shared by the CLI, MCP server, viewer and LSP.
 * Everything that writes goes through here so redaction and validation happen in one place.
 */
import { makeAnchor, resolveAnchor, type Resolved } from './anchor.ts';
import { configGet, headSha, openRepo, readAt, readManyAt, repoPath, revParse, type Repo } from './git.ts';
import { redact } from './redact.ts';
import { SEVERITIES, WORKTREE, type Actor, type Anchor, type RevRange, type Severity, type Side } from './schema.ts';
import { reduce, findByPrefix, type Annotation, type Highlight, type State, type Walkthrough } from './state.ts';
import { EventStore, makeEvent, newId } from './store.ts';

export class UsageError extends Error {}

export interface AnchorInput {
  path: string;
  startLine: number;
  endLine?: number;
  startCol?: number;
  endCol?: number;
  side?: Side;
  /** Revision the line numbers refer to. Defaults: new side → range.to or WORKTREE; old side → range.from or HEAD. */
  rev?: string;
  range?: { from: string; to: string };
}

export interface Located<T> {
  item: T;
  /** Where the anchor is in the requested target, or null when orphaned/outdated. */
  at: Resolved | null;
}

/** Determine the acting identity from explicit input, environment, or git config. */
export function resolveActor(repo: Repo, explicit?: Partial<Actor>): Actor {
  const env = process.env;
  const agent = explicit?.name ?? env.REVIEWAL_AGENT;
  if (explicit?.kind === 'human' || (!agent && explicit?.kind !== 'agent')) {
    return { kind: 'human', name: explicit?.name ?? configGet(repo, 'user.name') ?? env.USER ?? 'unknown' };
  }
  const a: Actor = { kind: explicit?.kind ?? 'agent', name: agent ?? 'agent' };
  const session = explicit?.session ?? env.REVIEWAL_SESSION;
  const model = explicit?.model ?? env.REVIEWAL_MODEL;
  if (session) a.session = session;
  if (model) a.model = model;
  return a;
}

export class Workspace {
  readonly repo: Repo;
  readonly store: EventStore;
  actor: Actor;

  constructor(repo: Repo, actor?: Partial<Actor>) {
    this.repo = repo;
    this.store = new EventStore(repo);
    this.actor = resolveActor(repo, actor);
  }

  static open(cwd?: string, actor?: Partial<Actor>): Workspace {
    return new Workspace(openRepo(cwd), actor);
  }

  state(): State {
    return reduce(this.store.read().events);
  }

  /** Normalize a revision argument to a full sha (or WORKTREE). */
  rev(rev: string): string {
    try {
      return revParse(this.repo, rev);
    } catch (err) {
      throw new UsageError(`unknown revision "${rev}": ${(err as Error).message}`);
    }
  }

  range(r?: { from: string; to: string }): RevRange | undefined {
    return r ? { from: this.rev(r.from), to: this.rev(r.to) } : undefined;
  }

  buildAnchor(i: AnchorInput): Anchor {
    const side: Side = i.side ?? 'new';
    const range = this.range(i.range);
    let rev: string;
    if (i.rev) rev = this.rev(i.rev);
    else if (side === 'new') rev = range?.to ?? WORKTREE;
    else rev = range?.from ?? headSha(this.repo) ?? (() => { throw new UsageError('old side needs a revision'); })();
    const path = repoPath(this.repo, i.path);
    const text = readAt(this.repo, rev, path);
    if (text === null) throw new UsageError(`${path} does not exist at ${rev === WORKTREE ? 'the working tree' : rev.slice(0, 8)}`);
    try {
      const input: Parameters<typeof makeAnchor>[0] = { path, side, rev, startLine: i.startLine, fileText: text };
      if (i.endLine !== undefined) input.endLine = i.endLine;
      if (i.startCol !== undefined) input.startCol = i.startCol;
      if (i.endCol !== undefined) input.endCol = i.endCol;
      return makeAnchor(input);
    } catch (err) {
      throw new UsageError(`${path}: ${(err as Error).message}`);
    }
  }

  addAnnotation(i: AnchorInput & { body: string; severity?: Severity; origin?: string; anchor?: Anchor }): Annotation {
    const severity = i.severity ?? 'info';
    if (!SEVERITIES.includes(severity)) throw new UsageError(`severity must be one of ${SEVERITIES.join(', ')}`);
    if (!i.body.trim()) throw new UsageError('annotation body is empty');
    const anchor = i.anchor ?? this.buildAnchor(i);
    const annotationId = newId('a');
    const payload: Parameters<typeof makeEvent<'annotation.add'>>[2] = { annotationId, anchor, body: redact(i.body), severity };
    const range = this.range(i.range);
    if (range) payload.range = range;
    if (i.origin) payload.origin = i.origin;
    this.store.append([makeEvent('annotation.add', this.actor, payload)]);
    return this.getAnnotation(annotationId);
  }

  getAnnotation(idOrPrefix: string): Annotation {
    const a = findByPrefix(this.state().annotations, idOrPrefix);
    if (!a) throw new UsageError(`no annotation ${idOrPrefix}`);
    return a;
  }

  reply(idOrPrefix: string, body: string, origin?: string): Annotation {
    if (!body.trim()) throw new UsageError('reply is empty');
    const a = this.getAnnotation(idOrPrefix);
    const payload: { annotationId: string; body: string; origin?: string } = { annotationId: a.id, body: redact(body) };
    if (origin) payload.origin = origin;
    this.store.append([makeEvent('annotation.reply', this.actor, payload)]);
    return this.getAnnotation(a.id);
  }

  resolve(idOrPrefix: string, note?: string): Annotation {
    const a = this.getAnnotation(idOrPrefix);
    const payload: { annotationId: string; note?: string } = { annotationId: a.id };
    if (note) payload.note = redact(note);
    this.store.append([makeEvent('annotation.resolve', this.actor, payload)]);
    return this.getAnnotation(a.id);
  }

  reopen(idOrPrefix: string): Annotation {
    const a = this.getAnnotation(idOrPrefix);
    this.store.append([makeEvent('annotation.reopen', this.actor, { annotationId: a.id })]);
    return this.getAnnotation(a.id);
  }

  addHighlight(i: AnchorInput & { label?: string; group?: string }): Highlight {
    const anchor = this.buildAnchor(i);
    const highlightId = newId('h');
    const payload: { highlightId: string; anchor: Anchor; label?: string; group?: string } = { highlightId, anchor };
    if (i.label) payload.label = redact(i.label);
    if (i.group) payload.group = i.group;
    this.store.append([makeEvent('highlight.add', this.actor, payload)]);
    return this.state().highlights.get(highlightId)!;
  }

  clearHighlights(opts: { ids?: string[]; group?: string } = {}): number {
    const before = this.state().highlights;
    const payload: { highlightIds?: string[]; group?: string } = {};
    if (opts.ids?.length) payload.highlightIds = opts.ids.map((p) => findByPrefix(before, p)?.id ?? p);
    if (opts.group) payload.group = opts.group;
    this.store.append([makeEvent('highlight.clear', this.actor, payload)]);
    return before.size - this.state().highlights.size;
  }

  createWalkthrough(i: { title: string; from: string; to: string; paths?: string[] }): Walkthrough {
    const walkthroughId = newId('w');
    const payload: { walkthroughId: string; title: string; range: RevRange; paths?: string[] } = {
      walkthroughId, title: redact(i.title), range: { from: this.rev(i.from), to: this.rev(i.to) },
    };
    if (i.paths?.length) payload.paths = i.paths.map((p) => repoPath(this.repo, p));
    this.store.append([makeEvent('walkthrough.create', this.actor, payload)]);
    return this.state().walkthroughs.get(walkthroughId)!;
  }

  getWalkthrough(idOrPrefix: string): Walkthrough {
    const w = findByPrefix(this.state().walkthroughs, idOrPrefix);
    if (!w) throw new UsageError(`no walkthrough ${idOrPrefix}`);
    return w;
  }

  addStep(walkthroughId: string, i: Omit<AnchorInput, 'range'> & { body: string }): Walkthrough {
    const w = this.getWalkthrough(walkthroughId);
    const anchor = this.buildAnchor({ ...i, range: w.range });
    this.store.append([makeEvent('walkthrough.step', this.actor, {
      walkthroughId: w.id, stepId: newId('s'), anchor, body: redact(i.body),
    })]);
    return this.getWalkthrough(w.id);
  }

  /**
   * Locate anchored items in a target revision (default: the revision each anchor was made against,
   * except WORKTREE anchors which are always re-located in the current working tree).
   */
  locate<T extends { anchor: Anchor }>(items: T[], target?: string): Located<T>[] {
    const targetRev = target === undefined ? undefined : this.rev(target);
    const texts = readManyAt(this.repo, items.map((i) => ({ rev: targetRev ?? i.anchor.rev, path: i.anchor.path })));
    return items.map((item) => {
      const text = texts.get(`${targetRev ?? item.anchor.rev}\0${item.anchor.path}`) ?? null;
      return { item, at: text === null ? null : resolveAnchor(item.anchor, text) };
    });
  }

  listAnnotations(f: { path?: string; status?: 'open' | 'resolved' | 'all'; target?: string } = {}): Located<Annotation>[] {
    const status = f.status ?? 'open';
    if (!['open', 'resolved', 'all'].includes(status)) throw new UsageError('status must be one of open, resolved, all');
    const path = f.path ? repoPath(this.repo, f.path) : undefined;
    const items = [...this.state().annotations.values()]
      .filter((a) => status === 'all' || a.status === status)
      .filter((a) => !path || a.anchor.path === path);
    return this.locate(items, f.target);
  }
}
