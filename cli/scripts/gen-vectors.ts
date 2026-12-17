/**
 * Cross-language test vectors: the TypeScript implementation is the reference; ports (the Rust
 * `reviewal_core` crate in Reviewal) must reproduce every output exactly.
 *
 *   node scripts/gen-vectors.ts > test/vectors/core-v1.json
 */
import { makeAnchor, normalize, resolveAnchor, snapshotHash, splitLines, lineSimilarity } from '../src/anchor.ts';
import { redact, redactLines } from '../src/redact.ts';
import { reduce } from '../src/state.ts';
import type { LdEvent } from '../src/schema.ts';

// Deterministic PRNG (mulberry32) so the vectors are stable across runs.
function rng(seed: number) {
  return () => {
    seed |= 0; seed = (seed + 0x6d2b79f5) | 0;
    let t = Math.imul(seed ^ (seed >>> 15), 1 | seed);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}
const rand = rng(20261210);
const pick = <T>(xs: T[]): T => xs[Math.floor(rand() * xs.length)]!;
const int = (lo: number, hi: number) => lo + Math.floor(rand() * (hi - lo + 1));

const FILES = [
  [
    "import { createHash } from 'node:crypto';", '', 'export interface Session {', '  user: string;', '  expires: number;', '}', '',
    'export function checkToken(given: string, expected: string): boolean {', '  return given == expected;', '}', '',
    'export function hash(s: string): string {', "  return createHash('sha1').update(s).digest('hex');", '}', '',
    'export function add(a: number, b: number): number {', '  return a + b;', '}', '', 'export function sub(a: number, b: number): number {', '  return a - b;', '}',
  ],
  [
    'fn main() {', '    let args: Vec<String> = std::env::args().collect();', '    let config = Config::parse(&args);', '    if config.verbose {', '        println!("starting");', '    }',
    '    for item in config.items.iter() {', '        process(item);', '    }', '}', '', 'fn process(item: &Item) {', '    match item.kind {',
    '        Kind::A => handle_a(item),', '        Kind::B => handle_b(item),', '        _ => {}', '    }', '}', '', '// ünïcödé ✓ and emoji 🎉 lines', 'const TOKEN: &str = "ghp_' + 'A'.repeat(36) + '";',
    '\tlet tabbed = 1;', 'let password = "hunter2hunter2";',
  ],
  Array.from({ length: 60 }, (_, i) => `  const value${i} = compute(${i}, "item-${i % 7}") + offset * ${i % 5};`),
];

function mutate(lines: string[]): string[] {
  const out = [...lines];
  const ops = int(1, 4);
  for (let k = 0; k < ops; k++) {
    const i = int(0, Math.max(0, out.length - 1));
    switch (pick(['insert', 'insert', 'delete', 'edit', 'ws', 'dup', 'prepend'])) {
      case 'insert': out.splice(i, 0, ...Array.from({ length: int(1, 3) }, () => `// inserted ${int(0, 999)}`)); break;
      case 'delete': out.splice(i, int(1, 2)); break;
      case 'edit': if (out[i] !== undefined) out[i] = out[i]!.replace(/[a-z]+/, (m) => m + 'X'); break;
      case 'ws': if (out[i] !== undefined) out[i] = '    ' + out[i]!.trim() + '  '; break;
      case 'dup': out.splice(i, 0, ...out.slice(i, i + int(1, 3))); break;
      case 'prepend': out.unshift('// header'); break;
    }
  }
  return out;
}

const anchors = [];
for (let n = 0; n < 400; n++) {
  const file = pick(FILES);
  const text = file.join('\n') + (rand() < 0.8 ? '\n' : '');
  const lines = splitLines(text);
  const start = int(1, lines.length);
  const end = Math.min(lines.length, start + int(0, 3));
  const withCols = rand() < 0.2;
  const anchor = makeAnchor({
    path: 'f', side: 'new', rev: 'WORKTREE', startLine: start, endLine: end, fileText: text,
    ...(withCols ? { startCol: int(1, 10), endCol: int(1, 120) } : {}),
  });
  const target = rand() < 0.15 ? text : mutate(lines).join(rand() < 0.5 ? '\n' : '\r\n') + '\n';
  anchors.push({ fileText: text, startLine: start, endLine: end, startCol: anchor.startCol ?? null, endCol: anchor.endCol ?? null,
    anchor, target, expected: resolveAnchor(anchor, target) });
}

const redactCases = [
  'token ghp_' + 'a'.repeat(36), 'github_pat_' + 'A'.repeat(30), 'key sk-ant-' + 'x'.repeat(30), 'sk-proj-' + 'y'.repeat(24), 'AKIAABCDEFGHIJKLMNOP',
  'Authorization: Bearer abcdefghijklmnopqrstuvwxyz123', 'password = "hunter2hunter2"', "api_key: 's3cr3tvalue1234'", 'API_KEY: s3cr3tvalue1234', 'API_KEY: s3cr3tvalue1234.more',
  'https://user:pa55word@example.com/repo.git', '-----BEGIN RSA PRIVATE KEY-----\nMIIabc\n-----END RSA PRIVATE KEY-----', '-----BEGIN PRIVATE KEY-----\nunterminated',
  'eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U', 'xoxb-1234567890-abcdef', 'AIza' + 'B'.repeat(35),
  'const password = getPassword();', 'function apiKey() { return cfg.key }', 'let x = a + b;', 'secret_token = abcdefghijklmnop1', 'token   ' + 'z'.repeat(25) + '==',
  'API_KEY = abcdef123456-foo.bar', 'api_key=abcdef123456+tail(1)', 'PASSWORD: abcdefghijkl.9',
  // A rejected candidate must not hide a later assignment that starts inside it.
  'password=not-a-secret-password: mysecret123456', 'secret=aaaaaaaaaaaaaaaa.api_key=bbbbbbbbbbbb1 password: ünïcödé-secret=abcdefghijk12',
  // Where JavaScript and other regex engines part ways: `\s` has U+FEFF and no U+0085, and `/i` never
  // folds a non-ASCII character (ſ, the Kelvin sign K) onto an ASCII one.
  'TOKEN\u0085' + 'a'.repeat(24), 'token\ufeff' + 'a'.repeat(24), 'Bearer\u00a0' + 'b'.repeat(24), 'Bearer ' + 'ſ'.repeat(24), 'paſſword = "hunter2hunter2"',
  'to\u212aen ' + 'c'.repeat(24), 'password\u0085= "hunter2hunter2"', 'password = "hunter2\u0085hunter2"', 'api_\u212aey: s3cr3tvalue1234', 'httpſ://user:pa55word@example.com/x',
];

// Whole files: a private key spans lines, and every line of it must go.
const redactLinesCases = [
  ['const a = 1;', '-----BEGIN RSA PRIVATE KEY-----', 'MIIEvQIBADANBgkqhkiG9w0BAQEFAASC', 'BKcwggSjAgEAAoIBAQC7', '-----END RSA PRIVATE KEY-----', 'const b = 2;'],
  ['key = `-----BEGIN PRIVATE KEY-----', 'AAAA', '-----END PRIVATE KEY-----`; const t = "ghp_' + 'B'.repeat(36) + '";', 'after'],
  ['-----BEGIN OPENSSH PRIVATE KEY-----', 'b3BlbnNzaC1rZXktdjEAAAAA', 'never closed'],
  ['-----BEGIN PRIVATE KEY-----AAAA-----END PRIVATE KEY----- -----BEGIN EC PRIVATE KEY-----', 'BBBB', '-----END EC PRIVATE KEY----- tail', 'plain'],
  ['-----BEGIN CERTIFICATE-----', 'MIIB', '-----END CERTIFICATE-----'],
  // An END marker far along its line, then a one-line key: no state may carry over between calls.
  ['-----BEGIN RSA PRIVATE KEY-----', 'secret', ' '.repeat(40) + '-----END RSA PRIVATE KEY-----'],
  ['-----BEGIN PRIVATE KEY-----AAAA-----END PRIVATE KEY-----', 'not a secret'],
];

const similarity = [['abc', 'abc'], ['abcdef', 'uvwxyz'], ['return a + b;', 'return a - b;'], ['é🎉x', 'é🎉y'], ['a', 'ab'], ['', '']]
  .map(([a, b]) => ({ a, b, expected: lineSimilarity(a!, b!) }));
const normalizeCases = ['  a\t b  ', ' x y﻿', 'line\u0085next', 'ghp_' + 'Q'.repeat(36) + '  x', '\u0000'];

// Reducer vector: an event sequence (deliberately out of order) and the resulting state summary.
const actor = { kind: 'agent', name: 'claude-code', model: 'opus' } as const;
const human = { kind: 'human', name: 'Dev' } as const;
const a1 = anchors[0]!.anchor;
const ev = (id: string, ts: string, type: string, payload: unknown, who: object = actor) => ({ v: 1, id, ts, actor: who, type, payload }) as unknown as LdEvent;
const events = [
  ev('e3', '2026-01-01T00:00:03Z', 'annotation.resolve', { annotationId: 'a1' }, human),
  ev('e1', '2026-01-01T00:00:01Z', 'annotation.add', { annotationId: 'a1', anchor: a1, body: 'first', severity: 'warning' }),
  ev('e2', '2026-01-01T00:00:02Z', 'annotation.reply', { annotationId: 'a1', body: 'reply' }, human),
  ev('e4', '2026-01-01T00:00:04Z', 'annotation.reopen', { annotationId: 'a1' }),
  ev('e5', '2026-01-01T00:00:05Z', 'highlight.add', { highlightId: 'h1', anchor: a1, group: 'g' }),
  ev('e6', '2026-01-01T00:00:05Z', 'highlight.add', { highlightId: 'h2', anchor: a1 }),
  ev('e7', '2026-01-01T00:00:06Z', 'highlight.clear', { group: 'g' }),
  ev('e8', '2026-01-01T00:00:07Z', 'walkthrough.create', { walkthroughId: 'w1', title: 'T', range: { from: 'a', to: 'b' } }),
  ev('e9', '2026-01-01T00:00:08Z', 'walkthrough.step', { walkthroughId: 'w1', stepId: 's1', anchor: a1, body: 'one' }),
  ev('e10', '2026-01-01T00:00:09Z', 'walkthrough.step', { walkthroughId: 'w1', stepId: 's2', anchor: a1, body: 'two' }),
  ev('e11', '2026-01-01T00:00:10Z', 'annotation.add', { annotationId: 'a2', anchor: a1, body: 'gh', severity: 'info', origin: 'github:x#comment-1' }),
];
const st = reduce(events);
const reducer = {
  events,
  expected: {
    annotations: [...st.annotations.values()].map((a) => ({ id: a.id, status: a.status, replies: a.replies.map((r) => r.body), resolvedBy: a.resolvedBy?.name ?? null })),
    highlights: [...st.highlights.keys()],
    walkthroughs: [...st.walkthroughs.values()].map((w) => ({ id: w.id, steps: w.steps.map((s) => [s.n, s.body]) })),
    origins: [...st.origins],
  },
};

process.stdout.write(JSON.stringify({
  version: 1,
  note: 'Generated by scripts/gen-vectors.ts from the TypeScript reference implementation. Do not edit.',
  redact: redactCases.map((input) => ({ input, expected: redact(input) })),
  redactLines: redactLinesCases.map((input) => ({ input, expected: redactLines(input) })),
  normalize: normalizeCases.map((input) => ({ input, expected: normalize(input) })),
  similarity,
  snapshotHash: [{ before: ['a'], lines: ['b  c'], after: [], expected: snapshotHash(['a'], ['b  c'], []) }],
  anchors,
  reducer,
}, null, 1) + '\n');
