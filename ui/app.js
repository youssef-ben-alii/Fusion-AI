'use strict';
const { invoke } = window.__TAURI__.core;
const $ = id => document.getElementById(id);

/* ---- words and pictures ---- */
const svg = d => `<svg viewBox="0 0 24 24" aria-hidden="true">${d}</svg>`;
const ICON = {
  menu: svg('<path d="M4 7h16M4 12h16M4 17h16"/>'),
  gear: svg('<circle cx="12" cy="12" r="3.200"/><path d="M19.400 14.500a1.600 1.600 0 0 0 .3 1.800l.1.1a2 2 0 1 1-2.800 2.800l-.1-.1a1.600 1.600 0 0 0-2.700 1.100V20.500a2 2 0 1 1-4 0v-.2a1.600 1.600 0 0 0-2.800-1.100l-.1.1a2 2 0 1 1-2.800-2.800l.1-.1a1.600 1.600 0 0 0-1.100-2.700H3.500a2 2 0 1 1 0-4h.2a1.600 1.600 0 0 0 1.100-2.800l-.1-.1a2 2 0 1 1 2.800-2.800l.1.1a1.600 1.600 0 0 0 2.700-1.100V3.500a2 2 0 1 1 4 0v.2a1.600 1.600 0 0 0 2.700 1.100l.1-.1a2 2 0 1 1 2.800 2.800l-.1.1a1.600 1.600 0 0 0 1.100 2.700h.2a2 2 0 1 1 0 4h-.2a1.600 1.600 0 0 0-1.400.2z"/>'),
  core: svg('<path d="M12 2.500l8.500 4.800v9.400L12 21.500l-8.500-4.800V7.300zM3.500 7.300L12 12l8.500-4.700M12 12v9.500"/>'),
  arrow: svg('<path d="M5 12h14M13 6l6 6-6 6"/>'),
  done: svg('<path d="M5 12.500l4.500 4.500L19 7.500"/>'),
  folder: svg('<path d="M3 7a2 2 0 0 1 2-2h4l2 2.500h8a2 2 0 0 1 2 2V17a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>'),
  list: svg('<path d="M4 6.500l1.300 1.300L7.800 5M4 13l1.300 1.300 2.500-2.800M11.500 6.500H20M11.500 13H20M11.500 19H20M5 19h1.500"/>'),
  team: svg('<circle cx="9" cy="8.500" r="3.500"/><path d="M2.500 19.500c.6-3.500 3.200-5.500 6.500-5.500s5.900 2 6.500 5.500M16 5.500a3.500 3.500 0 0 1 0 6.200M18 14.500c1.900.8 3.100 2.500 3.500 5"/>'),
};
const ROLE = {
  orchestrator: { n: 'Planner', d: 'Turns your idea into small parts and decides what matters most.', i: svg('<circle cx="12" cy="5" r="2.500"/><circle cx="5" cy="18" r="2.500"/><circle cx="19" cy="18" r="2.500"/><path d="M11 7.300L6.200 15.800M13 7.300l4.800 8.500M7.500 18h9"/>') },
  designer: { n: 'Designer', d: 'Chooses the look before the work starts, then looks at pictures of the finished app and improves it. Only for projects with an interface.', i: svg('<path d="M12 3a9 9 0 1 0 0 18c1.500 0 2-1 1.600-2.200-.5-1.500.4-2.800 2-2.800H18a3 3 0 0 0 3-3.200C20.700 7.200 16.800 3 12 3z"/><path d="M7.500 12h.01M9.500 7.800h.01M14.500 7.800h.01"/>') },
  developer: { n: 'Builder', d: 'Writes the code for one part at a time. It cannot touch the tests.', i: svg('<path d="M8 7l-5 5 5 5M16 7l5 5-5 5M13.500 5l-3 14"/>') },
  tester: { n: 'Tester', d: 'Writes the tests. The real test run decides, not the AI.', i: svg('<path d="M9 3h6M10 3v6L5 18.500A1.700 1.700 0 0 0 6.500 21h11a1.700 1.700 0 0 0 1.500-2.500L14 9V3M7.500 15h9"/>') },
  reviewer: { n: 'Checker', d: 'Reads every change and looks for what the others missed.', i: svg('<path d="M2 12s3.600-6.500 10-6.500S22 12 22 12s-3.600 6.500-10 6.500S2 12 2 12z"/><circle cx="12" cy="12" r="3"/>') },
  auditor: { n: 'Auditor', d: 'Criticizes the plan if you ask for it, and the whole project at the end. It changes nothing: you choose what gets fixed.', i: svg('<circle cx="10.500" cy="10.500" r="6.500"/><path d="M15.500 15.500L21 21M10.500 7.500v3.500M10.500 13.700h.01"/>') },
};
const HELPER = svg('<path d="M12 3l7.500 3v5.500c0 4.500-3 8-7.500 9.500-4.500-1.500-7.500-5-7.500-9.500V6z"/><path d="M9 12l2.200 2.200L15.200 10"/>');
const HEX = { claude: '#f04be0', codex: '#36e0ee', antigravity: '#7d7aff' };
const MORE = ['#5fe3b1', '#ffb86b', '#6fb4ff', '#ff8fa8'];
const linked = a => s?.connections.list.some(c => c.id === a);
const hex = a => HEX[a] || MORE[Math.max(0, s?.connections.list.findIndex(c => c.id === a)) % MORE.length], aiName = a => s?.connections.list.find(c => c.id === a)?.name || a[0].toUpperCase() + a.slice(1);
const PART = { todo: 'Waiting its turn', setup: 'Getting ready', code: 'Being built', write_tests: 'Tests being written', test: 'Testing', review: 'Being checked', github: 'Testing on GitHub', approval: 'Ready for you', merge: 'Being added', done: 'Finished', failed: 'Stuck, needs you' };
const RUN = { planning: 'Planning', plan_ready: 'Plan ready for you', running: 'Working', paused: 'Paused', audit_ready: 'Audit ready for you', stopped: 'Stopped', done: 'Finished' };
const MODES = [
  ['ask', 'I decide', 'You read the plan and say yes. Nothing starts before.'],
  ['audit', 'Audited', 'The Auditor criticizes the plan and the Planner corrects it once. Then you read it and say yes.'],
  ['auto', 'Automatic', 'The plan is accepted by itself and the work starts. You still approve every part.'],
];
const LEVEL = { claude: [['Fast', { model: 'sonnet', effort: 'low' }], ['Balanced', { model: 'sonnet', effort: 'medium' }], ['Best quality', { model: 'opus', effort: 'high' }]] };
const ANY_LEVEL = [['Fast', { effort: 'low' }], ['Balanced', { effort: 'medium' }], ['Best quality', { effort: 'high' }]];
const TOKENS = [0, 250e3, 500e3, 1e6, 2e6, 5e6, 10e6];
const count = n => n >= 1e6 ? `${+(n / 1e6).toFixed(1)} million` : n >= 1000 ? `${Math.round(n / 1000)} thousand` : String(n);

