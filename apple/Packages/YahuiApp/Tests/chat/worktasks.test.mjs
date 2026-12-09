// node --test apple/Packages/YahuiApp/Tests/chat/worktasks.test.mjs
// One strip above the composer for the work that runs and the tasks
// (`live.tasks`): sub-agents, background agents and shells, monitors and
// workflows. It replaced a pinned "N running" row (the live calls of a fold
// outside the last turn) and the task strips, where a task an earlier turn
// started showed twice. A call is live outside its own turn only while the
// task it launched runs (`Task.launched_by`; a launch can also name its task,
// `display.task_id`), so each task is one row. Each row says its kind
// (`Task.kind`, as the source gives it) and, where the transcript has the
// call that launched it, ↑ goes there. Constructed protocol data; the page
// in Chromium and WebKit, a Mac pane and the phone.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');

const text = s => [{type: 'text', body: {text: s}}];
let pos = 0;
const at = (turn, x) => Object.assign({position: String(++pos * 256), revision: '1', created_at: '2026-01-01T10:00:00Z', turn_id: turn}, x);
const call = (turn, id, extra) => at(turn, Object.assign({id, kind: 'tool_call', name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: id, locations: [],
  started_at: '2026-01-01T10:00:00Z', display: {type: 'shell', command: 'npm run dev'}}, extra));
const ended = (id, p) => ({id, position: String(p), revision: '1', state: 'ended', outcome: 'completed', duration_ms: 4000, started_at: '2026-01-01T10:00:00Z'});
const live = tasks => ({activity: {state: 'idle', observed_at: '2026-01-01T10:00:00Z'}, requests: [], queue: [], schedules: [], settings: [], tasks});

// Every kind the protocol names, and a word it does not (yet): each says its kind.
const KINDS = [['subagent', 'Sub-agent'], ['background_agent', 'Background agent'], ['background_shell', 'Background shell'],
  ['monitor', 'Monitor'], ['workflow', 'Workflow'], ['cron_job', 'Cron job']];

/** Turn one launches a background command (its task runs on) and a sub-agent (its launch names the task by
 *  `display.task_id`, no `launched_by`); turn two answers; a monitor with no launch on record. */
