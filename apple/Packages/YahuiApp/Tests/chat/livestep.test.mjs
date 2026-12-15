// node --test apple/Packages/YahuiApp/Tests/chat/livestep.test.mjs
// One live step while the agent works: a running call or "Thinking",
// never "Worked" plus a separate "Thinking…" row between steps. Thinking
// without text is a step of the fold like a running call; each change rolls
// the old step up and the new one in. CONSTRUCTED items, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const at = '2026-01-01T10:00:00Z';
const item = (id, n, kind, extra) => Object.assign({id, kind, position: String(n * 256), revision: '1', turn_id: 't1', created_at: at}, extra);
const call = (id, n, state) => item(id, n, 'tool_call', {name: 'Bash', tool_kind: 'execute', state, call_id: id, locations: [], started_at: at, display: {type: 'shell', command: 'step ' + id}});
// Thinking without text, or with a summary and its title (Codex): both are steps of the fold.
const think = (id, n, text) => item(id, n, 'reasoning', text ? {visibility: 'summary', subject: 'Title ' + id, body: {text: `**Title ${id}**\n${'more words '.repeat(40)}`}} : {visibility: 'redacted'});
const turn = {id: 't1', position: '0', revision: '1', state: 'running', started_at: at};
const live = {activity: {state: 'working', observed_at: at}, requests: [], queue: [], tasks: []};

/** tool, think, tool, think, tool as the record grows: each step's items. */
function steps(text) {
  const prompt = item('u', 1, 'user_message', {blocks: [{type: 'text', body: {text: 'go'}}]});
  const out = [];
  const done = [];
  let n = 2;
  for (const [i, k] of ['a', 'r1', 'b', 'r2', 'c'].entries()) {
    if (k.startsWith('r')) { done.push(think(k, n++, text)); out.push({items: [prompt, ...done], want: 'think:' + k, title: text ? 'Title ' + k : ''}); continue; }
    out.push({items: [prompt, ...done, call(k, n, 'running')], want: k});
    done.push(call(k, n++, 'succeeded'));
    // The call returned, nothing recorded yet: the agent thinks.
    if (i < 4) out.push({items: [prompt, ...done], want: 'think', title: ''});
  }
  return out;
}

