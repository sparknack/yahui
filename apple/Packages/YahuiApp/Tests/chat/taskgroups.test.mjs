// node --test apple/Packages/YahuiApp/Tests/chat/taskgroups.test.mjs
// Task states in three groups (03.03 §7.1), told apart in one place (projection.js taskGroup):
// running (pending, running, waiting, unknown, a word the page does not know: counted, launch row
// live), waiting on background work (`waiting_background`: not counted, listed after the running
// ones, launch row not live, never dismissed) and finished (`ended` among them: over with no outcome
// recorded, "Result unknown"). The work strip's groups and count, the
// launch rows, the task notice, the empty sub-agent view, the state words, and a dismissal that
// names the end it dismissed (a resumed sub-agent that ends again is shown again). Nesting: a task
// beneath its listed parent, in the parent's group, unless the parent has finished and the task has
// not (then at the top level by its own state); counted by its own state; a finished task dismissed by
// hand takes the rows drawn beneath it. Constructed protocol data through projection.js and
// render.js, in node; the page: taskgroups-page.test.mjs, dismiss.test.mjs.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');
const R = require('../../Sources/ChatHost/Resources/Chat/render.js');

const text = s => [{type: 'text', body: {text: s}}];
let pos = 0;
const at = x => Object.assign({position: String(++pos * 256), revision: '1', created_at: '2026-01-01T09:00:00Z', turn_id: 't1'}, x);
const task = (id, state, extra) => Object.assign({id, kind: 'subagent', state, title: 'agent ' + id, launched_by: 'L-' + id}, extra);
const live = (tasks, activity = 'idle') => ({activity: {state: activity}, requests: [], queue: [], schedules: [], settings: [], tasks});
const TURNS = {t1: {id: 't1', position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 4000, started_at: '2026-01-01T09:00:00Z'}};
/** One ended turn: a prompt, a launch per task (its `launched_by`), the answer; then `after` (notices). */
function convo(tasks, after = []) {
  pos = 0;
  const items = [at({id: 'u1', kind: 'user_message', blocks: text('run the checks')}),
    ...tasks.map(t => at({id: t.launched_by, kind: 'tool_call', name: 'Agent', tool_kind: 'agent', state: 'succeeded', call_id: t.launched_by, locations: [],
      started_at: '2026-01-01T09:00:00Z', display: {type: 'task', task_id: t.id, description: t.title}})),
    at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Started.')}),
    ...after.map(at)];
  return {items, live: live(tasks)};
}
const project = (c, extra) => P.project(Object.assign({items: c.items, turns: TURNS, live: c.live}, extra));
const work = out => out.dock.strips.find(s => s.kind === 'work');
const ctx = l => ({ui: {isOpen: () => true}, live: l, task: id => l.tasks.find(t => t.launched_by === id) || null});
/** The launch row of `t` in its turn's fold, drawn open: {spin, end (its words), clock}. */
function launchRow(t) {
  const c = convo([t]);
  const fold = project(c).rows.find(r => r.type === 'fold');
  const html = R.renderRow(fold, ctx(c.live));
  const i = html.indexOf(`data-target="${t.launched_by}"`);
  assert.ok(i >= 0, 'its launch row is drawn');
  const j = html.indexOf('<div class="wk-', i);
  const row = html.slice(html.lastIndexOf('<div', i), j < 0 ? undefined : j);
  const end = row.slice(row.lastIndexOf('<', row.indexOf('class="end')));
  return {fold, spin: /class="spin[ "]/.test(row), end: end.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim(), clock: /data-elapsed/.test(row),
    cls: (/^<div class="wk-r ([^ "]+)/.exec(row) || [])[1], warn: /class="end warn"/.test(row), tip: (/ title="([^"]*)"/.exec(row) || [])[1] || ''};
}

