// node --test apple/Packages/YahuiApp/Tests/chat/taskgroups.test.mjs
// Task states in three groups (03.03 §7.1), from the protocol's contract fixture
// (core/yahui-protocol/tests/fixtures/agent/subagents_main_idle.json): the main session
// idle while two sub-agents wait on their own background work (running), one has no
// follow-up (folded, "may have ended", not counted) and one finished. The Work card,
// the launch rows, the task notice, the iPhone's tasks button; and the composer's button,
// Stop only while the capabilities list `agent.interrupt` (03.03 §7.3), never by the
// activity. Constructed protocol data; the page in Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {readFileSync} from 'node:fs';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');
const FIX = JSON.parse(readFileSync(new URL('../../../../../core/yahui-protocol/tests/fixtures/agent/subagents_main_idle.json', import.meta.url), 'utf8'));

const text = s => [{type: 'text', body: {text: s}}];
const at = (p, x) => Object.assign({position: String(p), revision: '1', created_at: '2026-12-10T09:00:00Z', turn_id: 't1'}, x);
/** One ended turn that launched the four sub-agents (their launch calls are the tasks' `launched_by`), then the
 *  fixture's notices. */
function convo(over) {
  const launch = (p, id, task) => at(p, {id, kind: 'tool_call', name: 'Agent', tool_kind: 'agent', state: 'succeeded', call_id: id, locations: [],
    started_at: '2026-12-10T09:00:00Z', display: {type: 'task', task_id: task.id, description: task.title}});
  const byLaunch = Object.fromEntries(FIX.live.tasks.map(t => [t.launched_by, t]));
  const items = [
    at(10000, {id: 'u1', kind: 'user_message', blocks: text('run the checks')}),
    launch(10100, 'i008', byLaunch.i008), launch(10200, 'i015', byLaunch.i015), launch(10300, 'i020', byLaunch.i020), launch(10400, 'i021', byLaunch.i021),
    at(10500, {id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('They run.')}),
    ...FIX.notices.map(n => at(n.position, n)),
  ];
  const turns = [{id: 't1', position: '10000', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 4000, started_at: '2026-12-10T09:00:00Z'}];
  return Object.assign({items, turns, live: Object.assign({requests: [], queue: [], schedules: [], settings: []}, FIX.live), capabilities: FIX.capabilities}, over);
}
const project = (c, extra) => P.project(Object.assign({items: c.items, turns: Object.fromEntries(c.turns.map(t => [t.id, t])), live: c.live}, extra));
// The host's composer state from the same capabilities (AppState ComposerState.from).
const HOST = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};

test('projection: running are pending, running, waiting, waiting_background, unknown and unknown words; no_follow_up is neither', () => {
  for (const s of ['pending', 'running', 'waiting', 'waiting_background', 'unknown', 'a_new_word'])
    assert.ok(P.taskRuns({state: s}) && !P.taskDone({state: s}) && !P.taskQuiet({state: s}), s);
  for (const s of ['completed', 'failed', 'stopped', 'interrupted'])
    assert.ok(P.taskDone({state: s}) && !P.taskRuns({state: s}) && P.taskDismissable({state: s}), s);
  const q = {state: 'no_follow_up'};
  assert.ok(P.taskQuiet(q) && !P.taskRuns(q) && !P.taskDone(q) && P.taskDismissable(q));
});

