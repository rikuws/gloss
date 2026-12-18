import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { SAMPLE, sh, tmpRepo } from './helpers.ts';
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

test('agent blame follows a file whose name git would quote', async () => {
  const r = tmpRepo();
  r.write('src/ünï cödé.ts', 'export const a = 1;\n');
  r.commit('human init');
  r.write('src/ünï cödé.ts', 'export const a = 1;\nexport const b = 2;\n');
  const sha = r.commit('agent edit');
  await runJson(r.dir, '--agent', 'codex', 'blame', 'record', '--commit', 'HEAD');
  const lines = await runJson(r.dir, 'blame', 'src/ünï cödé.ts');
  assert.deepEqual(lines.map((l: any) => [l.origPath, l.commit === sha, l.agent?.agent ?? null]),
    [['src/ünï cödé.ts', false, null], ['src/ünï cödé.ts', true, 'codex']]);
});

test('agent blame reads a SHA-256 repository', async (t) => {
  const r = tmpRepo();
  try {
    r.git('init', '-q', '--object-format=sha256', '-b', 'main', 'inner');
  } catch {
    return t.skip('this git cannot create SHA-256 repositories');
  }
  const dir = join(r.dir, 'inner');
  const g = (...args: string[]) => sh(dir, 'git', args);
  g('config', 'user.name', 'Test Human');
  g('config', 'user.email', 'test@example.invalid');
  g('config', 'commit.gpgsign', 'false');
  writeFileSync(join(dir, 'a.ts'), 'one\n');
  g('add', '-A');
  g('commit', '-q', '-m', 'init');
  const lines = await runJson(dir, 'blame', 'a.ts');
  assert.equal(lines.length, 1);
  assert.equal(lines[0].commit.length, 64);
  // A first commit is compared with the empty tree, whose name depends on the hash.
  const rec = await runJson(dir, '--agent', 'codex', 'blame', 'record', '--commit', 'HEAD');
  assert.deepEqual([rec.files, rec.lines], [1, 1]);
  assert.equal((await runJson(dir, 'blame', 'a.ts'))[0].agent.agent, 'codex');
});
