// node --test apple/Packages/YahuiApp/Tests/chat/hookevents-page.test.mjs
// Settings › Appearance › Chat › "Show hook events" (`showHooks` in the page's meta, off by
// default): the page draws no hook event while it is off, neither in the conversation nor in an
// open Working fold, and the Worked and Working counts are the same either way; turning it on
// draws them where they happened at once; a toggle keeps the reading position and counts nothing
// as new. Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const BASE = {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''};
const meta = (page, extra) => page.evaluate(m => yahuiChat.setMeta(m), Object.assign({}, BASE, extra));
const text = s => [{type: 'text', body: {text: s}}];
let p = 0;
const at = (turn, x) => Object.assign({position: String(++p * 256), revision: '1', turn_id: turn, created_at: '2026-01-01T10:00:00Z'}, x);
const tool = (turn, id, state, cmd) => at(turn, {id, kind: 'tool_call', name: 'Bash', tool_kind: 'execute', state, call_id: 'k' + id, locations: [],
  display: {type: 'shell', command: cmd, exit_code: state === 'succeeded' ? 0 : null}});
const hook = (turn, id, x) => at(turn, Object.assign({id, kind: 'hook', event: 'PostToolUse', name: 'lint', outcome: 'passed', exit_code: 0}, x));

/** A running turn: a call, a hook before the next call, the next call running. */
function runningTurn() {
  p = 0;
  return {
    items: [at('T1', {id: 'u1', kind: 'user_message', blocks: text('Build it')}), tool('T1', 'c1', 'succeeded', 'make'),
      hook('T1', 'h1', {event: 'PreToolUse', name: 'guard', target: 'c2'}), tool('T1', 'c2', 'running', 'make test')],
    turns: [{id: 'T1', position: '0', revision: '1', state: 'running', started_at: '2026-01-01T10:00:00Z'}],
    live: {activity: {state: 'working', since: '2026-01-01T10:00:00Z'}, requests: [], queue: [], tasks: []},
  };
}

