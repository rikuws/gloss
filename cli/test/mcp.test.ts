import { test } from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { SAMPLE, tmpRepo } from './helpers.ts';

const CLI = fileURLToPath(new URL('../src/cli.ts', import.meta.url));

test('MCP server exposes Reviewal tools and attributes calls to the MCP client', async () => {
  const r = tmpRepo();
  r.write('m.ts', SAMPLE);
  const c1 = r.commit('init');
  r.write('m.ts', SAMPLE + 'export const z = 1;\n');
  const transport = new StdioClientTransport({
    command: process.execPath, args: [CLI, 'mcp'], cwd: r.dir,
    env: { ...process.env as Record<string, string>, REVIEWAL_MODEL: 'test-model', REVIEWAL_SESSION: 'sess-42' },
  });
  const client = new Client({ name: 'test-agent', version: '1.0.0' });
  await client.connect(transport);
  try {
    const { tools } = await client.listTools();
    const names = tools.map((t) => t.name).sort();
    for (const n of ['annotate_add', 'annotate_list', 'annotate_resolve', 'highlight_add', 'highlight_clear', 'walkthrough_create', 'walkthrough_step', 'diff_open', 'blame_record']) {
      assert.ok(names.includes(n), `missing tool ${n}`);
    }
    const call = async (name: string, args: Record<string, unknown>) => {
      const res = await client.callTool({ name, arguments: args }) as { isError?: boolean; content: { text: string }[] };
      if (res.isError) throw new Error(res.content[0]!.text);
      return JSON.parse(res.content[0]!.text);
    };
    const a = await call('annotate_add', { path: 'm.ts', line: 10, body: 'new export', severity: 'suggestion', from: c1 });
    assert.equal(a.actor.name, 'test-agent');
    assert.equal(a.actor.model, 'test-model');
    assert.equal(a.actor.session, 'sess-42');
    const list = await call('annotate_list', {});
    assert.equal(list[0].line, 10);
    const w = await call('walkthrough_create', { title: 'tour', from: c1 });
    assert.equal((await call('walkthrough_step', { walkthrough_id: w.id, path: 'm.ts', line: 10, body: 'look here' })).steps, 1);
    const err = await client.callTool({ name: 'annotate_add', arguments: { path: 'm.ts', line: 999, body: 'x' } }) as { isError?: boolean };
    assert.equal(err.isError, true);
    const v = await call('diff_open', { from: c1, open_browser: false });
    assert.match(v.url, /^http:\/\/127\.0\.0\.1:\d+\/\?t=[a-f0-9]{48}$/);
    const b = await call('blame_record', { prompt_summary: 'add z' });
    assert.equal(b.mode, 'pending');
    assert.equal(b.lines, 1);
  } finally {
    await client.close();
  }
});