test('projection: the contract: 4 tasks, 2 running; the no-follow-up launch is not live, the waiting ones are; no working row', () => {
  const c = convo();
  const out = project(c);
  const w = out.dock.strips.find(s => s.kind === 'work');
  assert.deepEqual(w.tasks.map(t => t.id), ['task-a1', 'task-a2', 'task-a3', 'task-a4']);
  assert.equal(w.running, 2);
  assert.equal(w.first.id, 'task-a1');
  assert.deepEqual([...P.runningLaunches(c.live).keys()].sort(), ['i020', 'i021']);
  assert.ok(!out.rows.some(r => r.type === 'working'), 'the main session is idle: no working row');
  // Dismissed: the finished one and the one with no follow-up leave the strip; a running one stays.
  const d = project(c, {dismissedTasks: ['task-a1', 'task-a3', 'task-a4']}).dock.strips.find(s => s.kind === 'work');
  assert.deepEqual(d.tasks.map(t => t.id), ['task-a1', 'task-a2']);
});

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;
  const posts = (t, type) => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);

  test(`${engine}: the Work card: running first, one collapsed fold for no follow-up, then finished; Dismiss Completed takes both`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900});
    try {
      await load(t.page, Object.assign({provider: 'claude', agentName: 'Claude Code'}, convo()));
      await t.page.evaluate(c => yahuiChat.setComposer(c), HOST);
      await t.frame();
      const bar = t.page.locator('#dock-activity .tb.work');
      assert.match(await bar.textContent(), /4 tasks\s*· 2 running\s*Run the integration suite/);
      await bar.click();
      await t.frame();
      const card = t.page.locator('#dock-activity .dockc[data-strip="work"]');
      const kicker = (await card.locator('.yx-kicker').innerText()).replace(/\s+/g, ' ').trim();
      assert.match(kicker, /^Work · 4 · 2 running Dismiss Completed/);
      const rows = () => card.locator('.sa-list > .sarow').evaluateAll(rs => rs.map(r => r.classList.contains('sa-fold')
        ? {fold: r.textContent.trim(), open: r.getAttribute('aria-expanded')}
        : {task: r.dataset.task, sub: r.querySelector('small').textContent, spin: !!r.querySelector('.yx-spin'), x: !!r.querySelector('.sa-x')}));
      assert.deepEqual(await rows(), [
        {task: 'task-a1', sub: 'Background agent · Waiting on background work', spin: true, x: false},
        {task: 'task-a2', sub: 'Background agent · Waiting on background work', spin: true, x: false},
        {fold: '▸1 with no further messages · may have ended', open: 'false'},
        {task: 'task-a4', sub: 'Sub-agent · completed', spin: false, x: true},
      ]);
      await card.locator('.sa-fold').click();
      await t.frame();
      assert.deepEqual((await rows()).slice(2, 4), [
        {fold: '▾1 with no further messages · may have ended', open: 'true'},
        {task: 'task-a3', sub: 'Background agent · No further messages · may have ended', spin: false, x: true},
      ]);
      await card.locator('[data-act="dismiss-tasks"]').click();
      await t.frame();
      assert.deepEqual(posts(t, 'dismissTasks').at(-1).ids, ['task-a3', 'task-a4']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the interim notice and the launch row say "Waiting on background work"; the no-follow-up launch is not live`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900});
    try {
      await load(t.page, Object.assign({provider: 'claude', agentName: 'Claude Code'}, convo()));
      await t.frame();
      const note = (await t.page.locator('.nl', {hasText: 'Run the integration suite'}).innerText()).replace(/\s+/g, ' ');
      assert.match(note, /Run the integration suite · Waiting on background work · Started the suite in the background/);
      // The fold opened: the launches' rows.
      await t.page.click('.wk-h[data-act="fold"]');
      await t.frame();
      const end = id => t.page.locator(`.wk-r[data-target="${id}"]`).evaluate(r => ({spin: !!r.querySelector('.lead .spin'), end: r.querySelector('.end').textContent}));
      const a1 = await end('i020'), a3 = await end('i008');
      assert.ok(a1.spin && /Waiting on background work/.test(a1.end), JSON.stringify(a1));
      assert.ok(!a3.spin && /No further messages · may have ended/.test(a3.end), JSON.stringify(a3));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the contract's composer: Send, no "not working", never a greyed Stop`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900});
    try {
      await load(t.page, Object.assign({provider: 'claude', agentName: 'Claude Code'}, convo()));
      await t.page.evaluate(c => yahuiChat.setComposer(c), HOST);
      await t.frame();
      const btn = () => t.page.$eval('#composer-send', b => ({cls: b.className, label: b.getAttribute('aria-label'), disabled: b.disabled, title: b.title}));
      const empty = await btn();
      assert.ok(/\bsend\b/.test(empty.cls) && !/\bstop\b/.test(empty.cls), empty.cls);
      assert.equal(empty.label, 'Send');
      assert.ok(!/not working/i.test(await t.page.evaluate(() => document.body.innerText + ' ' + document.querySelector('#composer-send').title)), 'no "not working"');
      await t.page.fill('#composer-input', 'and then?');
      await t.frame();
      const typed = await btn();
      assert.deepEqual([/\bsend\b/.test(typed.cls), typed.disabled], [true, false]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: Stop goes by agent.interrupt, not by the activity`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900});
    try {
      const btn = () => t.page.$eval('#composer-send', b => ({stop: b.classList.contains('stop'), disabled: b.disabled, label: b.getAttribute('aria-label')}));
      // Working, but Stop unavailable (its status unknown to the source): Send, not a greyed Stop.
      const working = convo();
      working.live = Object.assign({}, working.live, {activity: {state: 'working', observed_at: '2026-12-10T10:05:00Z', freshness: 'live'}});
      working.capabilities = {available: ['prompt.submit'], unavailable: {'agent.interrupt': 'status_unknown'}};
      await load(t.page, Object.assign({provider: 'claude', agentName: 'Claude Code'}, working));
      await t.page.evaluate(c => yahuiChat.setComposer(c), Object.assign({}, HOST, {stopReason: 'status_unknown'}));
      await t.frame();
      assert.deepEqual(await btn(), {stop: false, disabled: true, label: 'Send'});
      assert.ok(!/status is unknown/.test(await t.page.$eval('#composer-send', b => b.title)));
      // Idle, Stop available: Stop, and it stops.
      await t.page.evaluate(() => yahuiChat.apply({header: {capabilities: {available: ['prompt.submit', 'agent.interrupt'], unavailable: {}}}}));
      await t.page.evaluate(c => yahuiChat.setComposer(c), Object.assign({}, HOST, {canStop: true, stopReason: null}));
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), convo().live);
      await t.frame();
      assert.deepEqual(await btn(), {stop: true, disabled: false, label: 'Stop response'});
      await t.page.click('#composer-send');
      assert.equal(posts(t, 'stop').length, 1);
      // A draft: Send again.
      await t.page.fill('#composer-input', 'more');
      await t.frame();
      assert.equal((await btn()).stop, false);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the iPhone's box: the tasks button counts 2; no Stop`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 390, height: 700, touch: true});
    try {
      await t.page.evaluate(() => new Promise(r => {
        document.getElementById('pane').classList.add('v-body', 'phone');
        document.documentElement.dataset.platform = 'phone';
        const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
      }));
      await load(t.page, Object.assign({provider: 'claude', agentName: 'Claude Code', meta: {nativeComposer: true}}, convo()));
      await t.page.evaluate(c => yahuiChat.setComposer(c), HOST);
      await t.frame();
      const all = posts(t, 'composerState');
      assert.ok(all.length, 'the page posted its state');
      const s = JSON.parse(all.at(-1).json);
      assert.equal(s.tasks.running, 2);
      assert.deepEqual(s.tasks.rows.map(r => [r.id, r.state, r.done, r.since]), [
        ['task-a1', 'waiting_background', false, '2026-12-10T09:30:00Z'],
        ['task-a2', 'waiting_background', false, '2026-12-10T09:31:00Z'],
        ['task-a3', 'no_follow_up', false, null],
        ['task-a4', 'completed', true, null],
      ]);
      assert.equal(s.send.kind, 'send');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
