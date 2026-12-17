/**
 * Local diff viewer: HTTP server bound to 127.0.0.1 only.
 *
 * Security model (the browser is the only client, but other local pages and processes exist):
 *  - Bound to 127.0.0.1, random port by default.
 *  - A random token is handed out in the launch URL and exchanged for an HttpOnly SameSite=Strict
 *    cookie named for this port (cookies are shared across ports of one host, so each viewer keeps
 *    its own); every API call requires the cookie (or the X-Reviewal-Token header). The launch URL
 *    stays valid for the life of the viewer, so it can be opened again; the token dies with it.
 *  - Host header must be 127.0.0.1:<port> or localhost:<port> (DNS-rebinding defence).
 *  - Mutating requests require a custom header, which forces a CORS preflight we never approve.
 *  - Strict CSP; the page loads nothing but its own two static files. No external assets.
 */
import { randomBytes, timingSafeEqual } from 'node:crypto';
import { spawn } from 'node:child_process';
import { readFileSync, watch, type FSWatcher } from 'node:fs';
import { createServer, type IncomingMessage, type ServerResponse } from 'node:http';
import type { AddressInfo } from 'node:net';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { gitDiff, type FileDiff } from '../diff.ts';
import { shortSha } from '../git.ts';
import { SEVERITIES, WORKTREE, type Severity, type Side } from '../schema.ts';
import { UsageError, Workspace } from '../workspace.ts';
import type { Anchor } from '../schema.ts';

const STATIC_DIR = join(fileURLToPath(new URL('.', import.meta.url)), 'static');
const STATIC: Record<string, string> = {
  '/': 'index.html',
  '/app.js': 'app.js',
  '/app.css': 'app.css',
};
const MIME: Record<string, string> = { html: 'text/html; charset=utf-8', js: 'text/javascript; charset=utf-8', css: 'text/css; charset=utf-8' };

export const CSP = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'self' data:; " +
  "base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

export interface ViewerOptions {
  from: string;
  to: string;
  paths: string[];
  browser: boolean;
  port?: number;
  walkthrough?: string;
  /** Lines of context around changes (default 3; the UI can request full files). */
  context?: number;
}

export interface Viewer {
  url: string;
  port: number;
  token: string;
  close(): Promise<void>;
  closed: Promise<void>;
}

interface PlacedItem {
  id: string;
  side: Side;
  startLine: number;
  endLine: number;
  outdated: boolean;
  method?: string;
  confidence?: number;
}

export function buildReview(ws: Workspace, o: Pick<ViewerOptions, 'from' | 'to' | 'paths' | 'walkthrough'>, context = 3) {
  const from = ws.rev(o.from);
  const to = ws.rev(o.to);
  const files: FileDiff[] = gitDiff(ws.repo, from, to, o.paths, context);
  const st = ws.state();
  const pathSet = new Set(files.flatMap((f) => [f.path, f.oldPath]));

  // Re-anchor every item into the revision of the side it lives on.
  const place = <T extends { id: string; anchor: Anchor }>(items: T[]) => {
    const relevant = items.filter((i) => pathSet.has(i.anchor.path));
    const out: (T & { place: PlacedItem })[] = [];
    for (const side of ['old', 'new'] as const) {
      const target = side === 'new' ? to : from;
      const sideItems = relevant.filter((i) => i.anchor.side === side);
      for (const { item, at } of ws.locate(sideItems, target)) {
        const place: PlacedItem = {
          id: item.id, side, startLine: at?.startLine ?? item.anchor.startLine, endLine: at?.endLine ?? item.anchor.endLine, outdated: !at,
        };
        if (at) {
          place.method = at.method;
          place.confidence = at.confidence;
        }
        out.push({ ...item, place });
      }
    }
    return out;
  };

  const walkthroughs = [...st.walkthroughs.values()]
    .filter((w) => (o.walkthrough ? w.id.startsWith(o.walkthrough) : true))
    .map((w) => ({ ...w, steps: place(w.steps) }));

  return {
    from, to,
    fromLabel: shortSha(from), toLabel: shortSha(to),
    files,
    annotations: place([...st.annotations.values()]),
    highlights: place([...st.highlights.values()]),
    walkthroughs,
    activeWalkthrough: o.walkthrough ? walkthroughs[0]?.id ?? null : null,
    actor: ws.actor,
    version: ws.store.version(),
  };
}

function send(res: ServerResponse, status: number, body: string | Buffer, type = 'application/json; charset=utf-8'): void {
  res.writeHead(status, {
    'Content-Type': type,
    'Content-Security-Policy': CSP,
    'X-Content-Type-Options': 'nosniff',
    'Referrer-Policy': 'no-referrer',
    'Cross-Origin-Resource-Policy': 'same-origin',
    'Cross-Origin-Opener-Policy': 'same-origin',
    'Cache-Control': 'no-store',
  });
  res.end(body);
}