test('groups: running is every word but the finished ones and waiting_background', () => {
  for (const s of ['pending', 'running', 'waiting', 'unknown', 'a_new_word', 'no_follow_up'])
    assert.deepEqual([P.taskGroup({state: s}), P.taskRuns({state: s}), P.taskDone({state: s})], ['running', true, false], s);
  assert.deepEqual([P.taskGroup({state: 'waiting_background'}), P.taskRuns({state: 'waiting_background'}), P.taskDone({state: 'waiting_background'})], ['waiting', false, false]);
  for (const s of ['completed', 'failed', 'stopped', 'interrupted'])
    assert.deepEqual([P.taskGroup({state: s}), P.taskRuns({state: s}), P.taskDone({state: s})], ['done', false, true], s);
});

test('state words: every protocol word, waiting_background and unknown included; a word the page does not know, as it is', () => {
  const words = {pending: 'Starting', running: 'Running', waiting: 'Waiting for you', waiting_background: 'Waiting on background work', unknown: 'State unknown',
    completed: 'Finished', failed: 'Failed', stopped: 'Stopped', interrupted: 'Interrupted', a_new_word: 'a_new_word'};
  for (const [s, w] of Object.entries(words)) assert.equal(P.taskWord({state: s}), w, s);
  assert.equal(P.taskWord({}), '');
});

test('the work strip: by group, each in the source order; waiting_background not counted; a shell of a sub-agent listed like any task', () => {
  const tasks = [
    task('a1', 'waiting_background', {progress: {current: 'Reading logs'}}),
    task('d', 'completed', {duration_ms: 3000}),
    {id: 'sh', kind: 'background_shell', state: 'running', title: 'npm test', parent_task_id: 'a1', started_at: '2026-01-01T09:01:00Z'},
    task('u', 'unknown'),
    task('w', 'a_new_word'),
    task('i', 'interrupted'),
  ];
  const w = work(project(convo(tasks)));
  assert.deepEqual(w.tasks.map(t => t.id), ['a1', 'd', 'sh', 'u', 'w', 'i'], 'tasks: the source order');
  assert.deepEqual(Object.fromEntries(Object.entries(w.groups).map(([g, ts]) => [g, ts.map(t => t.id)])),
    {running: ['sh', 'u', 'w'], waiting: ['a1'], done: ['d', 'i']});
  assert.equal(w.running, 3);
  assert.equal(w.first.id, 'sh', 'the first running one, not the one waiting');
  assert.equal(w.since, '2026-01-01T09:01:00Z');
});

test('the work strip: only waiting and finished ones is not finished: it stays in front of an unfinished plan', () => {
  const l = live([task('a1', 'waiting_background'), task('d', 'completed')]);
  l.plan = {kind: 'todo', entries: [{content: 'x', status: 'in_progress'}]};
  const d = P.project({items: [], turns: {}, live: l}).dock;
  assert.equal(work({dock: d}).running, 0);
  assert.deepEqual(d.strips.map(s => s.kind), ['plan', 'work'], 'the work strip last: the front one');
  l.tasks = [task('d', 'completed')];
  assert.deepEqual(P.project({items: [], turns: {}, live: l}).dock.strips.map(s => s.kind), ['work', 'plan'], 'all finished: behind');
});

test('a launch whose task waits on background work is not live: its turn has ended; a running one keeps it working', () => {
  const waits = convo([task('a1', 'waiting_background')]);
  const out = project(waits);
  assert.deepEqual([...P.runningLaunches(waits.live).keys()], []);
  const fold = out.rows.find(r => r.type === 'fold');
  assert.equal(fold.running, false, 'the fold has ended');
  assert.ok(out.rows.some(r => r.type === 'answer'), 'the turn ends with its answer');
  for (const s of ['running', 'unknown', 'a_new_word']) {
    const c = convo([task('a1', s)]);
    assert.equal(project(c).rows.find(r => r.type === 'fold').running, true, s);
  }
});

