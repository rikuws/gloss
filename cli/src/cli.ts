#!/usr/bin/env node
/** `gloss` command-line entry point. */
import { parseArgs, type ParseArgsConfig } from 'node:util';
import { WORKTREE, type Actor, type Severity, type Side } from './schema.ts';
import { UsageError, Workspace, type AnchorInput } from './workspace.ts';
import { formatAnnotation, formatHighlight, formatWalkthrough } from './format.ts';

const HELP = `gloss — local-first agent code review (all data stays in your repo's .git dir)

Annotations
  annotate add <path>:<line>[-<end>] -m <text> [--severity info|suggestion|warning|blocker]
               [--side new|old] [--rev <rev>] [--range <from>..<to>] [--cols <start>-<end>]
  annotate list [--path <p>] [--status open|resolved|all] [--at <rev>]
  annotate reply <id> -m <text>
  annotate resolve <id> [-m <note>]
  annotate reopen <id>
Highlights
  highlight add <path>:<line>[-<end>] [--label <text>] [--group <g>] [--side/--rev/--range]
  highlight list
  highlight clear [<id>...] [--group <g>]          (no args: clear all)
Walkthroughs
  walkthrough create <from> [<to>] --title <t> [-- <paths>...]   (<to> defaults to the working tree)
  walkthrough step <walkthrough-id> <path>:<line>[-<end>] -m <text> [--side old|new]
  walkthrough list | walkthrough show <id>
Viewer / integrations
  open [<path>[:<line>]] [--dry-run]    show this repo in Gloss (default: first walkthrough step)
  diff [<from>] [<to>] [-- <paths>...] [--port <n>] [--no-browser] [--walkthrough <id>]
                                        review a diff in the browser (<from> defaults to HEAD,
                                        <to> to the working tree; "diff open" is the same)
  mcp                                   MCP server on stdio
  lsp                                   Language server on stdio (diagnostics/hover/code actions)
GitHub (only network use; runs the \`gh\` CLI with your existing auth)
  gh import <pr>                        import PR review comments as annotations
  gh export <pr> [<id>...] [--dry-run]  create a PENDING review from open annotations (you submit it)
Agent blame
  blame record [--commit <rev>] [--prompt <summary>] [-- <paths>...]
  blame attach [<rev>]                  attach pending records to a commit (post-commit hook)
  blame <file>                          show which agent session produced each line
Sharing (optional; git only)
  notes export | notes import           event log <-> refs/notes/gloss/*
  notes push [<remote>] | notes pull [<remote>]
  hooks install                         install post-commit hook for agent blame

Global options
  -C <dir>        run as if started in <dir>
  --json          machine-readable output
  --agent <name>  act as an agent (also GLOSS_AGENT); --session, --model (GLOSS_SESSION/MODEL)
  --human         act as the human git user
`;

const GLOBAL: NonNullable<ParseArgsConfig['options']> = {
  C: { type: 'string', short: 'C' },
  json: { type: 'boolean' },
  agent: { type: 'string' },
  session: { type: 'string' },
  model: { type: 'string' },
  human: { type: 'boolean' },
  help: { type: 'boolean', short: 'h' },
};

const OPTS: NonNullable<ParseArgsConfig['options']> = {
  ...GLOBAL,
  message: { type: 'string', short: 'm' },
  severity: { type: 'string' },
  side: { type: 'string' },
  rev: { type: 'string' },
  range: { type: 'string' },
  cols: { type: 'string' },
  path: { type: 'string' },
  status: { type: 'string' },
  at: { type: 'string' },
  label: { type: 'string' },
  group: { type: 'string' },
  title: { type: 'string' },
  port: { type: 'string' },
  'no-browser': { type: 'boolean' },
  walkthrough: { type: 'string' },
  'dry-run': { type: 'boolean' },
  commit: { type: 'string' },
  prompt: { type: 'string' },
  remote: { type: 'string' },
};

export interface Parsed {
  values: Record<string, string | boolean | undefined>;
  positionals: string[];
  /** Arguments after a literal `--` (paths). */
  rest: string[];
}

