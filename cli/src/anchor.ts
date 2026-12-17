/**
 * Content-based anchors.
 *
 * An anchor remembers the anchored lines plus CONTEXT lines on either side (all redacted).
 * To find it again in a different version of the file we try, in order:
 *   1. same position, exact (normalized) match of the anchored lines   → confidence 1
 *   2. exact match of the anchored lines elsewhere; ties broken by context similarity,
 *      then by distance from the original position                     → confidence 0.95
 *   3. fuzzy: candidate windows (exact hits of any informative anchored/context line, plus ±40 lines
 *      around the original position) scored 0.6 × anchored-line similarity + 0.4 × context similarity,
 *      ignoring uninformative lines (blank, braces)                    → confidence = score
 * Below FUZZY_THRESHOLD the anchor is reported as orphaned (outdated).
 */
import { createHash } from 'node:crypto';
import { redact, redactLines } from './redact.ts';
import type { Anchor, AnchorSnapshot, Side } from './schema.ts';

export const CONTEXT = 3;
export const FUZZY_THRESHOLD = 0.7;

export function splitLines(text: string): string[] {
  if (text === '') return [];
  const lines = text.split(/\r?\n/);
  if (lines[lines.length - 1] === '') lines.pop();
  return lines;
}

/** Whitespace-insensitive comparison key; redacted so snapshot and live text compare equally. */
export function normalize(line: string): string {
  return redact(line).replace(/\s+/g, ' ').trim();
}

export function snapshotHash(before: string[], lines: string[], after: string[]): string {
  const h = createHash('sha256');
  for (const l of [...before, '\u0000', ...lines, '\u0000', ...after]) h.update(normalize(l) + '\n');
  return h.digest('hex').slice(0, 16);
}

export function makeSnapshot(fileLines: string[], startLine: number, endLine: number): AnchorSnapshot {
  if (startLine < 1 || endLine < startLine || endLine > fileLines.length) {
    throw new RangeError(`line range ${startLine}-${endLine} outside file (1-${fileLines.length})`);
  }
  // Redact the file as a whole first: a private key spans lines, and its inner lines carry no
  // marker of their own.
  const safe = redactLines(fileLines);
  const lines = safe.slice(startLine - 1, endLine);
  const before = safe.slice(Math.max(0, startLine - 1 - CONTEXT), startLine - 1);
  const after = safe.slice(endLine, endLine + CONTEXT);
  return { lines, before, after, hash: snapshotHash(before, lines, after) };
}

export interface MakeAnchorInput {
  path: string;
  side: Side;
  rev: string;
  startLine: number;
  endLine?: number;
  startCol?: number;
  endCol?: number;
  fileText: string;
}

export function makeAnchor(i: MakeAnchorInput): Anchor {
  const fileLines = splitLines(i.fileText);
  const endLine = i.endLine ?? i.startLine;
  const a: Anchor = {
    path: i.path,
    side: i.side,
    rev: i.rev,
    startLine: i.startLine,
    endLine,
    snapshot: makeSnapshot(fileLines, i.startLine, endLine),
  };
  if (i.startCol !== undefined) a.startCol = i.startCol;
  if (i.endCol !== undefined) a.endCol = i.endCol;
  return a;
}

export interface Resolved {
  startLine: number;
  endLine: number;
  startCol?: number;
  endCol?: number;
  confidence: number;
  method: 'exact' | 'moved' | 'fuzzy';
}

const PROFILES = new Map<string, Uint32Array>();
const PROFILES_MAX = 50_000;

/** Sorted bigram codes of a line, cached (lines repeat across anchors and windows). */
function profile(line: string): Uint32Array {
  let p = PROFILES.get(line);
  if (p) return p;
  p = new Uint32Array(Math.max(0, line.length - 1));
  for (let i = 0; i < line.length - 1; i++) p[i] = (line.charCodeAt(i) << 16) | line.charCodeAt(i + 1);
  p.sort();
  if (PROFILES.size >= PROFILES_MAX) PROFILES.clear();
  PROFILES.set(line, p);
  return p;
}

/** Similarity of two normalized lines in [0,1], via bigram (multiset) Dice coefficient. */
export function lineSimilarity(a: string, b: string): number {
  if (a === b) return 1;
  if (a.length < 2 || b.length < 2) return 0;
  const x = profile(a);
  const y = profile(b);
  let i = 0;
  let j = 0;
  let hits = 0;
  while (i < x.length && j < y.length) {
    if (x[i] === y[j]) { hits++; i++; j++; } else if (x[i]! < y[j]!) i++; else j++;
  }
  return (2 * hits) / (x.length + y.length);
}

/** Lines like "", "}", ");" carry no identity and would make unrelated code look similar. */
export function informative(normLine: string): boolean {
  return normLine.length >= 3 && /[A-Za-z0-9]/.test(normLine);
}

function seqSimilarity(want: string[], have: string[]): number {
  const idx = want.map((_, i) => i).filter((i) => informative(want[i]!));
  const use = idx.length ? idx : want.map((_, i) => i);
  if (use.length === 0) return 1;
  let s = 0;
  for (const i of use) s += lineSimilarity(want[i]!, have[i] ?? '');
  return s / use.length;
}

/** Order-insensitive similarity of informative context lines; 0.5 (neutral) when there is nothing to compare. */
function sideScore(want: string[], have: string[]): number {
  const w = want.filter(informative);
  if (w.length === 0) return 0.5;
  const h = have.filter(informative);
  let s = 0;
  for (const line of w) s += Math.max(0, ...h.map((x) => lineSimilarity(line, x)));
  return s / w.length;
}

