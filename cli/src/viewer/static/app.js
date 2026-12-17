// Reviewal viewer. Vanilla JS, no dependencies, no network beyond this local server.
// All user/agent text is inserted with textContent, never parsed as HTML, to stay XSS-safe.

const $ = (sel) => document.querySelector(sel);
const state = {
  review: null,
  full: false,
  showResolved: false,
  stepIndex: -1,
  noteIndex: -1,
  composer: null, // { path, side, start, end }
  dirty: false,
};

function el(tag, attrs = {}, ...children) {
  const n = document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) {
    if (v === undefined || v === null || v === false) continue;
    if (k === 'class') n.className = v;
    else if (k === 'text') n.textContent = v;
    else if (k.startsWith('on')) n.addEventListener(k.slice(2), v);
    else n.setAttribute(k, v === true ? '' : String(v));
  }
  for (const c of children.flat()) if (c != null) n.append(c instanceof Node ? c : document.createTextNode(String(c)));
  return n;
}

async function api(path, body) {
  const res = await fetch(path, body === undefined ? {} : {
    method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Reviewal': '1' }, body: JSON.stringify(body),
  });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(data.error || res.statusText);
  return data;
}

let jumped = false;
/** "View thread" from an editor opens /#note-<id>: show resolved too if needed, then focus that note once. */
function jumpToHash() {
  if (jumped || !location.hash.startsWith('#note-')) return;
  jumped = true;
  const id = location.hash.slice(6);
  const a = state.review.annotations.find((x) => x.id === id);
  if (a && a.status !== 'open' && !state.showResolved) { state.showResolved = true; $('#opt-resolved').checked = true; render(); }
  const n = document.getElementById(`note-${id}`);
  if (!n) return;
  n.classList.add('focus');
  n.scrollIntoView({ block: 'center' });
  n.focus({ preventScroll: true });
}

async function load() {
  try {
    state.review = await api(`/api/review?context=${state.full ? 100000 : 3}`);
    state.dirty = false;
    $('#refresh-pill').hidden = true;
    render();
    jumpToHash();
  } catch (e) {
    $('#main').replaceChildren(el('p', { class: 'error', text: `Could not load the review: ${e.message}` }));
  }
}

function who(actor) {
  const bits = [actor.name];
  if (actor.model) bits.push(actor.model);
  return (actor.kind === 'agent' ? '🤖 ' : actor.kind === 'github' ? '@' : '') + bits.join(' · ');
}

const fileId = (path) => 'f-' + encodeURIComponent(path).replace(/%/g, '_');

/** Index items by "path|side|line" for the line they should render after (their end line). */
function indexBy(items, pathOf) {
  const m = new Map();
  for (const it of items) {
    const k = `${pathOf(it)}|${it.place.side}|${it.place.endLine}`;
    if (!m.has(k)) m.set(k, []);
    m.get(k).push(it);
  }
  return m;
}

