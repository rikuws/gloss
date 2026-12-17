import { execFileSync } from 'node:child_process';
import { mkdtempSync, mkdirSync, realpathSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';

export function sh(cwd: string, cmd: string, args: string[], input?: string): string {
  return execFileSync(cmd, args, { cwd, encoding: 'utf8', input, env: { ...process.env, GIT_CONFIG_NOSYSTEM: '1' } });
}

export interface TmpRepo {
  dir: string;
  write(path: string, text: string): void;
  commit(msg: string): string;
  git(...args: string[]): string;
}

export function tmpRepo(): TmpRepo {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'ld-test-')));
  const g = (...args: string[]) => sh(dir, 'git', args);
  g('init', '-q', '-b', 'main');
  g('config', 'user.name', 'Test Human');
  g('config', 'user.email', 'test@example.invalid');
  g('config', 'commit.gpgsign', 'false');
  return {
    dir,
    git: g,
    write(path, text) {
      mkdirSync(dirname(join(dir, path)), { recursive: true });
      writeFileSync(join(dir, path), text);
    },
    commit(msg) {
      g('add', '-A');
      g('commit', '-q', '-m', msg);
      return g('rev-parse', 'HEAD').trim();
    },
  };
}

export const SAMPLE = [
  'import { x } from "./x";',
  '',
  'export function add(a: number, b: number): number {',
  '  return a + b;',
  '}',
  '',
  'export function sub(a: number, b: number): number {',
  '  return a - b;',
  '}',
  '',
].join('\n');