export function parse(argv: string[]): Parsed {
  const dd = argv.indexOf('--');
  const head = dd >= 0 ? argv.slice(0, dd) : argv;
  const rest = dd >= 0 ? argv.slice(dd + 1) : [];
  const { values, positionals } = parseArgs({ args: head, options: OPTS, allowPositionals: true, strict: true });
  return { values: values as Parsed['values'], positionals, rest };
}

/** Parse "path:12" / "path:12-20". */
export function parseLoc(s: string | undefined): { path: string; startLine: number; endLine?: number } {
  const m = s?.match(/^(.+?):(\d+)(?:-(\d+))?$/);
  if (!m) throw new UsageError(`expected <path>:<line>[-<end>], got "${s ?? ''}"`);
  const out: { path: string; startLine: number; endLine?: number } = { path: m[1]!, startLine: Number(m[2]) };
  if (m[3]) out.endLine = Number(m[3]);
  return out;
}

function parseRange(s: string | undefined): { from: string; to: string } | undefined {
  if (!s) return undefined;
  const m = s.match(/^(.+?)\.\.\.?(.*)$/);
  if (!m) throw new UsageError(`--range expects <from>..<to>`);
  return { from: m[1]!, to: m[2] || WORKTREE };
}

function anchorInput(p: Parsed, loc: string | undefined): AnchorInput {
  const a: AnchorInput = { ...parseLoc(loc) };
  const v = p.values;
  if (v.side !== undefined) {
    if (v.side !== 'old' && v.side !== 'new') throw new UsageError('--side must be old or new');
    a.side = v.side as Side;
  }
  if (typeof v.rev === 'string') a.rev = v.rev;
  const range = parseRange(v.range as string | undefined);
  if (range) a.range = range;
  if (typeof v.cols === 'string') {
    const m = v.cols.match(/^(\d+)(?:-(\d+))?$/);
    if (!m) throw new UsageError('--cols expects <start>[-<end>]');
    a.startCol = Number(m[1]);
    if (m[2]) a.endCol = Number(m[2]);
  }
  return a;
}

function actorFrom(v: Parsed['values']): Partial<Actor> | undefined {
  if (v.human) return { kind: 'human' };
  const a: Partial<Actor> = {};
  if (typeof v.agent === 'string') {
    a.kind = 'agent';
    a.name = v.agent;
  }
  if (typeof v.session === 'string') a.session = v.session;
  if (typeof v.model === 'string') a.model = v.model;
  return Object.keys(a).length ? a : undefined;
}

function need(v: unknown, what: string): string {
  if (typeof v !== 'string' || !v) throw new UsageError(`missing ${what}`);
  return v;
}

export interface Io {
  out: (s: string) => void;
  err: (s: string) => void;
}

