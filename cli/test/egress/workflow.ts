// A full local Reviewal session, run under the egress guard by egress.test.ts.
import { readFileSync } from 'node:fs';
import { pathToFileURL, fileURLToPath } from 'node:url';
import { Client } from '@modelcontextprotocol/sdk/client/index.js';
import { StdioClientTransport } from '@modelcontextprotocol/sdk/client/stdio.js';
import { SAMPLE, tmpRepo } from '../helpers.ts';
import { run } from '../cliutil.ts';
import { req } from '../httputil.ts';
import { LspClient } from '../lspclient.ts';
import { Workspace } from '../../src/workspace.ts';
import { openViewer } from '../../src/viewer/server.ts';

const CLI = fileURLToPath(new URL('../../src/cli.ts', import.meta.url));
const must = async (p: Promise<{ code: number; err: string }>) => {
  const r = await p;
  if (r.code !== 0) throw new Error(r.err);
};

const r = tmpRepo();
r.write('m.ts', SAMPLE);
const c1 = r.commit('init');
r.write('m.ts', SAMPLE + 'export const z = 1;\n');
const ag = ['--agent', 'claude-code', '--session', 's', '--model', 'm'];
await must(run(r.dir, ...ag, 'annotate', 'add', 'm.ts:10', '-m', 'note'));
await must(run(r.dir, 'annotate', 'list'));
await must(run(r.dir, ...ag, 'highlight', 'add', 'm.ts:3'));
await must(run(r.dir, 'highlight', 'clear'));
await must(run(r.dir, ...ag, 'walkthrough', 'create', c1, '--title', 't'));
await must(run(r.dir, ...ag, 'blame', 'record'));
r.commit('z');
await must(run(r.dir, 'blame', 'attach'));
await must(run(r.dir, 'blame', 'm.ts'));
await must(run(r.dir, 'hooks', 'install'));
await must(run(r.dir, 'notes', 'export'));
await must(run(r.dir, 'notes', 'import'));

// Viewer over loopback
const v = await openViewer(Workspace.open(r.dir), { from: c1, to: 'HEAD', paths: [], browser: false });
const res = await req(v.port, '/api/review', { headers: { Cookie: `rv_${v.port}=${v.token}` } });
if (res.status !== 200) throw new Error('viewer failed');
await v.close();

// MCP session (child node process inherits the guard via NODE_OPTIONS)
const client = new Client({ name: 'egress-test', version: '1' });
await client.connect(new StdioClientTransport({ command: process.execPath, args: [CLI, 'mcp'], cwd: r.dir, env: process.env as Record<string, string> }));
await client.callTool({ name: 'annotate_add', arguments: { path: 'm.ts', line: 3, body: 'via mcp' } });
await client.callTool({ name: 'diff_open', arguments: { from: c1, open_browser: false } });
await client.close();

// LSP session
const lsp = new LspClient(r.dir);
await lsp.request('initialize', { processId: null, rootUri: pathToFileURL(r.dir).href, capabilities: {} });
const uri = pathToFileURL(`${r.dir}/m.ts`).href;
lsp.notify('textDocument/didOpen', { textDocument: { uri, languageId: 'typescript', version: 1, text: readFileSync(`${r.dir}/m.ts`, 'utf8') } });
await lsp.waitFor('textDocument/publishDiagnostics', (p) => p.diagnostics.length > 0);
lsp.close();
console.log('WORKFLOW-OK');
process.exit(0);
