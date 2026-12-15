// node --test apple/Packages/YahuiApp/Tests/chat/running.test.mjs
// Work still running is never folded away (with agy, a reply was
// recorded while a command it started still ran; the command's row was
// folded into "Worked · N tools" and the conversation looked finished).
// CONSTRUCTED items in the shapes the readers produce (tests in
// core/yahui-agents/tests/running_work.rs): agy (the call running, its
// background task running), Claude Code (the launch succeeded, its
// background command running), a Codex command still running after the
// final answer. Once the turn's record says it ended, such a fold never says
// Working: "Worked · N tools · M running" (only work the turn started runs).
// The page in Chromium and WebKit, Mac and phone widths, and the Mac's
// sub-agent side view.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');

let pos = 0;
const it = (kind, extra) => Object.assign({id: kind[0] + (++pos), kind, position: String(pos * 256), revision: '1', turn_id: 't1', created_at: '2026-01-01T10:00:00Z'}, extra);
const shell = (state, cmd, extra) => it('tool_call', Object.assign({name: 'run_command', tool_kind: 'execute', state, call_id: 'c' + pos, locations: [],
  started_at: '2026-01-01T10:00:00Z', display: {type: 'shell', command: cmd}}, extra));
const text = s => [{type: 'text', body: {text: s}}];
const ended = extra => Object.assign({id: 't1', position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 62000, started_at: '2026-01-01T10:00:00Z'}, extra);
const task = (launched_by, state) => ({id: 'c/task-2', kind: 'background_shell', state, launched_by, background: true, started_at: '2026-01-01T10:00:01Z'});
const live = (tasks, activity = 'idle') => ({activity: {state: activity, observed_at: '2026-01-01T10:00:00Z'}, requests: [], queue: [], tasks});
const types = rows => rows.map(r => r.type);

/** agy's shape: prompt, a work message with the command, the command still running (a background task), the reply. */
function agy(state = 'running', taskState = 'running') {
  pos = 0;
  const items = [it('user_message', {blocks: text('build it')}), it('assistant_message', {phase: 'commentary', blocks: text('Starting the build.')}),
    shell(state, 'make all'), it('reasoning', {visibility: 'full', body: {text: 'wait'}}), shell('succeeded', 'ls'),
    it('assistant_message', {phase: 'answer', blocks: text('The build is running; I will report back.')})];
  return {items, turns: [ended()], live: live([task('t3', taskState)])};
}
const turnsOf = c => Object.fromEntries(c.turns.map(t => [t.id, t]));

test('a reply recorded while a command it started runs: the fold lists the command and says the turn worked and what still runs, never Working; the reply is interim', () => {
  const c = agy();
  const {rows} = P.project({items: c.items, turns: turnsOf(c), live: c.live});
  assert.ok(!rows.some(r => r.type === 'fold' && /Working/.test(r.summary.text)), 'the turn has ended: never Working');
  const fold = rows.find(r => r.type === 'fold' && r.running);
  assert.ok(fold, JSON.stringify(types(rows)));
  assert.equal(fold.summary.text, 'Worked · 2 tools · 1 running');
  assert.deepEqual(fold.live.map(x => x.id), ['t3']);
  const answer = rows.find(r => r.type === 'answer' && r.item.phase === 'answer');
  assert.equal(answer.final, false, 'interim while its work runs');
  // The turn's record still running: the turn works.
  const running = P.project({items: c.items, turns: {t1: ended({state: 'running', outcome: null, duration_ms: null})}, live: c.live});
  assert.equal(running.rows.find(r => r.type === 'fold' && r.running).summary.text, 'Working for {elapsed} · 2 tools');
  // A sub-agent it launched, still running after the turn ended: the same.
  pos = 0;
  const launch = it('tool_call', {name: 'Agent', tool_kind: 'agent', state: 'succeeded', call_id: 'call_s', locations: []});
  const sub = P.project({items: [it('user_message', {blocks: text('go')}), launch, it('assistant_message', {phase: 'answer', final: true, blocks: text('Started.')})],
    turns: {t1: ended()}, live: live([{id: 'call_s', kind: 'subagent', state: 'running', launched_by: launch.id}])});
  assert.equal(sub.rows.find(r => r.type === 'fold').summary.text, 'Worked · 1 tool · 1 running');
});

