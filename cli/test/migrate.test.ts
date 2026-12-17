import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { existsSync, renameSync } from 'node:fs';
import { join } from 'node:path';
import { SAMPLE, tmpRepo } from './helpers.ts';
import { runJson } from './cliutil.ts';

test('a repo reviewed under the old LocalDelta name is migrated on first use', async () => {
  const r = tmpRepo();
  r.write('src/m.ts', SAMPLE);
  r.commit('init');
  await runJson(r.dir, '--agent', 'claude-code', 'annotate', 'add', 'src/m.ts:7', '-m', 'check overflow');
  const git = (...a: string[]) => execFileSync('git', a, { cwd: r.dir, encoding: 'utf8' }).trim();
  // Recreate the pre-rename layout: store folder and notes refs under the old name.
  renameSync(join(r.dir, '.git/reviewal'), join(r.dir, '.git/localdelta'));
  git('notes', '--ref=refs/notes/localdelta/events', 'add', '-m', 'legacy', 'HEAD');

  const list = await runJson(r.dir, 'annotate', 'list');
  assert.equal(list.length, 1, 'the old note is still there');
  assert.ok(existsSync(join(r.dir, '.git/reviewal/events.jsonl')));
  assert.ok(!existsSync(join(r.dir, '.git/localdelta')));
  assert.equal(git('rev-parse', 'refs/notes/reviewal/events'), git('rev-parse', 'refs/notes/localdelta/events'));
});

test('old notes refs are migrated even when the store folder already has the new name', async () => {
  const r = tmpRepo();
  r.write('src/m.ts', SAMPLE);
  r.commit('init');
  await runJson(r.dir, '--agent', 'claude-code', 'annotate', 'add', 'src/m.ts:7', '-m', 'check overflow');
  const git = (...a: string[]) => execFileSync('git', a, { cwd: r.dir, encoding: 'utf8' }).trim();
  // As after `git fetch` of someone's old notes: the ref exists, the old folder never did.
  git('notes', '--ref=refs/notes/localdelta/events', 'add', '-m', 'legacy', 'HEAD');
  await runJson(r.dir, 'annotate', 'list');
  assert.equal(git('rev-parse', 'refs/notes/reviewal/events'), git('rev-parse', 'refs/notes/localdelta/events'));
});