/* ---- small helpers ---- */
let s = null, run = null, open = null, version = null, wake = () => {};
const el = (tag, o = {}, ...kids) => {
  const e = document.createElement(tag);
  for (const [k, v] of Object.entries(o)) {
    if (k === 'text') e.textContent = v; else if (k === 'icon') e.innerHTML = v; else if (k === 'css') e.style.cssText = v;
    else if (k in e && k !== 'role' && k !== 'list') e[k] = v; else e.setAttribute(k, v);
  }
  e.append(...kids.flat().filter(k => k != null && k !== false));
  return e;
};
const p = (text, className = '') => el('p', { text, className });
const h3 = text => el('h3', { text });
const fail = (m, ok) => { $('err').className = ok ? 'ok' : ''; $('err').textContent = m; $('err').hidden = false; clearTimeout(fail.t); fail.t = setTimeout(() => $('err').hidden = true, 8000); };
const safe = f => async (...a) => { try { await f(...a); } catch (e) { fail(e.message || String(e)); } };
const btn = (text, f, kind = '', o = {}) => {
  const b = el('button', { text, className: 'glass pill ' + kind, ...o });
  b.onclick = safe(async () => { b.disabled = true; try { await f(b); } finally { b.disabled = !!o.disabled; } });
  return b;
};
/** A button that asks once more before it acts. */
const twice = (text, ask, f, kind = 'quiet') => {
  const b = btn(text, async () => {
    if (b.textContent === ask) { b.textContent = text; return f(); }
    b.textContent = ask; setTimeout(() => { if (b.textContent === ask) b.textContent = text; }, 4000);
  }, kind);
  return b;
};
const box = (...kids) => el('div', { className: 'card box' }, ...kids);
const row = (...kids) => el('div', { className: 'row' }, ...kids);
const item = (a, b) => el('div', { className: 'it' }, el('span', { text: a }), el('span', { text: b }));
const field = (id, label, o = {}, tag = 'input') => [el('label', { text: label, htmlFor: id }), el(tag, { id, ...o })];
const more = (id, label, ...kids) => el('details', { id }, el('summary', { text: label }), ...kids);
const choose = (id, options, now, f) => {
  const e = el('select', { id }, options.map(([value, text]) => el('option', { value, text, selected: String(value) === String(now) })));
  e.onchange = safe(() => f(e.value));
  return e;
};
const tick = (type, name, checked, title, text, f) => {
  const i = el('input', { type, name, checked });
  i.onchange = safe(() => f(i.checked));
  return el('label', { className: 'ck' }, i, el('span', {}, el('strong', { text: title }), text && el('small', { text })));
};
const time = t => new Date(t * 1000).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' });
const day = t => new Date(t * 1000).toLocaleDateString([], { weekday: 'long', day: 'numeric', month: 'long' });
const act = (action, task = null, note = '') => invoke('act', { run: s.run.id, action, task, note });
const manage = (what, data = {}) => invoke('manage', { what, data });
const set = data => manage('set', data);
const score = t => { const a = Object.values(t.scores || {}); return a.length ? Math.round(a.reduce((x, y) => x + y, 0) / a.length) : 50; };
const show = id => { run = id; version = null; wake(); };

