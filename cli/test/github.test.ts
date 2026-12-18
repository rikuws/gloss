import { test } from 'node:test';
import assert from 'node:assert/strict';
import { SAMPLE, tmpRepo } from './helpers.ts';
import { ghStub, withEnv } from './ghstub.ts';
import { runJson, run } from './cliutil.ts';

function prRepo() {
  const r = tmpRepo();
  r.write('m.ts', SAMPLE);
  const base = r.commit('base');
  r.write('m.ts', SAMPLE.replace('return a - b;', 'return a - b; // v2') + '\n' + Array.from({ length: 30 }, (_, i) => `const k${i} = ${i};`).join('\n') + '\n');
  const head = r.commit('head');
  const pr = { number: 7, url: 'https://github.example/o/r/pull/7', baseRefOid: base, headRefOid: head };
  return { r, base, head, pr };
}

const comment = (o: Record<string, unknown>) => ({
  in_reply_to_id: undefined, start_line: null, original_start_line: null, side: 'RIGHT', subject_type: 'line',
  user: { login: 'octo' }, created_at: '2026-01-01T00:00:00Z', ...o,
});

test('gh import: review comments become annotations, replies thread, re-import is idempotent', async () => {
  const { r, base, head, pr } = prRepo();
  const comments = [
    comment({ id: 1, path: 'm.ts', line: 8, original_line: 8, commit_id: head, original_commit_id: head, body: 'why v2?' }),
    comment({ id: 2, in_reply_to_id: 1, path: 'm.ts', line: 8, original_line: 8, commit_id: head, original_commit_id: head, body: 'because', user: { login: 'author' } }),
    comment({ id: 3, path: 'm.ts', line: null, original_line: 4, commit_id: head, original_commit_id: base, body: 'outdated one' }),
    comment({ id: 4, path: 'm.ts', line: 8, original_line: 8, side: 'LEFT', commit_id: head, original_commit_id: head, body: 'old side' }),
  ];
  const stub = ghStub([{ match: 'pr view 7', out: pr }, { match: '/pulls/7/comments', out: [comments] }]);
  await withEnv(stub.env, async () => {
    const res = await runJson(r.dir, 'gh', 'import', '7');
    assert.deepEqual([res.added, res.replies, res.failed.length], [3, 1, 0], JSON.stringify(res.failed));
    const again = await runJson(r.dir, 'gh', 'import', '7');
    assert.deepEqual([again.added, again.skipped], [0, 4]);
  });
  const list = await runJson(r.dir, 'annotate', 'list');
  const why = list.find((x: any) => x.item.body === 'why v2?');
  assert.equal(why.item.actor.kind, 'github');
  assert.equal(why.item.replies[0].actor.name, 'author');
  assert.equal(list.find((x: any) => x.item.body === 'old side').item.anchor.side, 'old');
  // Only read-only GitHub calls were made.
  assert.ok(stub.calls().every((c) => !/--method (POST|PUT|PATCH|DELETE)/.test(c.args)));
});

test('gh export: creates a PENDING review (no event), redacts secrets, puts out-of-diff notes in the body', async () => {
  const { r, pr } = prRepo();
  const inDiff = await runJson(r.dir, '--agent', 'claude-code', '--model', 'opus', 'annotate', 'add', 'm.ts:8', '--rev', pr.headRefOid,
    '-m', 'use checked arithmetic; token ghp_' + 'Q'.repeat(36), '--severity', 'warning');
  const multi = await runJson(r.dir, 'annotate', 'add', 'm.ts:11-13', '--rev', pr.headRefOid, '-m', 'block of constants');
  const outside = await runJson(r.dir, 'annotate', 'add', 'm.ts:1', '--rev', pr.headRefOid, '-m', 'import is unused');
  const stub = ghStub([
    { match: 'pr view 7', out: pr },
    { match: '/pulls/7/reviews', out: { id: 99, state: 'PENDING', html_url: 'https://github.example/o/r/pull/7#pullrequestreview-99' } },
  ]);
  await withEnv(stub.env, async () => {
    const dry = await runJson(r.dir, 'gh', 'export', '7', '--dry-run');
    assert.equal(dry.dryRun, true);
    assert.ok(!stub.calls().some((c) => c.args.includes('/reviews')), 'dry run must not call the reviews API');

    const res = await runJson(r.dir, 'gh', 'export', '7');
    assert.equal(res.review.state, 'PENDING');
    assert.deepEqual(res.inline.sort(), [inDiff.id, multi.id].sort());
    assert.deepEqual(res.inBody, [outside.id]);
  });
  const post = stub.calls().find((c) => c.args.includes('/reviews'))!;
  assert.match(post.args, /--method POST/);
  const payload = JSON.parse(post.input);
  assert.ok(!('event' in payload), 'never submits: no event field');
  assert.equal(payload.commit_id, pr.headRefOid);
  assert.ok(!post.input.includes('ghp_'), 'secret redacted');
  const c1 = payload.comments.find((c: any) => c.line === 8);
  assert.deepEqual([c1.side, c1.path], ['RIGHT', 'm.ts']);
  const c2 = payload.comments.find((c: any) => c.line === 13);
  assert.deepEqual([c2.start_line, c2.start_side], [11, 'RIGHT']);
  assert.match(payload.body, /import is unused/);
});

test('gh export: a note that spans two hunks goes in the body, not in a comment GitHub would refuse', async () => {
  const r = tmpRepo();
  const lines = Array.from({ length: 40 }, (_, i) => `const k${i} = ${i};`);
  r.write('m.ts', lines.join('\n') + '\n');
  const base = r.commit('base');
  // Two edits far apart: two hunks, with unchanged lines 9-28 in neither.
  r.write('m.ts', lines.map((l, i) => (i === 4 || i === 32 ? l + ' // changed' : l)).join('\n') + '\n');
  const head = r.commit('head');
  const pr = { number: 7, url: 'https://github.example/o/r/pull/7', baseRefOid: base, headRefOid: head };
  const across = await runJson(r.dir, 'annotate', 'add', 'm.ts:5-33', '--rev', head, '-m', 'both edits');
  const within = await runJson(r.dir, 'annotate', 'add', 'm.ts:3-6', '--rev', head, '-m', 'one hunk');
  const stub = ghStub([{ match: 'pr view 7', out: pr }]);
  await withEnv(stub.env, async () => {
    const dry = await runJson(r.dir, 'gh', 'export', '7', '--dry-run');
    assert.deepEqual(dry.inline, [within.id]);
    assert.deepEqual(dry.inBody, [across.id]);
    assert.deepEqual(dry.payload.comments.map((c: any) => [c.start_line, c.line]), [[3, 6]]);
    assert.match(dry.payload.body, /m\.ts:5-33.*both edits/);
  });
});

test('gh export refuses a non-pending result and reports missing gh clearly', async () => {
  const { r, pr } = prRepo();
  await runJson(r.dir, 'annotate', 'add', 'm.ts:8', '--rev', pr.headRefOid, '-m', 'x');
  const stub = ghStub([{ match: 'pr view 7', out: pr }, { match: '/reviews', out: { id: 1, state: 'COMMENTED', html_url: '' } }]);
  await withEnv(stub.env, async () => {
    const res = await run(r.dir, 'gh', 'export', '7');
    assert.equal(res.code, 1);
    assert.match(res.err, /expected PENDING/);
  });
  await withEnv({ REVIEWAL_GH: '/nonexistent/gh' }, async () => {
    const res = await run(r.dir, 'gh', 'export', '7');
    assert.match(res.err, /gh auth login/);
  });
});
