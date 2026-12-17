/** Materialized view of the event log. Pure: (events) -> state. */
import type { Actor, Anchor, LdEvent, RevRange, Severity } from './schema.ts';

export interface Reply {
  id: string;
  ts: string;
  actor: Actor;
  body: string;
  origin?: string;
}

export interface Annotation {
  id: string;
  createdAt: string;
  actor: Actor;
  anchor: Anchor;
  range?: RevRange;
  body: string;
  severity: Severity;
  status: 'open' | 'resolved';
  resolvedBy?: Actor;
  replies: Reply[];
  origin?: string;
}

export interface Highlight {
  id: string;
  createdAt: string;
  actor: Actor;
  anchor: Anchor;
  label?: string;
  group?: string;
}

export interface WalkthroughStepState {
  id: string;
  n: number;
  anchor: Anchor;
  body: string;
  actor: Actor;
}

export interface Walkthrough {
  id: string;
  title: string;
  range: RevRange;
  paths?: string[];
  actor: Actor;
  createdAt: string;
  steps: WalkthroughStepState[];
}

export interface State {
  annotations: Map<string, Annotation>;
  highlights: Map<string, Highlight>;
  walkthroughs: Map<string, Walkthrough>;
  /** Origins already imported (for idempotent imports). */
  origins: Set<string>;
}

export function reduce(events: LdEvent[]): State {
  const s: State = { annotations: new Map(), highlights: new Map(), walkthroughs: new Map(), origins: new Set() };
  // Stable order: timestamp, then id (ids are time-sortable and unique).
  const sorted = [...events].sort((a, b) => (a.ts < b.ts ? -1 : a.ts > b.ts ? 1 : a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
  for (const e of sorted) apply(s, e);
  return s;
}

function apply(s: State, e: LdEvent): void {
  switch (e.type) {
    case 'annotation.add': {
      const p = e.payload;
      if (s.annotations.has(p.annotationId)) return;
      const a: Annotation = {
        id: p.annotationId, createdAt: e.ts, actor: e.actor, anchor: p.anchor,
        body: p.body, severity: p.severity, status: 'open', replies: [],
      };
      if (p.range) a.range = p.range;
      if (p.origin) {
        a.origin = p.origin;
        s.origins.add(p.origin);
      }
      s.annotations.set(a.id, a);
      return;
    }
    case 'annotation.reply': {
      const a = s.annotations.get(e.payload.annotationId);
      if (!a) return;
      const r: Reply = { id: e.id, ts: e.ts, actor: e.actor, body: e.payload.body };
      if (e.payload.origin) {
        r.origin = e.payload.origin;
        s.origins.add(e.payload.origin);
      }
      a.replies.push(r);
      return;
    }
    case 'annotation.resolve': {
      const a = s.annotations.get(e.payload.annotationId);
      if (!a) return;
      a.status = 'resolved';
      a.resolvedBy = e.actor;
      return;
    }
    case 'annotation.reopen': {
      const a = s.annotations.get(e.payload.annotationId);
      if (!a) return;
      a.status = 'open';
      delete a.resolvedBy;
      return;
    }
    case 'highlight.add': {
      const p = e.payload;
      const h: Highlight = { id: p.highlightId, createdAt: e.ts, actor: e.actor, anchor: p.anchor };
      if (p.label !== undefined) h.label = p.label;
      if (p.group !== undefined) h.group = p.group;
      s.highlights.set(h.id, h);
      return;
    }
    case 'highlight.clear': {
      const { highlightIds, group } = e.payload;
      for (const [id, h] of s.highlights) {
        const byId = highlightIds?.includes(id) ?? false;
        const byGroup = group !== undefined && h.group === group;
        const all = highlightIds === undefined && group === undefined;
        if (byId || byGroup || all) s.highlights.delete(id);
      }
      return;
    }
    case 'walkthrough.create': {
      const p = e.payload;
      if (s.walkthroughs.has(p.walkthroughId)) return;
      const w: Walkthrough = { id: p.walkthroughId, title: p.title, range: p.range, actor: e.actor, createdAt: e.ts, steps: [] };
      if (p.paths) w.paths = p.paths;
      s.walkthroughs.set(w.id, w);
      return;
    }
    case 'walkthrough.step': {
      const w = s.walkthroughs.get(e.payload.walkthroughId);
      if (!w) return;
      w.steps.push({ id: e.payload.stepId, n: w.steps.length + 1, anchor: e.payload.anchor, body: e.payload.body, actor: e.actor });
      return;
    }
  }
}

/** Find an annotation/highlight/walkthrough by full id or unique prefix. */
export function findByPrefix<T>(m: Map<string, T>, prefix: string): T | undefined {
  const exact = m.get(prefix);
  if (exact) return exact;
  const hits = [...m.keys()].filter((k) => k.startsWith(prefix));
  if (hits.length > 1) throw new Error(`ambiguous id prefix "${prefix}" (${hits.length} matches)`);
  return hits.length === 1 ? m.get(hits[0]!) : undefined;
}
