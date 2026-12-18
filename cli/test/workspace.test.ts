import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { SAMPLE, tmpRepo } from './helpers.ts';
import { run, runJson } from './cliutil.ts';
import { Workspace } from '../src/workspace.ts';

function setup() {
  const r = tmpRepo();
  r.write('src/m.ts', SAMPLE);
  const c1 = r.commit('init');
  return { r, c1 };
}

test('annotate add/list/reply/resolve/reopen round-trip through the event log', async () => {
  const { r } = setup();
  const a = await runJson(r.dir, '--agent', 'claude-code', '--session', 's1', '--model', 'opus',
    'annotate', 'add', 'src/m.ts:7-9', '-m', 'sub() needs overflow handling', '--severity', 'warning');
  assert.equal(a.actor.name, 'claude-code');
  assert.equal(a.anchor.rev, 'WORKTREE');
  assert.deepEqual(a.anchor.snapshot.lines[0], 'export function sub(a: number, b: number): number {');

  await runJson(r.dir, '--human', 'annotate', 'reply', a.id.slice(0, 12), '-m', 'agreed');
  const list = await runJson(r.dir, 'annotate', 'list');
  assert.equal(list.length, 1);
  assert.equal(list[0].item.replies[0].actor.name, 'Test Human');
  assert.equal(list[0].at.startLine, 7);

  await runJson(r.dir, 'annotate', 'resolve', a.id);
  assert.equal((await runJson(r.dir, 'annotate', 'list')).length, 0);
  assert.equal((await runJson(r.dir, 'annotate', 'list', '--status', 'resolved')).length, 1);
  await runJson(r.dir, 'annotate', 'reopen', a.id);
  assert.equal((await runJson(r.dir, 'annotate', 'list')).length, 1);

  // human-readable JSONL in the git common dir, schema-versioned
  const lines = readFileSync(join(r.dir, '.git/gloss/events.jsonl'), 'utf8').trim().split('\n');
  assert.equal(lines.length, 4);
  for (const l of lines) assert.equal(JSON.parse(l).v, 1);
});

test('worktree anchors follow edits; commit anchors re-anchor onto a rebased commit', async () => {
  const { r, c1 } = setup();
  const wt = await runJson(r.dir, 'annotate', 'add', 'src/m.ts:4', '-m', 'add');
  const committed = await runJson(r.dir, 'annotate', 'add', 'src/m.ts:8', '--rev', c1, '-m', 'sub body');
  r.write('src/m.ts', '// license\n// header\n' + SAMPLE);
  const c2 = r.commit('prepend header (simulates rebase onto new base)');
  const now = await runJson(r.dir, 'annotate', 'list');
  assert.equal(now.find((x: any) => x.item.id === wt.id).at.startLine, 6);
  const atC2 = await runJson(r.dir, 'annotate', 'list', '--at', c2);
  assert.equal(atC2.find((x: any) => x.item.id === committed.id).at.startLine, 10);
});

test('secrets are never written to the log', async () => {
  const { r } = setup();
  r.write('src/cfg.ts', 'export const cfg = {\n  token: "ghp_' + 'Z'.repeat(36) + '",\n};\n');
  await runJson(r.dir, 'annotate', 'add', 'src/cfg.ts:2', '-m', 'leaked ghp_' + 'Z'.repeat(36) + ' here');
  const raw = readFileSync(join(r.dir, '.git/gloss/events.jsonl'), 'utf8');
  assert.ok(!raw.includes('ghp_'), raw);
});

test('highlights: add, group clear, clear all', async () => {
  const { r } = setup();
  await runJson(r.dir, 'highlight', 'add', 'src/m.ts:3', '--group', 'g1', '--label', 'entry');
  await runJson(r.dir, 'highlight', 'add', 'src/m.ts:7', '--group', 'g2');
  await runJson(r.dir, 'highlight', 'add', 'src/m.ts:8');
  assert.equal((await runJson(r.dir, 'highlight', 'clear', '--group', 'g1')).cleared, 1);
  assert.equal((await runJson(r.dir, 'highlight', 'list')).length, 2);
  assert.equal((await runJson(r.dir, 'highlight', 'clear')).cleared, 2);
});

test('walkthrough create + numbered steps', async () => {
  const { r, c1 } = setup();
  r.write('src/m.ts', SAMPLE + 'export const mul = (a: number, b: number) => a * b;\n');
  const c2 = r.commit('mul');
  const w = await runJson(r.dir, 'walkthrough', 'create', c1, c2, '--title', 'Add mul', '--', 'src/m.ts');
  await runJson(r.dir, 'walkthrough', 'step', w.id, 'src/m.ts:10', '-m', 'New helper');
  await runJson(r.dir, 'walkthrough', 'step', w.id, 'src/m.ts:3-5', '-m', 'Existing add for comparison');
  const shown = await runJson(r.dir, 'walkthrough', 'show', w.id);
  assert.deepEqual(shown.steps.map((s: any) => s.item.n), [1, 2]);
  assert.equal(shown.steps[0].item.anchor.rev, c2);
  assert.deepEqual(shown.paths, ['src/m.ts']);
});

test('usage errors are reported with exit code 2', async () => {
  const { r } = setup();
  assert.equal((await run(r.dir, 'annotate', 'add', 'src/m.ts:99', '-m', 'x')).code, 2);
  assert.equal((await run(r.dir, 'annotate', 'add', 'nope.ts:1', '-m', 'x')).code, 2);
  assert.equal((await run(r.dir, 'annotate', 'add', 'src/m.ts', '-m', 'x')).code, 2);
  assert.equal((await run(r.dir, 'frobnicate')).code, 2);
  // A mistyped value is said, not read as "nothing found" or written to the log.
  const a = await runJson(r.dir, 'annotate', 'add', 'src/m.ts:1', '-m', 'x');
  const bogus = await run(r.dir, 'annotate', 'list', '--status', 'bogus');
  assert.deepEqual([bogus.code, bogus.out], [2, '']);
  assert.match(bogus.err, /open, resolved, all/);
  assert.equal((await run(r.dir, 'annotate', 'reply', a.id, '-m', '   ')).code, 2);
  assert.equal((await runJson(r.dir, 'annotate', 'list'))[0].item.replies.length, 0);
  assert.equal((await run(r.dir, 'blame', 'nope.ts')).code, 2);
  for (const port of ['abc', '', '  ', '0x10', '-1', '1.5', '70000']) {
    assert.equal((await run(r.dir, 'diff', 'open', 'HEAD', `--port=${port}`, '--no-browser')).code, 2, `--port '${port}'`);
    assert.equal((await run(r.dir, 'diff', `--port=${port}`, '--no-browser')).code, 2, `bare diff, --port '${port}'`);
  }
});

test('torn final line in the log is skipped, not fatal', () => {
  const { r } = setup();
  const ws = Workspace.open(r.dir);
  ws.addAnnotation({ path: 'src/m.ts', startLine: 1, body: 'ok' });
  const p = join(r.dir, '.git/gloss/events.jsonl');
  require_append(p, '{"v":1,"id":"x');
  const res = ws.store.read();
  assert.equal(res.events.length, 1);
  assert.equal(res.skipped.length, 1);
});

function require_append(p: string, s: string) {
  (process.getBuiltinModule('node:fs') as typeof import('node:fs')).appendFileSync(p, s);
}