function convo({running = true} = {}) {
  pos = 0;
  const items = [
    at('t1', {id: 'u1', kind: 'user_message', blocks: text('start the dev server and look around')}),
    call('t1', 'c-dev'),
    call('t1', 'c-agent', {name: 'Agent', tool_kind: 'agent', display: {type: 'task', task_id: 'sa-1', description: 'explore the repo'}}),
    at('t1', {id: 'a1', kind: 'assistant_message', phase: 'answer', blocks: text('Both started.')}),
    at('t2', {id: 'u2', kind: 'user_message', blocks: text('and now?')}),
    at('t2', {id: 'a2', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Still running.')}),
  ];
  const state = running ? 'running' : 'completed';
  const tasks = [
    {id: 'bg-1', kind: 'background_shell', state, launched_by: 'c-dev', background: true, started_at: '2026-01-01T10:00:01Z'},
    {id: 'sa-1', kind: 'subagent', state, title: 'explore the repo', started_at: '2026-01-01T10:00:02Z'},
    {id: 'mon-1', kind: 'monitor', state: 'running', title: 'Watch CI', started_at: '2026-01-01T10:00:03Z'},
  ];
  return {items, turns: [ended('t1', 0), ended('t2', 1)], live: live(tasks)};
}
const turnsOf = c => Object.fromEntries(c.turns.map(t => [t.id, t]));
const workOf = c => P.project({items: c.items, turns: turnsOf(c), live: c.live}).dock.strips.find(s => s.kind === 'work');

test('projection: each kind in words, as the source gives it', () => {
  for (const [kind, words] of KINDS) assert.equal(P.taskKind({kind}), words);
  assert.equal(P.taskKind({}), 'Task');
});

test('projection: a task started in an earlier turn is one row of one strip; its launch found by launched_by or display.task_id', () => {
  const c = convo();
  const out = P.project({items: c.items, turns: turnsOf(c), live: c.live});
  assert.deepEqual(out.dock.strips.map(s => s.kind), ['work']);
  assert.equal(out.dock.pinned, undefined);
  const w = workOf(c);
  assert.deepEqual(w.tasks.map(t => t.id), ['bg-1', 'sa-1', 'mon-1'], 'each once, in the source order');
  assert.equal(w.running, 3);
  const fold = out.rows.find(r => r.type === 'fold');
  assert.deepEqual(w.jump['bg-1'], {target: fold.key, call: 'c-dev'}, 'by launched_by');
  assert.deepEqual(w.jump['sa-1'], {target: fold.key, call: 'c-agent'}, 'by display.task_id');
  assert.equal(w.jump['mon-1'], undefined, 'no launch on record: no jump');
  assert.equal(w.first.id, 'bg-1');
  assert.equal(w.since, '2026-01-01T10:00:01Z');
  // The launch not loaded (an earlier page of the history): no jump.
  const later = convo();
  later.items = later.items.filter(i => i.turn_id === 't2');
  assert.deepEqual(workOf(later).jump, {});
});

const phoneLayout = page => page.evaluate(() => new Promise(r => {
  document.getElementById('pane').classList.add('v-body', 'phone');
  document.documentElement.dataset.platform = 'phone';
  const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
}));

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;
  for (const phone of [false, true]) {
    const where = `${engine}${phone ? ', phone' : ''}`;

    test(`${where}: one strip, collapsed then expanded: every task once, its kind said, ↑ where its launch is in the transcript`, {skip: sk}, async () => {
      const t = await openPage({engine, width: phone ? 390 : 800, height: phone ? 760 : 700, touch: phone});
      try {
        if (phone) await phoneLayout(t.page);
        const c = convo();
        await load(t.page, Object.assign({provider: 'claude', agentName: 'Claude Code'}, c));
        await t.frame();
        // Collapsed: one row, nothing else for the same work.
        assert.equal(await t.page.locator('#dock-activity .tb').count(), 1, 'one row above the composer');
        const bar = t.page.locator('#dock-activity .tb.work');
        assert.equal(await bar.getAttribute('aria-expanded'), 'false');
        assert.match(await bar.textContent(), /3 tasks.*3 running.*npm run dev/);
        assert.equal(await bar.locator('.yx-spin').count(), 1);
        assert.equal(await bar.locator('[data-elapsed]').count(), 1, 'how long the first running task has run');
        assert.equal(await t.page.locator('#dock-activity .dockc').count(), 0, 'no list while collapsed');
        const box = await bar.boundingBox();
        if (phone) assert.ok(box.height >= 43.5, `44 pt to tap (${box.height})`);
        assert.ok(box.x >= 0 && box.x + box.width <= (phone ? 390 : 800) + 0.5, `inside the page ${JSON.stringify(box)}`);
        // Expanded: one list, a row per task, each with its kind.
        if (phone) await bar.tap(); else await bar.click();
        await t.frame();
        const card = t.page.locator('#dock-activity .dockc[data-strip="work"]');
        assert.equal(await card.count(), 1);
        assert.equal(await card.locator('.yx-kicker').getAttribute('aria-expanded'), 'true');
        const rows = await card.locator('.sarow').evaluateAll(rs => rs.map(r => ({task: r.dataset.task, name: r.querySelector('b').textContent,
          kind: r.querySelector('.sa-kind').textContent, go: r.querySelector('.sa-go') && r.querySelector('.sa-go').dataset.call})));
        assert.deepEqual(rows, [
          {task: 'bg-1', name: 'npm run dev', kind: 'Background shell', go: 'c-dev'},
          {task: 'sa-1', name: 'explore the repo', kind: 'Sub-agent', go: 'c-agent'},
          {task: 'mon-1', name: 'Watch CI', kind: 'Monitor', go: null},
        ]);
        // Each row inside the page at this width.
        const out = await card.locator('.sarow').evaluateAll(rs => rs.map(r => r.getBoundingClientRect()).filter(b => b.left < -0.5 || b.right > innerWidth + 0.5).length);
        assert.equal(out, 0, 'every row inside the page');
        // Collapsed again by its own button.
        const x = card.locator('.strip-x');
        if (phone) await x.tap(); else await x.click();
        await t.frame();
        assert.equal(await t.page.locator('#dock-activity .dockc').count(), 0);
        assert.equal(await t.page.getAttribute('#dock-activity .tb.work', 'aria-expanded'), 'false');
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }

  test(`${engine}: every kind is said on its row`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      const tasks = KINDS.map(([kind], i) => ({id: 'k' + i, kind, state: i % 2 ? 'running' : 'completed', title: 'task ' + i}));
      await load(t.page, {items: [], turns: [], live: live(tasks)});
      await t.frame();
      await t.page.click('#dock-activity .tb.work');
      await t.frame();
      // The running ones (odd) first, then the finished ones.
      const order = [1, 3, 5, 0, 2, 4];
      assert.deepEqual(await t.page.$$eval('#dock-activity .sarow .sa-kind', ks => ks.map(k => k.textContent)), order.map(i => KINDS[i][1]));
      assert.equal(await t.page.locator('#dock-activity .sarow .sa-go').count(), 0, 'no launch on record: no ↑');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a sub-agent's ↑ opens the fold with its launch and lights the launch up`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 1000});
    try {
      const c = convo();
      await load(t.page, Object.assign({provider: 'claude', agentName: 'Claude Code'}, c));
      await t.frame();
      await t.page.click('#dock-activity .tb.work');
      await t.frame();
      await t.page.click('#dock-activity .sarow[data-task="sa-1"] .sa-go');
      await t.frame(); await t.frame();
      assert.equal(await t.page.locator('#dock-activity .dockc').count(), 0, 'the list closed');
      assert.equal(await t.page.locator('.wk.open .wk-r.jumped[data-target="c-agent"]').count(), 1, 'its launch, highlighted');
      assert.equal(await t.page.locator('#child .sa-panel').count(), 0, '↑ did not open the transcript');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