/** What a part does: the first sentence, and the exact text for those who want it. */
const goal = t => {
  const first = t.goal.match(/^.{20,}?[.:](?=\s|$)/)?.[0].replace(/[`:]/g, '') || t.goal.split('\n')[0].replace(/`/g, '');
  return [p(first), first.length + 5 < t.goal.length && more('g-' + t.id, 'Exact instructions', el('p', { text: t.goal, css: 'white-space:pre-line' }))];
};

/** Everyone who works now, in the order of the work. */
function team() {
  const c = s.roles, one = id => ({ id, name: ROLE[id].n, text: ROLE[id].d, icon: ROLE[id].i, ...c[id] });
  return [one('orchestrator'), c.designer?.on && one('designer'), one('developer'), one('tester'), one('reviewer'),
    ...s.helpers.map(h => ({ ...h, name: h.name, text: h.job, icon: HELPER, helper: true })), c.auditor?.on && one('auditor')].filter(Boolean);
}
const roleName = id => ROLE[id]?.n || s.helpers.find(h => h.id === id)?.name || { command: 'Tests and setup', launcher: 'Finding how to open your app' }[id] || 'Agent';

/* ---- the main screen ---- */
let shape = '';
function need() {
  const r = s.run;
  if (!r) return ['Start with an idea', () => enter('idea')];
  if (r.status === 'plan_ready') return ['The plan is ready. Take a look', () => enter('plan')];
  if (r.status === 'audit_ready') return ['The audit is ready. Choose what to fix', () => enter('audit')];
  if (r.status === 'paused') return ['Paused. See why', () => enter('project')];
  if (r.status === 'done') {
    const a = s.app?.status;
    if (a === 'starting') return [s.app.text + '…', () => enter('project')];
    if (a === 'ready') return ['Your app is open', () => enter('project')];
    return ['Open my app', async () => { enter('project'); await act('open_app'); }];
  }
  const t = s.tasks.find(t => t.status === 'approval') || s.tasks.find(t => t.status === 'failed');
  if (t && r.status === 'running') return [t.status === 'failed' ? `I'm stuck on "${t.title}"` : `"${t.title}" is ready for you`, () => enter('part', t.id)];
}

function node(key, cls, label, sub, inner, u, off, color, f) {
  let b = [...$('nodes').children].find(n => n.dataset.key === key);
  if (!b) { b = el('button', {}, el('b'), el('span')); b.dataset.key = key; $('nodes').append(b); }
  const at = Fibers.at(u, off);
  b.className = 'n ' + cls; b.onclick = f; b.id = key === 'core' ? 'core' : '';
  const side = cls.startsWith('role') ? team().length : s.tasks.length, room = Fibers.size(side), limit = Fibers.tall ? 44 : 50;
  if (key !== 'core') { b.classList.toggle('tight', room < limit); b.style.setProperty('--s', room + 'px'); }
  b.style.setProperty('--c', color); b.style.left = at[0] + 'px'; b.style.top = at[1] + 'px';
  b.setAttribute('aria-label', `${label}. ${sub}`); b.title = Fibers.tall ? `${label}: ${sub}` : '';
  if (b.dataset.in !== inner) { b.dataset.in = inner; b.firstChild.innerHTML = inner; }
  if (key !== 'core') b.lastChild.replaceChildren(label, el('small', { text: sub }));
  return key;
}

function draw() {
  const r = s.run, T = s.tasks, who = team(), working = r && ['planning', 'running'].includes(r.status) ? s.working : [];
  const now = [who.map(a => a.id + a.ai), T.map(t => t.id), innerWidth, innerHeight].join();
  if (now !== shape) { shape = now; Fibers.layout(); Fibers.weave(who.map(a => ({ id: a.id, color: hex(a.ai) })), T.length); }
  const title = id => T.find(t => t.id === id)?.title || 'the whole project';
  const keep = who.map((a, i) => {
    const mine = working.filter(w => w.role === a.id), ai = mine[0]?.ai || a.ai, full = s.limits[a.ai]?.full;
    const sub = mine.length > 1 ? `Working on ${mine.length} parts` : mine.length ? `Working on ${mine[0].task ? title(mine[0].task) : r.status === 'planning' ? 'your idea' : 'the whole project'}`
      : full ? `${aiName(a.ai)}, no tokens left` : `${aiName(a.ai)}, resting`;
    return node(a.id, 'role' + (mine.length ? ' on' : ''), a.name, sub, a.icon, 0, Fibers.lane(i, who.length), hex(ai), () => enter('role', a.id));
  });
  T.forEach((t, i) => {
    const testing = s.line.some(q => q.now && q.task === t.id && q.run === r.id), you = ['approval', 'failed'].includes(t.status);
    keep.push(node('t:' + t.id, 'part' + (t.status === 'done' || you ? ' on' : '') + (t.status === 'todo' ? ' off' : '') + (you ? ' you' : ''), t.title,
      t.status === 'test' && !testing ? 'In line to test' : PART[t.status], t.status === 'done' ? ICON.done : String(score(t)), 1, Fibers.lane(i, T.length),
      t.status === 'failed' ? '#ff6b7d' : you ? '#ffffff' : '#36e0ee', () => enter('part', t.id)));
  });
  keep.push(node('core', '', 'Project', 'Open the project', ICON.core, .5, 0, '#8fa4ff', () => enter('project')));
  for (const n of [...$('nodes').children]) if (!keep.includes(n.dataset.key)) n.remove();

  // What moves: from an agent to its part, or from a part back to the project.
  Fibers.move([
    ...working.filter(w => who.some(a => a.id === w.role)).map(w => ({ r: who.findIndex(a => a.id === w.role), t: w.task ? T.findIndex(t => t.id === w.task) : null, a: 0, b: w.task ? 1 : .5, c: hex(w.ai) })),
    ...(r?.status === 'running' ? T.map((t, i) => [t, i]).filter(([t]) => ['github', 'merge'].includes(t.status) || s.line.some(q => q.now && q.task === t.id && q.run === r.id)).map(([, i]) => ({ r: null, t: i, a: 1, b: .5, c: '#ffffff' })) : []),
  ]);

  $('title').textContent = r ? r.request : 'What do you want to create?';
  $('sub').textContent = r ? `${r.project.split('\\').pop()} · ${RUN[r.status] || r.status}` : 'Your team is ready.';
  const low = s.ram_level > 0, m = $('memory');
  m.hidden = false; m.className = low ? 'low' : '';
  m.firstChild.textContent = ['', 'Memory almost full, tests wait', 'Memory very low, test stopped', 'Memory is full, work stopped'][s.ram_level] || `${s.free} GB of memory free`;
  m.title = 'Memory (RAM) of your PC. Fusion slows down by itself when it gets full.';
  m.querySelector('b').style.width = Math.round((1 - s.free / s.total) * 100) + '%';
  progress(T, r);
  const name = q => q.run === r?.id ? title(q.task) : 'A part of another project';
  $('line').hidden = !s.line.length;
  $('line').replaceChildren('Test line, most important first', el('ol', {}, s.line.slice(0, 4).map(q => el('li', {}, el('i', { text: q.score }), el('span', { text: name(q) + (q.now ? ' (testing now)' : '') })))));

  const w = need(), b = $('need');
  b.hidden = !w;
  if (w) {
    if (b.dataset.t !== w[0]) { b.dataset.t = w[0]; b.replaceChildren(el('span', { text: w[0] }), el('i', { icon: ICON.arrow })); $('say').textContent = w[0]; }
    b.onclick = safe(w[1]);
    const at = Fibers.at(.5, 0);
    b.style.left = at[0] + 'px'; b.style.top = at[1] + (Fibers.tall ? 74 : 92) + 'px';
  }
  if (open) render();
}

/** A small ring with one arc for each part. */
function progress(T, r) {
  const e = $('progress'), n = T.length, done = T.filter(t => t.status === 'done').length;
  e.hidden = !n;
  if (!n) return;
  const len = 2 * Math.PI * 18, gap = n > 1 ? 3 : 0, one = len / n - gap;
  const arc = (i, color) => `<circle cx="21" cy="21" r="18" stroke="${color}" stroke-dasharray="${one} ${len - one}" stroke-dashoffset="${-(i * len / n + gap / 2)}" transform="rotate(-90 21 21)"/>`;
  const color = t => ({ done: 'url(#g)', failed: '#ff6b7d', approval: '#fff', todo: 'rgba(255,255,255,.14)' }[t.status] || 'rgba(143,164,255,.6)');
  const ring = `<svg viewBox="0 0 42 42" aria-hidden="true"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop offset="0" stop-color="#f04be0"/><stop offset=".5" stop-color="#7f93ff"/><stop offset="1" stop-color="#36e0ee"/></linearGradient></defs>${T.map((t, i) => arc(i, color(t))).join('')}</svg>`;
  const limit = s.settings.limits.idea, used = s.tokens ? `${count(s.tokens)} tokens` + (limit ? ` of ${count(limit)}` : '') : 'No tokens used yet';
  if (e.dataset.k === ring + used) return;
  e.dataset.k = ring + used;
  e.innerHTML = ring;
  e.append(el('div', {}, el('strong', { text: `${done} of ${n} parts` }), el('small', { text: used })));
}

/* ---- inside: one view for each thing you can open ---- */
let diff = {}, shown = '', github = null, repos = null, sent = null, ticks = null, asking = null, telling = null;

const VIEW = {
  role(id) {
    const a = team().find(a => a.id === id);
    if (!a) return [el('h2', { text: 'This agent has left the team' })];
    const levels = LEVEL[a.ai] || ANY_LEVEL, give = n => invoke('role', { role: id, ai: a.ai, model: a.model, effort: a.effort, ...n });
    const same = s.roles.developer.ai === s.roles.reviewer.ai && ['developer', 'reviewer'].includes(id);
    return [el('h2', { text: a.name }), p(a.text), h3('Who does this job'),
      row(Object.keys(s.ais).map(x => btn(aiName(x) + (s.missing[x] ? linked(x) ? ' (not ready)' : ' (not installed)' : ''), () => give({ ai: x, ...(LEVEL[x] ? LEVEL[x][1][1] : { model: s.ais[x][0] }) }), '', { 'aria-pressed': x === a.ai, id: 'ai-' + x })), btn('Add an AI', () => enter('addai'), 'quiet')),
      same && p('Your Builder and Checker are the same AI, so they may miss the same mistakes.', 'dim'),
      linked(a.ai) ? [el('label', { text: 'Model', htmlFor: 'r-m' }), choose('r-m', s.ais[a.ai].map(m => [m, m]), a.model, m => give({ model: m })), p('Small models make more mistakes. You still approve every part.', 'dim')] : [
      h3('How carefully'),
      row(levels.map(([n, m]) => btn(n, () => give(m), '', { 'aria-pressed': Object.entries(m).every(([k, v]) => a[k] === v), id: 'lv-' + n[0] }))),
      p('Better quality is slower and uses your AI limit faster. A change applies to the next job.', 'dim'),
      more('d-role', 'Exact model and effort', el('label', { text: 'Model', htmlFor: 'r-m' }), choose('r-m', s.ais[a.ai].map(m => [m, m]), a.model, m => give({ model: m })),
        el('label', { text: 'Effort', htmlFor: 'r-e' }), choose('r-e', s.efforts.map(m => [m, m]), a.effort, e => give({ effort: e })))],
      row(btn('Manage all agents', () => enter('agents'), 'quiet'))];
  },

  part(id) {
    const t = s.tasks.find(t => t.id === id);
    if (!t) return [el('h2', { text: 'This part is gone' })];
    const v = t.review || {}, can = s.run.status === 'running', o = [el('h2', { text: t.title }), p(PART[t.status] + (t.attempt > 1 ? `, try ${t.attempt}` : ''), t.status === 'failed' ? 'bad' : 'dim')];
    if (can && t.status === 'approval') {
      o.push(box(el('strong', { text: 'What the Checker says' }), p(v.summary || 'No remarks.'), (v.risks || []).map(z => p('Still uncertain: ' + z, 'dim')),
        (v.others || []).map(h => p(`${h.name}: ${h.summary}`, 'dim')), row(btn('Keep this version', async () => { await act('approve_merge', id); leave(); }, 'main'))));
    } else if (v.summary && t.status !== 'todo') o.push(h3('What the Checker says'), p(v.summary), (v.risks || []).map(z => p('Still uncertain: ' + z, 'dim')));
    if (t.status === 'failed') o.push(h3('What went wrong'), el('pre', { text: t.feedback.slice(-900) }));
    if (can && ['approval', 'failed'].includes(t.status)) {
      const stuck = t.status === 'failed';
      o.push(...field('note', stuck ? 'Advice for the next try (optional)' : 'Or say what should change', { rows: 3 }, 'textarea'),
        row(btn(stuck ? 'Try again' : 'Ask for changes', async () => { const n = $('note').value; await act(stuck ? 'retry' : 'send_back', id, n); $('note').value = ''; leave(); })));
    }
    o.push(h3('What it does'), goal(t), h3(`Importance: ${score(t)} out of 100`), p('Each AI gives a score. The highest average is tested first.', 'dim'),
      Object.entries(t.scores).map(([q, n]) => el('div', { className: 'bar' }, el('span', { text: roleName(q) }), el('div', {}, el('i', { css: `width:${n}%` })), el('span', { text: n }))));
    o.push(more('d-part', 'Show details', p('Done when: ' + t.done_when), t.files.length > 0 && p('Files: ' + t.files.join(', '), 'dim'),
      t.deps.length > 0 && p('Comes after: ' + t.deps.map(d => s.tasks.find(z => z.id === d)?.title || d).join(', '), 'dim'),
      !['todo', 'setup', 'done'].includes(t.status) && btn('See the code change', async () => { diff = { id, text: (await invoke('diff', { run: s.run.id, task: id })).text || 'Nothing changed yet.' }; render(); }),
      el('pre', { id: 'diff', text: diff.id === id ? diff.text : '', hidden: diff.id !== id })));
    return o;
  },

  plan() {
    const w = s.run.status === 'plan_ready', a = s.run.plan_audit;
    return [el('h2', { text: w ? 'Does this plan look right?' : 'The plan' }), w && p('Nothing is built until you say yes.', 'dim'),
      s.tasks.map(t => box(el('div', { className: 'top' }, el('strong', { text: t.title }), el('span', { className: 'tag', text: `Importance ${score(t)}` })), goal(t),
        t.deps.length > 0 && p('Waits for: ' + t.deps.map(d => s.tasks.find(z => z.id === d)?.title || d).join(', '), 'dim'))),
      a?.summary && [h3('What the Auditor said about the first plan'), p(a.summary), a.remarks.length > 0 && more('d-aud', `Remarks (${a.remarks.length}), already given to the Planner`, a.remarks.map(m => box(el('strong', { text: m.title }), p(m.detail, 'dim'))))],
      s.run.style && more('d-look', 'The look chosen by the Designer', el('pre', { text: s.run.style })),
      w && [row(btn('Looks good, start', async () => { await act('approve_plan'); leave(); }, 'main')), ...field('wish', 'Or say what should change', { rows: 3 }, 'textarea'),
        row(btn('Change the plan', async () => { const n = $('wish').value.trim(); if (!n) throw Error('Say what should change first.'); await act('replan', null, n); $('wish').value = ''; leave(); }))]].flat(3);
  },

  audit() {
    const a = s.run.audit, wait = s.run.status === 'audit_ready';
    if (!a?.remarks) return [el('h2', { text: 'No audit yet' })];
    ticks ??= new Set(a.remarks.flatMap((m, i) => m.level === 'blocking' ? [i] : []));
    return [el('h2', { text: wait ? 'What should be fixed?' : 'The audit' }), p(a.summary),
      wait && p('Tick what you want. The serious ones are ticked already. The Builder fixes them, and you approve the result.', 'dim'),
      a.remarks.map((m, i) => box(el('div', { className: 'top' }, wait ? tick('checkbox', 'r' + i, ticks.has(i), m.title, m.detail, on => { on ? ticks.add(i) : ticks.delete(i); render(); }) : el('div', {}, el('strong', { text: m.title }), p(m.detail, 'dim')),
        el('span', { className: 'tag ' + m.level, text: { blocking: 'Serious', important: 'Important', idea: 'Idea' }[m.level] })))),
      wait && row(btn('Fix what I ticked', async () => { await act('fix_audit', null, JSON.stringify([...ticks])); ticks = null; leave(); }, 'main', { disabled: !ticks.size }),
        btn('Keep the project as it is', async () => { await act('fix_audit', null, '[]'); ticks = null; leave(); }))];
  },

  project() {
    const r = s.run;
    if (!r) return [el('h2', { text: 'No project yet' }), row(btn('Start with an idea', () => enter('idea'), 'main'))];
    const live = !['done', 'stopped'].includes(r.status), a = s.app, on = ['starting', 'ready'].includes(a?.status);
    const o = [el('h2', { text: RUN[r.status] || r.status }), p(r.request)];
    if (r.status === 'paused') o.push(box(p(r.note, 'bad'), row(btn('Continue', () => act('resume'), 'main'), btn('Open settings', () => enter('settings'), 'quiet'))));
    if (s.tasks.some(t => t.status === 'done')) {
      o.push(box(el('strong', { text: 'Try it' }), a?.status === 'failed' ? el('pre', { text: a.text }) : p(a ? a.text + (a.status === 'starting' ? '…' : '') : 'It runs in Docker, a sealed box away from your files. What you type in it is lost when you close it.', 'dim'),
        row(a?.status !== 'starting' && (a?.status !== 'ready' || a.url) && btn(a?.status === 'ready' ? 'Show it in the browser' : a?.status === 'failed' ? 'Try again' : 'Open my app', () => act('open_app'), 'main'),
          on && btn(a.status === 'starting' ? 'Cancel' : 'Close my app', () => act('close_app')), btn('Open the folder', () => act('open_folder')))));
    }
    o.push(row(s.tasks.length > 0 && btn('See the plan', () => enter('plan')), r.audit?.remarks && btn('See the audit', () => enter('audit')),
      btn('Push to GitHub', () => enter('push', r.project)), !live && btn('Continue with a new idea', () => enter('idea', { project: r.project })), ['planning', 'running'].includes(r.status) && btn('Pause', () => act('pause')),
      live && twice('Stop', 'Stop for good? Press again', () => act('stop'))));
    o.push(h3('What happened'), s.events.slice(0, 12).map(e => item((e.task ? (s.tasks.find(t => t.id === e.task)?.title || e.task) + ': ' : '') + e.text, time(e.ts))));
    o.push(h3('Where it is'), item('Folder', r.project), item('Tests run in', `Docker (${r.image || s.image})`), item('Extra test on GitHub', r.github ? 'Yes' : 'No'));
    o.push(more('d-use', 'Tokens and memory', s.usage.map(u => item(roleName(u.role), `${u.calls} times, up to ${u.peak || 0} MB of memory` + (u.tin ? `, ${count(u.tin + u.tout)} tokens` : '')))));
    return o.flat();
  },

  idea(from) {
    const f = from || {}, known = s.projects.filter(q => q.there), own = {};
    const text = field('i-idea', 'Describe it in your own words', { rows: 4, placeholder: 'A small tool that…', value: f.text || '' }, 'textarea');
    const where = field('i-dir', 'Folder', { value: s.home + '\\my-idea' }), details = [...field('i-test', 'Test command', { value: 'python -m unittest discover' }),
      ...field('i-setup', 'Setup command (optional)', { placeholder: 'npm ci' }), ...field('i-img', 'Docker image', { value: s.image })];
    const name = t => t.toLowerCase().normalize('NFD').replace(/[^a-z0-9 ]/g, '').split(' ').filter(z => z.length > 2).slice(0, 4).join('-') || 'my-idea';
    const folder = el('div', {}, ...where), pick = choose('i-project', [['', 'A new project'], ...known.map(q => [q.path, q.name])], f.project || '', async path => {
      folder.hidden = !!path;
      if (!path) return;
      const last = known.find(q => q.path === path)?.last, g = last || await manage('guess', { path });
      details[1].value = g.test_cmd; details[3].value = g.setup_cmd; details[5].value = g.image || s.image;
    });
    if (f.project) safe(pick.onchange)();
    text[1].oninput = () => { if (!own.dir) where[1].value = s.home + '\\' + name(text[1].value); };
    where[1].oninput = () => own.dir = true;
    if (f.text) text[1].oninput();
    let mode = s.settings.plan_mode;
    const docker = s.tools.docker;
    return [el('h2', { text: f.project ? 'What should come next?' : 'What do you want to create?' }), ...text,
      el('label', { text: 'Project', htmlFor: 'i-project' }), pick, folder,
      h3('How is the plan accepted?'), box(MODES.map(([k, n, d]) => tick('radio', 'mode', k === mode, n, d + (k === 'audit' && !s.roles.auditor.on ? ' Add the Auditor to your team first.' : ''), () => mode = k))),
      p(docker ? 'Tests run inside Docker, a sealed box away from your files. Keep Docker Desktop open.' : 'Fusion needs Docker Desktop to test safely.', 'dim'), !docker && row(btn('See what is missing', () => enter('start'), 'main')),
      more('d-idea', 'Tests and other details', ...details, tick('checkbox', 'i-git', false, 'Also test on GitHub', s.tools.github ? 'This uploads the code to the GitHub project.' : 'Connect GitHub in Settings first.', on => own.github = on)),
      row(btn('Make a plan', async () => {
        if (!text[1].value.trim()) throw Error('Describe your idea first.');
        const made = await invoke('create', { new: { project: pick.value || where[1].value, request: text[1].value, test_cmd: details[1].value, setup_cmd: details[3].value, image: details[5].value, github: !!own.github, plan_mode: mode } });
        if (f.saved) await manage('delete_idea', { id: f.saved });
        leave(); show(made.run);
      }, 'main', { disabled: !docker }),
        !f.saved && btn('Save it for later', async () => { await manage('add_idea', { text: text[1].value }); enter('todo'); }, 'quiet'))];
  },

  projects() {
    const card = q => {
      const last = q.last, over = !last || ['done', 'stopped'].includes(last.status), about = q.about || q.first || 'No description yet.';
      // Straight to work: the unfinished idea, or a new one for this project.
      const resume = async () => {
        if (!over) {
          const mine = last.status === 'paused' && last.note === 'Paused by you';
          leave(); show(q.run);
          if (mine) await invoke('act', { run: q.run, action: 'resume', task: null, note: '' });
          return;
        }
        if (q.run) show(q.run);
        enter('idea', { project: q.path });
      };
      const tag = q.there ? RUN[last?.status] || 'New' : 'Folder not found';
      return box(el('div', { className: 'top' }, el('div', {}, el('strong', { text: q.name }), el('span', { className: 'tag' + (last?.status === 'done' ? ' good' : q.there ? '' : ' blocking'), text: tag })),
        q.there && btn('Resume my project', resume, 'main')),
      telling === q.path ? [...field('p-about', 'Description', { rows: 2, value: about, maxLength: 500 }, 'textarea'),
        row(btn('Save', async () => { await manage('describe', { path: q.path, text: $('p-about').value }); telling = null; render(true); }, 'main'), btn('Cancel', () => { telling = null; render(true); }, 'quiet'))]
        : el('p', { text: about, className: 'dim about', title: about }),
      row(q.run && over && btn('Open', () => { leave(); show(q.run); }, 'small'), telling !== q.path && btn('Edit description', () => { telling = q.path; render(true); $('p-about').focus(); }, 'small'),
        q.there && btn('Push to GitHub', () => enter('push', q.path), 'small'),
        twice('Remove from the list', 'Remove? Your files stay. Press again', () => manage('hide_project', { path: q.path }), 'quiet small')));
    };
    return [tabs('projects'), el('h2', { text: 'My projects' }), row(btn('New project', () => enter('idea'), 'main'), btn('Add an existing project', async () => {
      const path = await invoke('pick_folder', { start: s.home });
      if (!path) return;
      const a = await manage('add_project', { path });
      asking = a.needs_git ? path : null; render(true);
    })),
    asking && box(el('strong', { text: 'Start keeping versions here?' }), p(asking, 'dim'),
      p('Fusion saves each step with Git, so that nothing is lost. It adds a hidden .git folder and, if there is none, a small .gitignore file that keeps passwords (.env) and rebuilt files out. Your own files do not change.'),
      row(btn('Yes, add it', async () => { await manage('add_project', { path: asking, prepare: true }); asking = null; render(true); }, 'main'), btn('No', () => { asking = null; render(true); }, 'quiet'))),
    s.projects.length ? s.projects.map(card) : p('Nothing here yet.', 'dim')].flat(3);
  },

  push(path) {
    const name = path.split('\\').pop(), head = [el('h2', { text: 'Push to GitHub' }), p(name)];
    if (!github) return [...head, p('Looking for your GitHub account…', 'dim')];
    if (!github.account) return [...head, p('Connect your GitHub account first. You do it once.'), row(btn('Open settings', () => enter('settings'), 'main'))];
    if (sent) return [...head, box(el('strong', { text: `Sent to ${sent.repo}` }), p(`Branch: ${sent.branch}`, 'dim'), row(btn('Done', leave, 'main'), btn('Send it somewhere else', () => { sent = null; render(true); }, 'quiet')))];
    if (!repos) return [...head, p('Getting your repositories…', 'dim')];
    const list = repos.repos.map(r => [r.nameWithOwner, `${r.nameWithOwner} (${r.visibility.toLowerCase()}${r.isEmpty ? ', empty' : ''})`]);
    if (repos.linked && !list.some(r => r[0] === repos.linked)) list.unshift([repos.linked, repos.linked]);
    const fresh = field('p-name', 'Name', { value: name.replace(/[^A-Za-z0-9_-]+/g, '-').replace(/^-+/, '') });
    let open = false;
    const make = el('div', {}, ...fresh, tick('checkbox', 'p-public', false, 'Public', 'Everyone on the internet can read the code. Leave it off to keep it private.', on => { open = on; }));
    const note = p('', 'dim'), say = () => {
      make.hidden = !!where.value;
      const r = repos.repos.find(r => r.nameWithOwner === where.value);
      note.textContent = r?.visibility === 'PUBLIC' ? 'This repository is public: everyone will be able to read the code.' : '';
    };
    const where = choose('p-repo', [['', 'Create a new repository'], ...list], repos.linked || '', say);
    say();
    return [...head, el('label', { text: 'Repository', htmlFor: 'p-repo' }), where, note, make,
      p('All saved versions are sent, with the name and email written on them. Parts you have not approved stay on this PC. Nothing already on GitHub is replaced.', 'dim'),
      row(btn('Push', async b => { b.textContent = 'Sending…'; try { sent = await manage('github_push', { path, repo: where.value || fresh[1].value.trim(), public: open }); render(true); } finally { b.textContent = 'Push'; } }, 'main'))];
  },

  todo() {
    return [tabs('todo'), el('h2', { text: 'TODO projects' }), p('Ideas you want to build later.', 'dim'), ...field('new-idea', 'Write an idea down', { rows: 2, placeholder: 'A page that…' }, 'textarea'),
      row(btn('Save', async () => { await manage('add_idea', { text: $('new-idea').value }); $('new-idea').value = ''; }, 'main')),
      s.ideas.length ? s.ideas.map(i => box(el('p', { text: i.text, css: 'white-space:pre-line' }), row(btn('Start it', () => enter('idea', { text: i.text, saved: i.id })), twice('Delete', 'Delete? Press again', () => manage('delete_idea', { id: i.id }))))) : p('No ideas saved yet.', 'dim')].flat();
  },

  start() {
    return [el('h2', { text: s.settings.welcomed ? 'What Fusion needs' : 'Welcome to Fusion' }), p('Several AIs build your project together, and you approve every part.'),
      el('div', { id: 'needs' }, p('Looking at what is on this PC…', 'dim'))];
  },

  addai() {
    const here = el('div', { id: 'here' }), key = field('c-key', 'Key', { type: 'password', autocomplete: 'off', placeholder: 'Leave empty if it needs none' });
    const name = field('c-name', 'Name', { maxLength: 30, placeholder: 'Mistral' }), address = field('c-address', 'Address', { placeholder: 'https://…/v1', spellcheck: false });
    const model = field('c-model', 'Model', { list: 'c-models', placeholder: 'Press "Find the models" first', autocomplete: 'off' }), models = el('datalist', { id: 'c-models' }), note = p('', 'dim');
    model[1].setAttribute('list', 'c-models');
    const pick = ([n, a, about]) => el('button', { className: 'glass pick', onclick: () => { name[1].value = n; address[1].value = a; model[1].value = ''; models.replaceChildren(); note.textContent = ''; key[1].focus(); } }, el('strong', { text: n }), el('small', { text: about }));
    const wait = async (b, text, f) => { const old = b.textContent; b.textContent = text; try { await f(); } finally { b.textContent = old; } };
    VIEW.addai.local(here);
    return [el('h2', { text: 'Add an AI' }), here,
      h3('Any other AI, by its address'), p('The universal connector. It works with every service that uses the OpenAI format, and most do. You need a key from their website.'),
      el('div', { className: 'picks' }, SERVICES.map(pick)), p('For OpenAI, use Codex: it is already in Fusion and works with your ChatGPT account.', 'dim'),
      box(name, address, key, p('The key is kept by Windows, not in a file of Fusion. It is only sent to this address.', 'dim'),
        row(btn('Find the models', b => wait(b, 'Looking…', async () => {
          const found = await manage('ai_models', { address: address[1].value, key: key[1].value });
          address[1].value = found.address; models.replaceChildren(...found.models.map(m => el('option', { value: m })));
          note.textContent = `${found.models.length} models found. Choose one below: click in the field, or type a part of its name.`; model[1].focus();
        }))), note, model, models,
        p('Online AIs receive the code of your project, and most of them cost money for each use. They never take over a job by themselves: you choose it.', 'dim'),
        row(btn('Test and add', b => wait(b, 'Testing…', async () => {
          await manage('add_ai', { name: name[1].value, address: address[1].value, key: key[1].value, model: model[1].value });
          key[1].value = ''; fail(`${name[1].value} is ready. Give it a job in "Your team".`, true); enter('agents');
        }), 'main')))].flat(3);
  },

  agents() {
    const conn = ai => s.connections.list.find(c => c.id === ai);
    const about = ai => p(conn(ai).local ? 'Runs on this PC, free. Your code stays here.' : `Online, at ${conn(ai).address.split('/')[2]}. Your code is sent there, and its price is between you and them.`, 'dim');
    const limit = (ai, n) => set({ limits: { ...s.settings.limits, day: { ...s.settings.limits.day, [ai]: +n } } });
    const card = a => box(el('div', { className: 'top' }, el('div', { className: 'who' }, el('i', { icon: a.icon, css: `--c:${hex(a.ai)}` }), el('div', {}, el('strong', { text: a.name }), p(`${aiName(a.ai)}, ${a.model}, ${a.effort} effort`, 'dim'))),
      row(btn('Change', () => enter('role', a.id)), a.helper ? twice('Remove', 'Remove? Press again', () => manage('remove_agent', { id: a.id })) : ['designer', 'auditor'].includes(a.id) && btn('Remove', () => manage('agent_on', { role: a.id, on: false }), 'quiet'))));
    const out = ['designer', 'auditor'].filter(q => !s.roles[q].on);
    const ready = [['Security', 'Look for passwords or keys in the code, unsafe input, and data that others could read.'], ['Simple words', 'Check that every text a user sees is short, clear and free of technical words.'], ['Speed', 'Look for slow code, repeated work and pages that load too much.']].filter(([n]) => !s.helpers.some(h => h.name === n));
    return [el('h2', { text: 'Your agents' }), h3('Your AIs'), p('Fusion finds the AIs on this PC by itself.', 'dim'), row(btn('Add an AI', () => enter('addai'), 'main')),
      Object.entries(s.limits).map(([ai, u]) => box(el('div', { className: 'top' }, el('div', { className: 'who' }, el('i', { css: `--c:${hex(ai)}`, text: aiName(ai)[0] }), el('div', {}, el('strong', { text: aiName(ai) }),
        p(`${count(u.day)} tokens in 24 hours, ${count(u.week)} in 7 days`, 'dim'))), el('span', { className: 'tag' + (s.missing[ai] || u.full ? ' blocking' : ' good'), text: s.missing[ai] ? linked(ai) ? 'Not ready' : 'Not installed' : u.full ? 'No tokens left' : 'Ready' })),
      s.missing[ai] ? p(s.missing[ai], 'dim') : linked(ai) ? about(ai) : u.left ? [el('div', { className: 'meter' + (u.left.percent < 15 ? ' low' : '') }, el('i', { css: `width:${u.left.percent}%` })), p(`${u.left.percent} % of your account's limit is left` + (u.left.resets ? `, full again on ${day(u.left.resets)}.` : '.'), 'dim')]
        : p(ai === 'claude' ? 'Claude does not tell other apps how much is left, so you see the tokens that Fusion counted.' : loading ? 'Asking how much is left…' : 'It did not say how much is left.', 'dim'),
      u.full && p(`${u.full.why} Fusion tries again at ${time(u.full.until)}.`, 'bad'),
      el('label', { text: 'Most tokens in 24 hours', htmlFor: 'l-' + ai }), choose('l-' + ai, amounts(u.limit), u.limit || 0, n => limit(ai, n)),
      linked(ai) && (s.missing[ai] || !conn(ai).local) && row(twice('Remove', 'Remove? Press again', () => manage('remove_ai', { id: ai }))))),
      h3('Your team'), team().map(card),
      out.map(q => box(el('div', { className: 'top' }, el('div', { className: 'who' }, el('i', { icon: ROLE[q].i, css: '--c:#777' }), el('div', {}, el('strong', { text: ROLE[q].n }), p(ROLE[q].d, 'dim'))), btn('Add', () => manage('agent_on', { role: q, on: true }), 'main')))),
      h3('Add an agent'), p('An extra checker with one special job. It reads every part before you do and can send it back. Each one uses more tokens.', 'dim'),
      ready.length > 0 && row(ready.map(([n, d]) => btn(n, () => { $('a-name').value = n; $('a-job').value = d; }))),
      ...field('a-name', 'Name', { maxLength: 30 }), ...field('a-job', 'What should it look at?', { rows: 3 }, 'textarea'),
      row(btn('Add to the team', async () => { await manage('save_agent', { name: $('a-name').value, job: $('a-job').value }); $('a-name').value = $('a-job').value = ''; }, 'main'))].flat(3);
  },

  settings() {
    const c = s.settings, line = (id, label, key, o = {}) => { const f = field(id, label, { value: c[key], ...o }); f[1].onchange = safe(() => set({ [key]: f[1].value.trim() })); return f; };
    const home = field('s-home', 'New projects are saved in', { value: s.home });
    home[1].onchange = safe(() => set({ home: home[1].value.trim() }));
    const g = github;
    return [el('h2', { text: 'Settings' }),
      h3('Projects'), home[0], el('div', { className: 'join' }, home[1], btn('Choose…', async () => { const d = await invoke('pick_folder', { start: s.home }); if (d) await set({ home: d }); })), p('Projects you already have stay where they are.', 'dim'),
      h3('How is a plan accepted?'), box(MODES.map(([k, n, d]) => tick('radio', 's-mode', c.plan_mode === k, n, d, () => set({ plan_mode: k })))),
      h3('Tokens'), box(el('label', { text: 'Most tokens for one idea', htmlFor: 's-idea', css: 'margin-top:0' }), choose('s-idea', amounts(c.limits.idea), c.limits.idea, n => set({ limits: { ...c.limits, idea: +n } })),
        p('You are told at 80 %. At the limit, work in progress finishes and nothing new starts.', 'dim'),
        el('label', { text: 'Most AI calls for one idea', htmlFor: 's-calls' }), choose('s-calls', [...new Set([20, 40, 60, 100, 200, c.max_calls_per_run])].sort((a, b) => a - b).map(n => [n, n]), c.max_calls_per_run, n => set({ max_calls_per_run: +n })),
        tick('checkbox', 's-switch', c.switch_when_full, 'Use another AI when one is full', 'Otherwise the work pauses until you continue it. The Builder never checks its own work if a third AI is free.', on => set({ switch_when_full: on }))),
      h3('Git and GitHub'), box(!g ? p('Looking for your GitHub account…', 'dim') : g.account ? [el('strong', { text: `Connected as ${g.account}` }), p('Open "My projects" and press "Push to GitHub" on the project you want to send.', 'dim')]
        : [el('strong', { text: g.tool ? 'Not connected' : 'GitHub needs a small free tool' }), p(g.tool ? 'A black window opens and your browser asks you to sign in. Fusion never sees your password.' : 'A black window opens and installs GitHub CLI, the official tool, with Windows (winget). Then come back to connect.', 'dim'),
          row(btn(g.tool ? 'Connect GitHub' : 'Install the tool', () => manage('github_connect'), 'main'), btn('Check again', async () => { github = null; render(true); github = await manage('github'); if (open?.kind === 'settings') render(true); }))],
        line('s-name', 'Name on your saved versions', 'git_name', { placeholder: 'Fusion engine' }), line('s-mail', 'Email on your saved versions', 'git_email', { placeholder: 'fusion@localhost' }),
        p('This address is written in the history of the project. Anyone who gets the project can read it.', 'dim')),
      h3('This PC'), row(btn('Check what Fusion needs', () => enter('start'))), box(tick('checkbox', 's-note', c.notifications, 'Windows notifications', 'When something is ready for you and Fusion is not in front.', on => set({ notifications: on })),
        el('label', { text: 'Memory for each test', htmlFor: 's-ram' }), choose('s-ram', [...new Set([1, 1.5, 2, 3, 4, c.test_memory_gb])].sort((a, b) => a - b).map(n => [n, `${n} GB`]), c.test_memory_gb, n => set({ test_memory_gb: +n })))].flat(3);
  },
};
const SERVICES = [
  ['OpenRouter', 'https://openrouter.ai/api/v1', 'One key for models from many companies.'],
  ['Mistral', 'https://api.mistral.ai/v1', 'A French company, with models made for code.'],
  ['DeepSeek', 'https://api.deepseek.com/v1', 'A Chinese company, known for low prices.'],
  ['Groq', 'https://api.groq.com/openai/v1', 'Runs open models from other companies, very fast.'],
  ['Grok', 'https://api.x.ai/v1', 'The AI of xAI. Not the same as Groq.'],
];
const install = id => btn('Install', () => manage('install_ai', { id }), 'main');
/** Something Fusion needs: its name, what it is for, and a button when it is not ready. */
const line = (id, name, sub, problem, ...buttons) => box(el('div', { className: 'top' }, el('div', { className: 'who' }, el('i', { css: `--c:${hex(id)}`, text: name[0] }), el('div', {}, el('strong', { text: name }), p(sub, 'dim'))),
  problem ? row(buttons) : el('span', { className: 'tag good', text: 'Ready' })));
const localLines = () => s.connections.here.map(h => {
  const none = /not installed/.test(h.problem), shut = /not open/.test(h.problem), empty = /no model/.test(h.problem);
  const help = { ollama: 'Free AIs on this PC.', lmstudio: 'Free AIs on this PC. In LM Studio, load a model with 16,000 tokens of context, then start its server in the Developer tab.' }[h.id];
  return line(h.id, h.name, h.problem ? `${h.problem} ${help}` : h.models.join(', '), h.problem, none && install(h.id), shut && h.id === 'ollama' && btn('Open Ollama', () => manage('open_ollama'), 'main'),
    empty && h.id === 'ollama' && [['qwen3:8b', 'Get a model (5.2 GB)'], ['qwen3:4b', 'Get a small one (2.5 GB)']].map(([model, text]) => btn(text, () => manage('get_model', { model }), 'small')));
});
/** The first start: what is missing on this PC. It looks again by itself while it is open. */
VIEW.start.fill = found => {
  const place = $('needs'), key = JSON.stringify([found, s.missing, s.connections.here]);
  if (!place || place.dataset.k === key) return;
  if (!place.dataset.k) $('cell').scrollTop = 0;
  place.dataset.k = key;
  const mine = Object.keys(s.ais).filter(a => !linked(a)), able = a => !s.missing[a] && found.signed[a] !== false;
  const ai = Object.keys(s.ais).some(a => linked(a) ? !s.missing[a] : able(a)), shut = /not running/.test(found.docker), all = found.git && !found.docker && ai;
  watchNeeds.all = all;
  const about = { claude: 'Uses your Claude account.', codex: 'Uses your ChatGPT account.', antigravity: 'Uses your Google account.' };
  const words = { git: 'Saves a version of every step, so nothing is lost.', docker: 'Runs the tests of your projects in a sealed box, away from your files.' };
  place.replaceChildren(p(all ? 'Everything is ready.' : 'Install what is missing. This page sees it by itself.', all ? 'good' : 'dim'),
    h3('Always needed'), line('git', 'Git', words.git, !found.git, install('git')),
    line('docker', 'Docker Desktop', found.docker ? `${found.docker} ${shut ? '' : words.docker + ' Windows may ask to restart.'}` : words.docker, found.docker, shut ? btn('Open Docker', () => manage('open_docker'), 'main') : /not installed/.test(found.docker) && install('docker')),
    h3('At least one AI'), p('One is enough to start. With two or three, one can check the work of another.', 'dim'),
    ...mine.map(a => line(a, aiName(a), s.missing[a] || (found.signed[a] === false ? 'Installed, but nobody is signed in.' : found.signed[a] ? about[a] : about[a] + ' Fusion cannot see if you are signed in.'),
      s.missing[a] || !found.signed[a], s.missing[a] ? install(a) : btn('Sign in', () => manage('sign_in', { id: a }), found.signed[a] === false ? 'main' : 'quiet'))),
    ...localLines(), row(btn('Add an AI by its address', () => enter('addai'), 'quiet')),
    row(btn(all ? 'Start using Fusion' : 'Continue anyway', async () => { await set({ welcomed: true }); leave(); }, all ? 'main' : 'quiet')));
};
/** Each look starts a few programs, so when all is ready it waits until you come back to the window. */
async function watchNeeds() {
  while (open?.kind === 'start') {
    watchNeeds.back = false;
    try { const found = await manage('check'); await new Promise(r => setTimeout(r, 150)); VIEW.start.fill(found); } catch (e) { fail(e.message || String(e)); }
    const until = Date.now() + 6000;
    do await new Promise(r => setTimeout(r, 500)); while (open?.kind === 'start' && !watchNeeds.back && (watchNeeds.all || document.hidden || Date.now() < until));
  }
  watchNeeds.on = false;
}
addEventListener('focus', () => watchNeeds.back = true);
/** The part of "Add an AI" that Fusion finds by itself. */
VIEW.addai.local = (place = $('here')) => {
  const again = btn('Look again', async () => { await manage('look_here'); VIEW.addai.local(); }, 'quiet');
  const known = Object.keys(s.ais).filter(a => !linked(a)).map(a => line(a, aiName(a), s.missing[a] || 'Uses your own account.', s.missing[a], install(a)));
  place.replaceChildren(h3('Found on this PC'), p('Fusion looks for these by itself. Local AIs are free and your code stays here, but they are weaker and use the memory of your PC.', 'dim'), ...known, ...localLines(), row(again),
    p('After an installation, press "Look again". Sign in to the AI once if it asks.', 'dim'));
};
const tabs = now => el('div', { className: 'tabs', role: 'tablist' }, [['projects', 'My projects'], ['todo', 'TODO projects']].map(([kind, text]) =>
  el('button', { role: 'tab', id: 'tab-' + kind, text: text + (kind === 'todo' && s.ideas.length ? ` (${s.ideas.length})` : ''), 'aria-selected': kind === now, onclick: () => { enter(kind); $('tab-' + kind).focus(); } })));
let loading = false;
const amounts = now => [...new Set([...TOKENS, now || 0])].sort((a, b) => a - b).map(n => [n, n ? `${count(n)} tokens` : 'No limit']);

function render(first) {
  const { kind, id } = open;
  if (['idea', 'addai', 'start'].includes(kind) && !first) return; // it is a form: nothing may move while you write
  const shared = [s.roles, s.helpers, s.missing, s.limits, s.settings, s.home, s.connections];
  const key = JSON.stringify({ role: shared, agents: [shared, loading], settings: [shared, github], projects: [s.projects, asking, telling], todo: [s.ideas], push: [id, github, repos, sent] }[kind] || [kind, id, s.run, s.tasks, s.app, kind === 'project' && [s.events, s.usage], diff.id, ticks && [...ticks]]);
  if (key === shown && !first) return;
  shown = key;
  const B = $('body'), focus = document.activeElement, at = focus?.id, from = focus?.selectionStart, old = {};
  const wide = [...B.querySelectorAll('details[open]')].map(d => d.id);
  if (!first) B.querySelectorAll('textarea,#a-name').forEach(e => old[e.id] = e.value);
  if (!first && focus?.matches?.('#body input:not([type=checkbox]):not([type=radio])')) old[at] = focus.value;
  B.replaceChildren(...VIEW[kind](id).flat(3).filter(Boolean));
  for (const [i, v] of Object.entries(old)) if ($(i)) $(i).value = v;
  if (!first) wide.forEach(i => $(i) && ($(i).open = true));
  if (!first && at && $(at)) { $(at).focus({ preventScroll: true }); try { $(at).selectionStart = $(at).selectionEnd = from; } catch { /* not a text field */ } }
}

function enter(kind, id) {
  $('pop').hidden = true;
  const place = kind === 'role' ? Fibers.at(0, Fibers.lane(team().findIndex(a => a.id === id), team().length)) : kind === 'part' ? Fibers.at(1, Fibers.lane(s.tasks.findIndex(t => t.id === id), s.tasks.length)) : Fibers.at(.5, 0);
  if (!open) open = { from: document.activeElement };
  Object.assign(open, { kind, id }); diff = {}; asking = telling = null; ticks = null; repos = sent = null;
  Fibers.zoom(place); render(true);
  $('stage').inert = true; $('cell').scrollTop = 0; $('cell').classList.add('in');
  (kind === 'idea' ? $('i-idea') : $('back')).focus();
  if (kind === 'agents' && !loading) { loading = true; render(); safe(() => manage('usage'))().then(() => { loading = false; if (open?.kind === 'agents') render(); }); }
  if (kind === 'start' && !watchNeeds.on) { watchNeeds.on = true; watchNeeds(); }
  if (kind === 'addai') safe(() => manage('look_here'))().then(() => { if (open?.kind === 'addai') VIEW.addai.local(); });
  if (['settings', 'push'].includes(kind)) safe(async () => {
    if (!github?.account) github = await manage('github');
    const here = () => open?.kind === kind && open.id === id;
    if (here()) render();
    if (kind !== 'push' || !github.account) return;
    const found = await manage('github_repos', { path: id });
    if (here()) { repos = found; render(); }
  })();
}
function leave() {
  if (!open) return;
  const from = open.from; open = null;
  Fibers.zoom(null); $('stage').inert = false; $('cell').classList.remove('in');
  if (from?.isConnected) from.focus({ preventScroll: true });
  draw();
}

/* ---- buttons that are always there ---- */
$('menu').innerHTML = ICON.menu; $('gear').innerHTML = ICON.gear;
$('back').onclick = leave; $('new').onclick = () => s && enter('idea'); $('gear').onclick = () => s && enter('settings');
const menu = on => {
  const m = $('pop'); if (on && !s) return;
  m.hidden = !on; $('menu').setAttribute('aria-expanded', on);
  if (!on) return;
  const line = (icon, name, sub, kind) => el('button', { role: 'menuitem', onclick: () => enter(kind) }, el('span', { icon }), el('span', {}, name, el('small', { text: sub })));
  const ideas = s.ideas.length;
  m.replaceChildren(line(ICON.folder, 'My projects', 'Resume, add, push to GitHub', 'projects'), line(ICON.list, 'TODO projects', ideas ? `${ideas} saved for later` : 'Ideas for later', 'todo'), line(ICON.team, 'Manage agents', 'Your team and what is left', 'agents'));
  m.firstChild.focus();
};
$('menu').onclick = () => menu($('pop').hidden);
addEventListener('pointerdown', e => { if (!$('pop').hidden && !e.target.closest('#pop,#menu')) menu(false); });
addEventListener('keydown', e => {
  if (!$('pop').hidden) {
    const f = [...$('pop').children], i = f.indexOf(document.activeElement);
    if (e.key === 'Escape') { menu(false); $('menu').focus(); }
    if (['ArrowDown', 'ArrowUp'].includes(e.key)) { e.preventDefault(); f[(i + (e.key === 'ArrowDown' ? 1 : f.length - 1)) % f.length].focus(); }
    if (e.key === 'Tab') menu(false);
    return;
  }
  if (!open) return;
  if (e.key === 'Escape') leave();
  if (e.key === 'Tab') {
    const f = [...$('cell').querySelectorAll('button,input,select,textarea,summary')].filter(z => !z.disabled && z.getClientRects().length), a = document.activeElement;
    if (e.shiftKey && a === f[0]) { e.preventDefault(); f.at(-1).focus(); } else if (!e.shiftKey && a === f.at(-1)) { e.preventDefault(); f[0].focus(); }
  }
});
addEventListener('resize', () => { shape = ''; if (s) draw(); });

/* ---- news from the engine ---- */
function down(why) {
  $('title').textContent = 'Fusion cannot go on'; $('sub').textContent = why;
  $('nodes').replaceChildren(); $('progress').hidden = $('line').hidden = $('memory').hidden = true;
  const b = $('need'); b.hidden = false; b.dataset.t = ''; b.replaceChildren(el('span', { text: 'Restart Fusion' }), el('i', { icon: ICON.arrow }));
  b.onclick = () => invoke('restart'); b.style.left = '50%'; b.style.top = '56%';
}
Fibers.layout();
(async () => {
  let first = true;
  for (;;) {
    if (document.hidden) { await new Promise(r => document.addEventListener('visibilitychange', r, { once: true })); continue; }
    const asked = run;
    try {
      const n = await Promise.race([invoke('state', { seen: version, run }), new Promise(r => wake = () => r(null))]);
      if (!n || asked !== run) continue;
      s = { app: null, tokens: 0, ...n }; for (const k of ['tasks', 'events', 'usage', 'working']) s[k] ??= [];
      version = n.version; run = n.run?.id ?? null;
    } catch (e) { down(e.message || String(e)); s = null; version = null; await new Promise(r => setTimeout(r, 3000)); continue; }
    draw();
    if (first) { first = false; if (!s.settings.welcomed) enter('start'); }
  }
})();
