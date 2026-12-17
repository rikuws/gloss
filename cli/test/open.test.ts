import { test } from 'node:test';
import assert from 'node:assert/strict';
import { chmodSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { SAMPLE, tmpRepo } from './helpers.ts';
import { run, runJson } from './cliutil.ts';
import { withEnv } from './ghstub.ts';

test('reviewal open: repo folder + first walkthrough step; explicit path:line; missing IDE is a clear error', async () => {
  const r = tmpRepo();
  r.write('m.ts', SAMPLE);
  const c1 = r.commit('init');
  r.write('m.ts', SAMPLE + 'export const z = 1;\n');
  const w = await runJson(r.dir, '--agent', 'a', 'walkthrough', 'create', c1, '--title', 't');
  await runJson(r.dir, '--agent', 'a', 'walkthrough', 'step', w.id, 'm.ts:7-9', '-m', 'sub');
  const fakeIde = join(mkdtempSync(join(tmpdir(), 'ld-ide-')), 'reviewal');
  writeFileSync(fakeIde, '#!/bin/sh\nexit 0\n');
  chmodSync(fakeIde, 0o755);
  await withEnv({ REVIEWAL_IDE: fakeIde }, async () => {
    const d = await runJson(r.dir, 'open', '--dry-run');
    assert.deepEqual(d.args, [r.dir, `${r.dir}/m.ts:7`]);
    const e = await runJson(r.dir, 'open', 'm.ts:10', '--dry-run');
    assert.deepEqual(e.args, [r.dir, `${r.dir}/m.ts:10`]);
    const live = await runJson(r.dir, 'open', 'm.ts:10');
    assert.equal(live.opened, true);
  });
  await withEnv({ REVIEWAL_IDE: '/nonexistent/ide' }, async () => {
    const res = await run(r.dir, 'open');
    assert.equal(res.code, 2);
    assert.match(res.err, /Reviewal not found/);
  });
});

test('reviewal open lands on the line where a committed step is now', async () => {
  const r = tmpRepo();
  r.write('m.ts', SAMPLE);
  const c1 = r.commit('init');
  r.write('m.ts', SAMPLE + 'export const z = 1;\n');
  const c2 = r.commit('z');
  const w = await runJson(r.dir, '--agent', 'a', 'walkthrough', 'create', c1, c2, '--title', 't');
  await runJson(r.dir, '--agent', 'a', 'walkthrough', 'step', w.id, 'm.ts:10', '-m', 'z');
  // Work goes on after the commit the walkthrough is about.
  r.write('m.ts', '// header\n// more\n' + SAMPLE + 'export const z = 1;\n');
  await withEnv({ REVIEWAL_IDE: process.execPath }, async () => {
    const d = await runJson(r.dir, 'open', '--dry-run');
    assert.deepEqual(d.args, [r.dir, `${r.dir}/m.ts:12`]);
  });
});