function contextScore(snap: AnchorSnapshot, norm: string[], start: number, len: number): number {
  const before = norm.slice(Math.max(0, start - snap.before.length), start);
  const after = norm.slice(start + len, start + len + snap.after.length);
  return (sideScore(snap.before.map(normalize), before) + sideScore(snap.after.map(normalize), after)) / 2;
}

function withCols(anchor: Anchor, r: Omit<Resolved, 'startCol' | 'endCol'>, fileLines: string[]): Resolved {
  const out: Resolved = { ...r };
  if (anchor.startCol !== undefined) {
    out.startCol = Math.min(anchor.startCol, (fileLines[r.startLine - 1]?.length ?? 0) + 1);
  }
  if (anchor.endCol !== undefined) {
    out.endCol = Math.min(anchor.endCol, (fileLines[r.endLine - 1]?.length ?? 0) + 1);
  }
  return out;
}

/** A file version prepared once and reused for every anchor resolved against it. */
export interface PreparedText {
  lines: string[];
  norm: string[];
  /** normalized line → 0-based positions */
  index: Map<string, number[]>;
}

const PREPARED = new Map<string, PreparedText>();
const PREPARED_MAX = 32;

export function prepare(text: string): PreparedText {
  const hit = PREPARED.get(text);
  if (hit) {
    PREPARED.delete(text); // LRU bump
    PREPARED.set(text, hit);
    return hit;
  }
  const lines = splitLines(text);
  // Compared as the snapshot was stored: with multi-line private keys redacted whole.
  const norm = redactLines(lines).map(normalize);
  const index = new Map<string, number[]>();
  norm.forEach((l, i) => {
    const arr = index.get(l);
    if (arr) arr.push(i);
    else index.set(l, [i]);
  });
  const p = { lines, norm, index };
  PREPARED.set(text, p);
  if (PREPARED.size > PREPARED_MAX) PREPARED.delete(PREPARED.keys().next().value!);
  return p;
}

/** How far around the original position fuzzy matching always looks, even without exact line hits. */
const NEIGHBORHOOD = 40;
/** Ignore very common lines when generating fuzzy candidates. */
const MAX_HITS_PER_LINE = 200;

/** Locate `anchor` in `fileText`. Returns null when the anchor cannot be found (orphaned). */
export function resolveAnchor(anchor: Anchor, fileText: string | PreparedText): Resolved | null {
  const { lines: fileLines, norm, index } = typeof fileText === 'string' ? prepare(fileText) : fileText;
  const want = anchor.snapshot.lines.map(normalize);
  const len = want.length;
  if (len === 0 || len > norm.length) return null;
  const origStart = anchor.startLine - 1;
  const maxStart = norm.length - len;

  const matchesAt = (s: number) => {
    if (s < 0 || s > maxStart) return false;
    for (let i = 0; i < len; i++) if (norm[s + i] !== want[i]) return false;
    return true;
  };

  // 1. same position
  if (matchesAt(origStart)) {
    return withCols(anchor, { startLine: origStart + 1, endLine: origStart + len, confidence: 1, method: 'exact' }, fileLines);
  }

  // 2. exact match elsewhere (candidates from the line index)
  const candidates = (index.get(want[0]!) ?? []).filter(matchesAt);
  if (candidates.length > 0) {
    let best = candidates[0]!;
    let bestKey = -Infinity;
    for (const s of candidates) {
      const key = contextScore(anchor.snapshot, norm, s, len) * 1000 - Math.abs(s - origStart) / 1000;
      if (key > bestKey) {
        bestKey = key;
        best = s;
      }
    }
    return withCols(anchor, { startLine: best + 1, endLine: best + len, confidence: 0.95, method: 'moved' }, fileLines);
  }

  // 3. fuzzy. Candidate window starts come from exact hits of any informative anchored or context
  //    line, plus a neighbourhood of the original position; only those windows are scored.
  const starts = new Set<number>();
  const addHits = (line: string, offset: number) => {
    if (!informative(line)) return;
    const hits = index.get(line);
    if (!hits || hits.length > MAX_HITS_PER_LINE) return;
    for (const p of hits) starts.add(p - offset);
  };
  want.forEach((l, i) => addHits(l, i));
  const before = anchor.snapshot.before.map(normalize);
  before.forEach((l, j) => addHits(l, j - before.length));
  anchor.snapshot.after.map(normalize).forEach((l, m) => addHits(l, len + m));
  for (let d = -NEIGHBORHOOD; d <= NEIGHBORHOOD; d++) starts.add(origStart + d);

  let best = -1;
  let bestScore = 0;
  for (const s of starts) {
    if (s < 0 || s > maxStart) continue;
    const core = seqSimilarity(want, norm.slice(s, s + len));
    if (core < FUZZY_THRESHOLD) continue;
    const ctx = contextScore(anchor.snapshot, norm, s, len);
    const score = 0.6 * core + 0.4 * ctx - Math.min(0.02, Math.abs(s - origStart) / 50000);
    if (score > bestScore || (score === bestScore && Math.abs(s - origStart) < Math.abs(best - origStart))) {
      bestScore = score;
      best = s;
    }
  }
  if (best >= 0 && bestScore >= FUZZY_THRESHOLD) {
    return withCols(anchor, {
      startLine: best + 1, endLine: best + len,
      confidence: Math.round(bestScore * 100) / 100, method: 'fuzzy',
    }, fileLines);
  }
  return null;
}