test('the command ends: one Worked fold and the final reply', () => {
  const c = agy('succeeded', 'completed');
  const {rows} = P.project({items: c.items, turns: turnsOf(c), live: c.live});
  assert.deepEqual(types(rows), ['top', 'user', 'fold', 'answer']);
  assert.match(rows[2].summary.text, /^Worked for 1m 02s · 2 tools/);
  assert.equal(rows[2].running, false);
  assert.ok(rows[3].final);
});

test('a launch that returned (Claude Code background command) runs while its task runs', () => {
  pos = 0;
  const items = [it('user_message', {blocks: text('watch')}), shell('succeeded', 'npm run watch', {name: 'Bash', display: {type: 'shell', command: 'npm run watch', task_id: 'bash_1'}}),
    it('assistant_message', {phase: 'answer', final: true, blocks: text('The watcher runs.')})];
  const run = P.project({items, turns: {t1: ended()}, live: live([task('t2', 'running')])});
  assert.deepEqual(run.rows.find(r => r.type === 'fold').live.map(x => x.id), ['t2']);
  const done = P.project({items, turns: {t1: ended()}, live: live([task('t2', 'completed')])});
  assert.match(done.rows.find(r => r.type === 'fold').summary.text, /^Worked/);
});

test('more than three running: three rows, then +N more running', () => {
  pos = 0;
  const items = [it('user_message', {blocks: text('go')})];
  for (let i = 0; i < 5; i++) items.push(shell('running', 'job ' + i));
  items.push(it('assistant_message', {phase: 'answer', final: true, blocks: text('Five jobs started.')}));
  const {rows} = P.project({items, turns: {t1: ended()}, live: live([])});
  const fold = rows.find(r => r.type === 'fold');
  assert.equal(fold.live.length, P.LIVE_ROWS);
  assert.equal(fold.moreLive, 2);
});

test('a call an older turn left running (no result recorded) is not live; the terminal working keeps a working row', () => {
  pos = 0;
  const items = [it('user_message', {blocks: text('a')}), shell('running', 'ls'), it('assistant_message', {phase: 'answer', blocks: text('a done')}),
    it('user_message', {blocks: text('b'), turn_id: 't2'}), it('assistant_message', {phase: 'answer', final: true, blocks: text('b done'), turn_id: 't2'})];
  const turns = {t1: ended({state: 'unknown', outcome: null}), t2: ended({id: 't2'})};
  let {rows} = P.project({items, turns, live: live([])});
  assert.ok(!rows.some(r => r.running), 'nothing live');
  assert.ok(!rows.some(r => r.type === 'working'));
  // The terminal says the agent works (a Codex background terminal the record does not show).
  ({rows} = P.project({items, turns, live: live([], 'working')}));
  assert.equal(rows.at(-1).type, 'working');
  assert.equal(rows.at(-1).label, 'Working…');
});

/** A shape seen with agy: round N starts two commands that run on
 * (background tasks); rounds N+1 and N+2 each ran two tools and answered. */
function threeRounds(states = ['running', 'running'], long = false) {
  const filler = long ? '\n\n' + Array.from({length: 30}, (_, i) => `Paragraph ${i + 1}: still waiting for the two jobs to finish.`).join('\n\n') : '';
  pos = 0;
  const items = [it('user_message', {blocks: text('round one')}), it('assistant_message', {phase: 'commentary', blocks: text('Starting two jobs.')}),
    shell('running', 'npm run serve'), shell('running', 'cargo build --release'),
    it('assistant_message', {phase: 'answer', blocks: text('Both started.')})];
  const ids = [items[2].id, items[3].id];
  for (const t of ['t2', 't3']) {
    items.push(it('user_message', {blocks: text('next'), turn_id: t}));
    items.push(Object.assign(shell('succeeded', 'ls', {turn_id: t}), {ended_at: '2026-01-01T10:00:02Z'}));
    items.push(Object.assign(shell('succeeded', 'pwd', {turn_id: t}), {ended_at: '2026-01-01T10:00:03Z'}));
    items.push(it('assistant_message', {phase: 'answer', final: true, blocks: text('Still waiting.' + filler), turn_id: t}));
  }
  const tasks = ids.map((id, i) => Object.assign(task(id, states[i]), {id: 'c/task-' + (i + 2)}));
  return {items, ids, turns: [ended(), ended({id: 't2', position: '1'}), ended({id: 't3', position: '2'})], live: live(tasks)};
}