/** An ended turn: two calls with a hook between them, the final answer. */
function endedTurn() {
  p = 0;
  return {
    items: [at('T1', {id: 'u1', kind: 'user_message', blocks: text('Build it')}), tool('T1', 'c1', 'succeeded', 'make'), hook('T1', 'h1', {target: 'c1'}),
      tool('T1', 'c2', 'succeeded', 'make test'), at('T1', {id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Built.')})],
    turns: [{id: 'T1', position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 62000}],
  };
}

/** n ended turns: prompt, a call, a hook, the answer. */
function longTurns(n = 30) {
  p = 0;
  const items = [], turns = [];
  for (let i = 0; i < n; i++) {
    const t = 'T' + i;
    turns.push({id: t, position: String(i), revision: '1', state: 'ended', outcome: 'completed', duration_ms: 3000});
    items.push(at(t, {id: 'u' + i, kind: 'user_message', blocks: text('Prompt ' + i)}), tool(t, 'c' + i, 'succeeded', 'make ' + i),
      hook(t, 'h' + i, {target: 'c' + i, output: {text: 'lint ok ' + i}}),
      at(t, {id: 'a' + i, kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Answer ' + i + '\n\nline two\n\nline three')}));
  }
  return {items, turns};
}

const hookText = page => page.evaluate(() => [...document.querySelectorAll('#rows .row')].filter(r => /Hook ·|hook: continuing/.test(r.textContent)).map(r => r.dataset.key));
const rowKeys = page => page.evaluate(() => [...document.querySelectorAll('#rows > .row')].map(r => r.dataset.key));

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: hook events hidden by default, also in an open Working fold; on, drawn between the folds`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, runningTurn());
      let d = await t.dbg();
      assert.equal(d.hooks.shown, false, 'off by default');
      assert.equal(d.kinds.hook, 1, 'the page still holds the hook');
      assert.deepEqual(await hookText(t.page), []);
      assert.equal(await t.page.locator('.row[data-key="h1"]').count(), 0);
      assert.equal(d.types.fold, 1, 'one Working fold: the hook no longer splits it');
      const head = t.page.locator('.row[data-key="fold:c1"] .wk-h');
      assert.match(await head.getAttribute('aria-label'), /2 tools/);
      // Open the Working fold: both calls, nothing of the hook.
      await head.click();
      await t.frame();
      assert.deepEqual(await t.page.$$eval('.row[data-key="fold:c1"] .wk-b [data-act="tool"]', rs => rs.map(r => r.dataset.target)), ['c1', 'c2']);
      assert.doesNotMatch(await t.page.locator('.row[data-key="fold:c1"]').textContent(), /guard|PreToolUse/);
      const empty = await t.page.evaluate(() => [...document.querySelectorAll('#rows > .row')].filter(r => !r.textContent.trim() && !r.querySelector('img, svg')).length);
      assert.equal(empty, 0, 'no empty row left');

      // On: the hook between the two folds, at once.
      await meta(t.page, {showHooks: true});
      d = await t.dbg();
      assert.equal(d.hooks.shown, true);
      assert.deepEqual(await hookText(t.page), ['h1']);
      assert.match(await t.page.locator('.row[data-key="h1"]').textContent(), /Hook · PreToolUse/);
      assert.equal(d.types.fold, 2);
      assert.deepEqual((await rowKeys(t.page)).filter(k => /^(fold:|h1)/.test(k)), ['fold:c1', 'h1', 'fold:c2']);
      assert.equal(await t.page.locator('.row[data-key="fold:c1"] .wk.open').count(), 1, 'the open fold stays open');

      // Off again: gone; the fold is one again, still open, both calls listed.
      await meta(t.page, {showHooks: false});
      await t.frame();
      assert.deepEqual(await hookText(t.page), []);
      assert.deepEqual(await t.page.$$eval('.row[data-key="fold:c1"] .wk-b [data-act="tool"]', rs => rs.map(r => r.dataset.target)), ['c1', 'c2']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: an ended turn: the Worked line counts the same tools with hook events hidden or shown`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, endedTurn());
      await t.frame();
      const label = () => t.page.locator('.row[data-key="fold:c1"] .wk-h').getAttribute('aria-label');
      const off = await label();
      assert.match(off, /Worked for 1m 02s, 2 tools/);
      assert.deepEqual(await hookText(t.page), []);
      assert.deepEqual(await rowKeys(t.page), ['top', 'u1', 'fold:c1', 'a1']);
      await meta(t.page, {showHooks: true});
      await t.frame();
      assert.equal(await label(), off);
      assert.deepEqual(await rowKeys(t.page), ['top', 'u1', 'fold:c1', 'h1', 'a1']);
      // The hook's own line and its output on demand, as before the setting.
      assert.match(await t.page.locator('.row[data-key="h1"]').textContent(), /Hook · PostToolUse/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: toggling the setting keeps the row being read in place and counts nothing as new`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, longTurns());
      let d = await t.dbg();
      const rowsOff = d.rows;
      assert.ok(!d.types.hook);
      const top = key => t.page.evaluate(k => { const r = document.querySelector(`.row[data-key="${k}"]`); return r ? r.getBoundingClientRect().top : null; }, key);
      await t.page.evaluate(() => yahuiChat.reveal('u20'));
      d = await t.dbg();
      const first = d.firstVisible;
      const y0 = await top('u20');
      assert.ok(y0 != null && y0 > 0 && y0 < 40, `u20 at the top (${y0})`);

      // On: 30 hook rows more, the row being read where it was, not reloaded, nothing new.
      await meta(t.page, {showHooks: true});
      const on = await t.dbg();
      assert.equal(on.rows, rowsOff + 30);
      assert.equal(on.types.hook, 30);
      assert.equal(on.stats.t0, d.stats.t0, 'not reloaded');
      assert.equal(on.newCount, 0);
      assert.equal(on.following, false);
      assert.equal(on.firstVisible, first);
      const y1 = await top('u20');
      assert.ok(Math.abs(y1 - y0) < 2, `reading position moved ${y1 - y0}px`);

      // Reading a hook row, then off: the answer after it takes its place.
      await t.page.evaluate(() => yahuiChat.reveal('h21'));
      await t.dbg();
      const yh = await top('h21');
      assert.ok(yh != null && yh > 0 && yh < 40, `h21 at the top (${yh})`);
      await meta(t.page, {showHooks: false});
      const off = await t.dbg();
      assert.equal(off.rows, rowsOff);
      assert.equal(off.newCount, 0);
      assert.equal(off.following, false);
      assert.equal(await top('h21'), null);
      const ya = await top('a21');
      assert.ok(Math.abs(ya - yh) < 2, `the answer after the hidden hook takes its place (${ya} vs ${yh})`);

      // A hook arriving while hidden counts as nothing new.
      await t.page.evaluate(() => yahuiChat.apply({upserts: [JSON.stringify({id: 'h99', kind: 'hook', turn_id: 'T29', event: 'Stop', name: 'x', outcome: 'passed', position: '999999', revision: '1'})]}));
      assert.equal((await t.dbg()).newCount, 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