function render() {
  const r = state.review;
  $('#range').textContent = `${r.fromLabel}..${r.toLabel}`;
  const visible = r.annotations.filter((a) => state.showResolved || a.status === 'open');
  const open = r.annotations.filter((a) => a.status === 'open').length;
  $('#summary').textContent = `${r.files.length} file${r.files.length === 1 ? '' : 's'} · ${open} open note${open === 1 ? '' : 's'}`;

  const wt = r.walkthroughs.find((w) => w.id === r.activeWalkthrough) ?? r.walkthroughs.find((w) => w.steps.length) ?? null;
  state.wt = wt;
  const steps = wt ? wt.steps : [];

  const notesAt = indexBy(visible, (a) => a.anchor.path);
  const stepsAt = indexBy(steps, (s) => s.anchor.path);
  const hlLines = new Set();
  const hlLabels = new Map();
  for (const h of r.highlights) {
    for (let l = h.place.startLine; l <= h.place.endLine; l++) hlLines.add(`${h.anchor.path}|${h.place.side}|${l}`);
    if (h.label) hlLabels.set(`${h.anchor.path}|${h.place.side}|${h.place.startLine}`, `${h.label} — ${who(h.actor)}`);
  }
  const stepLines = new Set();
  const cur = steps[state.stepIndex];
  if (cur) for (let l = cur.place.startLine; l <= cur.place.endLine; l++) stepLines.add(`${cur.anchor.path}|${cur.place.side}|${l}`);
  const stepStartAt = new Map(steps.map((s) => [`${s.anchor.path}|${s.place.side}|${s.place.startLine}`, s]));

  // Sidebar: files
  const counts = new Map();
  for (const a of visible) counts.set(a.anchor.path, (counts.get(a.anchor.path) ?? 0) + 1);
  $('#files').replaceChildren(...r.files.map((f) => el('li', {},
    el('a', { href: '#' + fileId(f.path), title: f.path },
      el('span', { class: 'name', text: f.path }),
      counts.get(f.path) ? el('span', { class: 'count', text: `💬 ${counts.get(f.path)}` }) : null))));

  // Sidebar: walkthrough
  $('#walkthrough').hidden = !wt;
  if (wt) {
    $('#wt-title').textContent = wt.title;
    $('#wt-pos').textContent = state.stepIndex >= 0 ? `Step ${state.stepIndex + 1} of ${steps.length}` : `${steps.length} steps`;
    $('#wt-steps').replaceChildren(...steps.map((s, i) => el('li', {},
      el('button', { type: 'button', 'aria-current': i === state.stepIndex ? 'step' : null, onclick: () => goStep(i) },
        el('span', { class: 'badge', text: s.n }),
        el('span', { class: 'step-text', text: s.body })))));
  }

  // Main
  const frag = document.createDocumentFragment();
  if (r.files.length === 0) frag.append(el('p', { class: 'empty', text: 'No changes between these revisions.' }));
  for (const f of r.files) {
    const shown = new Set();
    const section = el('section', { class: 'file', id: fileId(f.path) },
      el('header', {}, el('span', { text: f.status === 'renamed' ? `${f.oldPath} → ${f.path}` : f.path }),
        el('span', { class: 'status', text: f.status })));
    if (f.binary) section.append(el('p', { class: 'empty', text: 'Binary file' }));
    const table = el('table', { class: 'diff' }, el('colgroup', {}, el('col', { class: 'num' }), el('col', { class: 'num' }), el('col')));
    const tbody = el('tbody');
    for (const h of f.hunks) {
      tbody.append(el('tr', { class: 'hunk' }, el('td', { colspan: 3, text: `@@ -${h.oldStart},${h.oldLines} +${h.newStart},${h.newLines} @@ ${h.header}` })));
      for (const l of h.lines) {
        const keys = [];
        if (l.old != null && l.kind !== 'add') keys.push(`${f.oldPath}|old|${l.old}`);
        if (l.new != null) keys.push(`${f.path}|new|${l.new}`);
        const cls = [l.kind === 'ctx' ? '' : l.kind];
        if (keys.some((k) => hlLines.has(k))) cls.push('hl');
        if (keys.some((k) => stepLines.has(k))) cls.push('step-on');
        const c = state.composer;
        if (c && c.path === (c.side === 'old' ? f.oldPath ?? f.path : f.path) && ((c.side === 'new' && l.new >= c.start && l.new <= c.end) || (c.side === 'old' && l.kind === 'del' && l.old >= c.start && l.old <= c.end))) cls.push('sel');
        const stepHere = keys.map((k) => stepStartAt.get(k)).find(Boolean);
        const code = el('td', { class: 'code', text: l.text });
        if (stepHere) code.append(el('span', { class: 'badge step-mark', text: stepHere.n, title: `Walkthrough step ${stepHere.n}` }));
        const hlLabel = keys.map((k) => hlLabels.get(k)).find(Boolean);
        if (hlLabel) code.append(el('span', { class: 'hl-label', text: hlLabel }));
        const side = l.kind === 'del' ? 'old' : 'new';
        const line = side === 'old' ? l.old : l.new;
        tbody.append(el('tr', { class: cls.join(' ').trim() || null, 'data-key': keys.join(' ') },
          el('td', { class: 'num', text: l.old ?? '', onclick: (ev) => l.kind === 'del' && startComposer(f.oldPath ?? f.path, 'old', l.old, ev) }),
          el('td', { class: 'num', text: l.new ?? '', onclick: (ev) => l.new != null && startComposer(f.path, 'new', l.new, ev) }),
          code));
        // Threads, steps and the composer that end on this line
        const thread = [];
        for (const k of keys) {
          for (const s of stepsAt.get(k) ?? []) if (!shown.has(s.id)) { shown.add(s.id); thread.push(renderStep(s)); }
          for (const a of notesAt.get(k) ?? []) if (!shown.has(a.id)) { shown.add(a.id); thread.push(renderNote(a)); }
        }
        if (c && c.path === (side === 'old' ? f.oldPath ?? f.path : f.path) && c.side === side && c.end === line) thread.push(renderComposer());
        if (thread.length) tbody.append(el('tr', { class: 'thread' }, el('td', { colspan: 3 }, thread)));
      }
    }
    table.append(tbody);
    if (f.hunks.length) section.append(table);
    // Notes that are not on a visible diff line
    const rest = [...visible, ...steps].filter((a) => !shown.has(a.id) && (a.anchor.path === f.path || a.anchor.path === f.oldPath));
    if (rest.length) {
      section.append(el('div', { class: 'outside' },
        el('h3', { text: state.full ? 'Notes that could not be placed' : 'Notes outside the visible diff' }),
        !state.full ? el('button', { type: 'button', onclick: () => setFull(true), text: 'Show full files' }) : null,
        rest.map((a) => (a.place && 'severity' in a ? renderNote(a) : renderStep(a)))));
    }
    frag.append(section);
  }
  const main = $('#main');
  const scroll = main.scrollTop;
  main.replaceChildren(frag);
  main.scrollTop = scroll;
}