test('launch rows: live only while the task runs; its state in words; a finished one with no duration says no time', () => {
  const S = '2026-01-01T09:00:30Z';
  let r = launchRow(task('a1', 'waiting_background', {started_at: S}));
  assert.deepEqual([r.spin, r.clock, r.end], [false, false, 'Waiting on background work']);
  r = launchRow(task('a1', 'unknown', {started_at: S}));
  assert.deepEqual([r.spin, r.clock, r.end], [true, true, 'State unknown']);
  r = launchRow(task('a1', 'a_new_word', {started_at: S}));
  assert.deepEqual([r.spin, r.clock, r.end], [true, true, 'a_new_word']);
  r = launchRow(task('a1', 'running', {started_at: S}));
  assert.deepEqual([r.spin, r.clock, r.end], [true, true, 'Running']);
  r = launchRow(task('a1', 'waiting', {started_at: S}));
  assert.deepEqual([r.spin, r.end], [true, 'Waiting for you']);
  // Ended with the agent's process: no ended_at, no duration_ms.
  r = launchRow(task('a1', 'interrupted', {started_at: S}));
  assert.deepEqual([r.spin, r.clock, r.end], [false, false, 'Interrupted']);
  r = launchRow(task('a1', 'completed', {started_at: S}));
  assert.deepEqual([r.spin, r.clock], [false, false]);
  assert.doesNotMatch(r.end, /\d/, 'no time: ' + r.end);
  r = launchRow(task('a1', 'failed', {started_at: S, duration_ms: 40000}));
  assert.deepEqual([r.spin, r.clock, r.end], [false, false, 'Failed 40s']);
});

test('the task notice: an interim report and an unknown state are said after the title; ▸ until finished', () => {
  const note = (state, extra) => {
    const c = convo([task('a1', 'running')], [Object.assign({id: 'n1', kind: 'task_notice', task_id: 'a1', state, title: 'agent a1'}, extra)]);
    const row = project(c).rows.find(r => r.type === 'task_notice');
    const html = R.renderRow(row, ctx(c.live));
    return {text: html.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim(), run: /st-run/.test(html), ok: /st-ok/.test(html)};
  };
  let n = note('waiting_background', {summary: {text: 'Started the suite in the background'}});
  assert.match(n.text, /^agent a1 · Waiting on background work · Started the suite in the background/);
  assert.ok(n.run);
  n = note('unknown');
  assert.match(n.text, /^agent a1 · State unknown/);
  assert.ok(n.run);
  n = note('completed', {duration_ms: 3000});
  assert.match(n.text, /^agent a1 finished · 3s/);
  assert.ok(n.ok && !n.run);
});

