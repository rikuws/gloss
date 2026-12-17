/**
 * Language server that surfaces Reviewal notes in any LSP editor (VS Code, JetBrains via LSP4IJ, Neovim…).
 *
 * Editors differ in what custom UI they allow, so everything goes through standard LSP surfaces:
 *  - inlay hints (end of line): "💬 claude-code with opus: <message> · View thread ›" for open notes,
 *    "🤖 claude-code · opus · 2 hours ago" agent blame, walkthrough steps and highlight labels.
 *    Each hint carries a Markdown tooltip with the full thread.
 *  - diagnostics: open annotations only (severity mapped), so they show in problem lists and status bars
 *  - hover: the full thread card for notes under the cursor
 *  - code actions / code lens: "View thread" (opens the local viewer via window/showDocument) and "Resolve"
 *  - live: watches the event log and refreshes when an agent adds or resolves a note
 *
 * Anchors are re-located against the *editor buffer*, so notes follow unsaved edits.
 */
import { existsSync, watch, type FSWatcher } from 'node:fs';
import { dirname, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  CodeActionKind, createConnection, DiagnosticSeverity, InlayHint, MarkupKind, ProposedFeatures, TextDocuments,
  TextDocumentSyncKind, type CodeAction, type CodeLens, type Connection, type Diagnostic, type Hover,
  type InlayHintLabelPart, type MarkupContent,
} from 'vscode-languageserver/node';
import { TextDocument } from 'vscode-languageserver-textdocument';
import { prepare, resolveAnchor, type Resolved } from './anchor.ts';
import { blameFile, type BlameLine } from './blame.ts';
import { openRepo, tryGit } from './git.ts';
import { WORKTREE, type Actor, type Anchor, type Severity } from './schema.ts';
import type { Annotation, State } from './state.ts';
import { Workspace } from './workspace.ts';

export const RESOLVE_COMMAND = 'reviewal.resolve';
export const OPEN_THREAD_COMMAND = 'reviewal.openThread';

const DEFAULT_SEVERITY: Record<Severity, DiagnosticSeverity> = {
  info: DiagnosticSeverity.Information,
  suggestion: DiagnosticSeverity.Information,
  warning: DiagnosticSeverity.Warning,
  blocker: DiagnosticSeverity.Error,
};

export interface LspOptions {
  severity: Record<Severity, DiagnosticSeverity>;
  /** Show agent-blame inlay hints (default true). */
  blame: boolean;
  /** Show walkthrough steps and highlights as inlay hints (default true). */
  steps: boolean;
  /** Max characters of a note shown inline (default 90). */
  inlineWidth: number;
}

const DEFAULTS: LspOptions = { severity: DEFAULT_SEVERITY, blame: true, steps: true, inlineWidth: 90 };

interface RepoCtx {
  ws: Workspace;
  version: string;
  state: State;
  watcher?: FSWatcher;
}

export interface NoteAt {
  kind: 'annotation' | 'highlight' | 'step';
  id: string;
  at: Resolved;
  /** Diagnostics are produced for annotations only. */
  diagnostic?: Diagnostic;
  hint: InlayHint;
  hover: string;
}

// ---------------------------------------------------------------- formatting helpers

export function relativeTime(iso: string, now = Date.now()): string {
  const s = Math.max(0, Math.round((now - Date.parse(iso)) / 1000));
  const units: [number, string][] = [[31536000, 'year'], [2592000, 'month'], [604800, 'week'], [86400, 'day'], [3600, 'hour'], [60, 'minute']];
  for (const [secs, name] of units) {
    const n = Math.floor(s / secs);
    if (n >= 1) return `${n} ${name}${n === 1 ? '' : 's'} ago`;
  }
  return 'just now';
}

/** "claude-code with opus" / "Dev Human" / "@octo". */
export function byline(a: Actor): string {
  if (a.kind === 'github') return `@${a.name}`;
  return a.model ? `${a.name} with ${a.model}` : a.name;
}

const icon = (a: Actor) => (a.kind === 'agent' ? '🤖' : a.kind === 'github' ? '🐙' : '👤');

function oneLine(text: string, width: number): string {
  const first = text.split('\n').find((l) => l.trim())?.trim() ?? '';
  return first.length > width ? first.slice(0, width - 1).trimEnd() + '…' : first;
}

