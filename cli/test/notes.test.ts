import { test } from 'node:test';
import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { SAMPLE, tmpRepo } from './helpers.ts';
import { runJson, run } from './cliutil.ts';

test('notes push/pull shares the event log and blame via a plain git remote (cat_sort_uniq merge)', async () => {
  const bare = mkdtempSync(join(tmpdir(), 'ld-remote-'));
  // The branch pushed below is main, whatever this machine's init.defaultBranch says.
  execFileSync('git', ['init', '-q', '--bare', '-b', 'main', bare]);
  const a = tmpRepo();
  a.write('m.ts', SAMPLE);
  a.commit('init');
  a.git('remote', 'add', 'origin', bare);
  a.git('push', '-q', 'origin', 'main');
  const note = await runJson(a.dir, '--agent', 'claude-code', 'annotate', 'add', 'm.ts:3', '--rev', 'HEAD', '-m', 'from A');
  await runJson(a.dir, '--agent', 'claude-code', 'blame', 'record', '--commit', 'HEAD');

  const bDir = mkdtempSync(join(tmpdir(), 'ld-clone-'));
  execFileSync('git', ['clone', '-q', bare, bDir]);
  // B writes its own note first so the pull has to merge, not fast-forward.
  await runJson(bDir, 'annotate', 'add', 'm.ts:7', '--rev', 'HEAD', '-m', 'from B');
  await run(bDir, 'notes', 'export');

  assert.equal((await run(a.dir, 'notes', 'push', 'origin')).code, 0);
  const pulled = await runJson(bDir, 'notes', 'pull', 'origin');
  assert.equal(pulled.added, 1, 'exactly the one event A wrote');
  const list = await runJson(bDir, 'annotate', 'list');
  assert.deepEqual(list.map((x: any) => x.item.body).sort(), ['from A', 'from B']);
  assert.ok(list.some((x: any) => x.item.id === note.id));
  assert.equal((await runJson(bDir, 'blame', 'm.ts'))[2].agent.agent, 'claude-code');

  // Importing twice is idempotent.
  assert.equal((await runJson(bDir, 'notes', 'import')).added, 0);
});