test('ended (over, no outcome recorded): finished, "Result unknown", not counted; its launch row a call whose result is unknown, with how long it ran', () => {
  assert.deepEqual([P.taskGroup({state: 'ended'}), P.taskRuns({state: 'ended'}), P.taskDone({state: 'ended'})], ['done', false, true]);
  assert.equal(P.taskWord({state: 'ended'}), 'Result unknown');
  const w = work(project(convo([task('e', 'ended', {duration_ms: 81234}), task('r', 'running')])));
  assert.deepEqual([w.groups.done.map(t => t.id), w.groups.running.map(t => t.id), w.running], [['e'], ['r'], 1]);
  const r = launchRow(task('e', 'ended', {started_at: '2026-01-01T09:00:30Z', duration_ms: 81234}));
  assert.deepEqual([r.spin, r.clock, r.end, r.cls, r.warn], [false, false, 'Result unknown 1m 21s', 'u', true]);
  assert.match(r.tip, /the record doesn(&#39;|')t say how this task ended/);
  assert.equal(r.fold.running, false, 'nothing of the turn runs');
  assert.match(R.subagentEmpty('ended'), /Nothing was recorded for this sub-agent/);
});

test('a sub-agent with nothing recorded: working while it runs; waiting on background work or finished: nothing was recorded', () => {
  for (const s of ['pending', 'running', 'waiting', 'unknown', 'a_new_word']) assert.match(R.subagentEmpty(s), /Working…/, s);
  for (const s of ['waiting_background', 'completed', 'interrupted', null, undefined]) assert.match(R.subagentEmpty(s), /Nothing was recorded for this sub-agent/, String(s));
});

// Nesting (03.03 §7.1): a task whose `parent_task_id` names a listed task is drawn directly beneath it, indented, in
// the parent's group, unless the parent has finished and the task has not: such a task, and a task whose parent is
// not listed, at the top level by its own state (nothing that runs or waits is in the finished group). The count
// goes by each task's own state. The strip's `list`: [{task, depth}] in the order drawn.
const drawn = w => w.list.map(x => [x.task.id, x.depth]);

test('nesting: a child beneath its listed parent, in its group; a child that runs under a finished parent at the top level; children in their order', () => {
  const tasks = [
    task('a1', 'waiting_background'),
    task('d', 'completed'),
    {id: 'sh', kind: 'background_shell', state: 'running', title: 'npm test', parent_task_id: 'a1', started_at: '2026-01-01T09:01:00Z'},
    task('u', 'unknown'),
    {id: 'sh2', kind: 'background_shell', state: 'completed', title: 'make', parent_task_id: 'a1'},
    {id: 'sh3', kind: 'background_shell', state: 'running', title: 'tail -f log', parent_task_id: 'd'},
  ];
  const w = work(project(convo(tasks)));
  // sh runs under a1, which waits: drawn beneath it, in the waiting group; sh2 finished under a1: beneath it too.
  // sh3 runs under d, which finished: at the top level with the running ones, never in the finished group.
  assert.deepEqual(drawn(w), [['u', 0], ['sh3', 0], ['a1', 0], ['sh', 1], ['sh2', 1], ['d', 0]]);
  for (let i = 0; i < w.list.length; i++) {
    const x = w.list[i];
    if (!P.taskDone(x.task)) continue;
    for (let j = i + 1; j < w.list.length && w.list[j].depth > x.depth; j++) assert.ok(P.taskDone(w.list[j].task), `${w.list[j].task.id} beneath finished ${x.task.id}`);
  }
  assert.equal(w.running, 3, 'sh, u and sh3 run, wherever they are drawn');
  assert.deepEqual(w.groups.running.map(t => t.id), ['sh', 'u', 'sh3'], 'the groups count by each task\'s own state');
  assert.equal(w.first.id, 'sh', 'the first running one in the source order');
  assert.deepEqual(w.tasks.map(t => t.id), ['a1', 'd', 'sh', 'u', 'sh2', 'sh3'], 'tasks: the source order');
});

test('nesting: a parent not listed (never there, or dismissed): the child at the top level by its own state', () => {
  const orphan = {id: 'sh', kind: 'background_shell', state: 'running', title: 'npm test', parent_task_id: 'gone'};
  let w = work(project(convo([task('d', 'completed'), orphan])));
  assert.deepEqual(drawn(w), [['sh', 0], ['d', 0]]);
  // The parent finished and was dismissed: its running shell at the top level, with the running ones.
  const parent = task('p', 'completed', {started_at: '2026-01-01T09:00:00Z'});
  const kid = {id: 'k', kind: 'background_shell', state: 'running', title: 'serve', parent_task_id: 'p'};
  w = work(project(convo([task('w', 'waiting_background'), parent, kid]), {dismissedTasks: [P.taskKey(parent)]}));
  assert.deepEqual(drawn(w), [['k', 0], ['w', 0]]);
  assert.equal(w.running, 1);
});

test('nesting: a child of a child one level deeper, unless it runs under a finished one; parents naming each other are each drawn once', () => {
  const tasks = [
    task('a', 'running'),
    task('b', 'completed', {parent_task_id: 'a'}),
    {id: 'c', kind: 'background_shell', state: 'running', title: 'c', parent_task_id: 'b'},
    {id: 'e', kind: 'background_shell', state: 'failed', title: 'e', parent_task_id: 'b'},
    task('x', 'running', {parent_task_id: 'y'}),
    task('y', 'running', {parent_task_id: 'x'}),
  ];
  const w = work(project(convo(tasks)));
  // b finished beneath a, which runs; e finished beneath b; c runs under b, which finished: at the top level.
  assert.deepEqual(drawn(w), [['a', 0], ['b', 1], ['e', 2], ['c', 0], ['x', 0], ['y', 1]]);
  assert.equal(w.running, 4);
});

test('dismissing a finished task by hand takes exactly the rows drawn beneath it; a task that runs under it is at the top level and stays', () => {
  const S = '2026-01-01T09:00:00Z';
  const tasks = [
    task('p', 'completed', {started_at: S}),
    {id: 'k1', kind: 'background_shell', state: 'completed', title: 'make', parent_task_id: 'p', started_at: S},
    {id: 'k2', kind: 'background_shell', state: 'running', title: 'serve', parent_task_id: 'p'},
    {id: 'k3', kind: 'background_shell', state: 'interrupted', title: 'tail', parent_task_id: 'k2'},
    {id: 'k4', kind: 'background_shell', state: 'failed', title: 'lint', parent_task_id: 'k1'},
    task('o', 'completed'),
  ];
  let w = work(project(convo(tasks)));
  assert.deepEqual(drawn(w), [['k2', 0], ['k3', 1], ['p', 0], ['k1', 1], ['k4', 2], ['o', 0]]);
  const keys = P.dismissWith(w.list, [P.taskKey(tasks[0])]);
  assert.deepEqual(keys, [P.taskKey(tasks[0]), P.taskKey(tasks[1]), P.taskKey(tasks[4])], 'p, and k1 and k4 drawn beneath it; not k3, beneath k2');
  w = work(project(convo(tasks), {dismissedTasks: keys}));
  assert.deepEqual(drawn(w), [['k2', 0], ['k3', 1], ['o', 0]]);
  // A finished task beneath a running one dismissed: only it and what is drawn beneath it.
  assert.deepEqual(P.dismissWith(w.list, [P.taskKey(tasks[3])]), [P.taskKey(tasks[3])]);
  // A key of no listed task (a goal's) passes as it is.
  assert.deepEqual(P.dismissWith(w.list, ['goal:met::1']), ['goal:met::1']);
});

test('dismissed: finished tasks by the end they dismissed; one waiting on background work never; a resumed one that ends again is shown', () => {
  const S1 = '2026-01-01T09:00:00Z', S2 = '2026-01-01T10:00:00Z';
  const shown = (tasks, dismissedTasks) => (work(P.project({items: [], turns: {}, live: live(tasks), dismissedTasks})) || {tasks: []}).tasks.map(t => t.id);
  const first = task('a', 'completed', {started_at: S1});
  const key = P.taskKey(first);
  assert.equal(P.taskKey(task('x', 'completed')), 'x', 'no start recorded: its id');
  assert.deepEqual(shown([first, task('b', 'running')], [key]), ['b'], 'dismissed');
  assert.deepEqual(shown([task('w', 'waiting_background', {started_at: S1})], ['w', P.taskKey(task('w', 'waiting_background', {started_at: S1}))]), ['w'], 'waiting: never dismissed');
  // Resumed: running again from S2, shown; it ends again: that end is shown too.
  assert.deepEqual(shown([task('a', 'running', {started_at: S2})], [key]), ['a']);
  const again = task('a', 'completed', {started_at: S2});
  assert.notEqual(P.taskKey(again), key);
  assert.deepEqual(shown([again], [key]), ['a'], 'the later end is shown');
  assert.deepEqual(shown([again], [key, P.taskKey(again)]), [], 'until it is dismissed in turn');
});
