import { test } from 'node:test';
import assert from 'node:assert/strict';
import { gitDiff, parseUnifiedDiff, rangeInDiff } from '../src/diff.ts';
import { openRepo } from '../src/git.ts';
import { WORKTREE } from '../src/schema.ts';
import { tmpRepo } from './helpers.ts';

function changedRepo() {
  const r = tmpRepo();
  r.write('src/a.ts', 'one\ntwo\nthree\n');
  r.write('b/inner.ts', 'x\n');
  r.write('gone.ts', 'bye\n');
  r.write('old name.ts', 'same\ncontent\nhere\n');
  const base = r.commit('base');
  r.write('src/a.ts', 'one\nTWO\nthree\nfour\n');
  r.write('b/inner.ts', 'y\n');
  r.write('ünï cödé.ts', 'new\n');
  r.git('rm', '-q', 'gone.ts');
  r.git('mv', 'old name.ts', 'new name.ts');
  const head = r.commit('change');
  return { r, base, head };
}

const summary = (files: ReturnType<typeof gitDiff>) =>
  files.map((f) => `${f.status} ${f.oldPath} -> ${f.path}`).sort();

const EXPECTED = [
  'added ünï cödé.ts -> ünï cödé.ts',
  'deleted gone.ts -> gone.ts',
  'modified b/inner.ts -> b/inner.ts',
  'modified src/a.ts -> src/a.ts',
  'renamed old name.ts -> new name.ts',
];

test('diff names every changed file: added, deleted, renamed, quoted and spaced paths', () => {
  const { r, base, head } = changedRepo();
  const files = gitDiff(openRepo(r.dir), base, head);
  assert.deepEqual(summary(files), EXPECTED);
  const a = files.find((f) => f.path === 'src/a.ts')!;
  assert.deepEqual(
    a.hunks[0]!.lines.map((l) => [l.kind, l.old ?? null, l.new ?? null, l.text]),
    [['ctx', 1, 1, 'one'], ['del', 2, null, 'two'], ['add', null, 2, 'TWO'], ['ctx', 3, 3, 'three'], ['add', null, 4, 'four']],
  );
  assert.equal(rangeInDiff(a, 'new', 1, 4), true);
  assert.equal(rangeInDiff(a, 'old', 2, 2), true);
  assert.equal(rangeInDiff(a, 'old', 1, 1), false, 'an unchanged line is commentable on the new side only');
  assert.equal(rangeInDiff(a, 'new', 4, 9), false);
});

// A person's own git config must not change what the diff says: these settings rename or drop
// the a/ and b/ prefixes that the parser strips.
for (const setting of ['diff.mnemonicPrefix', 'diff.noprefix']) {
  test(`diff paths are the same with ${setting} set`, () => {
    const { r, base, head } = changedRepo();
    r.git('config', setting, 'true');
    assert.deepEqual(summary(gitDiff(openRepo(r.dir), base, head)), EXPECTED);
    r.write('b/inner.ts', 'z\n');
    assert.deepEqual(summary(gitDiff(openRepo(r.dir), head, WORKTREE)), ['modified b/inner.ts -> b/inner.ts']);
  });
}

test('diff of a file without a final newline, and of a binary file', () => {
  const r = tmpRepo();
  r.write('t.txt', 'a\nb');
  r.write('img.bin', Buffer.from([0, 1, 2, 3]) as unknown as string);
  const base = r.commit('base');
  r.write('t.txt', 'a\nc');
  r.write('img.bin', Buffer.from([0, 9, 9, 9]) as unknown as string);
  const files = gitDiff(openRepo(r.dir), base, WORKTREE);
  const t = files.find((f) => f.path === 't.txt')!;
  assert.deepEqual(t.hunks[0]!.lines.map((l) => `${l.kind}:${l.text}`), ['ctx:a', 'del:b', 'add:c']);
  const bin = files.find((f) => f.path === 'img.bin')!;
  assert.equal(bin.binary, true);
  assert.equal(bin.hunks.length, 0);
});

test('a removed line that looks like a header stays a removed line', () => {
  const files = parseUnifiedDiff([
    'diff --git a/x.md b/x.md', '--- a/x.md', '+++ b/x.md', '@@ -1,3 +1,2 @@ title',
    ' keep', '--- a/not-a-header', '+++ b/also-not', '-@@ -9 +9 @@', '',
  ].join('\n'));
  assert.equal(files.length, 1);
  assert.equal(files[0]!.path, 'x.md');
  assert.deepEqual(files[0]!.hunks[0]!.lines.map((l) => `${l.kind}:${l.text}`),
    ['ctx:keep', 'del:-- a/not-a-header', 'add:++ b/also-not', 'del:@@ -9 +9 @@']);
});
