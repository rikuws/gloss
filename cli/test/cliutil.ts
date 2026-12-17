import { main } from '../src/cli.ts';

export async function run(dir: string, ...argv: string[]): Promise<{ code: number; out: string; err: string }> {
  let out = '';
  let err = '';
  const code = await main(['-C', dir, ...argv], { out: (s) => { out += s + '\n'; }, err: (s) => { err += s + '\n'; } });
  return { code, out, err };
}

export async function runJson<T = any>(dir: string, ...argv: string[]): Promise<T> {
  const r = await run(dir, '--json', ...argv);
  if (r.code !== 0) throw new Error(`exit ${r.code}: ${r.err}`);
  return JSON.parse(r.out) as T;
}
