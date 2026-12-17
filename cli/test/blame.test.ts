import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { SAMPLE, tmpRepo } from './helpers.ts';
import { runJson, run } from './cliutil.ts';

test('agent blame: pending record → attach on commit → per-line attribution; survives amend', async () => {
  const r = tmpRepo();
  r.write('m.ts', SAMPLE);
  r.commit('human init');

  // Agent edits an existing file and creates a new one, then records the session.
  r.write('m.ts', SAMPLE + 'export function mul(a: number, b: number): number {\n  return a * b;\n}\n');
  r.write('util.ts', 'export const twice = (x: number) => mul(x, 2);\n');
  const rec = await runJson(r.dir, '--agent', 'claude-code', '--session', 'sess-123456789', '--model', 'opus',
    'blame', 'record', '--prompt', 'add mul and twice');
  assert.deepEqual([rec.mode, rec.files, rec.lines], ['pending', 2, 4]);
  // Pending file stores hashes only, never code.
  const pending = readFileSync(join(r.dir, '.git/reviewal/blame-pending.jsonl'), 'utf8');
  assert.ok(!pending.includes('a * b') && !pending.includes('twice ='), 'no source text in pending records');

  const wt = await runJson(r.dir, 'blame', 'm.ts');
  assert.equal(wt.find((l: any) => l.text.includes('a * b')).pending.agent, 'claude-code');

  // The human adds a line of their own before committing.
  r.write('m.ts', readFileSync(join(r.dir, 'm.ts'), 'utf8') + 'export const human = true;\n');
  const sha = r.commit('mul');
  const att = await runJson(r.dir, 'blame', 'attach', 'HEAD');
  assert.equal(att.lines, 4);

  const lines = await runJson(r.dir, 'blame', 'm.ts');
  const byText = (t: string) => lines.find((l: any) => l.text.includes(t));
  assert.equal(byText('a * b').agent.agent, 'claude-code');
  assert.equal(byText('a * b').agent.model, 'opus');
  assert.equal(byText('a * b').agent.prompt, 'add mul and twice');
  assert.equal(byText('a * b').commit, sha);
  assert.equal(byText('human = true').agent, undefined, 'human line is not attributed');
  assert.equal(byText('return a + b').agent, undefined, 'older human line is not attributed');
  assert.equal((await runJson(r.dir, 'blame', 'util.ts'))[0].agent.session, 'sess-123456789');

  const text = (await run(r.dir, 'blame', 'm.ts')).out;
  assert.match(text, /claude-code \(opus\) #sess-123/);
  assert.match(text, /↳ "add mul and twice"/);

  // With hooks installed, notes.rewriteRef keeps attribution across amend/rebase.
  const hooks = (await run(r.dir, 'hooks', 'install')).out;
  assert.match(hooks, /post-commit/);
  assert.match(readFileSync(join(r.dir, '.git/hooks/post-commit'), 'utf8'), /reviewal blame attach HEAD/);
  r.git('commit', '-q', '--amend', '-m', 'mul (amended)');
  const after = await runJson(r.dir, 'blame', 'm.ts');
  assert.equal(after.find((l: any) => l.text.includes('a * b')).agent?.agent, 'claude-code');
});

test('blame record --commit attributes a commit directly', async () => {
  const r = tmpRepo();
  r.write('a.txt', 'one\n');
  r.commit('init');
  r.write('a.txt', 'one\ntwo\nthree\n');
  r.commit('agent commit');
  const rec = await runJson(r.dir, '--agent', 'codex', 'blame', 'record', '--commit', 'HEAD');
  assert.deepEqual([rec.mode, rec.lines], ['commit', 2]);
  const lines = await runJson(r.dir, 'blame', 'a.txt');
  assert.deepEqual(lines.map((l: any) => l.agent?.agent ?? null), [null, 'codex', 'codex']);
});