function locLabel(p) {
  const range = p.startLine === p.endLine ? `L${p.startLine}` : `L${p.startLine}–${p.endLine}`;
  return `${p.side === 'old' ? 'old ' : ''}${range}`;
}

function renderNote(a) {
  const tags = [];
  if (a.place.outdated) tags.push(el('span', { class: 'tag warn', text: 'outdated', title: 'Code changed; original snapshot kept' }));
  else if (a.place.method && a.place.method !== 'exact') tags.push(el('span', { class: 'tag', text: `${a.place.method} ${Math.round(a.place.confidence * 100)}%`, title: `Re-anchored from line ${a.anchor.startLine}` }));
  if (a.status === 'resolved') tags.push(el('span', { class: 'tag', text: 'resolved' }));
  const box = el('article', { class: `note sev-${a.severity}${a.status === 'resolved' ? ' resolved' : ''}`, id: `note-${a.id}`, 'data-note': a.id, tabindex: -1 },
    el('div', { class: 'meta' }, el('span', { class: 'sev', text: a.severity }), el('span', { class: 'who', text: who(a.actor) }),
      el('span', { text: locLabel(a.place) }), el('time', { datetime: a.createdAt, text: new Date(a.createdAt).toLocaleString() }), tags),
    el('p', { class: 'body', text: a.body }),
    a.place.outdated ? el('pre', { class: 'body', text: a.anchor.snapshot.lines.join('\n') }) : null,
    a.replies.map((r) => el('div', { class: 'reply' }, el('div', { class: 'meta' }, el('span', { class: 'who', text: who(r.actor) })), el('p', { class: 'body', text: r.body }))));
  const actions = el('div', { class: 'actions' },
    el('button', { type: 'button', text: 'Reply', onclick: () => replyTo(a, box) }),
    el('button', { type: 'button', text: a.status === 'open' ? 'Resolve' : 'Reopen', onclick: () => act(`/api/annotations/${a.id}/${a.status === 'open' ? 'resolve' : 'reopen'}`, {}) }));
  box.append(actions);
  return box;
}

function renderStep(s) {
  return el('article', { class: 'note step', 'data-step': s.id },
    el('div', { class: 'meta' }, el('span', { class: 'badge', text: s.n }), el('span', { class: 'who', text: who(s.actor) }), el('span', { text: locLabel(s.place) }),
      s.place.outdated ? el('span', { class: 'tag warn', text: 'outdated' }) : null),
    el('p', { class: 'body', text: s.body }));
}

function renderComposer() {
  const c = state.composer;
  const ta = el('textarea', { 'aria-label': 'Comment', placeholder: `Comment on ${c.path}:${c.start}${c.end !== c.start ? '-' + c.end : ''}` });
  const sev = el('select', { 'aria-label': 'Severity' }, ['info', 'suggestion', 'warning', 'blocker'].map((s) => el('option', { value: s, text: s })));
  const err = el('span', { class: 'error' });
  const save = async () => {
    if (!ta.value.trim()) return ta.focus();
    try {
      await api('/api/annotations', { path: c.path, side: c.side, startLine: c.start, endLine: c.end, body: ta.value, severity: sev.value });
      state.composer = null;
      await load();
    } catch (e) { err.textContent = e.message; }
  };
  ta.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) save();
    if (e.key === 'Escape') { state.composer = null; render(); }
  });
  queueMicrotask(() => ta.focus());
  return el('div', { class: 'note composer' }, ta,
    el('div', { class: 'row' }, sev, el('button', { type: 'button', class: 'primary', text: 'Comment', onclick: save }),
      el('button', { type: 'button', text: 'Cancel', onclick: () => { state.composer = null; render(); } }), err));
}

