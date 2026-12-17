/**
 * "Nothing leaves the machine" tests.
 *  1. Runtime: a full CLI + viewer + MCP + LSP session runs under a guard that blocks and logs every
 *     non-loopback connect, DNS lookup, fetch, and network-capable subprocess (in all child node processes too).
 *  2. Canary: the guard really catches each of those.
 *  3. Static: network-capable APIs and network subprocesses appear only in the modules that are allowed them.
 *  4. OS sandbox (macOS sandbox-exec, when available): the same session succeeds with outbound network denied.
 */
import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, relative } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = fileURLToPath(new URL('.', import.meta.url));
const GUARD = join(HERE, 'egress/guard.mjs');
const WORKFLOW = join(HERE, 'egress/workflow.ts');
const SRC = join(HERE, '../src');

function underGuard(args: string[], extraEnv: Record<string, string> = {}, wrap: string[] = []) {
  const dir = mkdtempSync(join(tmpdir(), 'ld-egress-'));
  const log = join(dir, 'violations.jsonl');
  const spawns = join(dir, 'spawns.jsonl');
  const env = {
    ...process.env, ...extraEnv,
    NODE_OPTIONS: `${process.env.NODE_OPTIONS ?? ''} --import=${pathToFileURL(GUARD).href}`.trim(),
    LD_EGRESS_LOG: log, LD_SPAWN_LOG: spawns,
  };
  const cmd = wrap.length ? wrap[0]! : process.execPath;
  const argv = wrap.length ? [...wrap.slice(1), process.execPath, ...args] : args;
  const r = spawnSync(cmd, argv, { env, encoding: 'utf8', timeout: 60_000 });
  const read = (p: string) => (existsSync(p) ? readFileSync(p, 'utf8').trim().split('\n').filter(Boolean).map((l) => JSON.parse(l)) : []);
  return { ...r, violations: read(log), spawns: read(spawns) };
}

test('a full local session makes no outbound connections, DNS lookups or network subprocesses', () => {
  const r = underGuard([WORKFLOW]);
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /WORKFLOW-OK/);
  assert.deepEqual(r.violations, []);
  // Sanity: the guard was active in child processes too (MCP + LSP servers spawn git).
  assert.ok(r.spawns.some((s: any) => s.name === 'git'));
});

test('the guard catches fetch, raw sockets, DNS, gh and git network commands (canary)', () => {
  const dir = mkdtempSync(join(tmpdir(), 'ld-canary-'));
  const script = join(dir, 'canary.mjs');
  writeFileSync(script, `
    import net from 'node:net'; import dns from 'node:dns'; import { spawnSync } from 'node:child_process';
    const tries = [
      () => fetch('https://example.invalid/'),
      () => new Promise((res) => net.connect(443, '192.0.2.1').on('error', res)),
      () => dns.promises.resolve4('example.invalid'),
      () => spawnSync('gh', ['api', 'user']),
      () => spawnSync('git', ['fetch', 'origin']),
      () => spawnSync('curl', ['https://example.invalid']),
    ];
    for (const t of tries) { try { await t(); } catch {} }
  `);
  const r = underGuard([script]);
  const kinds = r.violations.map((v: any) => `${v.kind}:${v.detail.split(' ')[0]}`);
  for (const k of ['fetch:https://example.invalid/', 'connect:192.0.2.1:443', 'dns:resolve4', 'spawn:gh', 'spawn:git', 'spawn:curl']) {
    assert.ok(kinds.includes(k), `guard missed ${k}; got ${kinds.join(', ')}`);
  }
});

test('GitHub commands are the only path to the network, and only via `gh`', () => {
  const r = underGuard([join(SRC, 'cli.ts'), 'gh', 'export', '1', '--dry-run'], {}, []);
  assert.ok(r.violations.length > 0, 'gh export must attempt to run gh');
  assert.ok(r.violations.every((v: any) => v.kind === 'spawn' && v.detail.startsWith('gh ')), JSON.stringify(r.violations));
});

function walk(dir: string): string[] {
  return readdirSync(dir).flatMap((f) => {
    const p = join(dir, f);
    return statSync(p).isDirectory() ? walk(p) : [p];
  });
}

test('static: network-capable APIs only where allowed', () => {
  const allowed: Record<string, RegExp> = {
    'viewer/server.ts': /node:http'/, // local server bound to 127.0.0.1
  };
  const banned = /from 'node:(https|net|tls|dns|dgram|http2)'|from 'node:http'|\b(fetch|WebSocket|XMLHttpRequest|EventSource)\s*\(|require\(['"](https?|net|tls|dns)['"]\)|undici|axios|node-fetch/;
  for (const file of walk(SRC)) {
    const rel = relative(SRC, file);
    const text = readFileSync(file, 'utf8');
    if (rel.startsWith('viewer/static/')) {
      // Browser code: only same-origin, relative requests.
      for (const m of text.matchAll(/\b(fetch|EventSource)\(\s*([^)]*)/g)) {
        assert.ok(!/https?:|\/\//.test(m[2]!), `${rel}: non-relative ${m[1]} target ${m[2]}`);
      }
      continue;
    }
    const lines = text.split('\n').filter((l) => !/^import type /.test(l) && banned.test(l) && !(allowed[rel]?.test(l)));
    assert.deepEqual(lines, [], `${rel} uses a network-capable API`);
  }
});

test('static: `gh` is spawned only by github.ts, and git network verbs only by notes push/pull', () => {
  for (const file of walk(SRC).filter((f) => f.endsWith('.ts'))) {
    const rel = relative(SRC, file);
    const text = readFileSync(file, 'utf8');
    if (rel !== 'github.ts') assert.ok(!/(spawn\w*|execFile\w*|exec\w*)\(\s*['"]gh['"]|\?\?\s*['"]gh['"]/.test(text), `${rel} spawns the gh binary`);
    if (rel !== 'notes.ts') assert.ok(!/\[\s*'(push|fetch|pull|clone|ls-remote)'/.test(text), `${rel} runs a git network verb`);
  }
});

const sandboxExec = '/usr/bin/sandbox-exec';
test('OS sandbox: the session works with outbound network denied (macOS)', { skip: !existsSync(sandboxExec) && 'sandbox-exec not available' }, () => {
  const profile = '(version 1)(allow default)(deny network-outbound)' +
    '(allow network-outbound (remote ip "localhost:*"))(allow network-outbound (remote unix-socket))';
  const r = underGuard([WORKFLOW], {}, [sandboxExec, '-p', profile]);
  assert.equal(r.status, 0, r.stderr);
  assert.match(r.stdout, /WORKFLOW-OK/);
});