const json = (res: ServerResponse, status: number, v: unknown) => send(res, status, JSON.stringify(v));

async function readBody(req: IncomingMessage, limit = 1 << 20): Promise<unknown> {
  let size = 0;
  const chunks: Buffer[] = [];
  for await (const c of req) {
    size += (c as Buffer).length;
    if (size > limit) throw new UsageError('request body too large');
    chunks.push(c as Buffer);
  }
  return chunks.length ? JSON.parse(Buffer.concat(chunks).toString('utf8')) : {};
}

function safeEq(a: string, b: string): boolean {
  const x = Buffer.from(a);
  const y = Buffer.from(b);
  return x.length === y.length && timingSafeEqual(x, y);
}

function cookieToken(req: IncomingMessage, port: number): string | undefined {
  const m = (req.headers.cookie ?? '').match(new RegExp(`(?:^|;\\s*)rv_${port}=([a-f0-9]+)`));
  return m?.[1];
}

export async function openViewer(ws: Workspace, o: ViewerOptions): Promise<Viewer> {
  // Validate revisions up-front so errors surface in the CLI, not in the browser.
  ws.rev(o.from);
  ws.rev(o.to);
  const token = randomBytes(24).toString('hex');
  // Viewer actions are the human's, whichever agent launched the viewer.
  const humanWs = new Workspace(ws.repo, { kind: 'human' });
  const clients = new Set<ServerResponse>();
  let port = 0;

  const server = createServer(async (req, res) => {
    try {
      const host = req.headers.host ?? '';
      if (host !== `127.0.0.1:${port}` && host !== `localhost:${port}`) return send(res, 421, 'bad host', 'text/plain');
      const url = new URL(req.url ?? '/', `http://${host}`);

      // Token exchange: ?t=<token> → cookie, then redirect to strip it from the address bar/history.
      const qt = url.searchParams.get('t');
      if (req.method === 'GET' && url.pathname === '/' && qt) {
        if (!safeEq(qt, token)) return send(res, 403, 'forbidden', 'text/plain');
        res.writeHead(303, {
          'Set-Cookie': `rv_${port}=${token}; HttpOnly; SameSite=Strict; Path=/`,
          Location: '/', 'Referrer-Policy': 'no-referrer', 'Cache-Control': 'no-store',
        });
        return res.end();
      }
      const presented = cookieToken(req, port) ?? (req.headers['x-reviewal-token'] as string | undefined) ?? '';
      if (!safeEq(presented, token)) return send(res, 403, 'forbidden: open the URL printed by `reviewal diff open`', 'text/plain');

      if (req.method === 'GET' && STATIC[url.pathname]) {
        const file = STATIC[url.pathname]!;
        return send(res, 200, readFileSync(join(STATIC_DIR, file)), MIME[file.split('.').pop()!]);
      }
      if (req.method === 'GET' && url.pathname === '/api/review') {
        const ctx = Math.min(Number(url.searchParams.get('context') ?? o.context ?? 3) || 3, 100000);
        const r: Parameters<typeof buildReview>[1] = { from: o.from, to: o.to, paths: o.paths };
        if (o.walkthrough) r.walkthrough = o.walkthrough;
        return json(res, 200, buildReview(ws, r, ctx));
      }
      if (req.method === 'GET' && url.pathname === '/api/events') {
        res.writeHead(200, {
          'Content-Type': 'text/event-stream', 'Cache-Control': 'no-store', Connection: 'keep-alive',
          'Content-Security-Policy': CSP, 'X-Content-Type-Options': 'nosniff', 'Cross-Origin-Resource-Policy': 'same-origin',
        });
        res.on('error', () => clients.delete(res));
        res.write('retry: 1000\n\n');
        clients.add(res);
        req.on('close', () => clients.delete(res));
        return;
      }
      if (req.method === 'POST' && url.pathname.startsWith('/api/')) {
        if (req.headers['x-reviewal'] !== '1') return send(res, 403, 'missing X-Reviewal header', 'text/plain');
        const body = (await readBody(req)) as Record<string, unknown>;
        const m = url.pathname.match(/^\/api\/annotations\/([A-Za-z0-9_.:-]+)\/(resolve|reopen|reply)$/);
        if (url.pathname === '/api/annotations') {
          const side = body.side === 'old' ? 'old' : 'new';
          const severity = SEVERITIES.includes(body.severity as Severity) ? (body.severity as Severity) : 'info';
          const a = humanWs.addAnnotation({
            path: String(body.path), side, rev: side === 'new' ? o.to : o.from,
            startLine: Number(body.startLine), endLine: Number(body.endLine ?? body.startLine),
            body: String(body.body ?? ''), severity, range: { from: o.from, to: o.to },
          });
          notify();
          return json(res, 200, a);
        }
        if (m) {
          const [, id, action] = m;
          const a = action === 'resolve' ? humanWs.resolve(id!) : action === 'reopen' ? humanWs.reopen(id!) : humanWs.reply(id!, String(body.body ?? ''));
          notify();
          return json(res, 200, a);
        }
      }
      return send(res, 404, 'not found', 'text/plain');
    } catch (err) {
      // Too late for an error response once one has begun (an SSE stream, a half-sent body).
      if (res.headersSent) return void res.destroy();
      const status = err instanceof UsageError || err instanceof SyntaxError ? 400 : 500;
      return json(res, status, { error: (err as Error).message });
    }
  });


  // A client that went away mid-write must not take the server down with it.
  const broadcast = (chunk: string) => {
    for (const c of clients) {
      try {
        if (c.destroyed || c.writableEnded) clients.delete(c);
        else c.write(chunk);
      } catch {
        clients.delete(c);
      }
    }
  };
  let lastVersion = ws.store.version();
  function notify(): void {
    lastVersion = ws.store.version();
    broadcast(`event: change\ndata: ${JSON.stringify({ version: lastVersion })}\n\n`);
  }
  let pending: NodeJS.Timeout | undefined;
  const debounced = () => {
    clearTimeout(pending);
    pending = setTimeout(notify, 50);
  };
  const watchers: FSWatcher[] = [];
  const tryWatch = (dir: string, opts: { recursive?: boolean }, filter: (f: string) => boolean) => {
    try {
      // A watcher can fail later too (EPERM, ENOSPC); unhandled, that would end the process.
      watchers.push(watch(dir, opts, (_e, f) => { if (f && filter(String(f))) debounced(); }).on('error', () => {}));
    } catch { /* platform without (recursive) fs.watch: the poll below still works */ }
  };
  tryWatch(ws.store.path.replace(/events\.jsonl$/, ''), {}, (f) => f.startsWith('events'));
  if (o.to === WORKTREE) tryWatch(ws.repo.root, { recursive: true }, (f) => !f.startsWith('.git') && !f.includes('node_modules'));
  // Poll fallback (also covers the store dir not existing yet).
  const poll = setInterval(() => { if (ws.store.version() !== lastVersion) notify(); }, 500);
  const keepalive = setInterval(() => broadcast(': ping\n\n'), 15000);

  const stopWatching = () => {
    clearInterval(poll);
    clearInterval(keepalive);
    clearTimeout(pending);
    for (const w of watchers) w.close();
  };
  try {
    await new Promise<void>((resolve, reject) => {
      server.once('error', reject);
      server.listen(o.port ?? 0, '127.0.0.1', () => resolve());
    });
  } catch (err) {
    // The port is taken: leave no timer or watcher behind to keep the process alive.
    stopWatching();
    throw err;
  }
  port = (server.address() as AddressInfo).port;
  const url = `http://127.0.0.1:${port}/?t=${token}`;

  let resolveClosed!: () => void;
  const closed = new Promise<void>((r) => { resolveClosed = r; });
  const close = async () => {
    stopWatching();
    for (const c of clients) c.end();
    // close() only stops accepting; it waits for open keep-alive sockets (a browser tab) unless
    // they are closed too.
    const stopped = new Promise<void>((r) => server.close(() => r()));
    server.closeAllConnections();
    await stopped;
    resolveClosed();
  };

  if (o.browser) openBrowser(url);
  return { url, port, token, close, closed };
}

/** Open the system browser. Local process spawn only; no network involved. */
export function openBrowser(url: string): void {
  // Only ever a viewer's own address: nothing else is handed to the system.
  if (!/^http:\/\/127\.0\.0\.1:\d+\/[A-Za-z0-9\/?&=#%._:-]*$/.test(url)) return;
  const cmd = process.platform === 'darwin' ? 'open' : process.platform === 'win32' ? 'rundll32' : 'xdg-open';
  // No shell on Windows (`cmd /c start` would interpret &, |, ^ and %VAR% in the URL).
  const args = process.platform === 'win32' ? ['url.dll,FileProtocolHandler', url] : [url];
  try {
    spawn(cmd, args, { stdio: 'ignore', detached: true }).on('error', () => {}).unref();
  } catch { /* headless: the URL is printed anyway */ }
}
