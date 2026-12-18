import { test } from 'node:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';

// test/vectors/core-v1.json is the contract other implementations (the Rust crate, `crates/reviewal_core`)
// are tested against. If the TS reference changes behaviour, this fails until the vectors are
// regenerated (node scripts/gen-vectors.ts > test/vectors/core-v1.json) and copied to the port.
test('cross-language vectors are current with the TypeScript reference', () => {
  const root = fileURLToPath(new URL('..', import.meta.url));
  const fresh = spawnSync(process.execPath, ['scripts/gen-vectors.ts'], { cwd: root, encoding: 'utf8', maxBuffer: 64 << 20 });
  assert.equal(fresh.status, 0, fresh.stderr);
  assert.equal(fresh.stdout, readFileSync(`${root}/test/vectors/core-v1.json`, 'utf8'));
});
