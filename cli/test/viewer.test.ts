import { test } from 'node:test';
import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { request } from 'node:http';
import { fileURLToPath } from 'node:url';
import { SAMPLE, tmpRepo } from './helpers.ts';
import { req } from './httputil.ts';
import { Workspace } from '../src/workspace.ts';
import { openViewer, buildReview } from '../src/viewer/server.ts';

function setup() {
  const r = tmpRepo();
  r.write('src/m.ts', SAMPLE);
  const c1 = r.commit('init');
  r.write('src/m.ts', SAMPLE.replace('return a - b;', 'return a - b; // checked'));
  r.write('src/new.ts', 'export const n = 1;\n');
  const c2 = r.commit('change');
  return { r, c1, c2 };
}

test('viewer enforces host, token, cookie, CSP and custom-header CSRF guard', async () => {
  const { r, c1, c2 } = setup();
  const ws = Workspace.open(r.dir, { kind: 'agent', name: 'claude-code' });
  const v = await openViewer(ws, { from: c1, to: c2, paths: [], browser: false });
  try {
    assert.equal((await req(v.port, '/', { headers: { Host: `evil.example:${v.port}` } })).status, 421, 'DNS-rebinding host rejected');
    assert.equal((await req(v.port, '/')).status, 403, 'no token');
    assert.equal((await req(v.port, '/?t=deadbeef')).status, 403, 'bad token');
    const ex = await req(v.port, `/?t=${v.token}`);
    assert.equal(ex.status, 303);
    const cookie = String(ex.headers['set-cookie']).split(';')[0]!;
    assert.match(String(ex.headers['set-cookie']), /HttpOnly; SameSite=Strict/);
    const page = await req(v.port, '/', { headers: { Cookie: cookie } });
    assert.equal(page.status, 200);
    assert.match(String(page.headers['content-security-policy']), /default-src 'none'/);
    assert.equal(page.headers['x-content-type-options'], 'nosniff');

    const review = JSON.parse((await req(v.port, '/api/review', { headers: { Cookie: cookie } })).body);
    assert.deepEqual(review.files.map((f: any) => f.path).sort(), ['src/m.ts', 'src/new.ts']);

    const post = (headers: Record<string, string>) => req(v.port, '/api/annotations', {
      method: 'POST', headers: { Cookie: cookie, 'Content-Type': 'application/json', ...headers },
      body: JSON.stringify({ path: 'src/m.ts', side: 'new', startLine: 8, body: 'why the comment?', severity: 'suggestion' }),
    });
    assert.equal((await post({})).status, 403, 'missing X-Reviewal header');
    const created = await post({ 'X-Reviewal': '1' });
    assert.equal(created.status, 200, created.body);
    const a = JSON.parse(created.body);
    assert.equal(a.actor.kind, 'human', 'viewer actions are the human\'s, not the launching agent\'s');
    assert.equal(a.anchor.rev, c2);
    const resolved = await req(v.port, `/api/annotations/${a.id}/resolve`, { method: 'POST', headers: { Cookie: cookie, 'X-Reviewal': '1' } });
    assert.equal(JSON.parse(resolved.body).status, 'resolved');
  } finally {
    await v.close();
  }
});

test('viewer pushes a change event when an agent writes a note', async () => {
  const { r, c1, c2 } = setup();
  const ws = Workspace.open(r.dir);
  ws.addAnnotation({ path: 'src/m.ts', startLine: 1, body: 'init store dir' });
  const v = await openViewer(ws, { from: c1, to: c2, paths: [], browser: false });
  try {
    const got = await new Promise<string>((resolve, reject) => {
      const t = setTimeout(() => reject(new Error('no SSE change event within 2s')), 2000);
      const rq = request({ host: '127.0.0.1', port: v.port, path: '/api/events', headers: { Host: `127.0.0.1:${v.port}`, Cookie: `rv_${v.port}=${v.token}` } }, (res) => {
        res.setEncoding('utf8');
        res.on('data', (c: string) => {
          if (c.includes('retry')) setTimeout(() => Workspace.open(r.dir, { kind: 'agent', name: 'other-agent' }).addAnnotation({ path: 'src/m.ts', startLine: 3, body: 'live' }), 20);
          if (c.includes('event: change')) { clearTimeout(t); rq.destroy(); resolve(c); }
        });
      });
      rq.on('error', () => {});
      rq.end();
    });
    assert.match(got, /event: change/);
  } finally {
    await v.close();
  }
});

test('review payload re-anchors notes made on an older commit into the diff head', () => {
  const { r, c1, c2 } = setup();
  const ws = Workspace.open(r.dir);
  ws.addAnnotation({ path: 'src/m.ts', startLine: 3, rev: c1, body: 'made on c1' });
  r.write('src/m.ts', '// pre\n' + readFileSync(`${r.dir}/src/m.ts`, 'utf8'));
  const c3 = r.commit('shift');
  const review = buildReview(ws, { from: c2, to: c3, paths: [] }, 3);
  const a = review.annotations[0]!;
  assert.equal(a.place.startLine, 4);
  assert.equal(a.place.outdated, false);
});

test('static viewer assets reference no external origins and never use innerHTML', () => {
  const dir = fileURLToPath(new URL('../src/viewer/static/', import.meta.url));
  for (const f of readdirSync(dir)) {
    const text = readFileSync(dir + f, 'utf8');
    assert.ok(!/https?:\/\//.test(text), `${f} references an external URL`);
    assert.ok(!/innerHTML|outerHTML|insertAdjacentHTML|document\.write/.test(text), `${f} uses an HTML sink`);
  }
});
