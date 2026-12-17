/**
 * Random inputs for the same functions as `gen-vectors.ts`, with the TypeScript answers, to
 * hunt for differences in the Rust port. Not part of the test suite: run it when either side's
 * redaction or anchoring changes.
 *
 *   node scripts/fuzz-vectors.ts <seed> > /tmp/fuzz.json
 *   REVIEWAL_FUZZ_VECTORS=/tmp/fuzz.json cargo test -p reviewal_core --test fuzz -- --ignored --nocapture
 *
 * The inputs lean on what regex engines disagree about: Unicode whitespace, case folding,
 * line ends, and text that almost matches a secret rule.
 */
import { makeAnchor, normalize, resolveAnchor, snapshotHash, splitLines, lineSimilarity } from '../src/anchor.ts';
import { redact, redactLines } from '../src/redact.ts';
function rng(seed: number) { return () => { seed |= 0; seed = (seed + 0x6d2b79f5) | 0; let t = Math.imul(seed ^ (seed >>> 15), 1 | seed); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296; }; }
const rand = rng(Number(process.argv[2] ?? 1));
const pick = <T>(xs: T[]): T => xs[Math.floor(rand() * xs.length)]!;
const int = (lo: number, hi: number) => lo + Math.floor(rand() * (hi - lo + 1));
const TOK = ['password', 'PASSWORD', 'secret', 'api_key', 'api-key', 'apikey', 'access_key', 'auth_token', 'private_key', 'passwd', 'token', 'Bearer', 'bearer', 'TOKEN',
  '=', ':', ' ', '  ', '\t', '"', "'", '.', '(', ')', '_', '-', '+', '/', '==', '@', '://', 'https', 'user', 'x', 'é', 'ü', '🎉', '\u00a0', '\u0085', '\ufeff', '\u2028', '\u212a', '\u017f', '\u0130', 'ı',
  'abcdefgh', 'abcdefghijkl', 'abcdefghijk1', 'a1b2c3d4e5f6g7h8', 'ghp_' + 'a'.repeat(36), 'ghp_', 'github_pat_' + 'B'.repeat(22), 'sk-ant-' + 'x'.repeat(20), 'sk-' + 'y'.repeat(20), 'sk-proj-',
  'AKIA' + 'A'.repeat(16), 'ASIA', 'xoxb-1234567890', 'AIza' + 'C'.repeat(35), 'eyJabcdefgh', '.eyJabcdefgh.abcdefgh', '-----BEGIN RSA PRIVATE KEY-----', '-----END RSA PRIVATE KEY-----', '-----BEGIN PRIVATE KEY-----', '-----END PRIVATE KEY-----',
  '12345678', '9', 'Z', ',', ';', '\r', '\v', '\f', '\u3000', '\u180e', '\u200b', 'k', 's', 'K', 'S', '\u1e9e', 'ß'];
const str = (n: number, nl = false) => Array.from({ length: int(0, n) }, () => (nl && rand() < 0.1 ? '\n' : pick(TOK))).join('');
const N = 3000;
const redactCases = Array.from({ length: N }, () => str(8, true));
const redactLinesCases = Array.from({ length: 800 }, () => Array.from({ length: int(0, 6) }, () => str(5)));
const normalizeCases = Array.from({ length: N }, () => str(8, true));
const similarity = Array.from({ length: 1000 }, () => { const a = str(5), b = rand() < 0.3 ? a + pick(TOK) : str(5); return { a, b, expected: lineSimilarity(a, b) }; });
const hashes = Array.from({ length: 300 }, () => { const m = () => Array.from({ length: int(0, 3) }, () => str(4)); const [before, lines, after] = [m(), m(), m()]; return { before, lines, after, expected: snapshotHash(before, lines, after) }; });
const line = () => rand() < 0.3 ? pick(['', '}', ');', '  }', '{']) : `${pick(['let', 'const', 'fn', 'return', 'é', '🎉'])} ${pick(['a', 'value', 'item', 'x1'])}${int(0, 6)} = ${pick(['compute', 'call', 'get'])}(${int(0, 4)})${pick(['', ';', ' ', '\t', '\r', ' // é', str(2)])}`;
function mutate(lines: string[]): string[] {
  const out = [...lines]; const ops = int(0, 5);
  for (let k = 0; k < ops; k++) { const i = int(0, Math.max(0, out.length - 1));
    switch (pick(['insert', 'delete', 'edit', 'ws', 'dup', 'prepend', 'swap', 'trunc'])) {
      case 'insert': out.splice(i, 0, ...Array.from({ length: int(1, 50) }, line)); break;
      case 'delete': out.splice(i, int(1, 4)); break;
      case 'edit': if (out[i] !== undefined) out[i] = out[i]!.replace(/[a-z]+/, (m) => m + pick(['X', 'é', '1'])); break;
      case 'ws': if (out[i] !== undefined) out[i] = pick(['    ', '\u00a0', '\ufeff', '\u0085']) + out[i]!.trim() + '  '; break;
      case 'dup': out.splice(i, 0, ...out.slice(i, i + int(1, 3))); break;
      case 'prepend': out.unshift('// header'); break;
      case 'swap': if (i + 1 < out.length) [out[i], out[i + 1]] = [out[i + 1]!, out[i]!]; break;
      case 'trunc': out.length = Math.min(out.length, int(0, out.length)); break;
    } }
  return out;
}
const anchors = [];
for (let n = 0; n < 3000; n++) {
  const file = Array.from({ length: int(1, 40) }, line);
  const sep = pick(['\n', '\n', '\r\n']);
  const text = file.join(sep) + pick(['', sep, sep, '\r', '\n\n']);
  const lines = splitLines(text);
  if (!lines.length) continue;
  const start = int(1, lines.length); const end = Math.min(lines.length, start + int(0, 5));
  const withCols = rand() < 0.3;
  const anchor = makeAnchor({ path: 'f', side: 'new', rev: 'WORKTREE', startLine: start, endLine: end, fileText: text, ...(withCols ? { startCol: int(1, 30), endCol: int(1, 60) } : {}) });
  const target = rand() < 0.1 ? text : rand() < 0.05 ? '' : mutate(lines).join(pick(['\n', '\r\n'])) + pick(['\n', '']);
  anchors.push({ fileText: text, startLine: start, endLine: end, startCol: anchor.startCol ?? null, endCol: anchor.endCol ?? null, anchor, target, expected: resolveAnchor(anchor, target) });
}
process.stdout.write(JSON.stringify({ redact: redactCases.map((input) => ({ input, expected: redact(input) })), redactLines: redactLinesCases.map((input) => ({ input, expected: redactLines(input) })),
  normalize: normalizeCases.map((input) => ({ input, expected: normalize(input) })), similarity, snapshotHash: hashes, anchors, reducer: null }));