function startComposer(path, side, line, ev) {
  const c = state.composer;
  if (ev.shiftKey && c && c.path === path && c.side === side) {
    state.composer = { ...c, start: Math.min(c.start, line), end: Math.max(c.start, line) };
  } else {
    state.composer = { path, side, start: line, end: line };
  }
  render();
}

function replyTo(a, box) {
  if (box.querySelector('textarea')) return;
  const ta = el('textarea', { 'aria-label': 'Reply' });
  const send = async () => {
    if (!ta.value.trim()) return;
    await act(`/api/annotations/${a.id}/reply`, { body: ta.value });
  };
  ta.addEventListener('keydown', (e) => { if (e.key === 'Enter' && (e.metaKey || e.ctrlKey)) send(); });
  box.append(el('div', { class: 'composer' }, ta, el('div', { class: 'row' }, el('button', { type: 'button', class: 'primary', text: 'Reply', onclick: send }))));
  ta.focus();
}

async function act(path, body) {
  try {
    await api(path, body);
    await load();
  } catch (e) { alert(e.message); }
}

function setFull(v) {
  state.full = v;
  $('#opt-full').checked = v;
  load();
}

function goStep(i) {
  const steps = state.wt?.steps ?? [];
  if (!steps.length) return;
  state.stepIndex = Math.max(0, Math.min(steps.length - 1, i));
  render();
  const s = steps[state.stepIndex];
  const target = document.querySelector(`[data-step="${CSS.escape(s.id)}"]`);
  const row = document.querySelector(`tr[data-key~="${CSS.escape(`${s.anchor.path}|${s.place.side}|${s.place.startLine}`)}"]`);
  (row ?? target)?.scrollIntoView({ block: 'center' });
}

function goNote(delta) {
  const notes = [...document.querySelectorAll('article.note[data-note]:not(.resolved)')];
  if (!notes.length) return;
  state.noteIndex = (state.noteIndex + delta + notes.length) % notes.length;
  for (const n of notes) n.classList.remove('focus');
  const n = notes[state.noteIndex];
  n.classList.add('focus');
  n.scrollIntoView({ block: 'center' });
  n.focus({ preventScroll: true });
}

function goFile(delta) {
  const files = [...document.querySelectorAll('section.file')];
  const top = $('#main').getBoundingClientRect().top;
  let idx = files.findIndex((f) => f.getBoundingClientRect().bottom > top + 60);
  idx = Math.max(0, Math.min(files.length - 1, idx + delta));
  files[idx]?.scrollIntoView({ block: 'start' });
}

document.addEventListener('keydown', (e) => {
  if ((e.target instanceof Element && e.target.closest('textarea, input, select, dialog')) || e.metaKey || e.ctrlKey || e.altKey) return;
  const map = { n: () => goStep(state.stepIndex + 1), p: () => goStep(state.stepIndex - 1), j: () => goNote(1), k: () => goNote(-1), ']': () => goFile(1), '[': () => goFile(-1), '?': () => $('#help').showModal() };
  const fn = map[e.key];
  if (fn) { e.preventDefault(); fn(); }
});
$('#wt-next').addEventListener('click', () => goStep(state.stepIndex + 1));
$('#wt-prev').addEventListener('click', () => goStep(state.stepIndex - 1));
$('#opt-full').addEventListener('change', (e) => setFull(e.target.checked));
$('#opt-resolved').addEventListener('change', (e) => { state.showResolved = e.target.checked; render(); });
$('#refresh-pill').addEventListener('click', load);
$('#help-btn').addEventListener('click', () => $('#help').showModal());

// Live updates from agents (event log) and the working tree.
const es = new EventSource('/api/events');
es.addEventListener('change', () => {
  const typing = document.activeElement?.tagName === 'TEXTAREA' && document.activeElement.value.trim();
  if (typing) { state.dirty = true; $('#refresh-pill').hidden = false; } else load();
});

load();
