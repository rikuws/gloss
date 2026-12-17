/**
 * MCP server (stdio). Exposes Reviewal operations to any MCP-capable coding agent.
 * The calling agent is identified from the MCP `clientInfo` (e.g. "claude-code"), plus
 * REVIEWAL_SESSION / REVIEWAL_MODEL if the launcher sets them.
 */
import { randomUUID } from 'node:crypto';
import { realpathSync } from 'node:fs';
import { isAbsolute, relative, resolve, sep } from 'node:path';
import { McpServer } from '@modelcontextprotocol/sdk/server/mcp.js';
import { StdioServerTransport } from '@modelcontextprotocol/sdk/server/stdio.js';
import { z } from 'zod';
import { SEVERITIES, WORKTREE, type Actor } from './schema.ts';
import { Workspace, type AnchorInput } from './workspace.ts';

const VERSION = '0.1.0';

const loc = {
  path: z.string().describe('File path, repo-relative or absolute'),
  line: z.number().int().min(1).describe('1-based start line'),
  end_line: z.number().int().min(1).optional().describe('1-based inclusive end line (default: line)'),
  side: z.enum(['new', 'old']).optional().describe('Which side of the diff the lines refer to (default new)'),
  rev: z.string().optional().describe('Revision the line numbers refer to (default: working tree for new side)'),
  start_col: z.number().int().min(1).optional(),
  end_col: z.number().int().min(1).optional(),
};
const repoArg = { repo: z.string().optional().describe('Repository directory (default: server working directory)') };

type LocArgs = { path: string; line: number; end_line?: number | undefined; side?: 'new' | 'old' | undefined; rev?: string | undefined; start_col?: number | undefined; end_col?: number | undefined };

function anchorArgs(a: LocArgs): AnchorInput {
  const i: AnchorInput = { path: a.path, startLine: a.line };
  if (a.end_line !== undefined) i.endLine = a.end_line;
  if (a.side) i.side = a.side;
  if (a.rev) i.rev = a.rev;
  if (a.start_col !== undefined) i.startCol = a.start_col;
  if (a.end_col !== undefined) i.endCol = a.end_col;
  return i;
}

const ok = (value: unknown) => ({ content: [{ type: 'text' as const, text: JSON.stringify(value, null, 2) }] });
const fail = (err: unknown) => ({ isError: true, content: [{ type: 'text' as const, text: (err as Error).message }] });