export async function main(argv: string[], io: Io = { out: (s) => console.log(s), err: (s) => console.error(s) }): Promise<number> {
  let p: Parsed;
  try {
    p = parse(argv);
  } catch (err) {
    io.err(`gloss: ${(err as Error).message}\n\n${HELP}`);
    return 2;
  }
  let [cmd, sub, ...args] = p.positionals;
  // `gloss diff [<from> [<to>]]` is short for `gloss diff open ...`.
  if (cmd === 'diff' && sub !== 'open') {
    args = sub ? [sub, ...args] : [];
    sub = 'open';
  }
  const v = p.values;
  if (!cmd || v.help || cmd === 'help') {
    io.out(HELP);
    return 0;
  }
  const json = Boolean(v.json);
  const emit = (obj: unknown, text: () => string) => io.out(json ? JSON.stringify(obj, null, 2) : text());
  const cwd = typeof v.C === 'string' ? v.C : process.cwd();

  try {
    // Long-running servers: imported lazily so plain CLI calls stay fast.
    if (cmd === 'mcp') {
      const { runMcpServer } = await import('./mcp.ts');
      await runMcpServer(cwd);
      process.exit(0); // client disconnected: also stop any viewer this server started
    }
    if (cmd === 'lsp') {
      const { runLanguageServer } = await import('./lsp.ts');
      runLanguageServer();
      return 0;
    }

    const ws = Workspace.open(cwd, actorFrom(v));
    if (cmd === 'open') {
      const { openInIde } = await import('./open.ts');
      const r = openInIde(ws, sub, { dryRun: Boolean(v['dry-run']) });
      emit(r, () => r.opened ? `opened ${r.target} in Gloss` : `would run: ${r.ide} ${r.args.join(' ')}`);
      return 0;
    }
    switch (`${cmd} ${sub ?? ''}`.trim()) {
      case 'annotate add': {
        const sev = (v.severity as Severity | undefined) ?? 'info';
        const a = ws.addAnnotation({ ...anchorInput(p, args[0]), body: need(v.message, '-m <text>'), severity: sev });
        emit(a, () => `added ${a.id}`);
        return 0;
      }
      case 'annotate list': {
        const status = (v.status as 'open' | 'resolved' | 'all' | undefined) ?? 'open';
        const f: Parameters<typeof ws.listAnnotations>[0] = { status };
        if (typeof v.path === 'string') f.path = v.path;
        if (typeof v.at === 'string') f.target = v.at;
        const items = ws.listAnnotations(f);
        emit(items, () => items.length ? items.map(formatAnnotation).join('\n\n') : '(no annotations)');
        return 0;
      }
      case 'annotate reply': {
        const a = ws.reply(need(args[0], '<id>'), need(v.message, '-m <text>'));
        emit(a, () => `replied to ${a.id}`);
        return 0;
      }
      case 'annotate resolve': {
        const a = ws.resolve(need(args[0], '<id>'), v.message as string | undefined);
        emit(a, () => `resolved ${a.id}`);
        return 0;
      }
      case 'annotate reopen': {
        const a = ws.reopen(need(args[0], '<id>'));
        emit(a, () => `reopened ${a.id}`);
        return 0;
      }
      case 'highlight add': {
        const i: Parameters<typeof ws.addHighlight>[0] = anchorInput(p, args[0]);
        if (typeof v.label === 'string') i.label = v.label;
        if (typeof v.group === 'string') i.group = v.group;
        const h = ws.addHighlight(i);
        emit(h, () => `added ${h.id}`);
        return 0;
      }
      case 'highlight list': {
        const items = ws.locate([...ws.state().highlights.values()]);
        emit(items, () => items.length ? items.map(formatHighlight).join('\n') : '(no highlights)');
        return 0;
      }
      case 'highlight clear': {
        const o: { ids?: string[]; group?: string } = {};
        if (args.length) o.ids = args;
        if (typeof v.group === 'string') o.group = v.group;
        const n = ws.clearHighlights(o);
        emit({ cleared: n }, () => `cleared ${n} highlight(s)`);
        return 0;
      }
      case 'walkthrough create': {
        const w = ws.createWalkthrough({
          title: need(v.title, '--title'), from: need(args[0], '<from>'), to: args[1] ?? WORKTREE, paths: p.rest,
        });
        emit(w, () => `created ${w.id}`);
        return 0;
      }
      case 'walkthrough step': {
        const i = { ...anchorInput(p, args[1]), body: need(v.message, '-m <text>') };
        delete i.range;
        const w = ws.addStep(need(args[0], '<walkthrough-id>'), i);
        emit(w, () => `added step ${w.steps.length} to ${w.id}`);
        return 0;
      }
      case 'walkthrough list': {
        const ws2 = [...ws.state().walkthroughs.values()];
        emit(ws2, () => ws2.length ? ws2.map((w) => formatWalkthrough(w)).join('\n') : '(no walkthroughs)');
        return 0;
      }
      case 'walkthrough show': {
        const w = ws.getWalkthrough(need(args[0], '<id>'));
        const steps = ws.locate(w.steps);
        emit({ ...w, steps }, () => formatWalkthrough(w, steps));
        return 0;
      }
      case 'diff open': {
        const { openViewer } = await import('./viewer/server.ts');
        const o: Parameters<typeof openViewer>[1] = {
          from: args[0] ?? 'HEAD', to: args[1] ?? WORKTREE, paths: p.rest, browser: !v['no-browser'],
        };
        if (typeof v.port === 'string') {
          // Number() reads '' and ' ' as 0 and '0x10' as 16.
          o.port = /^\d+$/.test(v.port) ? Number(v.port) : NaN;
          if (!(o.port <= 65535)) throw new UsageError('--port expects a number from 0 to 65535');
        }
        if (typeof v.walkthrough === 'string') o.walkthrough = v.walkthrough;
        const viewer = await openViewer(ws, o);
        io.out(json ? JSON.stringify({ url: viewer.url }) : `Gloss viewer: ${viewer.url}\n(Ctrl-C to stop)`);
        // Ctrl-C is this command's to handle, not the viewer library's (the MCP server and the
        // language server use it too, and must not be exited from inside it).
        const onSig = () => { void viewer.close(); };
        process.once('SIGINT', onSig);
        await viewer.closed;
        process.off('SIGINT', onSig);
        return 0;
      }
      default:
        break;
    }
    if (cmd === 'gh') {
      const gh = await import('./github.ts');
      if (sub === 'import') {
        const r = await gh.importPr(ws, need(args[0], '<pr>'));
        emit(r, () => `imported ${r.added} comment(s), ${r.replies} repl(ies); ${r.skipped} already present`);
        return 0;
      }
      if (sub === 'export') {
        const r = await gh.exportPendingReview(ws, need(args[0], '<pr>'), { ids: args.slice(1), dryRun: Boolean(v['dry-run']) });
        emit(r, () => gh.describeExport(r));
        return 0;
      }
    }
    if (cmd === 'blame') {
      const blame = await import('./blame.ts');
      if (sub === 'record') {
        const o: Parameters<typeof blame.record>[1] = { paths: p.rest };
        if (typeof v.commit === 'string') o.commit = v.commit;
        if (typeof v.prompt === 'string') o.promptSummary = v.prompt;
        const r = blame.record(ws, o);
        emit(r, () => blame.describeRecord(r));
        return 0;
      }
      if (sub === 'attach') {
        const r = blame.attach(ws, args[0] ?? 'HEAD');
        emit(r, () => `attached ${r.records} record(s) covering ${r.lines} line(s) to ${r.commit.slice(0, 8)}`);
        return 0;
      }
      if (sub) {
        const lines = blame.blameFile(ws, sub);
        emit(lines, () => blame.formatBlame(lines));
        return 0;
      }
    }
    if (cmd === 'notes') {
      const notes = await import('./notes.ts');
      const remote = args[0] ?? 'origin';
      if (sub === 'export') { const r = notes.exportNotes(ws); emit(r, () => `exported ${r.events} event(s) on ${r.commits} commit(s)`); return 0; }
      if (sub === 'import') { const r = notes.importNotes(ws); emit(r, () => `imported ${r.added} new event(s)`); return 0; }
      if (sub === 'push') { notes.pushNotes(ws, remote); io.out(`pushed refs/notes/gloss/* to ${remote}`); return 0; }
      if (sub === 'pull') { const r = notes.pullNotes(ws, remote); emit(r, () => `fetched from ${remote}; imported ${r.added} new event(s)`); return 0; }
    }
    if (cmd === 'hooks' && sub === 'install') {
      const { installHooks } = await import('./blame.ts');
      io.out(installHooks(ws));
      return 0;
    }
    io.err(`gloss: unknown command "${[cmd, sub].filter(Boolean).join(' ')}"\n\n${HELP}`);
    return 2;
  } catch (err) {
    io.err(`gloss: ${(err as Error).message}`);
    return err instanceof UsageError ? 2 : 1;
  }
}

// `import.meta.main` is true when this module is the process entry point (Node >= 22.18 / 24.2).
if ((import.meta as ImportMeta & { main?: boolean }).main) {
  // Gloss was called Reviewal until 2026-12-18: a REVIEWAL_* variable set in a hook or an agent's
  // configuration still counts where its GLOSS_* successor is not set.
  for (const [key, value] of Object.entries(process.env)) {
    const renamed = key.startsWith('REVIEWAL_') ? `GLOSS_${key.slice('REVIEWAL_'.length)}` : undefined;
    if (renamed && process.env[renamed] === undefined) process.env[renamed] = value;
  }
  main(process.argv.slice(2)).then((code) => {
    if (code !== 0) process.exitCode = code;
  });
}