for (const engine of ['chromium', 'webkit']) for (const text of [false, true]) {
  test(`${engine}: tool, think${text ? ' (with a summary)' : ''}, tool, think, tool: one fold, never "Worked", always one live row that rolls`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      let prev = null;
      for (const [i, s] of steps(text).entries()) {
        if (i === 0) await load(t.page, {items: s.items, turns: [turn], live});
        else await t.page.evaluate(u => yahuiChat.apply({upserts: u.map(x => JSON.stringify(x))}), s.items);
        await t.frame();
        const r = await t.page.evaluate(() => {
          const rows = document.querySelector('#rows');
          const liveRows = [...rows.querySelectorAll('.wk-live > .wk-r, .wk-roll > .wk-r:last-child, .wk.live > .wk-h[role=status]')];
          return {folds: rows.querySelectorAll('.wk').length, text: rows.textContent, live: liveRows.length, now: (rows.querySelector('.wk-live') || {}).dataset?.live,
            rolled: !!rows.querySelector('.wk-roll'), title: (() => { const c = rows.querySelector('.wk-live > .wk-r.think code, .wk-roll > .wk-r.think:last-child code'); return c ? {t: c.textContent, h: c.getBoundingClientRect().height} : null; })()};
        });
        const where = `step ${i} (${s.want})`;
        assert.equal(r.folds, 1, `${where}: one fold`);
        assert.doesNotMatch(r.text, /Worked/, `${where}: no Worked header`);
        assert.doesNotMatch(r.text, /Thinking…/, `${where}: no working row of its own`);
        assert.equal(r.live, 1, `${where}: one live row`);
        assert.equal(r.now, s.want, `${where}: the live step`);
        if (s.want.startsWith('think')) {
          assert.equal(r.title.t, s.title, `${where}: the block's title after Thinking`);
          assert.ok(r.title.h < 24, `${where}: on one line`);
        }
        if (prev && prev !== s.want) assert.ok(r.rolled, `${where}: the change rolls`);
        prev = s.want;
      }
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

// The ring of the live step while the step changes (tool, Thinking, tool, then quick tools): it stays in its place
// while what is right of it rolls, and turns on from its angle (a ring drawn anew started again at 0°, so it
// jumped); it goes with the work.
const TURN_MS = 1000;   // .wk .spin: one turn a second
const sha = (id, n, state, rev) => Object.assign(call(id, n, state), {revision: rev});
/** The live step's rings that show: their angle (from the turn's progress) and place in the fold (their mark's box:
 *  a turning ring's own box grows and shrinks with its angle), and the time. */
const rings = page => page.evaluate(() => {
  const fold = document.querySelector('#rows .wk'), box = fold.getBoundingClientRect();
  const shown = [...fold.querySelectorAll('.wk-live .spin')].filter(s => getComputedStyle(s).visibility === 'visible');
  return {t: document.timeline.currentTime, rings: shown.map(s => {
    const a = s.getAnimations().find(x => x.animationName === 'yx-spin');
    const r = s.parentElement.getBoundingClientRect();
    return {angle: a ? a.effect.getComputedTiming().progress * 360 : null, x: r.x - box.x, y: r.y - box.y};
  })};
});
/** Waits (at most a turn and a half) until the ring (the first at `sel` that shows) is about half a turn round: a
 *  ring started again shows then. */
const halfTurn = (page, sel = '#rows .wk-live .spin') => page.evaluate(sel => new Promise(done => {
  const end = performance.now() + 1500;
  const look = () => {
    const s = [...document.querySelectorAll(sel)].find(x => getComputedStyle(x).visibility === 'visible');
    const a = s && s.getAnimations().find(x => x.animationName === 'yx-spin');
    const p = a ? a.effect.getComputedTiming().progress : null;
    if ((p != null && p > 0.4 && p < 0.6) || performance.now() > end) done(p); else requestAnimationFrame(look);
  };
  look();
}), sel);
/** Degrees from `b` to `a`, in -180…180. */
const turnDiff = (a, b) => ((a - b) % 360 + 540) % 360 - 180;
/** The ring at `sel`: its angle, whether it is the element marked before, and the time; `mark` marks it. */
const ringAt = (page, sel, mark) => page.evaluate(([sel, mark]) => {
  const s = document.querySelector(sel);
  const a = s && s.getAnimations().find(x => x.animationName === 'yx-spin');
  const same = !!s && s.__ring === 1;
  if (s && mark) s.__ring = 1;
  return {t: document.timeline.currentTime, angle: a ? a.effect.getComputedTiming().progress * 360 : null, same};
}, [sel, mark]);
/** `redraw` draws the ring's container again while the ring is half a turn round: the ring drawn anew turns on
 *  from the angle the one before had (one started again shows about 180° off). `anew` false: a redraw that changes
 *  nothing around the ring keeps it (the same element), turning on. */
async function keepsTurning(t, sel, redraw, what, anew = true) {
  await halfTurn(t.page, sel);
  const before = await ringAt(t.page, sel, true);
  await redraw();
  await t.frame();
  const now = await ringAt(t.page, sel, false);
  const where = `${what}: ${JSON.stringify({before, now})}`;
  assert.equal(now.same, !anew, `${where}: the ring is ${anew ? 'drawn anew' : 'kept'}`);
  assert.ok(before.angle != null && now.angle != null, `${where}: a turning ring`);
  const want = before.angle + (now.t - before.t) * 360 / TURN_MS;
  assert.ok(Math.abs(turnDiff(now.angle, want)) < 20, `${where}: it turns on from its angle (want ${Math.round(want % 360)}°, got ${Math.round(now.angle)}°)`);
}

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the live step's ring stays in its place and turns on while the step changes (tool, Thinking, tool, quick tools); it goes with the work`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      const prompt = item('u', 1, 'user_message', {blocks: [{type: 'text', body: {text: 'go'}}]});
      const up = u => t.page.evaluate(u => yahuiChat.apply({upserts: u.map(x => JSON.stringify(x))}), u);
      await load(t.page, {items: [prompt, sha('a', 2, 'running', '1')], turns: [turn], live});
      await t.frame();
      const first = await rings(t.page);
      assert.equal(first.rings.length, 1, 'one ring: ' + JSON.stringify(first));
      const place = first.rings[0];
      /** One change of the step: the ring after it is the one ring, in its place, at the angle the one before had
       *  plus the time between. */
      const change = async (what, u, {wait = true, mid = false} = {}) => {
        if (wait) await halfTurn(t.page);
        const before = await rings(t.page);
        await up(u);
        await t.frame();
        const checks = [await rings(t.page)];
        // Halfway through the roll (wf-in moves the new row between 45% and 55% of its 2.4 s).
        if (mid) { await t.page.waitForTimeout(1150); checks.push(await rings(t.page)); }
        let prev = before;
        for (const now of checks) {
          const where = `${what}, ${Math.round(now.t - before.t)} ms after: ${JSON.stringify({before, now})}`;
          assert.ok(now.rings.length >= 1 && now.rings.every(r => r.angle != null), `${where}: a turning ring`);
          const last = now.rings[now.rings.length - 1], was = prev.rings[prev.rings.length - 1];
          const want = was.angle + (now.t - prev.t) * 360 / TURN_MS;
          assert.ok(Math.abs(turnDiff(last.angle, want)) < 20, `${where}: the ring turns on from its angle (want ${Math.round(want % 360)}°, got ${Math.round(last.angle)}°)`);
          assert.equal(now.rings.length, 1, `${where}: one ring shows`);
          assert.ok(Math.abs(last.x - place.x) < 0.6 && Math.abs(last.y - place.y) < 0.6, `${where}: the ring stays in its place ${JSON.stringify(place)}`);
          prev = now;
        }
      };
      await change('tool → Thinking', [sha('a', 2, 'succeeded', '2')], {mid: true});
      assert.ok(await t.page.$('#rows .wk-roll'), 'the step rolls');
      await change('Thinking → tool', [sha('b', 3, 'running', '1')], {mid: true});
      // Quick: each tool after the one before, while that one still rolls.
      await change('tool → tool', [sha('b', 3, 'succeeded', '2'), sha('c', 4, 'running', '1')]);
      for (const [p, id, n] of [['c', 'd', 5], ['d', 'e', 6]]) {
        await t.page.waitForTimeout(120);
        await change('quick tool → tool', [sha(p, n - 1, 'succeeded', '2'), sha(id, n, 'running', '1')], {wait: false});
      }
      // The work ends: no ring.
      await t.page.evaluate(u => yahuiChat.apply({header: {turns: [Object.assign({}, u.turn, {state: 'ended', outcome: 'completed', revision: '2'})],
        live: {activity: {state: 'idle', observed_at: u.at}, requests: [], queue: [], tasks: []}}, upserts: u.items.map(x => JSON.stringify(x))}),
        {turn, at, items: [sha('e', 6, 'succeeded', '2'), item('f', 7, 'assistant_message', {phase: 'answer', blocks: [{type: 'text', body: {text: 'Done.'}}]})]});
      await t.frame();
      assert.equal(await t.page.$$eval('#rows .wk .spin, #rows .wk-mark', e => e.length), 0, 'no ring once the work ended');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

// Rings outside the transcript's rows: the work strip's (the dock drawn again) and the sub-agent panel's (the panel
// drawn again for a patch) turn on from their angle too.
const idle = tasks => ({activity: {state: 'idle', observed_at: at}, requests: [], queue: [], schedules: [], settings: [], tasks});
const task = (id, title, extra) => Object.assign({id, kind: 'monitor', state: 'running', title, started_at: at}, extra);
const quiet = () => [item('u', 1, 'user_message', {blocks: [{type: 'text', body: {text: 'go'}}]}),
  item('a', 2, 'assistant_message', {phase: 'answer', final: true, blocks: [{type: 'text', body: {text: 'Started.'}}]})];
const over = Object.assign({}, turn, {state: 'ended', outcome: 'completed'});

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: the work strip's ring turns on from its angle when the dock is drawn again`, opts, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: quiet(), turns: [over], live: idle([task('m1', 'Watch CI')])});
      await t.frame();
      const sel = '#dock-activity .tb.work .yx-spin';
      assert.equal(await t.page.locator(sel).count(), 1, 'the strip has its ring');
      await keepsTurning(t, sel, () => t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), idle([task('m1', 'Watch CI'), task('m2', 'Watch deploy')])), 'a task more');
      assert.match(await t.page.textContent('#dock-activity .tb.work'), /2 tasks/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the sub-agent panel's ring turns on from its angle when a patch draws the panel again`, opts, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: quiet(), turns: [over], live: idle([task('s1', 'inventory', {kind: 'subagent', child_conversation: 'child-1'})])});
      await t.frame();
      await t.page.click('#dock-activity .tb.work');
      await t.frame();
      await t.page.click('#dock-activity .sarow[data-act="open-child"]');
      await t.frame();
      const step = n => ({id: 'c' + n, kind: 'assistant_message', phase: 'commentary', turn_id: 'C1', position: String(n * 256), revision: '1', blocks: [{type: 'text', body: {text: 'Step ' + n}}]});
      await t.page.evaluate(x => yahuiChat.child.apply({header: {turns: [{id: 'C1', position: '0', revision: '1', state: 'running'}], info: {}, live: null, capabilities: {}, has_more: false},
        upserts: [JSON.stringify(x)]}), step(1));
      await t.frame();
      const sel = '#child .sa-state .yx-spin';
      assert.equal(await t.page.locator(sel).count(), 1, 'the running sub-agent\'s ring on the panel\'s head');
      // A step more changes nothing on the head: its ring stays. The sub-agent's state in other words: drawn anew.
      await keepsTurning(t, sel, () => t.page.evaluate(x => yahuiChat.child.apply({upserts: [JSON.stringify(x)]}), step(2)), 'a step more', false);
      assert.match(await t.page.textContent('#child .bd'), /Step 1[\s\S]*Step 2/);
      await keepsTurning(t, sel, () => t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), idle([task('s1', 'inventory', {kind: 'subagent', child_conversation: 'child-1', state: 'waiting'})])), 'waiting for you');
      assert.match(await t.page.textContent('#child .sa-state'), /Waiting for you/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