/** The thread card used for hovers and inlay-hint tooltips. */
export function threadCard(a: Annotation, now = Date.now()): string {
  const head = `${icon(a.actor)} **${byline(a.actor)}** · ${a.severity} · ${relativeTime(a.createdAt, now)}`;
  const replies = a.replies.map((r) => `\n\n---\n${icon(r.actor)} **${byline(r.actor)}** · ${relativeTime(r.ts, now)}\n\n${r.body}`).join('');
  const session = a.actor.session ? `\n\n<sub>session ${a.actor.session}</sub>` : '';
  return `${head}\n\n${a.body}${replies}${session}\n\n---\n_View thread_ opens it in the Reviewal viewer · _Resolve_ is a code action`;
}

const md = (value: string): MarkupContent => ({ kind: MarkupKind.Markdown, value });

// ---------------------------------------------------------------- pure core

/** Compute notes for one document text. Exported for tests and benchmarks. */
export function notesForDocument(state: State, path: string, text: string, opts: Partial<LspOptions> = {}, root = ''): NoteAt[] {
  const o = { ...DEFAULTS, ...opts };
  const out: NoteAt[] = [];
  const lines = prepare(text).lines;
  const eol = (line: number) => lines[line - 1]?.length ?? 0;
  // LSP positions are uinteger (< 2^31) and strict clients parse them as u32: never send a sentinel like
  // MAX_SAFE_INTEGER for "end of line". JS string length is in UTF-16 units, as LSP expects by default.
  const range = (at: Resolved) => ({
    start: { line: at.startLine - 1, character: (at.startCol ?? 1) - 1 },
    end: { line: at.endLine - 1, character: at.endCol ?? eol(at.endLine) },
  });
  const hintAt = (line: number, label: InlayHintLabelPart[]): InlayHint => ({
    position: { line: line - 1, character: eol(line) }, label, paddingLeft: true,
  });
  const locate = (anchor: Anchor) => (anchor.path === path && anchor.side === 'new' ? resolveAnchor(anchor, text) : null);

  for (const a of state.annotations.values()) {
    if (a.status !== 'open') continue;
    const at = locate(a.anchor);
    if (!at) continue;
    const card = threadCard(a);
    const replies = a.replies.length ? ` · ${a.replies.length} repl${a.replies.length === 1 ? 'y' : 'ies'}` : '';
    out.push({
      kind: 'annotation', id: a.id, at,
      diagnostic: {
        range: range(at), severity: o.severity[a.severity], source: 'reviewal', code: a.id.slice(0, 14),
        message: `${byline(a.actor)}: ${a.body}${a.replies.map((r) => `\n↳ ${byline(r.actor)}: ${r.body}`).join('')}` +
          `${at.method === 'fuzzy' ? ` (re-anchored, ${Math.round(at.confidence * 100)}%)` : ''}`,
        data: { id: a.id, kind: 'annotation' },
      },
      hint: hintAt(at.startLine, [
        { value: `💬 ${byline(a.actor)}: `, tooltip: md(card) },
        { value: oneLine(a.body, o.inlineWidth) + replies, tooltip: md(card) },
        { value: '  View thread ›', tooltip: 'Open this thread in the Reviewal viewer', command: { title: 'View thread', command: OPEN_THREAD_COMMAND, arguments: [root, a.id] } },
      ]),
      hover: card,
    });
  }
  if (o.steps) {
    for (const h of state.highlights.values()) {
      const at = locate(h.anchor);
      if (!at) continue;
      const tip = `${icon(h.actor)} **${byline(h.actor)}** highlighted this · ${relativeTime(h.createdAt)}${h.label ? `\n\n${h.label}` : ''}`;
      out.push({
        kind: 'highlight', id: h.id, at,
        hint: hintAt(at.startLine, [{ value: `▌ ${h.label ? oneLine(h.label, o.inlineWidth) + ' · ' : ''}${byline(h.actor)}`, tooltip: md(tip) }]),
        hover: tip,
      });
    }
    for (const w of state.walkthroughs.values()) {
      for (const s of w.steps) {
        const at = locate(s.anchor);
        if (!at) continue;
        const tip = `**${w.title}** · step ${s.n} of ${w.steps.length} · ${icon(s.actor)} ${byline(s.actor)}\n\n${s.body}`;
        out.push({
          kind: 'step', id: s.id, at,
          hint: hintAt(at.startLine, [{ value: `▸ ${s.n}/${w.steps.length} ${oneLine(s.body, o.inlineWidth)}`, tooltip: md(tip) }]),
          hover: tip,
        });
      }
    }
  }
  return out;
}

