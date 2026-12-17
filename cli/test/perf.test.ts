/**
 * Performance budgets. These fail the build on regressions.
 * Set LD_PERF_FACTOR (e.g. 3) on slow CI machines to scale every budget.
 */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { appendFileSync, mkdirSync } from 'node:fs';
import { join } from 'node:path';
import { performance } from 'node:perf_hooks';
import { fileURLToPath } from 'node:url';
import { makeAnchor, resolveAnchor } from '../src/anchor.ts';
import { notesForDocument } from '../src/lsp.ts';
import { reduce } from '../src/state.ts';
import { makeEvent, newId } from '../src/store.ts';
import { buildReview } from '../src/viewer/server.ts';
import { Workspace } from '../src/workspace.ts';
import { tmpRepo } from './helpers.ts';

const FACTOR = Number(process.env.LD_PERF_FACTOR ?? 1);
const CLI = fileURLToPath(new URL('../src/cli.ts', import.meta.url));

/** Median of `runs` timings, after one warm-up. */
function time(fn: () => void, runs = 5): number {
  fn();
  const ts: number[] = [];
  for (let i = 0; i < runs; i++) {
    const t = performance.now();
    fn();
    ts.push(performance.now() - t);
  }
  return ts.sort((a, b) => a - b)[Math.floor(runs / 2)]!;
}

function budget(name: string, ms: number, limit: number) {
  const max = limit * FACTOR;
  console.log(`  ${name}: ${ms.toFixed(1)} ms (budget ${max} ms)`);
  assert.ok(ms <= max, `${name} took ${ms.toFixed(1)} ms, budget ${max} ms`);
}

const LINES = Array.from({ length: 5000 }, (_, i) => `  const value${i} = compute(${i}, "item-${i % 97}") + offset * ${i % 13};`);
const TEXT = LINES.join('\n') + '\n';
const anchorAt = (i: number) => makeAnchor({ path: 'big.ts', side: 'new', rev: 'WORKTREE', startLine: 1 + (i * 5) % 4990, endLine: 3 + (i * 5) % 4990, fileText: TEXT });
const ANCHORS = Array.from({ length: 1000 }, (_, i) => anchorAt(i));

test('re-anchoring budgets (5,000-line file)', () => {
  budget('1,000 anchors, unchanged file', time(() => { for (const a of ANCHORS) resolveAnchor(a, TEXT); }), 50);
  const shifted = '// header\n'.repeat(7) + TEXT;
  budget('1,000 anchors, shifted (rebase-like)', time(() => { for (const a of ANCHORS) resolveAnchor(a, shifted); }), 150);
  const edited = '// x\n' + LINES.map((l, i) => (i % 5 === 1 ? l.replace('compute', 'computeV2') : l)).join('\n');
  budget('100 anchors, fuzzy (every anchored line edited)', time(() => { for (const a of ANCHORS.slice(0, 100)) resolveAnchor(a, edited); }, 3), 400);
});

test('LSP: diagnostics for a 5,000-line buffer with 200 notes within one keystroke budget', () => {
  const r = tmpRepo();
  const events = ANCHORS.slice(0, 200).map((anchor, i) => makeEvent('annotation.add', { kind: 'agent', name: 'bench' },
    { annotationId: newId('a'), anchor, body: `note ${i}`, severity: 'info' }));
  const state = reduce(events);
  const edited = '// typing\n' + TEXT;
  let n = 0;
  budget('notesForDocument after an edit', time(() => { n = notesForDocument(state, 'big.ts', edited).length; }), 20);
  assert.equal(n, 200);
  void r;
});

test('LSP: agent-blame inlay hints for a 5,000-line buffer', async () => {
  const { blameFile } = await import('../src/blame.ts');
  const { blameHints } = await import('../src/lsp.ts');
  const r = tmpRepo();
  r.write('big.ts', TEXT);
  r.commit('big');
  const ws = Workspace.open(r.dir, { kind: 'agent', name: 'bench' });
  const edited = '// typing\n' + TEXT;
  budget('git blame --contents + hints (cold, uncached)', time(() => { blameHints(blameFile(ws, 'big.ts', edited)); }, 3), 250);
});

test('event log: read + reduce 10,000 events', () => {
  const r = tmpRepo();
  r.write('big.ts', TEXT);
  r.commit('big');
  const ws = Workspace.open(r.dir, { kind: 'agent', name: 'bench' });
  mkdirSync(join(r.dir, '.git/reviewal'), { recursive: true });
  const lines: string[] = [];
  for (let i = 0; i < 10_000; i++) {
    const anchor = ANCHORS[i % ANCHORS.length]!;
    lines.push(JSON.stringify(makeEvent('annotation.add', ws.actor, { annotationId: newId('a'), anchor, body: `n${i}`, severity: 'info' })));
  }
  appendFileSync(join(r.dir, '.git/reviewal/events.jsonl'), lines.join('\n') + '\n');
  budget('read + reduce 10k events', time(() => { ws.state(); }, 3), 150);
  // CLI cold start end-to-end (node startup + TS strip + git rev-parse + read 10k events), JSON output of 10k items.
  const t = performance.now();
  const out = spawnSync(process.execPath, [CLI, '-C', r.dir, 'annotate', 'add', 'big.ts:10', '-m', 'x'], { encoding: 'utf8' });
  budget('CLI `annotate add` with a 10k-event log (cold process)', performance.now() - t, 600);
  assert.equal(out.status, 0, out.stderr);
});

test('viewer: /api/review payload for a 200-file change', () => {
  const r = tmpRepo();
  for (let f = 0; f < 200; f++) r.write(`src/f${f}.ts`, LINES.slice(0, 200).join('\n') + '\n');
  const c1 = r.commit('base');
  for (let f = 0; f < 200; f++) r.write(`src/f${f}.ts`, LINES.slice(0, 200).map((l, i) => (i % 20 === 0 ? l + ' // changed' : l)).join('\n') + '\n');
  const c2 = r.commit('change');
  const ws = Workspace.open(r.dir);
  for (let f = 0; f < 50; f++) ws.addAnnotation({ path: `src/f${f}.ts`, startLine: 21, rev: c2, body: 'note' });
  let files = 0;
  budget('buildReview (200 files, 50 notes)', time(() => { files = buildReview(ws, { from: c1, to: c2, paths: [] }).files.length; }, 3), 300);
  assert.equal(files, 200);
});
