/** Plain-text rendering of Reviewal objects for the CLI. */
import { shortSha } from './git.ts';
import type { Actor, Anchor } from './schema.ts';
import type { Annotation, Highlight, Walkthrough } from './state.ts';
import type { Located } from './workspace.ts';
import type { Resolved } from './anchor.ts';

export function actorLabel(a: Actor): string {
  const bits = [a.name];
  if (a.model) bits.push(`(${a.model})`);
  if (a.session) bits.push(`#${a.session.slice(0, 12)}`);
  return (a.kind === 'agent' ? '🤖 ' : a.kind === 'github' ? '@' : '') + bits.join(' ');
}

export function where(anchor: Anchor, at: Resolved | null): string {
  const orig = `${anchor.path}:${anchor.startLine}${anchor.endLine !== anchor.startLine ? `-${anchor.endLine}` : ''}`;
  if (!at) return `${orig} [outdated @${shortSha(anchor.rev)}]`;
  const now = `${anchor.path}:${at.startLine}${at.endLine !== at.startLine ? `-${at.endLine}` : ''}`;
  const moved = at.method === 'exact' ? '' : ` [${at.method} ${Math.round(at.confidence * 100)}%, was ${anchor.startLine}]`;
  return `${now}${anchor.side === 'old' ? ' (old)' : ''}${moved}`;
}

export function formatAnnotation({ item: a, at }: Located<Annotation>): string {
  const head = `${a.id.slice(0, 14)}  ${a.status === 'resolved' ? '✓' : '●'} ${a.severity.padEnd(10)} ${where(a.anchor, at)}  — ${actorLabel(a.actor)}`;
  const body = indent(a.body);
  const replies = a.replies.map((r) => `    ↳ ${actorLabel(r.actor)}: ${r.body.replace(/\n/g, '\n      ')}`);
  return [head, body, ...replies].join('\n');
}

export function formatHighlight({ item: h, at }: Located<Highlight>): string {
  return `${h.id.slice(0, 14)}  ▌ ${where(h.anchor, at)}${h.label ? `  ${h.label}` : ''}${h.group ? `  [${h.group}]` : ''}  — ${actorLabel(h.actor)}`;
}

export function formatWalkthrough(w: Walkthrough, steps?: Located<Walkthrough['steps'][number]>[]): string {
  const head = `${w.id.slice(0, 14)}  ${w.title}  (${shortSha(w.range.from)}..${shortSha(w.range.to)}, ${w.steps.length} steps)  — ${actorLabel(w.actor)}`;
  if (!steps) return head;
  return [head, ...steps.map(({ item: s, at }) => `  ${String(s.n).padStart(2)}. ${where(s.anchor, at)}\n${indent(s.body, 6)}`)].join('\n');
}

function indent(text: string, n = 4): string {
  const pad = ' '.repeat(n);
  return text.split('\n').map((l) => pad + l).join('\n');
}