/** One inlay hint per contiguous agent-authored range: "🤖 claude-code · opus · 2 hours ago · "prompt"". */
export function blameHints(lines: BlameLine[], now = Date.now()): InlayHint[] {
  const hints: InlayHint[] = [];
  let prevKey = '';
  for (const l of lines) {
    const a = l.agent ?? l.pending;
    const name = l.agent?.agent ?? l.pending?.agent;
    const key = a && name ? `${name}\0${a.session ?? ''}\0${a.prompt ?? ''}\0${l.commit ?? 'wt'}` : '';
    if (key && key !== prevKey) {
      const ts = l.agent?.ts ?? l.pending?.ts;
      const when = ts ? relativeTime(ts, now) : '';
      const bits = [name!, a!.model, when, l.commit ? l.commit.slice(0, 7) : 'uncommitted'].filter(Boolean).join(' · ');
      const tip = [
        `🤖 **${name}**${a!.model ? ` with **${a!.model}**` : ''}${when ? ` · ${when}` : ''}`,
        a!.prompt ? `\n\n> ${a!.prompt}` : '',
        `\n\n${l.commit ? `commit \`${l.commit.slice(0, 12)}\`` : 'not committed yet'}${a!.session ? ` · session \`${a!.session}\`` : ''}`,
        '\n\n<sub>Reviewal agent blame · `reviewal blame <file>`</sub>',
      ].join('');
      hints.push({
        position: { line: l.line - 1, character: l.text.length },
        label: [{ value: `🤖 ${bits}${a!.prompt ? ` · "${oneLine(a!.prompt, 50)}"` : ''}`, tooltip: md(tip) }],
        paddingLeft: true,
      });
    }
    prevKey = key;
  }
  return hints;
}

// ---------------------------------------------------------------- server

/** Starts serving `connection`. Returns what stops everything it started (viewers, watchers, timers). */
export function startLanguageServer(connection: Connection): () => Promise<void> {
  const documents = new TextDocuments(TextDocument);
  const repos = new Map<string, RepoCtx>(); // by repo root
  const dirToRoot = new Map<string, string | null>();
  const timers = new Map<string, NodeJS.Timeout>();
  const blameCache = new Map<string, { version: number; storeVersion: string; at: number; hints: InlayHint[] }>();
  const viewers = new Map<string, Promise<{ url: string; close(): Promise<void> }>>();
  const polls: NodeJS.Timeout[] = [];
  let opts: LspOptions = { ...DEFAULTS };
  let canShowDocument = false;

  const ctxFor = (uri: string): { ctx: RepoCtx; path: string } | null => {
    if (!uri.startsWith('file:')) return null;
    const file = fileURLToPath(uri);
    const dir = dirname(file);
    if (!dirToRoot.has(dir)) {
      try { dirToRoot.set(dir, openRepo(dir).root); } catch { dirToRoot.set(dir, null); }
    }
    const root = dirToRoot.get(dir);
    if (!root) return null;
    let ctx = repos.get(root);
    if (!ctx) {
      const ws = Workspace.open(root, { kind: 'human' });
      ctx = { ws, version: ws.store.version(), state: ws.state() };
      repos.set(root, ctx);
      watchRepo(ctx);
    }
    const rel = relative(ctx.ws.repo.root, file).split('\\').join('/');
    if (rel.startsWith('..')) return null;
    return { ctx, path: rel };
  };

  const refresh = (ctx: RepoCtx): boolean => {
    const v = ctx.ws.store.version();
    if (v === ctx.version) return false;
    ctx.version = v;
    ctx.state = ctx.ws.state();
    return true;
  };

  const notesFor = (doc: TextDocument): NoteAt[] => {
    const c = ctxFor(doc.uri);
    if (!c) return [];
    refresh(c.ctx);
    return notesForDocument(c.ctx.state, c.path, doc.getText(), opts, c.ctx.ws.repo.root);
  };

  const blameFor = (doc: TextDocument): InlayHint[] => {
    if (!opts.blame) return [];
    const c = ctxFor(doc.uri);
    if (!c) return [];
    const cached = blameCache.get(doc.uri);
    // Blame changes with the buffer, the event log, commits and pending agent records; the last two are
    // covered by a short TTL instead of extra file watching.
    const storeVersion = c.ctx.ws.store.version();
    if (cached && cached.version === doc.version && cached.storeVersion === storeVersion && Date.now() - cached.at < 5000) return cached.hints;
    let hints: InlayHint[] = [];
    try {
      hints = blameHints(blameFile(c.ctx.ws, c.path, doc.getText()));
    } catch { /* not blameable (binary, outside history): no hints */ }
    blameCache.set(doc.uri, { version: doc.version, storeVersion, at: Date.now(), hints });
    return hints;
  };

  const publish = (doc: TextDocument) => {
    const diagnostics = notesFor(doc).flatMap((n) => (n.diagnostic ? [n.diagnostic] : []));
    void connection.sendDiagnostics({ uri: doc.uri, version: doc.version, diagnostics });
  };
  const schedule = (doc: TextDocument, ms = 40) => {
    clearTimeout(timers.get(doc.uri));
    timers.set(doc.uri, setTimeout(() => { timers.delete(doc.uri); publish(doc); }, ms));
  };
  const refreshAll = (ctx: RepoCtx) => {
    for (const d of documents.all()) if (ctxFor(d.uri)?.ctx === ctx) schedule(d, 20);
    // Ask the editor to re-request hints/lenses (editors that support refresh do).
    void connection.languages.inlayHint.refresh().catch(() => {});
    void connection.sendRequest('workspace/codeLens/refresh').catch(() => {});
  };

  function watchRepo(ctx: RepoCtx): void {
    const dir = ctx.ws.store.path.replace(/events\.jsonl$/, '');
    const onChange = () => { if (refresh(ctx)) refreshAll(ctx); };
    try {
      if (existsSync(dir)) ctx.watcher = watch(dir, onChange).on('error', () => {});
    } catch { /* fall back to polling */ }
    const poll = setInterval(onChange, 1000);
    poll.unref();
    polls.push(poll);
  }

  async function openThread(root: string, id: string): Promise<{ url: string }> {
    const ctx = repos.get(root);
    if (!ctx) throw new Error(`unknown repository ${root}`);
    const a = ctx.ws.getAnnotation(id);
    const parent = a.anchor.rev === WORKTREE ? null : tryGit(root, ['rev-parse', '--verify', '--end-of-options', `${a.anchor.rev}~1`])?.trim();
    const from = a.range?.from ?? (a.anchor.rev === WORKTREE ? 'HEAD' : parent ?? a.anchor.rev);
    const to = a.range?.to ?? a.anchor.rev;
    const key = `${root}\0${from}\0${to}`;
    if (!viewers.has(key)) {
      const opening = import('./viewer/server.ts').then(({ openViewer }) =>
        openViewer(ctx.ws, { from, to, paths: [], browser: false }));
      viewers.set(key, opening);
      // A viewer that failed to open is not kept: the next click tries again.
      opening.catch(() => { if (viewers.get(key) === opening) viewers.delete(key); });
    }
    const v = await viewers.get(key)!;
    const url = `${v.url}#note-${encodeURIComponent(a.id)}`;
    // Editors handle an external showDocument by opening the URL in the browser.
    if (canShowDocument) await connection.window.showDocument({ uri: url, external: true });
    else (await import('./viewer/server.ts')).openBrowser(url);
    return { url };
  }

  connection.onInitialize((params) => {
    canShowDocument = Boolean(params.capabilities.window?.showDocument?.support);
    const init = (params.initializationOptions ?? {}) as {
      severity?: Partial<Record<Severity, keyof typeof DiagnosticSeverity>>; blame?: boolean; steps?: boolean; inlineWidth?: number;
    };
    opts = { ...DEFAULTS, severity: { ...DEFAULT_SEVERITY } };
    for (const [k, v] of Object.entries(init.severity ?? {})) if (v && v in DiagnosticSeverity) opts.severity[k as Severity] = DiagnosticSeverity[v] as DiagnosticSeverity;
    if (typeof init.blame === 'boolean') opts.blame = init.blame;
    if (typeof init.steps === 'boolean') opts.steps = init.steps;
    if (typeof init.inlineWidth === 'number') opts.inlineWidth = init.inlineWidth;
    return {
      capabilities: {
        textDocumentSync: TextDocumentSyncKind.Incremental,
        hoverProvider: true,
        inlayHintProvider: { resolveProvider: false },
        codeActionProvider: { codeActionKinds: [CodeActionKind.QuickFix] },
        codeLensProvider: { resolveProvider: false },
        executeCommandProvider: { commands: [RESOLVE_COMMAND, OPEN_THREAD_COMMAND] },
      },
      serverInfo: { name: 'reviewal', version: '0.2.0' },
    };
  });

  documents.onDidOpen((e) => publish(e.document));
  documents.onDidChangeContent((e) => schedule(e.document));
  documents.onDidClose((e) => {
    blameCache.delete(e.document.uri);
    void connection.sendDiagnostics({ uri: e.document.uri, diagnostics: [] });
  });

  connection.languages.inlayHint.on(({ textDocument, range }) => {
    const doc = documents.get(textDocument.uri);
    if (!doc) return [];
    const inRange = (h: InlayHint) => h.position.line >= range.start.line && h.position.line <= range.end.line;
    return [...notesFor(doc).map((n) => n.hint), ...blameFor(doc)].filter(inRange);
  });

  connection.onHover(({ textDocument, position }): Hover | null => {
    const doc = documents.get(textDocument.uri);
    if (!doc) return null;
    const line = position.line + 1;
    const hits = notesFor(doc).filter((n) => line >= n.at.startLine && line <= n.at.endLine);
    if (!hits.length) return null;
    return { contents: md(hits.map((h) => h.hover).join('\n\n---\n\n')) };
  });

  connection.onCodeAction(({ textDocument, range }): CodeAction[] => {
    const doc = documents.get(textDocument.uri);
    const c = doc && ctxFor(doc.uri);
    if (!doc || !c) return [];
    const root = c.ctx.ws.repo.root;
    const line = range.start.line + 1;
    return notesFor(doc)
      .filter((n) => n.kind === 'annotation' && line >= n.at.startLine && line <= n.at.endLine)
      .flatMap((n) => [
        { title: 'View Reviewal thread', kind: CodeActionKind.QuickFix, command: { title: 'View thread', command: OPEN_THREAD_COMMAND, arguments: [root, n.id] } },
        { title: 'Resolve Reviewal note', kind: CodeActionKind.QuickFix, ...(n.diagnostic ? { diagnostics: [n.diagnostic] } : {}), command: { title: 'Resolve', command: RESOLVE_COMMAND, arguments: [root, n.id] } },
      ]);
  });

  connection.onCodeLens(({ textDocument }): CodeLens[] => {
    const doc = documents.get(textDocument.uri);
    const c = doc && ctxFor(doc.uri);
    if (!doc || !c) return [];
    const root = c.ctx.ws.repo.root;
    return notesFor(doc).filter((n) => n.kind === 'annotation').flatMap((n) => {
      const pos = { start: { line: n.at.startLine - 1, character: 0 }, end: { line: n.at.startLine - 1, character: 0 } };
      const label = (n.hint.label as InlayHintLabelPart[]).slice(0, 2).map((p) => p.value).join('');
      return [
        { range: pos, command: { title: label, command: OPEN_THREAD_COMMAND, arguments: [root, n.id] } },
        { range: pos, command: { title: 'Resolve', command: RESOLVE_COMMAND, arguments: [root, n.id] } },
      ];
    });
  });

  connection.onExecuteCommand(async ({ command, arguments: args }) => {
    if (!args || args.length < 2) return null;
    const [root, id] = args as [string, string];
    if (command === OPEN_THREAD_COMMAND) {
      try {
        return await openThread(root, id);
      } catch (err) {
        void connection.window.showErrorMessage(`Reviewal: ${(err as Error).message}`);
        return null;
      }
    }
    if (command !== RESOLVE_COMMAND) return null;
    const ctx = repos.get(root);
    if (!ctx) return null;
    ctx.ws.resolve(id);
    refresh(ctx);
    for (const d of documents.all()) if (ctxFor(d.uri)?.ctx === ctx) publish(d);
    void connection.languages.inlayHint.refresh().catch(() => {});
    return { resolved: id };
  });

  // Leave nothing running when the editor goes: viewers hold a listening socket, watchers and
  // timers hold the event loop, and an orphaned server would otherwise never exit.
  const shutdown = async () => {
    for (const t of timers.values()) clearTimeout(t);
    for (const p of polls) clearInterval(p);
    for (const ctx of repos.values()) ctx.watcher?.close();
    const open = [...viewers.values()];
    viewers.clear();
    await Promise.all(open.map((v) => v.then((x) => x.close()).catch(() => {})));
  };
  connection.onShutdown(shutdown);
  connection.onExit(() => { void shutdown(); });

  documents.listen(connection);
  connection.listen();
  return shutdown;
}

export function runLanguageServer(): void {
  const shutdown = startLanguageServer(createConnection(ProposedFeatures.all, process.stdin, process.stdout));
  // An editor that crashed sends neither shutdown nor exit: its closed pipe is the signal.
  process.stdin.once('close', () => { void shutdown(); });
}
