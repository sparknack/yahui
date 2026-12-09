// node --test apple/Packages/YahuiApp/Tests/chat/interimalign.test.mjs
// An interim answer (a progress note) while its turn runs starts at the final answer's left
// edge; once the turn ends it folds into Worked and, opened, keeps the fold's indent. In both
// places it has Copy (Copy as Markdown) when Settings › Chat › Show Copy button is on, none when
// it is off; Copy copies that interim answer. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const BASE = {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''};
const meta = (page, extra) => page.evaluate(m => yahuiChat.setMeta(m), Object.assign({}, BASE, extra));
const text = s => [{type: 'text', body: {text: s}}];
const NOTE = 'Building now, then the tests.';

function conversation(state) {
  let p = 0;
  const at = (turn, x) => Object.assign({position: String(++p * 256), revision: '1', turn_id: turn, created_at: '2026-01-01T10:00:00Z'}, x);
  const items = [
    at('T0', {id: 'u0', kind: 'user_message', blocks: text('Earlier')}),
    at('T0', {id: 'a0', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('An earlier final answer.')}),
    at('T1', {id: 'u1', kind: 'user_message', blocks: text('Build it')}),
    at('T1', {id: 'm1', kind: 'assistant_message', phase: 'commentary', blocks: text(NOTE)}),
    at('T1', {id: 'c1', kind: 'tool_call', name: 'exec_command', tool_kind: 'execute', state: state === 'running' ? 'running' : 'succeeded',
      call_id: 'k', locations: [], display: {type: 'shell', command: 'make'}}),
  ];
  if (state === 'ended') items.push(at('T1', {id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Built.')}));
  return {
    items,
    turns: [{id: 'T0', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000},
      {id: 'T1', position: '600', revision: '1', state, outcome: state === 'ended' ? 'completed' : null, duration_ms: state === 'ended' ? 2000 : null}],
  };
}

/** The left edge of a message's text (its first block). */
const textLeft = (page, sel) => page.locator(sel + ' [data-assistant-block]').first().evaluate(e => e.getBoundingClientRect().left);
const copies = page => page.locator('.msg-copy').evaluateAll(bs => bs.map(b => b.dataset.target));
const copied = t => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'copy');

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: a running turn's interim answer starts at the final answer's left edge; in an open Worked, indented`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900, height: 900});
    try {
      await load(t.page, conversation('running'));
      await t.frame();
      const final = await textLeft(t.page, '.row[data-key="a0"] .ans');
      const live = await textLeft(t.page, '.row[data-key="m1"] .ans');
      assert.ok(Math.abs(live - final) < 0.5, `live interim ${live} = final ${final}`);
      // The turn ends: it folds into Worked; opened, it keeps the fold's indent.
      await load(t.page, conversation('ended'));
      await t.frame();
      await t.page.click('.wk-h');
      await t.frame();
      // The fold's indent: its body's inset plus the 19px of its items, so the message starts where
      // the fold's tool rows show their kind icon (and Thinking its text).
      const folded = await textLeft(t.page, '.wk-b .ans.wmsg[data-item="m1"]');
      const final1 = await textLeft(t.page, '.row[data-key="a1"] .ans');
      const icon = await t.page.locator('.wk-b .wk-r[data-target="c1"] .ki').evaluate(e => e.getBoundingClientRect().left);
      assert.ok(folded > final1 + 0.5, `folded ${folded} is indented from the final answer ${final1}`);
      assert.ok(Math.abs(folded - icon) < 0.5, `folded ${folded} starts at the tool row's kind icon ${icon}`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: an interim answer's Copy follows the setting, live and in an open Worked, and copies that answer`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 900, height: 900});
    try {
      // Live, the setting off: no Copy anywhere.
      await load(t.page, conversation('running'));
      await meta(t.page, {showCopyFinal: false});
      await t.frame();
      assert.deepEqual(await copies(t.page), [], 'off: no Copy');
      // On: Copy under the interim answer (and the earlier final answer); it copies the interim one.
      await meta(t.page, {showCopyFinal: true});
      await t.frame();
      assert.deepEqual(await copies(t.page), ['a0', 'm1']);
      const live = t.page.locator('.row[data-key="m1"] .msg-copy');
      assert.equal(await live.getAttribute('title'), 'Copy as Markdown');
      t.posted.length = 0;
      await live.click();
      assert.deepEqual(copied(t), [{type: 'copy', text: NOTE}]);
      // Ended, in an open Worked: the same, under the folded interim answer, lined up with it.
      await load(t.page, conversation('ended'));
      await t.frame();
      await t.page.click('.wk-h');
      await t.frame();
      assert.deepEqual(await copies(t.page), ['a0', 'm1', 'a1']);
      const inFold = t.page.locator('.wk-b .msg-copy[data-target="m1"]');
      const left = await inFold.evaluate(b => b.closest('.msg-f').getBoundingClientRect().left + parseFloat(getComputedStyle(b.closest('.msg-f')).paddingLeft));
      assert.ok(Math.abs(left - await textLeft(t.page, '.wk-b .ans.wmsg[data-item="m1"]')) < 0.5, 'its footer under the folded message');
      t.posted.length = 0;
      await inFold.click();
      assert.deepEqual(copied(t), [{type: 'copy', text: NOTE}]);
      // Off again: gone in the fold too.
      await meta(t.page, {showCopyFinal: false});
      await t.frame();
      assert.deepEqual(await copies(t.page), []);
      assert.equal(await t.page.locator('.wk-b .ans.wmsg[data-item="m1"]').count(), 1, 'the fold stays open');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
