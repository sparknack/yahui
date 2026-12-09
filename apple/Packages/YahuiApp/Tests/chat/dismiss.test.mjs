// node --test apple/Packages/YahuiApp/Tests/chat/dismiss.test.mjs
// Finished sub-agents and background tasks above the composer can be
// dismissed one by one or all at once; running ones stay. The row, also
// while collapsed, offers "Dismiss Completed" (some finished), "Dismiss All"
// (all finished) or nothing (none finished); the button does not open the
// row, and works by keyboard. Dismissed stays dismissed for the
// conversation: through the next update, and after the page is reset (the
// host keeps the list per conversation and gives it back in the meta).
// Sub-agents and background work share one strip (the work strip). The
// collapsed row keeps its title whole in a narrow pane and on the phone.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');

const task = (id, state) => ({id, kind: 'subagent', state, title: 'agent ' + id, launched_by: 't:' + id});
const bgt = (id, state) => ({id, kind: 'background_shell', state, title: 'make ' + id});
const live = tasks => ({activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [], tasks});
const TASKS = [task('a', 'completed'), task('b', 'failed'), task('c', 'running'), {id: 'bg', kind: 'background_shell', state: 'completed', title: 'make'}];

const work = d => d.strips.find(s => s.kind === 'work');

test('projection: dismissed finished tasks leave the work strip; running ones stay', () => {
  let d = P.project({items: [], turns: {}, live: live(TASKS), dismissedTasks: ['a', 'c']}).dock;
  assert.deepEqual(work(d).tasks.map(t => t.id), ['b', 'c', 'bg'], 'a dismissed; c running stays though listed');
  assert.equal(work(d).running, 1);
  const tasks = [bgt('x', 'completed'), bgt('y', 'running'), bgt('z', 'failed'), task('a', 'completed')];
  d = P.project({items: [], turns: {}, live: live(tasks), dismissedTasks: ['x', 'y']}).dock;
  assert.deepEqual(work(d).tasks.map(t => t.id), ['y', 'z', 'a'], 'x dismissed; y running stays though listed');
  d = P.project({items: [], turns: {}, live: live([bgt('x', 'completed'), task('b', 'failed')]), dismissedTasks: ['x', 'b']}).dock;
  assert.equal(work(d), undefined, 'all dismissed: no strip');
});

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: dismiss one, Dismiss All, kept through updates and a reset`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      const c = {items: [], turns: [], live: live(TASKS)};
      await load(t.page, c);
      await t.frame();
      await t.page.click('#dock-activity .tb.work');
      await t.frame();
      const rows = () => t.page.$$eval('#dock-activity .sarow b', bs => bs.map(b => b.textContent));
      assert.deepEqual(await rows(), ['agent c', 'agent a', 'agent b', 'make'], 'the running one first');
      assert.equal(await t.page.locator('.sarow .sa-x').count(), 3, 'finished rows only');
      assert.equal(await t.page.locator('.dockc .sa-all').count(), 1);
      const sent = () => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'dismissTasks').map(m => m.ids);
      await t.page.click('.sa-x[data-target="a"]');
      await t.frame();
      assert.deepEqual(await rows(), ['agent c', 'agent b', 'make']);
      // The next update of the live state: a stays dismissed.
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(TASKS));
      await t.frame();
      assert.deepEqual(await rows(), ['agent c', 'agent b', 'make']);
      await t.page.click('.dockc .sa-all');
      await t.frame();
      assert.deepEqual(await rows(), ['agent c']);
      assert.equal(await t.page.locator('.dockc .sa-all').count(), 0, 'nothing finished left');
      assert.deepEqual(sent(), [['a'], ['a', 'b', 'bg']]);
      // c finishes: it can be dismissed in turn.
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live([task('a', 'completed'), task('b', 'failed'), task('c', 'completed')]));
      await t.frame();
      assert.equal(await t.page.locator('.sarow .sa-x').count(), 1);
      // Another pane, or the page again: the host's list (meta) keeps them dismissed.
      await t.page.evaluate(l => {
        yahuiChat.reset({});
        yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '', dismissedTasks: ['a', 'b']});
        yahuiChat.apply({header: {turns: [], info: {}, live: l, capabilities: {}, has_more: false}, upserts: []});
      }, live([task('a', 'completed'), task('b', 'failed'), task('c', 'completed')]));
      await t.frame();
      assert.deepEqual(await rows(), ['agent c'], 'a and b stay dismissed after the reset');
      assert.match(await t.page.locator('#dock-activity').innerText(), /Work\s*· 1/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

// ---------------------------------------------------------------------------
// The collapsed row's own button: sub-agents and background tasks alike (both in the work strip).

const STRIPS = [{key: 'work', kind: 'sub-agents', mk: task, name: id => 'agent ' + id}, {key: 'work', kind: 'background tasks', mk: bgt, name: id => 'make ' + id}];
const rowSel = key => `#dock-activity .tb[data-target="${key}"]`;
const btnSel = key => `${rowSel(key)} [data-act="dismiss-tasks"]`;