test('live work three rounds back: its fold works with both live rows; the later rounds are finished', () => {
  const c = threeRounds();
  const {rows} = P.project({items: c.items, turns: turnsOf(c), live: c.live});
  const folds = rows.filter(r => r.type === 'fold');
  assert.equal(folds.length, 3, JSON.stringify(types(rows)));
  assert.ok(folds[0].running);
  assert.deepEqual(folds[0].live.map(x => x.id), c.ids);
  assert.ok(folds.slice(1).every(f => !f.running && /^Worked/.test(f.summary.text)));
  // One ends: the other stays live.
  const one = threeRounds(['completed', 'running']);
  const r1 = P.project({items: one.items, turns: turnsOf(one), live: one.live}).rows.filter(r => r.type === 'fold');
  assert.deepEqual(r1[0].live.map(x => x.id), [one.ids[1]]);
});

const workOf = out => out.dock.strips.find(s => s.kind === 'work');

test('the work strip: live work outside the last turn is its tasks, each once, with the fold that launched it; no pinned row of its own', () => {
  const c = threeRounds();
  let out = P.project({items: c.items, turns: turnsOf(c), live: c.live});
  const fold = out.rows.find(r => r.type === 'fold' && r.running);
  assert.equal(out.dock.pinned, undefined, 'no second, pinned row');
  assert.deepEqual(out.dock.strips.map(s => s.kind), ['work'], 'one strip for the running work and the tasks');
  const w = workOf(out);
  assert.deepEqual(w.tasks.map(t => t.id), ['c/task-2', 'c/task-3'], 'each task once');
  assert.equal(w.running, 2);
  assert.equal(w.first.launched_by, c.ids[0]);
  assert.deepEqual(w.jump['c/task-2'], {target: fold.key, call: c.ids[0]});
  assert.deepEqual(w.jump['c/task-3'], {target: fold.key, call: c.ids[1]});
  assert.equal(w.since, '2026-01-01T10:00:01Z', "the task's start, not its launching call's");
  // A resumed agent: its task restarted later, and the strip counts from then.
  const resumed = threeRounds();
  resumed.live.tasks[0].started_at = '2026-01-01T14:00:00Z';
  assert.equal(workOf(P.project({items: resumed.items, turns: turnsOf(resumed), live: resumed.live})).since, '2026-01-01T14:00:00Z');
  // The source says working (background_work) for that work: the strip says it, no wordless "Working…" row too.
  const wk = P.project({items: c.items, turns: turnsOf(c), live: Object.assign({}, c.live, {activity: {state: 'working', observed_at: '2026-01-01T10:00:00Z'}})});
  assert.ok(!wk.rows.some(r => r.type === 'working'), JSON.stringify(types(wk.rows)));
  const one = threeRounds(['completed', 'running']);
  out = P.project({items: one.items, turns: turnsOf(one), live: one.live});
  assert.equal(workOf(out).running, 1);
  assert.equal(workOf(out).first.launched_by, one.ids[1]);
  const none = threeRounds(['completed', 'completed']);
  const nw = workOf(P.project({items: none.items, turns: turnsOf(none), live: none.live}));
  assert.equal(nw.running, 0, 'nothing runs');
  assert.equal(nw.first, null);
  // Live work in the last turn: the strip lists it too, with its fold.
  const last = agy();
  const lw = workOf(P.project({items: last.items, turns: turnsOf(last), live: last.live}));
  assert.equal(lw.running, 1);
  assert.ok(lw.jump['c/task-2'], 'the launch is in the transcript');
});

