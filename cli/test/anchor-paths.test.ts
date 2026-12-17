import assert from 'node:assert/strict';
import { existsSync, mkdirSync, mkdtempSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { GitError, readAt, readManyAt, repoPath } from '../src/git.ts';
import { redactLines } from '../src/redact.ts';
import { isPlainId, isRepoRelativePath, isSafeRev, parseEvent, WORKTREE } from '../src/schema.ts';
import { makeSnapshot } from '../src/anchor.ts';
import { tmpRepo } from './helpers.ts';

test('repoPath never names a place outside the repository', () => {
  const r = tmpRepo();
  r.write('src/a.ts', 'x\n');
  const repo = { root: r.dir, commonDir: join(r.dir, '.git') };
  const sub = join(r.dir, 'src');
  assert.equal(repoPath(repo, 'src/a.ts', r.dir), 'src/a.ts');
  // From a subdirectory: as typed there, or already repo-relative.
  assert.equal(repoPath(repo, 'a.ts', sub), 'src/a.ts');
  assert.equal(repoPath(repo, 'src/a.ts', sub), 'src/a.ts');
  assert.equal(repoPath(repo, join(r.dir, 'src/a.ts'), '/'), 'src/a.ts');
  // From elsewhere (-C, the MCP repo argument): relative to the repository root.
  assert.equal(repoPath(repo, 'src/a.ts', tmpdir()), 'src/a.ts');
  assert.equal(repoPath(repo, 'src/../src/a.ts', r.dir), 'src/a.ts');
  for (const bad of ['a/../../../../etc/passwd', '../x', '/etc/passwd', 'src/../../x', '.']) {
    assert.throws(() => repoPath(repo, bad, r.dir), GitError, bad);
    assert.throws(() => repoPath(repo, bad, tmpdir()), GitError, bad);
  }
});

test('a symlink out of the repository is not followed', () => {
  const r = tmpRepo();
  const outside = mkdtempSync(join(tmpdir(), 'rv-outside-'));
  writeFileSync(join(outside, 'secret.txt'), 'top secret\n');
  mkdirSync(join(r.dir, 'src'), { recursive: true });
  symlinkSync(outside, join(r.dir, 'src/link'));
  const repo = { root: r.dir, commonDir: join(r.dir, '.git') };
  assert.throws(() => repoPath(repo, 'src/link/secret.txt', r.dir), GitError);
  assert.equal(readAt(repo, WORKTREE, 'src/link/secret.txt'), null);
  assert.equal(readAt(repo, WORKTREE, 'a/../../x'), null);
  assert.equal(readAt(repo, WORKTREE, '/etc/passwd'), null);
});

test('events with paths that climb out, or ids that are not plain, are rejected', () => {
  assert.ok(isRepoRelativePath('src/a b.ts'));
  for (const bad of ['', '/abs', '../a', 'a/../b', 'a//b', 'a/', 'a\\b', 'C:/x', 'a/./b']) assert.ok(!isRepoRelativePath(bad), bad);
  assert.ok(isPlainId('a0k3x9q2c000deadbeef'));
  for (const bad of ['', 'a b', 'a&calc', 'a|b', '%PATH%', 'a^b']) assert.ok(!isPlainId(bad), bad);
  const snapshot = { lines: ['x'], before: [], after: [], hash: 'h' };
  const anchor = (path: string) => ({ path, side: 'new', rev: 'WORKTREE', startLine: 1, endLine: 1, snapshot });
  const add = (path: string, annotationId = 'a1') => ({
    v: 1, id: 'e1', ts: 't', actor: { kind: 'agent', name: 'x' }, type: 'annotation.add',
    payload: { annotationId, anchor: anchor(path), body: 'b', severity: 'info' },
  });
  assert.ok(parseEvent(add('src/a.ts')));
  assert.throws(() => parseEvent(add('a/../../../etc/passwd')), /repository-relative/);
  assert.throws(() => parseEvent(add('src/a.ts', 'x & calc')), /annotationId/);
});

test('a private key that spans lines leaves no key material in a snapshot', () => {
  const file = ['const a = 1;', '-----BEGIN RSA PRIVATE KEY-----', 'MIIEvQIBADANBgkqhkiG9w0BAQEFAASC', 'BKcwggSjAgEAAoIBAQC7', '-----END RSA PRIVATE KEY-----', 'const b = 2;'];
  assert.deepEqual(redactLines(file), ['const a = 1;', '[REDACTED]', '[REDACTED]', '[REDACTED]', '[REDACTED]', 'const b = 2;']);
  // Anchored inside the key, where no line carries a marker of its own.
  const snap = makeSnapshot(file, 3, 4);
  assert.ok(!JSON.stringify(snap).includes('MIIE'));
  assert.ok(!JSON.stringify(snap).includes('BKcw'));
});

test('a broken link out of the repository is refused, a missing file is not', () => {
  const r = tmpRepo();
  mkdirSync(join(r.dir, 'src'), { recursive: true });
  symlinkSync('/nonexistent-rv-target/elsewhere', join(r.dir, 'src/escape'));
  const repo = { root: r.dir, commonDir: join(r.dir, '.git') };
  assert.throws(() => repoPath(repo, 'src/escape', r.dir), GitError);
  assert.throws(() => repoPath(repo, 'src/escape/new.txt', r.dir), GitError);
  assert.equal(repoPath(repo, 'src/not-yet/new.txt', r.dir), 'src/not-yet/new.txt');
});

test('a revision from the log can never be an option or a second batch line', () => {
  for (const ok of ['WORKTREE', 'HEAD', 'HEAD~1', 'main', 'origin/main', '@{u}', 'a'.repeat(40)]) assert.ok(isSafeRev(ok), ok);
  for (const bad of ['', '-x', '--output=/tmp/evil', 'a b', 'a\nb', 'a\rb', 'HEAD:x', 'a\0b', 'x'.repeat(300), 7]) assert.ok(!isSafeRev(bad), String(bad));

  const r = tmpRepo();
  r.write('a.ts', 'x\n');
  r.commit('one');
  const repo = { root: r.dir, commonDir: join(r.dir, '.git') };
  const evil = join(mkdtempSync(join(tmpdir(), 'rv-evil-')), 'out');
  assert.equal(readAt(repo, `--output=${evil}`, 'a\nb'), null);
  assert.ok(!existsSync(evil));
  const many = readManyAt(repo, [{ rev: 'HEAD\nHEAD:a.ts', path: 'a.ts' }, { rev: `--output=${evil}`, path: 'a\nb' }, { rev: 'HEAD', path: 'a.ts' }]);
  assert.equal(many.get('HEAD\0a.ts'), 'x\n');
  assert.equal(many.get('HEAD\nHEAD:a.ts\0a.ts'), null);
  assert.ok(!existsSync(evil));

  const snapshot = { lines: ['x'], before: [], after: [], hash: 'h' };
  const add = (rev: unknown, lines: unknown = ['x']) => ({
    v: 1, id: 'e1', ts: 't', actor: { kind: 'agent', name: 'x' }, type: 'annotation.add',
    payload: { annotationId: 'a1', anchor: { path: 'a.ts', side: 'new', rev, startLine: 1, endLine: 1, snapshot: { ...snapshot, lines } }, body: 'b', severity: 'info' },
  });
  assert.ok(parseEvent(add('HEAD')));
  assert.throws(() => parseEvent(add('--output=/tmp/evil')), /plain revision/);
  assert.throws(() => parseEvent(add('HEAD', [1, 2])), /snapshot malformed/);
  const walkthrough = (from: string) => ({
    v: 1, id: 'e2', ts: 't', actor: { kind: 'agent', name: 'x' }, type: 'walkthrough.create',
    payload: { walkthroughId: 'w1', title: 't', range: { from, to: 'WORKTREE' } },
  });
  assert.ok(parseEvent(walkthrough('main')));
  assert.throws(() => parseEvent(walkthrough('-n')), /plain revisions/);
});

test('redaction keeps no state between calls', () => {
  assert.deepEqual(
    redactLines(['-----BEGIN RSA PRIVATE KEY-----', 'secret', ' '.repeat(40) + '-----END RSA PRIVATE KEY-----']),
    ['[REDACTED]', '[REDACTED]', '[REDACTED]']);
  assert.deepEqual(
    redactLines(['-----BEGIN PRIVATE KEY-----AAAA-----END PRIVATE KEY-----', 'not a secret']),
    ['[REDACTED]', 'not a secret']);
});
