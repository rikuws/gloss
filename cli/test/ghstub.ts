import { chmodSync, mkdtempSync, readFileSync, writeFileSync, existsSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

/** A fake `gh` on PATH: answers from a fixture table and records argv + stdin of every call. */
export function ghStub(responses: { match: string; out: unknown }[]) {
  const dir = mkdtempSync(join(tmpdir(), 'ld-gh-'));
  writeFileSync(join(dir, 'responses.json'), JSON.stringify(responses));
  writeFileSync(join(dir, 'gh'), `#!${process.execPath}
const fs = require('fs'), path = require('path');
const dir = ${JSON.stringify(dir)};
const args = process.argv.slice(2).join(' ');
let input = '';
try { input = fs.readFileSync(0, 'utf8'); } catch {}
fs.appendFileSync(path.join(dir, 'calls.jsonl'), JSON.stringify({ args, input }) + '\\n');
const hit = JSON.parse(fs.readFileSync(path.join(dir, 'responses.json'), 'utf8')).find((r) => args.includes(r.match));
if (!hit) { process.stderr.write('stub: no response for ' + args); process.exit(1); }
process.stdout.write(JSON.stringify(hit.out));
`);
  chmodSync(join(dir, 'gh'), 0o755);
  return {
    dir,
    env: { PATH: `${dir}:${process.env.PATH}` },
    calls(): { args: string; input: string }[] {
      const p = join(dir, 'calls.jsonl');
      return existsSync(p) ? readFileSync(p, 'utf8').trim().split('\n').map((l) => JSON.parse(l)) : [];
    },
  };
}

export async function withEnv<T>(env: Record<string, string>, fn: () => Promise<T>): Promise<T> {
  const old: Record<string, string | undefined> = {};
  for (const k of Object.keys(env)) { old[k] = process.env[k]; process.env[k] = env[k]; }
  try { return await fn(); } finally {
    for (const k of Object.keys(env)) { if (old[k] === undefined) delete process.env[k]; else process.env[k] = old[k]; }
  }
}
