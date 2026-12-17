import { test } from 'node:test';
import assert from 'node:assert/strict';
import { makeAnchor, resolveAnchor, lineSimilarity } from '../src/anchor.ts';
import { SAMPLE } from './helpers.ts';

const anchorSub = () => makeAnchor({ path: 'm.ts', side: 'new', rev: 'WORKTREE', startLine: 7, endLine: 9, fileText: SAMPLE });

test('resolves at the same position when unchanged', () => {
  const r = resolveAnchor(anchorSub(), SAMPLE);
  assert.deepEqual([r?.startLine, r?.endLine, r?.method, r?.confidence], [7, 9, 'exact', 1]);
});

test('follows lines moved by an insertion above (rebase-like shift)', () => {
  const moved = '// header\n// more header\n' + SAMPLE;
  const r = resolveAnchor(anchorSub(), moved);
  assert.equal(r?.startLine, 9);
  assert.equal(r?.method, 'moved');
});

test('ignores whitespace-only changes', () => {
  const reindented = SAMPLE.replace('  return a - b;', '    return a - b;   ');
  const r = resolveAnchor(anchorSub(), reindented);
  assert.equal(r?.startLine, 7);
  assert.equal(r?.method, 'exact');
});

test('fuzzy-matches lightly edited code', () => {
  const edited = '// new\n' + SAMPLE.replace('return a - b;', 'return a - b - 0;');
  const r = resolveAnchor(anchorSub(), edited);
  assert.equal(r?.startLine, 8);
  assert.equal(r?.method, 'fuzzy');
  assert.ok(r!.confidence >= 0.6 && r!.confidence < 1);
});

test('disambiguates duplicate blocks using surrounding context', () => {
  const text = ['a()', 'b()', 'dup()', 'c()', 'x', 'y', 'z', 'q()', 'dup()', 'r()'].join('\n');
  const anchor = makeAnchor({ path: 'f', side: 'new', rev: 'WORKTREE', startLine: 9, fileText: text });
  const shifted = 'top\n' + text;
  assert.equal(resolveAnchor(anchor, shifted)?.startLine, 10);
  // remove the line at the original position so the exact-position check fails, context must decide
  const reordered = ['q()', 'dup()', 'r()', 'a()', 'b()', 'dup()', 'c()'].join('\n');
  assert.equal(resolveAnchor(anchor, reordered)?.startLine, 2);
});

test('orphans an anchor whose code is gone', () => {
  const gone = SAMPLE.replace(/export function sub[\s\S]*?\n}\n/, '');
  assert.equal(resolveAnchor(anchorSub(), gone), null);
});

test('clamps columns to the new line length', () => {
  const a = makeAnchor({ path: 'f', side: 'new', rev: 'W', startLine: 4, startCol: 3, endCol: 40, fileText: SAMPLE });
  const r = resolveAnchor(a, SAMPLE);
  assert.equal(r?.startCol, 3);
  assert.equal(r?.endCol, '  return a + b;'.length + 1);
});

test('rejects out-of-range anchors', () => {
  assert.throws(() => makeAnchor({ path: 'f', side: 'new', rev: 'W', startLine: 50, fileText: SAMPLE }), RangeError);
});

test('snapshots are redacted but still re-anchor', () => {
  const text = 'a\nconst token = "ghp_' + 'A'.repeat(36) + '";\nb\n';
  const a = makeAnchor({ path: 'f', side: 'new', rev: 'W', startLine: 2, fileText: text });
  assert.ok(!JSON.stringify(a).includes('ghp_'));
  assert.equal(resolveAnchor(a, 'z\n' + text)?.startLine, 3);
});

test('lineSimilarity basics', () => {
  assert.equal(lineSimilarity('abc', 'abc'), 1);
  assert.equal(lineSimilarity('abcdef', 'uvwxyz'), 0);
});
