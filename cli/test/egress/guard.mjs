// Egress guard, loaded with `node --import` (and inherited by child node processes via NODE_OPTIONS).
// Blocks and records any attempt to reach a non-loopback address, any DNS lookup, and any
// subprocess that could talk to the network (gh, curl, git push/fetch/clone/…).
import { appendFileSync } from 'node:fs';
import net from 'node:net';
import dns from 'node:dns';
import cp from 'node:child_process';
import { syncBuiltinESMExports } from 'node:module';

const LOG = process.env.LD_EGRESS_LOG;
const SPAWN_LOG = process.env.LD_SPAWN_LOG;
function violation(kind, detail) {
  if (LOG) appendFileSync(LOG, JSON.stringify({ pid: process.pid, kind, detail }) + '\n');
  const e = new Error(`egress blocked: ${kind} ${detail}`);
  e.code = 'EGRESS_BLOCKED';
  return e;
}
const LOOPBACK = new Set(['127.0.0.1', '::1', 'localhost', '::ffff:127.0.0.1']);

const origConnect = net.Socket.prototype.connect;
net.Socket.prototype.connect = function (...args) {
  // net.connect() passes its normalized [options, cb] array as the first argument.
  const first = Array.isArray(args[0]) ? args[0][0] : args[0];
  const o = typeof first === 'object' && first !== null ? first : { port: first, host: typeof args[1] === 'string' ? args[1] : undefined };
  if (o.path === undefined) {
    const host = o.host ?? 'localhost';
    if (!LOOPBACK.has(host)) {
      const err = violation('connect', `${host}:${o.port}`);
      process.nextTick(() => this.destroy(err));
      return this;
    }
  }
  return origConnect.apply(this, args);
};

for (const fn of ['lookup', 'resolve', 'resolve4', 'resolve6', 'resolveAny', 'resolveTxt', 'resolveSrv']) {
  const orig = dns[fn];
  dns[fn] = function (host, ...rest) {
    if (fn === 'lookup' && LOOPBACK.has(host)) return orig.call(this, host, ...rest);
    const cb = rest.find((x) => typeof x === 'function');
    const err = violation('dns', `${fn} ${host}`);
    if (cb) process.nextTick(() => cb(err));
    else throw err;
  };
}
for (const fn of ['lookup', 'resolve', 'resolve4', 'resolve6']) {
  const orig = dns.promises[fn];
  dns.promises[fn] = async (host, ...rest) => {
    if (fn === 'lookup' && LOOPBACK.has(host)) return orig(host, ...rest);
    throw violation('dns', `${fn} ${host}`);
  };
}

const origFetch = globalThis.fetch;
globalThis.fetch = async (input, init) => {
  const url = new URL(typeof input === 'string' ? input : input.url);
  if (!LOOPBACK.has(url.hostname.replace(/^\[|\]$/g, ''))) throw violation('fetch', url.href);
  return origFetch(input, init);
};

const NET_GIT = new Set(['push', 'fetch', 'pull', 'clone', 'ls-remote', 'submodule', 'remote']);
function checkSpawn(file, args) {
  const name = String(file).split('/').pop();
  const argv = Array.isArray(args) ? args.map(String) : [];
  if (SPAWN_LOG) appendFileSync(SPAWN_LOG, JSON.stringify({ name, argv: argv.slice(0, 3) }) + '\n');
  if (name === process.execPath.split('/').pop()) return;
  if (name === 'git') {
    if (argv.some((a) => NET_GIT.has(a))) throw violation('spawn', `git ${argv.join(' ')}`);
    return;
  }
  throw violation('spawn', `${name} ${argv.join(' ')}`);
}
for (const fn of ['spawn', 'spawnSync', 'execFile', 'execFileSync']) {
  const orig = cp[fn];
  cp[fn] = function (file, args, ...rest) {
    checkSpawn(file, args);
    return orig.call(this, file, args, ...rest);
  };
}
for (const fn of ['exec', 'execSync']) {
  cp[fn] = function (cmd) { throw violation('spawn', `shell: ${cmd}`); };
}
syncBuiltinESMExports();