export function createMcpServer(defaultCwd: string): McpServer {
  const server = new McpServer({ name: 'reviewal', version: VERSION }, {
    instructions:
      'Reviewal stores code-review notes locally in the git repo (never uploaded). Use annotate_add to leave ' +
      'line-anchored review comments, highlight_add to point at code, walkthrough_create + walkthrough_step to ' +
      'build a numbered tour of a change, diff_open to show the human a diff with your notes, and blame_record ' +
      'after you edit files so humans can see which agent session produced which lines.',
  });
  const session = process.env.REVIEWAL_SESSION ?? randomUUID();
  const actor = (): Partial<Actor> => {
    const client = server.server.getClientVersion();
    const a: Partial<Actor> = { kind: 'agent', name: process.env.REVIEWAL_AGENT ?? client?.name ?? 'mcp-agent', session };
    if (process.env.REVIEWAL_MODEL) a.model = process.env.REVIEWAL_MODEL;
    return a;
  };
  // The `repo` argument may name the server's own repository, a folder inside its working
  // directory, or another worktree of the same repository: nothing else on the machine.
  const home = (() => { try { return Workspace.open(defaultCwd, actor()).repo; } catch { return undefined; } })();
  const ws = (repo?: string) => {
    const opened = Workspace.open(repo === undefined ? defaultCwd : resolve(defaultCwd, repo), actor());
    if (repo !== undefined) {
      const inside = (parent: string, child: string) => {
        const rel = relative(parent, child);
        return rel === '' || (!isAbsolute(rel) && rel !== '..' && !rel.startsWith('..' + sep));
      };
      // Git reports real paths (`/private/tmp/...` on macOS for `/tmp/...`): compare like with like.
      const real = (p: string) => { try { return realpathSync(p); } catch { return resolve(p); } };
      const allowed = inside(real(defaultCwd), real(opened.repo.root)) || (home !== undefined && home.commonDir === opened.repo.commonDir);
      if (!allowed) throw new Error(`repo ${repo} is outside this server's workspace`);
    }
    return opened;
  };
  let viewer: { url: string; key: string; close(): Promise<void> } | undefined;
  let viewerQueue: Promise<void> = Promise.resolve();

  const tool = <S extends z.ZodRawShape>(name: string, description: string, shape: S,
    fn: (args: z.infer<z.ZodObject<S>>) => unknown | Promise<unknown>) => {
    server.registerTool(name, { description, inputSchema: shape }, (async (args: z.infer<z.ZodObject<S>>) => {
      try {
        return ok(await fn(args));
      } catch (err) {
        return fail(err);
      }
    }) as never);
  };

  tool('annotate_add', 'Attach a review comment to a line range. Stored locally in .git/reviewal.', {
    ...loc, ...repoArg,
    body: z.string().min(1).describe('Comment text (Markdown)'),
    severity: z.enum(SEVERITIES as [string, ...string[]]).optional().describe('info | suggestion | warning | blocker'),
    from: z.string().optional().describe('Base revision of the diff being reviewed'),
    to: z.string().optional().describe('Head revision of the diff being reviewed (default: working tree)'),
  }, (a) => {
    const i = { ...anchorArgs(a), body: a.body, severity: (a.severity ?? 'info') as never } as Parameters<Workspace['addAnnotation']>[0];
    if (a.from) i.range = { from: a.from, to: a.to ?? WORKTREE };
    return ws(a.repo).addAnnotation(i);
  });

  tool('annotate_list', 'List annotations with their current (re-anchored) locations.', {
    ...repoArg,
    path: z.string().optional(),
    status: z.enum(['open', 'resolved', 'all']).optional(),
    at: z.string().optional().describe('Re-anchor into this revision (default: where each was made / working tree)'),
  }, (a) => {
    const f: Parameters<Workspace['listAnnotations']>[0] = { status: a.status ?? 'open' };
    if (a.path) f.path = a.path;
    if (a.at) f.target = a.at;
    return ws(a.repo).listAnnotations(f).map(({ item, at }) => ({
      id: item.id, status: item.status, severity: item.severity, path: item.anchor.path,
      line: at?.startLine ?? null, end_line: at?.endLine ?? null, outdated: at === null,
      body: item.body, author: item.actor.name, replies: item.replies.map((r) => ({ author: r.actor.name, body: r.body })),
    }));
  });

  tool('annotate_reply', 'Reply to an annotation.', { ...repoArg, id: z.string(), body: z.string().min(1) },
    (a) => ws(a.repo).reply(a.id, a.body));
  tool('annotate_resolve', 'Mark an annotation resolved.', { ...repoArg, id: z.string(), note: z.string().optional() },
    (a) => ws(a.repo).resolve(a.id, a.note));

  tool('highlight_add', 'Highlight a line range (no comment), optionally in a named group.', {
    ...loc, ...repoArg, label: z.string().optional(), group: z.string().optional(),
  }, (a) => {
    const i: Parameters<Workspace['addHighlight']>[0] = anchorArgs(a);
    if (a.label) i.label = a.label;
    if (a.group) i.group = a.group;
    return ws(a.repo).addHighlight(i);
  });

  tool('highlight_clear', 'Clear highlights by id or group; with neither, clears all.', {
    ...repoArg, ids: z.array(z.string()).optional(), group: z.string().optional(),
  }, (a) => {
    const o: { ids?: string[]; group?: string } = {};
    if (a.ids) o.ids = a.ids;
    if (a.group) o.group = a.group;
    return { cleared: ws(a.repo).clearHighlights(o) };
  });

  tool('walkthrough_create', 'Start a numbered walkthrough of a change (from..to).', {
    ...repoArg, title: z.string().min(1), from: z.string(), to: z.string().optional().describe('default: working tree'),
    paths: z.array(z.string()).optional(),
  }, (a) => {
    const i: Parameters<Workspace['createWalkthrough']>[0] = { title: a.title, from: a.from, to: a.to ?? WORKTREE };
    if (a.paths) i.paths = a.paths;
    return ws(a.repo).createWalkthrough(i);
  });

  tool('walkthrough_step', 'Append the next step to a walkthrough. Line numbers refer to the walkthrough\'s `to` side unless side=old.', {
    ...repoArg, walkthrough_id: z.string(), path: loc.path, line: loc.line, end_line: loc.end_line, side: loc.side,
    body: z.string().min(1),
  }, (a) => {
    const i = { ...anchorArgs(a), body: a.body };
    const w = ws(a.repo).addStep(a.walkthrough_id, i);
    return { walkthrough_id: w.id, steps: w.steps.length };
  });

  tool('diff_open', 'Open the local diff viewer (http://127.0.0.1) for from..to with notes inline. Returns its URL.', {
    ...repoArg, from: z.string(), to: z.string().optional(), paths: z.array(z.string()).optional(),
    walkthrough: z.string().optional(), open_browser: z.boolean().optional().describe('Open the system browser (default true)'),
  }, async (a) => {
    const { openViewer } = await import('./viewer/server.ts');
    const key = JSON.stringify([a.repo, a.from, a.to, a.paths, a.walkthrough]);
    if (viewer?.key === key) return { url: viewer.url, reused: true };
    const o: Parameters<typeof openViewer>[1] = {
      from: a.from, to: a.to ?? WORKTREE, paths: a.paths ?? [], browser: a.open_browser ?? true,
    };
    if (a.walkthrough) o.walkthrough = a.walkthrough;
    // One viewer at a time: a new diff replaces the last one instead of leaving it listening.
    // Calls are queued, so two at once cannot each open a server and lose track of one.
    const opening = viewerQueue.then(async () => {
      if (viewer?.key === key) return { url: viewer.url, reused: true };
      await viewer?.close().catch(() => {});
      viewer = undefined;
      const v = await openViewer(ws(a.repo), o);
      viewer = { url: v.url, key, close: v.close };
      return { url: v.url };
    });
    viewerQueue = opening.then(() => {}, () => {});
    return opening;
  });

  // The client went away: stop the viewer, or its listening socket keeps the process alive.
  const onclose = server.server.onclose;
  server.server.onclose = () => {
    void viewerQueue.then(() => viewer?.close()).catch(() => {});
    onclose?.();
  };

  tool('blame_record', 'Record that this agent session produced the current uncommitted changes (or a commit), for `reviewal blame`.', {
    ...repoArg, commit: z.string().optional(), prompt_summary: z.string().optional().describe('One-line summary of the user request'),
    paths: z.array(z.string()).optional(),
  }, async (a) => {
    const blame = await import('./blame.ts');
    const o: Parameters<typeof blame.record>[1] = { paths: a.paths ?? [] };
    if (a.commit) o.commit = a.commit;
    if (a.prompt_summary) o.promptSummary = a.prompt_summary;
    return blame.record(ws(a.repo), o);
  });

  return server;
}

export async function runMcpServer(cwd: string): Promise<void> {
  const server = createMcpServer(cwd);
  await server.connect(new StdioServerTransport());
  const onclose = server.server.onclose;
  await new Promise<void>((resolve) => { server.server.onclose = () => { onclose?.(); resolve(); }; });
}
