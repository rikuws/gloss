import { test } from 'node:test';
import assert from 'node:assert/strict';
import { redact, containsSecret } from '../src/redact.ts';

const cases: [string, string][] = [
  ['token ghp_' + 'a'.repeat(36), 'ghp_'],
  ['github_pat_' + 'A'.repeat(30), 'github_pat_'],
  ['key sk-ant-' + 'x'.repeat(30), 'sk-ant-'],
  ['AKIAABCDEFGHIJKLMNOP', 'AKIA'],
  ['Authorization: Bearer abcdefghijklmnopqrstuvwxyz123', 'abcdefghijklmnop'],
  ['password = "hunter2hunter2"', 'hunter2'],
  ['API_KEY: s3cr3tvalue1234', 's3cr3t'],
  ['https://user:pa55word@example.com/repo.git', 'pa55word'],
  ['-----BEGIN RSA PRIVATE KEY-----\nMIIabc\n-----END RSA PRIVATE KEY-----', 'MIIabc'],
  ['eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U', 'eyJ'],
];

for (const [input, secret] of cases) {
  test(`redacts ${secret}`, () => {
    const out = redact(input);
    assert.ok(!out.includes(secret), out);
    assert.ok(out.includes('[REDACTED]'));
    assert.ok(containsSecret(input));
  });
}

test('leaves ordinary code alone', () => {
  const code = 'const password = getPassword();\nfunction apiKey() { return cfg.key }\nlet x = a + b;';
  assert.equal(redact(code), code);
});
