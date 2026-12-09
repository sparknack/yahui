// node --test apple/Packages/YahuiApp/Tests/chat/goal.test.mjs
// The agent's goal (`live.goal`) as a pin above the dock: active, paused,
// met, and a stopped goal (blocked, failed, a budget or usage limit) drawn
// in danger with its reason; a cleared goal (no `live.goal`) draws nothing.
// The `/goal` command the user ran is a command row in the conversation.
// The bug: a Codex goal was not recognised in the GUI.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');

const goal = (status, extra = {}) => Object.assign({status, objective: 'Say the word fig once.', tokens_used: 15971, time_used_s: 2}, extra);
const live = g => ({activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [], tasks: [], ...(g ? {goal: g} : {})});

test('projection: the dock carries the goal as the agent gives it', () => {
  assert.deepEqual(P.project({items: [], turns: {}, live: live(goal('blocked'))}).dock.goal.status, 'blocked');
  assert.equal(P.project({items: [], turns: {}, live: live(null)}).dock.goal, null);
});

const turn = {id: 'T1', position: '256', revision: '1', state: 'ended', outcome: 'completed'};
const cmd = {id: 'c:1', kind: 'command', turn_id: 'T1', position: '256', revision: '1', created_at: '2026-01-01T10:00:00Z', name: '/goal', args: 'Say the word fig once.'};

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the goal pin per state; a failed goal in danger with its reason; cleared draws none`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: [cmd], turns: [turn], live: live(goal('active'))});
      await t.frame();
      const pin = () => t.page.evaluate(() => {
        const p = document.querySelector('#dock-activity .pin.goal');
        if (!p) return null;
        const b = p.querySelector('b');
        const why = p.querySelector('.pwhy');
        return {state: p.dataset.goal, cls: p.className, label: b.textContent, objective: p.querySelector('.pt').textContent,
          why: why ? why.textContent : null, meta: [...p.querySelectorAll('.pm:not(.pwhy)')].map(x => x.textContent).join(''),
          color: getComputedStyle(b).color, border: getComputedStyle(p).borderTopColor, aria: p.getAttribute('aria-label')};
      });
      const set = async g => { await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(g)); await t.frame(); return pin(); };

      const active = await pin();
      assert.ok(active, 'an active goal is drawn');
      assert.equal(active.label, 'Goal');
      assert.equal(active.objective, 'Say the word fig once.');
      assert.equal(active.meta, '2s · 16k');
      // The command the user ran stays in the conversation as a command row.
      const row = await t.page.evaluate(() => { const r = document.querySelector('#rows .nl b'); return r && r.textContent; });
      assert.equal(row, '/goal Say the word fig once.');

      const paused = await set(goal('paused'));
      assert.equal(paused.label, 'Goal paused');
      const met = await set(goal('met'));
      assert.equal(met.label, 'Goal met');
      assert.notEqual(met.color, active.color);

      const blocked = await set(goal('blocked'));
      assert.equal(blocked.label, 'Goal blocked');
      assert.match(blocked.cls, /\bfail\b/);
      assert.notEqual(blocked.color, active.color, 'drawn apart from an active goal');
      assert.notEqual(blocked.color, met.color, 'and from a met one');
      assert.notEqual(blocked.border, active.border);

      const failed = await set(goal('failed'));
      assert.equal(failed.label, 'Goal failed');
      assert.equal(failed.color, blocked.color);

      const budget = await set(goal('budget_limited', {token_budget: 50000, tokens_used: 50000}));
      assert.equal(budget.label, 'Goal stopped');
      assert.equal(budget.why, 'token budget reached');
      assert.equal(budget.meta, '2s · 50k / 50k');
      assert.equal(budget.color, blocked.color);
      assert.match(budget.aria, /Goal stopped\. token budget reached\. Say the word fig once\./);
      const usage = await set(goal('usage_limited'));
      assert.equal(usage.why, 'usage limit reached');

      // A word this page does not know is still drawn, neutral.
      const odd = await set(goal('reviewing'));
      assert.equal(odd.label, 'Goal · reviewing');
      assert.doesNotMatch(odd.cls, /\bfail\b/);

      assert.equal(await set(null), null, 'cleared: no pin');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

// The pin in the dock's column: as wide as the messages, above the strips, not over them (it was
// floated over the pane, its whole width, at the dock's top).
for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the goal pin is as wide as the messages and sits above the strips`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 1400, height: 700});
    try {
      const l = Object.assign(live(goal('active')), {tasks: [{id: 's1', kind: 'subagent', state: 'running', title: 'helper', launched_by: 't:x'}]});
      await load(t.page, {items: [cmd], turns: [turn], live: l});
      await t.page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'}));
      for (let i = 0; i < 3; i++) await t.frame();
      const g = await t.page.evaluate(() => {
        const r = s => { const b = document.querySelector(s).getBoundingClientRect(); return {l: b.left, r: b.right, t: b.top, b: b.bottom}; };
        const col = document.querySelector('.col'), cs = getComputedStyle(col), c = col.getBoundingClientRect(), sc = document.getElementById('scroller');
        return {pin: r('#dock-activity .pin.goal'), strip: r('#dock-activity .tb'), feed: {l: c.left + parseFloat(cs.paddingLeft), r: c.right - parseFloat(cs.paddingRight)},
          gutter: sc.offsetWidth - sc.clientWidth};
      });
      const d = JSON.stringify(g);
      // The messages are centred in the list beside its scroll bar's gutter (Chromium's classic one), the dock in the pane.
      assert.ok(Math.abs((g.pin.r - g.pin.l) - (g.feed.r - g.feed.l)) < 1, `as wide as the messages ${d}`);
      assert.ok(Math.abs((g.pin.l + g.pin.r) / 2 - (g.feed.l + g.feed.r) / 2) <= g.gutter / 2 + 1, `in line with them ${d}`);
      assert.ok(g.pin.b <= g.strip.t + 0.5, `above the strip, not over it ${d}`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

// A goal no longer pursued (met, stopped) has ✕: it leaves the pin for this conversation (kept with
// the dismissed tasks); the same goal in another state, or a new goal, shows again. An active or a
// paused goal has none. A met goal could not be put away.
for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: a met or stopped goal can be dismissed; an active or paused one cannot`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      const g0 = goal('active', {set_at: '2026-01-01T10:00:00Z'});
      await load(t.page, {items: [cmd], turns: [turn], live: live(g0)});
      await t.frame();
      const set = async g => { await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(g)); await t.frame(); };
      const pin = () => t.page.evaluate(() => {
        const p = document.querySelector('#dock-activity .pin.goal');
        return p ? {state: p.dataset.goal, x: !!p.querySelector('[data-act="dismiss-goal"]')} : null;
      });
      assert.deepEqual(await pin(), {state: 'active', x: false});
      await set(Object.assign({}, g0, {status: 'paused'}));
      assert.deepEqual(await pin(), {state: 'paused', x: false});
      const met = Object.assign({}, g0, {status: 'met'});
      await set(met);
      assert.deepEqual(await pin(), {state: 'met', x: true});
      const x = t.page.locator('#dock-activity .pin.goal [data-act="dismiss-goal"]');
      assert.equal(await x.getAttribute('aria-label'), 'Dismiss goal');
      t.posted.length = 0;
      await x.click();
      await t.frame();
      assert.equal(await pin(), null, 'dismissed');
      const key = P.goalKey(met);
      assert.deepEqual(t.posted.filter(m => m.type === 'dismissTasks'), [{type: 'dismissTasks', ids: [key]}], 'kept by the host');
      // Live state replaced whole: still dismissed.
      await set(met);
      assert.equal(await pin(), null);
      // The same goal in another state, or a new goal: shown again.
      await set(Object.assign({}, g0, {status: 'active'}));
      assert.deepEqual(await pin(), {state: 'active', x: false});
      await set(Object.assign({}, met, {set_at: '2026-01-01T11:00:00Z'}));
      assert.deepEqual(await pin(), {state: 'met', x: true}, 'a goal set again');
      await set(Object.assign({}, met, {objective: 'Another goal.'}));
      assert.deepEqual(await pin(), {state: 'met', x: true}, 'another objective');
      for (const st of ['failed', 'blocked', 'budget_limited', 'usage_limited']) {
        await set(Object.assign({}, g0, {status: st}));
        assert.deepEqual(await pin(), {state: st, x: true}, st);
      }
      // The host's list (meta.dismissedTasks) after the page is made again.
      await t.page.evaluate(k => {
        yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '', dismissedTasks: [k]});
        yahuiChat.reset({});
      }, key);
      await t.page.evaluate(([c, tu, l]) => yahuiChat.apply({header: {turns: [tu], info: {}, live: l, capabilities: {}, has_more: false}, upserts: [JSON.stringify(c)]}), [cmd, turn, live(met)]);
      await t.frame();
      assert.equal(await pin(), null, 'still dismissed');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

test('projection: the dismissed goal key holds state, set time and objective', () => {
  const g = goal('met', {set_at: '2026-01-01T10:00:00Z'});
  assert.equal(P.goalKey(g), P.goalKey(Object.assign({}, g, {tokens_used: 99})), 'counts do not change it');
  assert.notEqual(P.goalKey(g), P.goalKey(Object.assign({}, g, {status: 'failed'})));
  assert.notEqual(P.goalKey(g), P.goalKey(Object.assign({}, g, {set_at: 'x'})));
  assert.notEqual(P.goalKey(g), P.goalKey(Object.assign({}, g, {objective: 'Say the word fig twice.'})));
  const shown = gl => P.project({items: [], turns: {}, live: live(gl), dismissedTasks: [P.goalKey(gl)]}).dock.goal;
  assert.equal(shown(g), null);
  assert.ok(shown(Object.assign({}, g, {status: 'active'})), 'an active goal is never dismissed');
  assert.ok(shown(Object.assign({}, g, {status: 'paused'})), 'nor a paused one');
});
