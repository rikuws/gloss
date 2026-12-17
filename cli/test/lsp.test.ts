import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { pathToFileURL } from 'node:url';
import { SAMPLE, tmpRepo } from './helpers.ts';
import { LspClient } from './lspclient.ts';
import { Workspace } from '../src/workspace.ts';
import { blameHints, relativeTime } from '../src/lsp.ts';

const WHOLE = { start: { line: 0, character: 0 }, end: { line: 10000, character: 0 } };
const validPos = (p: any) => Number.isInteger(p.line) && p.line >= 0 && p.character >= 0 && p.character <= 2 ** 31 - 1;
const text = (h: any) => (typeof h.label === 'string' ? h.label : h.label.map((p: any) => p.value).join(''));

test('LSP: diagnostics + inline agent messages + agent blame, following unsaved edits and live updates', async () => {
  const r = tmpRepo();
  r.write('m.ts', SAMPLE);
  r.commit('init');
  // An agent writes code and records the session; a human-visible note is anchored on it.
  r.write('m.ts', SAMPLE + 'export function mul(a: number, b: number): number {\n  return a * b;\n}\n');
  const ws = Workspace.open(r.dir, { kind: 'agent', name: 'claude-code', model: 'opus', session: 's-1' });
  const { record } = await import('../src/blame.ts');
  record(ws, { promptSummary: 'add mul', paths: [] });
  const a = ws.addAnnotation({ path: 'm.ts', startLine: 7, endLine: 9, body: 'check underflow', severity: 'warning' });
  ws.addHighlight({ path: 'm.ts', startLine: 3, label: 'entry point' });

  const c = new LspClient(r.dir);
  try {
    const init = await c.request('initialize', { processId: null, rootUri: pathToFileURL(r.dir).href, capabilities: { window: { showDocument: { support: true } } } });
    assert.ok(init.capabilities.inlayHintProvider);
    assert.deepEqual(init.capabilities.executeCommandProvider.commands.sort(), ['reviewal.openThread', 'reviewal.resolve']);
    c.notify('initialized', {});
    const uri = pathToFileURL(`${r.dir}/m.ts`).href;
    c.notify('textDocument/didOpen', { textDocument: { uri, languageId: 'typescript', version: 1, text: readFileSync(`${r.dir}/m.ts`, 'utf8') } });

    // Diagnostics: annotations only (highlights/steps are inlay hints now, not squiggles).
    const d1 = await c.waitFor('textDocument/publishDiagnostics', (p) => p.uri === uri && p.diagnostics.length === 1);
    const warn = d1.diagnostics[0];
    assert.equal(warn.severity, 2);
    assert.equal(warn.range.start.line, 6);
    assert.match(warn.message, /^claude-code with opus: check underflow/);
    for (const p of [warn.range.start, warn.range.end]) assert.ok(validPos(p), JSON.stringify(warn.range));

    // Inline agent message at the end of the anchored line, with a clickable "View thread".
    const hints = await c.request('textDocument/inlayHint', { textDocument: { uri }, range: WHOLE });
    for (const h of hints) assert.ok(validPos(h.position), JSON.stringify(h.position));
    const note = hints.find((h: any) => text(h).includes('check underflow'));
    assert.equal(note.position.line, 6);
    assert.equal(note.position.character, 'export function sub(a: number, b: number): number {'.length, 'at end of line');
    assert.match(text(note), /^💬 claude-code with opus: check underflow +View thread ›$/);
    assert.match(note.label[0].tooltip.value, /\*\*claude-code with opus\*\* · warning · just now/);
    assert.deepEqual(note.label[2].command.arguments, [r.dir, a.id]);
    assert.ok(hints.some((h: any) => text(h).startsWith('▌ entry point')));
    // Agent blame on the uncommitted agent-written lines (blamed against the buffer).
    const blame = hints.find((h: any) => text(h).startsWith('🤖'));
    assert.equal(blame.position.line, 9, 'first agent-written line');
    assert.match(text(blame), /🤖 claude-code · opus · just now · uncommitted · "add mul"/);

    // Unsaved edit: two lines inserted at the top; everything moves by two.
    c.notify('textDocument/didChange', { textDocument: { uri, version: 2 }, contentChanges: [{ range: { start: { line: 0, character: 0 }, end: { line: 0, character: 0 } }, text: '// a\n// b\n' }] });
    const d2 = await c.waitFor('textDocument/publishDiagnostics', (p) => p.version === 2);
    assert.equal(d2.diagnostics[0].range.start.line, 8);
    const hints2 = await c.request('textDocument/inlayHint', { textDocument: { uri }, range: WHOLE });
    assert.equal(hints2.find((h: any) => text(h).startsWith('🤖')).position.line, 11);

    const hover = await c.request('textDocument/hover', { textDocument: { uri }, position: { line: 9, character: 2 } });
    assert.match(hover.contents.value, /check underflow/);

    // View thread: starts the local viewer and asks the editor to open it externally.
    await c.request('workspace/executeCommand', { command: 'reviewal.openThread', arguments: [r.dir, a.id] });
    const show = c.serverRequests.find((q) => q.method === 'window/showDocument');
    assert.ok(show, 'window/showDocument sent');
    assert.equal(show.params.external, true);
    assert.match(show.params.uri, new RegExp(`^http://127\\.0\\.0\\.1:\\d+/\\?t=[a-f0-9]+#note-${a.id}$`));

    // Another agent adds a note → pushed without any editor action.
    Workspace.open(r.dir, { kind: 'agent', name: 'codex' }).addAnnotation({ path: 'm.ts', startLine: 4, body: 'from codex', severity: 'blocker' });
    const d3 = await c.waitFor('textDocument/publishDiagnostics', (p) => p.diagnostics.some((d: any) => /from codex/.test(d.message)));
    assert.equal(d3.diagnostics.find((d: any) => /from codex/.test(d.message)).severity, 1);
    assert.ok(c.serverRequests.some((q) => q.method === 'workspace/inlayHint/refresh'), 'asks the editor to refresh inline hints');

    // Code actions: View thread + Resolve; resolving clears the note.
    const actions = await c.request('textDocument/codeAction', { textDocument: { uri }, range: d2.diagnostics[0].range, context: { diagnostics: [] } });
    assert.deepEqual(actions.map((x: any) => x.title), ['View Reviewal thread', 'Resolve Reviewal note']);
    await c.request('workspace/executeCommand', { command: actions[1].command.command, arguments: actions[1].command.arguments });
    assert.equal(Workspace.open(r.dir).getAnnotation(a.id).status, 'resolved');
    const lenses = await c.request('textDocument/codeLens', { textDocument: { uri } });
    assert.equal(lenses.length, 2, 'View + Resolve lens for the remaining codex note only');
  } finally {
    c.close();
  }
});

test('blameHints: one hint per contiguous agent range; human lines get none', () => {
  const t = '2026-12-10T10:00:00Z';
  const agent = { v: 1 as const, agent: 'claude-code', kind: 'agent' as const, model: 'opus', ts: t, path: 'f', ranges: [] as [number, number][], prompt: 'do it' };
  const lines = [
    { line: 1, text: 'a', commit: 'c1'.padEnd(40, '0'), origLine: 1, origPath: 'f' },
    { line: 2, text: 'bb', commit: 'c2'.padEnd(40, '0'), origLine: 1, origPath: 'f', agent },
    { line: 3, text: 'cc', commit: 'c2'.padEnd(40, '0'), origLine: 2, origPath: 'f', agent },
    { line: 4, text: 'd', commit: 'c1'.padEnd(40, '0'), origLine: 2, origPath: 'f' },
  ];
  const hints = blameHints(lines, Date.parse(t) + 2 * 3600_000);
  assert.equal(hints.length, 1);
  assert.equal(hints[0]!.position.line, 1);
  assert.match(text(hints[0]), /🤖 claude-code · opus · 2 hours ago · c200000 · "do it"/);
  assert.equal(relativeTime(t, Date.parse(t) + 30_000), 'just now');
});
