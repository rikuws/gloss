import { spawn, type ChildProcessWithoutNullStreams } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const CLI = fileURLToPath(new URL('../src/cli.ts', import.meta.url));

/** Minimal LSP client over stdio (Content-Length framing) for tests. */
export class LspClient {
  proc: ChildProcessWithoutNullStreams;
  private buf = Buffer.alloc(0);
  private id = 0;
  private pending = new Map<number, (v: any) => void>();
  private waiters: { method: string; pred: (p: any) => boolean; resolve: (p: any) => void }[] = [];
  notifications: { method: string; params: any }[] = [];
  serverRequests: { method: string; params: any }[] = [];

  constructor(cwd: string) {
    this.proc = spawn(process.execPath, [CLI, 'lsp'], { cwd });
    this.proc.stdout.on('data', (c: Buffer) => this.onData(c));
  }

  private onData(c: Buffer) {
    this.buf = Buffer.concat([this.buf, c]);
    for (;;) {
      const sep = this.buf.indexOf('\r\n\r\n');
      if (sep < 0) return;
      const len = Number(/Content-Length: (\d+)/i.exec(this.buf.subarray(0, sep).toString())![1]);
      if (this.buf.length < sep + 4 + len) return;
      const msg = JSON.parse(this.buf.subarray(sep + 4, sep + 4 + len).toString('utf8'));
      this.buf = this.buf.subarray(sep + 4 + len);
      if (msg.id !== undefined && !msg.method) this.pending.get(msg.id)?.(msg.result ?? msg.error);
      else if (msg.method && msg.id !== undefined) { // server→client requests
        this.serverRequests.push({ method: msg.method, params: msg.params });
        this.send({ jsonrpc: '2.0', id: msg.id, result: msg.method === 'window/showDocument' ? { success: true } : null });
      }
      else if (msg.method) {
        this.notifications.push(msg);
        this.waiters = this.waiters.filter((w) => {
          if (w.method === msg.method && w.pred(msg.params)) { w.resolve(msg.params); return false; }
          return true;
        });
      }
    }
  }

  private send(m: object) {
    const s = JSON.stringify(m);
    this.proc.stdin.write(`Content-Length: ${Buffer.byteLength(s)}\r\n\r\n${s}`);
  }

  request(method: string, params: unknown): Promise<any> {
    const id = ++this.id;
    this.send({ jsonrpc: '2.0', id, method, params });
    return new Promise((r) => this.pending.set(id, r));
  }

  notify(method: string, params: unknown) { this.send({ jsonrpc: '2.0', method, params }); }

  waitFor(method: string, pred: (p: any) => boolean = () => true, ms = 4000): Promise<any> {
    const hit = this.notifications.find((n) => n.method === method && pred(n.params));
    if (hit) return Promise.resolve(hit.params);
    return new Promise((resolve, reject) => {
      const t = setTimeout(() => reject(new Error(`timeout waiting for ${method}`)), ms);
      this.waiters.push({ method, pred, resolve: (p) => { clearTimeout(t); resolve(p); } });
    });
  }

  close() { this.proc.kill(); }
}