for (const engine of ['chromium', 'webkit']) {
  for (const phone of [false, true]) {
    const where = `${engine}${phone ? ', phone' : ''}`;
    test(`${where}: collapsed fold with a running command after its turn ended: Worked and how many run, never Working; the command as a live row with the one spinner; it folds in when it ends`,
      {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
        const t = await openPage({engine, width: phone ? 390 : 800, height: phone ? 760 : 700, touch: phone});
        try {
          const c = agy();
          await load(t.page, Object.assign({provider: 'agy', agentName: 'Antigravity CLI'}, c));
          await t.frame();
          const head = await t.page.textContent('.wk.live > .wk-h');
          assert.equal(head.trim(), 'Worked · 2 tools · 1 running');
          assert.doesNotMatch(await t.page.textContent('#rows'), /Working/);
          assert.match(await t.page.getAttribute('.wk.live > .wk-h', 'aria-label'), /^Worked, .*make all, 2 tools, 1 running, collapsed$/);
          // One spinner: the live row's; the head shows its disclosure.
          assert.equal(await t.page.locator('.wk.live > .wk-h .lead .spin').count(), 0, 'no second spinner on the head');
          assert.equal(await t.page.locator('.wk.live > .wk-h .lead .dis').count(), 1, "the head's disclosure");
          const rows = t.page.locator('.wk.live:not(.open) > .wk-live .wk-r.run');
          assert.equal(await rows.count(), 1, 'the running command under the collapsed summary');
          assert.match(await rows.first().textContent(), /make all/);
          assert.equal(await rows.first().locator('[data-elapsed]').count(), 1, 'its elapsed time ticks');
          assert.equal(await t.page.locator('.wk-live .wk-r.run .lead .spin').count(), 1, 'live-tool row style');
          // The reply is not drawn as the final answer while the command runs.
          const d = await t.dbg();
          assert.ok(d, 'debug');
          // The command ends: it folds in; Worked.
          const done = agy('succeeded', 'completed');
          await t.page.evaluate(c => yahuiChat.apply({header: {live: c.live}, upserts: c.items.filter(i => i.id === 't3').map(i => JSON.stringify(Object.assign({}, i, {revision: '2'})))}), done);
          await t.frame();
          assert.equal(await t.page.locator('.wk-live').count(), 0);
          assert.equal(await t.page.locator('.wk.live').count(), 0);
          assert.match(await t.page.textContent('.wk-h'), /^Worked/);
          assert.deepEqual(t.errors, []);
        } finally { await t.browser.close(); }
      });
  }

  // The phone at the text sizes XS, L and XXXL (the page's CSS zoom 0.85, 1, 1.3).
  for (const [phone, zoom] of [[false, 1], [true, 0.85], [true, 1], [true, 1.3]]) {
    const where = `${engine}${phone ? `, phone, zoom ${zoom}` : ''}`;
    test(`${where}: live work three turns back: the work strip above the composer (spinner, 2 running, the command, its time); opened, a task's ↑ opens its fold at the top; nothing running: no spinner`,
      {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
        const t = await openPage({engine, width: phone ? 390 : 800, height: phone ? 760 : 700, touch: phone});
        try {
          if (phone) {
            await t.page.evaluate(z => new Promise(r => {
              document.documentElement.dataset.input = 'touch';
              document.documentElement.style.zoom = String(z);
              r();
            }), zoom);
          }
          const c = threeRounds(['running', 'running'], true);
          await load(t.page, Object.assign({provider: 'agy', agentName: 'Antigravity CLI'}, c));
          await t.frame();
          const pin = t.page.locator('#dock-activity .tb.work');
          assert.equal(await pin.count(), 1, 'one strip');
          assert.equal(await t.page.locator('#dock-activity .tb').count(), 1, 'no second row for the same work');
          assert.match(await pin.textContent(), /2 tasks.*2 running.*npm run serve/);
          assert.equal(await pin.locator('.yx-spin').count(), 1, 'its spinner');
          assert.equal(await pin.locator('[data-elapsed]').count(), 1, 'its elapsed time');
          const box = await pin.boundingBox();
          const comp = await t.page.locator('#composer-input').boundingBox();
          assert.ok(box.y + box.height <= comp.y + 1, 'above the composer');
          if (phone) assert.ok(box.height >= 43.5, `44 pt to tap (${box.height})`);
          assert.ok(box.x >= 0 && box.x + box.width <= (phone ? 390 : 800) + 0.5, `inside the page ${JSON.stringify(box)}`);
          // The live fold is off screen above (the latest message is in view).
          const foldKey = await t.page.evaluate(() => JSON.parse(yahuiChat.rowKeys('fold'))[0]);
          const inView = () => t.page.evaluate(k => { const el = document.querySelector(`.row[data-key="${CSS.escape(k)}"]`); const s = document.querySelector('#scroller') || document.scrollingElement;
            if (!el) return false; const r = el.getBoundingClientRect(), v = s.getBoundingClientRect(); return r.bottom > v.top && r.top < v.bottom; }, foldKey);
          assert.equal(await inView(), false, 'the fold starts off screen');
          // A tap opens the strip: one row per task, each with ↑ to its launch.
          if (phone) await pin.tap(); else await pin.click();
          await t.frame();
          const card = t.page.locator('#dock-activity .dockc[data-strip="work"]');
          assert.equal(await card.count(), 1, 'opened');
          assert.equal(await card.locator('.sarow').count(), 2);
          const go = card.locator(`.sarow[data-task="c/task-2"] .sa-go`);
          assert.equal(await go.getAttribute('data-call'), c.ids[0]);
          if (phone) {
            // 44 pt to tap, its look unchanged (the hit area is its ::after).
            const hit = await go.evaluate(el => { const a = getComputedStyle(el, '::after'); return [parseFloat(a.width), parseFloat(a.height)]; });
            assert.ok(hit[0] * zoom >= 43.5 && hit[1] * zoom >= 43.5, `↑ 44 pt to tap (${hit})`);
          }
          if (phone) await go.tap(); else await go.click();
          await t.frame(); await t.frame();
          assert.equal(await card.count(), 0, 'the card closed');
          assert.equal(await inView(), true, 'the click went to the fold');
          assert.equal(await t.page.locator(`.row[data-key="${foldKey}"] .wk.live.open`).count(), 1, 'opened');
          assert.equal(await t.page.locator(`.row[data-key="${foldKey}"] .wk-r.run`).count(), 2, 'both live rows');
          // The call the row named lights up briefly (only it), then not.
          const lit = () => t.page.evaluate(() => [...document.querySelectorAll('.wk-r.jumped')].map(el => [el.dataset.target, el.getAnimations().some(a => a.playState === 'running')]));
          assert.deepEqual(await lit(), [[c.ids[0], true]], 'the named call is highlighted');
          await t.page.waitForTimeout(1800);
          await t.frame();
          assert.deepEqual(await lit(), [], 'briefly');
          // Both end: no spinner, no "running"; the finished tasks stay until dismissed.
          const done = threeRounds(['completed', 'completed'], true);
          await t.page.evaluate(c => yahuiChat.apply({header: {live: c.live}}), done);
          await t.frame();
          assert.equal(await pin.locator('.yx-spin').count(), 0);
          assert.doesNotMatch(await pin.textContent(), /running/);
          assert.deepEqual(t.errors, []);
        } finally { await t.browser.close(); }
      });
  }

  // The iPhone's WebKit gives getBoundingClientRect without the root zoom (at XS the row above the composer was
  // 44 layout px, drawn about 38 pt). Simulated here: the page's boxes divided by the zoom, as that
  // WebKit reports them; the row is measured on screen (Playwright's box, not the page's).
  test(`${engine}, phone, zoom 0.863, boxes without the zoom (the iPhone's WebKit): the work strip is 44 pt on screen`,
    {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
      const t = await openPage({engine, width: 390, height: 760, touch: true});
      try {
        await t.page.evaluate(z => new Promise(r => {
          const own = Element.prototype.getBoundingClientRect;
          const probe = document.createElement('div');
          probe.style.cssText = 'position:absolute;visibility:hidden;left:0;top:0;width:100px;height:100px;';
          Element.prototype.getBoundingClientRect = function () {
            // This engine's own scale of boxes under the zoom (1 where it already leaves the zoom out).
            document.body.appendChild(probe); const k = own.call(probe).height / 100; probe.remove();
            const b = own.call(this);
            return new DOMRect(b.x / k, b.y / k, b.width / k, b.height / k);
          };
          document.documentElement.dataset.input = 'touch';
          document.documentElement.style.zoom = String(z);
          r();
        }), 0.863);
        assert.ok(Math.abs(await t.page.evaluate(() => { const p = document.createElement('div'); p.style.cssText = 'position:absolute;width:100px;height:100px';
          document.body.appendChild(p); const h = p.getBoundingClientRect().height; p.remove(); return h; }) - 100) < 0.5, 'boxes without the zoom');
        const c = threeRounds(['running', 'running'], true);
        await load(t.page, Object.assign({provider: 'agy', agentName: 'Antigravity CLI'}, c));
        await t.frame();
        const box = await t.page.locator('#dock-activity .tb.work').boundingBox();
        assert.ok(box && box.height >= 43.5, `44 pt to tap on screen (${box && box.height})`);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });

  test(`${engine}: live work in the last turn: its fold's live row, and the one work strip`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, Object.assign({provider: 'agy', agentName: 'Antigravity CLI'}, agy()));
      await t.frame();
      assert.equal(await t.page.locator('.wk.live .wk-live .wk-r.run').count(), 1);
      assert.equal(await t.page.locator('#dock-activity .tb').count(), 1);
      assert.match(await t.page.textContent('#dock-activity .tb.work'), /1 task.*1 running.*make all/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the terminal works after an ended turn: the working row stays`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      const c = agy('succeeded', 'completed');
      c.live = live([], 'working');
      await load(t.page, c);
      await t.frame();
      assert.match(await t.page.textContent('#rows'), /Working…/);
      await t.page.evaluate(() => yahuiChat.apply({header: {live: {activity: {state: 'idle', observed_at: '2026-01-01T10:00:00Z'}, requests: [], queue: [], tasks: []}}}));
      await t.frame();
      assert.doesNotMatch(await t.page.textContent('#rows'), /Working…/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the Mac's sub-agent side view: a running call in its last turn is a live row`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 1000});
    try {
      // A parent with a sub-agent launch; the side view shows the child's conversation.
      pos = 100;
      const launch = it('tool_call', {id: 't:call_s', name: 'Agent', tool_kind: 'agent', state: 'succeeded', call_id: 'call_s', locations: [], display: {type: 'task', task_id: 'call_s', description: 'explore'}});
      const parent = {items: [it('user_message', {blocks: text('go')}), launch, it('assistant_message', {phase: 'answer', final: true, blocks: text('Started.')})],
        turns: [ended()], live: live([{id: 'call_s', kind: 'subagent', state: 'running', launched_by: 't:call_s', child_conversation: 'child1', agent: {name: 'explore'}}])};
      await load(t.page, Object.assign({provider: 'claude', agentName: 'Claude Code'}, parent));
      await t.frame();
      assert.equal((await t.page.textContent('.wk.live > .wk-h')).trim(), 'Worked · 1 tool · 1 running', 'the running sub-agent keeps the fold live; the turn has ended');
      await t.page.click('.wk-live .wk-r[data-target="t:call_s"] .sa-open');
      await t.frame();
      const c = agy();
      c.live = null;
      await t.page.evaluate(c => yahuiChat.child.apply({header: {turns: c.turns, info: {}, live: null, capabilities: {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))}), c);
      await t.frame();
      assert.equal(await t.page.locator('#child .wk.live .wk-live .wk-r.run').count(), 1);
      assert.equal((await t.page.textContent('#child .wk.live > .wk-h')).trim(), 'Worked · 2 tools · 1 running');
      assert.doesNotMatch(await t.page.textContent('#child .bd'), /Working/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