function kit(t) {
  return {
    labels: key => t.page.$$eval(btnSel(key), bs => bs.map(b => b.textContent.trim())),
    setLive: async l => { await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), l); await t.frame(); },
    sent: () => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'dismissTasks').map(m => m.ids),
    rows: () => t.page.$$eval('#dock-activity .sarow b', bs => bs.map(b => b.textContent)),
    cards: () => t.page.locator('#dock-activity .yx-card.dockc').count(),
  };
}

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: collapsed row: Dismiss Completed with some finished, Dismiss All with all finished, nothing with none`, {skip: sk}, async () => {
    const t = await openPage({engine});
    const k = kit(t);
    try {
      for (const {key, mk} of STRIPS) {
        await load(t.page, {items: [], turns: [], live: live([mk('p', 'completed'), mk('q', 'running')])});
        await t.frame();
        assert.equal(await t.page.getAttribute(rowSel(key), 'aria-expanded'), 'false', `${key}: collapsed`);
        assert.deepEqual(await k.labels(key), ['Dismiss Completed'], `${key}: some finished`);
        await k.setLive(live([mk('p', 'completed'), mk('q', 'stopped')]));
        assert.deepEqual(await k.labels(key), ['Dismiss All'], `${key}: all finished`);
        await k.setLive(live([mk('p', 'running'), mk('q', 'running')]));
        assert.equal(await t.page.locator(rowSel(key)).count(), 1, `${key}: the row is there`);
        assert.deepEqual(await k.labels(key), [], `${key}: none finished: no button`);
      }
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: collapsed row: the click dismisses the finished ones without opening the row; running ones stay; gone after updates and a reset`, {skip: sk}, async () => {
    const t = await openPage({engine});
    const k = kit(t);
    try {
      for (const {key, mk, name} of STRIPS) {
        const before = k.sent().length;
        // Ids of their own per kind: the meta's list stays with the page.
        const id = (mk === task ? 'sa' : 'bg') + '-', p = id + 'p', q = id + 'q', r = id + 'r';
        const tasks = [mk(p, 'completed'), mk(q, 'failed'), mk(r, 'running')];
        await load(t.page, {items: [], turns: [], live: live(tasks)});
        await t.frame();
        await t.page.click(btnSel(key));
        await t.frame();
        assert.equal(await k.cards(), 0, `${key}: the row did not open`);
        assert.equal(await t.page.getAttribute(rowSel(key), 'aria-expanded'), 'false', `${key}: still collapsed`);
        assert.deepEqual(k.sent().slice(before), [[p, q]], `${key}: the finished ones, this strip's`);
        assert.deepEqual(await k.labels(key), [], `${key}: nothing finished left: no button`);
        // The next update with the same tasks: they stay dismissed; the running one stays.
        await k.setLive(live(tasks));
        await t.page.click(`${rowSel(key)} .strip-x`);
        await t.frame();
        assert.deepEqual(await k.rows(), [name(r)], `${key}: only the running one`);
        // The page again (another pane): the host's list keeps them dismissed.
        await t.page.evaluate(([l, ids]) => {
          yahuiChat.reset({});
          yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '', dismissedTasks: ids});
          yahuiChat.apply({header: {turns: [], info: {}, live: l, capabilities: {}, has_more: false}, upserts: []});
        }, [live(tasks), [p, q]]);
        await t.frame();
        assert.deepEqual(await k.rows(), [name(r)], `${key}: after the reset (the card still open)`);
        assert.equal(await t.page.locator(`[data-strip="${key}"] [data-act="dismiss-tasks"]`).count(), 0, `${key}: nothing finished left after the reset`);
        await t.page.click(`[data-strip="${key}"] .strip-x`);
        await t.frame();
      }
      // Sub-agents and background tasks together: the one button dismisses every finished one.
      await load(t.page, {items: [], turns: [], live: live([task('a', 'completed'), bgt('x', 'completed'), bgt('y', 'running')])});
      await t.frame();
      const before = k.sent().length;
      await t.page.click(btnSel('work'));
      await t.frame();
      assert.deepEqual(k.sent().slice(before), [['a', 'x']], 'both kinds');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: collapsed row: the button works by keyboard (Enter, Space) and does not open the row`, {skip: sk}, async () => {
    const t = await openPage({engine});
    const k = kit(t);
    try {
      for (const [{key, mk}, press] of [[STRIPS[0], 'Enter'], [STRIPS[1], 'Space']]) {
        await load(t.page, {items: [], turns: [], live: live([mk('p', 'completed'), mk('q', 'running')])});
        await t.frame();
        assert.equal(await t.page.$eval(btnSel(key), b => b.tabIndex), 0, `${key}: in the tab order`);
        const before = k.sent().length;
        await t.page.focus(btnSel(key));
        await t.page.keyboard.press(press);
        await t.frame();
        assert.deepEqual(k.sent().slice(before), [['p']], `${key}: ${press} dismisses`);
        assert.equal(await k.cards(), 0, `${key}: ${press} did not open the row`);
        assert.equal(await t.page.getAttribute(rowSel(key), 'aria-expanded'), 'false');
        // The button is gone (nothing finished left): the keyboard stays on the row.
        assert.equal(await t.page.evaluate(s => document.activeElement === document.querySelector(s), rowSel(key)), true, `${key}: the focus is on the row`);
      }
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // A narrow pane (320 px, the window's minimum with two panes) and the phone (390 pt): the row's title
  // and counts stay whole (twelve tasks: two-digit counts), the button and the row's own expand control
  // inside the pill.
  for (const phone of [false, true]) {
    test(`${engine}: collapsed row with the button fits ${phone ? 'the phone' : 'a 320 px pane'}`, {skip: sk}, async () => {
      const t = await openPage(phone ? {engine, width: 390, height: 800, touch: true} : {engine, width: 320, height: 700});
      try {
        if (phone) {
          await t.page.evaluate(() => new Promise(r => {
            document.getElementById('pane').classList.add('v-body', 'phone');
            document.documentElement.dataset.platform = 'phone';
            const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
          }));
        }
        for (const {key, mk} of STRIPS) {
          const done = Array.from({length: 11}, (_, i) => mk('d' + i, 'completed'));
          for (const tasks of [[...done, mk('r', 'running')], [...done, mk('r', 'failed')]]) {
            await load(t.page, {items: [], turns: [], live: live(tasks)});
            await t.frame(); await t.frame();
            const f = await t.page.$eval(rowSel(key), tb => {
              const r = e => { const b = e.getBoundingClientRect(); return {l: b.left, r: b.right, w: b.width}; };
              // Whole: not cut (scrollWidth is whole pixels; a cut text is many short).
              const whole = e => e.scrollWidth <= e.clientWidth + 1;
              const cs = getComputedStyle(tb), box = tb.getBoundingClientRect();
              const inner = {l: box.left + parseFloat(cs.borderLeftWidth) + parseFloat(cs.paddingLeft) - 0.5, r: box.right - parseFloat(cs.borderRightWidth) - parseFloat(cs.paddingRight) + 0.5};
              const b = tb.querySelector('b'), dt = tb.querySelector('.dt'), btn = tb.querySelector('[data-act="dismiss-tasks"]'), x = tb.querySelector('.strip-x'), rn = tb.querySelector('.rn');
              const lab = btn && btn.querySelector('.sa-all-t');
              return {inner, edge: box.right - parseFloat(cs.borderRightWidth) + 0.5, ki: r(tb.querySelector('.ki')), b: r(b), bWhole: whole(b), dt: r(dt), dtWhole: whole(dt), dtText: dt.textContent,
                rn: rn && r(rn), rnWhole: !!rn && whole(rn), rnText: rn && rn.textContent,
                // The button: its label whole (or ✕ in a narrow dock, its label hidden).
                btn: btn && r(btn), btnWhole: !!btn && lab.getBoundingClientRect().width <= btn.getBoundingClientRect().width + 0.5, btnName: btn && (btn.getAttribute('aria-label') || btn.textContent.trim()), x: r(x)};
            });
            const msg = `${key} ${tasks.map(t => t.state).join(',')}: ${JSON.stringify(f)}`;
            assert.ok(f.btn, 'the button is there: ' + msg);
            assert.ok(f.bWhole && f.b.l >= f.inner.l && f.b.r <= f.btn.l, 'the title whole, before the button: ' + msg);
            // The strip's kind mark stays, whole, before the title.
            assert.ok(f.ki.w >= 12 && f.ki.l >= f.inner.l && f.ki.r <= f.b.l, 'the kind mark kept: ' + msg);
            // The title carries the count, then how many run; the detail (names) may end in an ellipsis.
            if (tasks.some(x => x.state === 'running')) assert.ok(f.rn && f.rnWhole && f.rn.l >= f.b.r && f.rn.r <= f.btn.l && /1 running/.test(f.rnText), 'how many run, whole: ' + msg);
            // (▴ may reach into the pill's padding: the phone's round plate does.)
            assert.ok(f.btnWhole && f.btn.r <= f.x.l && f.x.r <= f.edge, 'the button and ▴ inside the pill: ' + msg);
            assert.match(f.btnName, /^Dismiss (Completed|All)$/, 'its name: ' + msg);
          }
        }
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }

  // The collapsed rows say how many tasks run: a spinner with the count while any runs; neither once none does.
  test(`${engine}: collapsed rows: how many run, with the spinner; none running: no spinner, no count`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900});
    try {
      const text = key => t.page.$eval(rowSel(key), e => e.innerText.replace(/\s+/g, ' ').trim());
      const spins = key => t.page.locator(`${rowSel(key)} > .yx-spin`).count();
      const many = state => Array.from({length: 33}, (_, i) => bgt('d' + i, 'completed')).concat([bgt('r', state)]);
      await load(t.page, {items: [], turns: [], live: live(many('running'))});
      await t.frame();
      assert.match(await text('work'), /34 tasks · 1 running/);
      assert.equal(await spins('work'), 1);
      assert.match(await t.page.getAttribute('#dock-activity .stk', 'aria-label'), /34 tasks, 1 running/);
      await load(t.page, {items: [], turns: [], live: live(many('completed'))});
      await t.frame();
      assert.match(await text('work'), /34 tasks/);
      assert.doesNotMatch(await text('work'), /running/);
      assert.equal(await spins('work'), 0);
      assert.equal(await t.page.locator(`${rowSel('work')} > .ok`).count(), 1, 'the ✓ instead');
      // One task: the same rule.
      await load(t.page, {items: [], turns: [], live: live([bgt('r', 'running')])});
      await t.frame();
      assert.match(await text('work'), /1 task · 1 running/);
      // Sub-agents: the same words.
      await load(t.page, {items: [], turns: [], live: live([task('a', 'completed'), task('b', 'completed'), task('c', 'running')])});
      await t.frame();
      assert.match(await text('work'), /3 tasks · 1 running/);
      assert.equal(await spins('work'), 1);
      await load(t.page, {items: [], turns: [], live: live([task('a', 'completed'), task('b', 'completed'), task('c', 'stopped')])});
      await t.frame();
      assert.match(await text('work'), /3 tasks/);
      assert.doesNotMatch(await text('work'), /running/);
      assert.equal(await spins('work'), 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: open work card: finished rows have ✕, its head the same Dismiss Completed / Dismiss All`, {skip: sk}, async () => {
    const t = await openPage({engine});
    const k = kit(t);
    try {
      await load(t.page, {items: [], turns: [], live: live([bgt('x', 'completed'), bgt('y', 'running')])});
      await t.frame();
      await t.page.click(`${rowSel('work')} .strip-x`);
      await t.frame();
      assert.equal(await t.page.locator('.sarow .sa-x').count(), 1, 'finished rows only');
      assert.deepEqual(await t.page.$$eval('.dockc .yx-kicker [data-act="dismiss-tasks"]', bs => bs.map(b => b.textContent.trim())), ['Dismiss Completed']);
      await t.page.click('.sa-x[data-target="x"]');
      await t.frame();
      assert.deepEqual(await k.rows(), ['make y']);
      assert.deepEqual(k.sent(), [['x']]);
      assert.equal(await t.page.locator('.dockc .yx-kicker [data-act="dismiss-tasks"]').count(), 0, 'nothing finished left');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

// ---------------------------------------------------------------------------
// autoDismissTasks (Settings › Chat › Dismiss finished tasks automatically; off by default): a finished
// sub-agent or background task (failed ones too, as Dismiss Completed takes them) leaves the strip by
// itself 5 s after the page saw it finished, as its ✕ would (dismissTasks to the host); running ones
// stay. Off, nothing leaves by itself. The page had no such setting: finished tasks stayed until dismissed.

const AUTO_MS = 5000;
const setAuto = (page, on) => page.evaluate(on => yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '', autoDismissTasks: on}), on);

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: autoDismissTasks: finished tasks leave by themselves after a few seconds, running ones stay; off: they stay`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    const k = kit(t);
    try {
      await load(t.page, {items: [], turns: [], live: live(TASKS)});
      await t.frame();
      await t.page.click('#dock-activity .tb.work');
      await t.frame();
      // Off (the default): nothing leaves by itself.
      await t.page.waitForTimeout(AUTO_MS + 600);
      assert.deepEqual(await k.rows(), ['agent c', 'agent a', 'agent b', 'make'], 'off: finished rows stay');
      assert.deepEqual(k.sent(), []);
      // On: the finished ones (completed, failed) stay a moment, so their end is seen, then leave.
      await setAuto(t.page, true);
      await t.page.waitForTimeout(1000);
      await t.frame();
      assert.deepEqual(await k.rows(), ['agent c', 'agent a', 'agent b', 'make'], 'still there a second later');
      await t.page.waitForTimeout(AUTO_MS - 1000 + 600);
      await t.frame();
      assert.deepEqual(await k.rows(), ['agent c'], 'finished rows gone (the background task too); the running one stays');
      assert.deepEqual(k.sent(), [['a', 'b', 'bg']], 'dismissed as Dismiss Completed would');
      // c finishes while d runs: c leaves a few seconds later, d stays.
      await k.setLive(live([task('a', 'completed'), task('b', 'failed'), task('c', 'completed'), task('d', 'running')]));
      await t.page.waitForTimeout(1000);
      await t.frame();
      assert.deepEqual(await k.rows(), ['agent d', 'agent c'], 'the running one first');
      await t.page.waitForTimeout(AUTO_MS - 1000 + 600);
      await t.frame();
      assert.deepEqual(await k.rows(), ['agent d']);
      assert.deepEqual(k.sent(), [['a', 'b', 'bg'], ['c']]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
