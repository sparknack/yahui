// node --test apple/Packages/YahuiApp/Tests/chat/redraw.test.mjs
// A row drawn again replaces only what it draws differently (chat.js `morph`), in the list and in the sub-agent
// panel:
// - a redraw that changes nothing in a row (a setting that does not show there: Copy selections as Markdown)
//   touches nothing in it: a selection from a prompt into an answer stays as it was (its start had been pulled back
//   to the prompt's start, the prompt's text drawn anew);
// - a redraw that changes a part of a row (Show message times) keeps the rest, and the selection's ends in it;
// - in the sub-agent panel, a message arriving keeps a selection in an earlier one, and a setting that shows in the
//   panel (the agent's name on its head) draws it again there too;
// - an open row of notices of one task that gets a notice more draws one line more: the earlier lines stay the
//   same elements, however many there are.
// Constructed protocol data; Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, skip, skipWebKit} from './pagekit.mjs';

const META = {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''};
const LONG = 'Lorem ipsum dolor sit amet, consectetur adipiscing elit, sed do eiusmod tempor incididunt ut labore. ';
const text = s => [{type: 'text', body: {text: s}}];

function conversation() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  const items = [
    at({id: 'u1', kind: 'user_message', blocks: text(LONG + LONG)}),
    at({id: 'c1', kind: 'tool_call', name: 'spawn_agent', tool_kind: 'agent', state: 'succeeded', call_id: 'k', locations: [], summary: 'helper',
      display: {type: 'task', task_id: 'k', description: 'helper'}}),
    at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text(LONG + '\n\n' + LONG)}),
  ];
  const turns = [{id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}];
  const live = {activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [],
    tasks: [{id: 'k', kind: 'subagent', state: 'completed', title: 'helper', launched_by: 'c1', child_conversation: 'child-1'}]};
  return {items, turns, live};
}

async function setUp(t, c) {
  await t.page.evaluate(([m, c]) => {
    yahuiChat.setMeta(m);
    yahuiChat.reset({});
    yahuiChat.apply({header: {turns: c.turns, info: {}, live: c.live, capabilities: {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))});
  }, [META, c]);
  await t.frame(); await t.frame();
}

/** Selects from the first text node with some words in `from` (offset `a`) to the one in `to` (offset `b`),
 *  remembering those text nodes; returns the selected text. */
const select = (page, from, a, to, b) => page.evaluate(([from, a, to, b]) => {
  const textIn = sel => {
    const w = document.createTreeWalker(document.querySelector(sel), NodeFilter.SHOW_TEXT);
    while (w.nextNode()) if (w.currentNode.data.trim().length > 40) return w.currentNode;
    return null;
  };
  const s = textIn(from), e = textIn(to);
  const r = document.createRange();
  r.setStart(s, a); r.setEnd(e, b);
  getSelection().removeAllRanges(); getSelection().addRange(r);
  window.__sel = {s, e};
  return String(getSelection());
}, [from, a, to, b]);

/** The selection now: its text, and its ends' offsets while they are still in the text nodes selected (else null). */
const selection = page => page.evaluate(() => {
  const s = getSelection(), r = s.rangeCount ? s.getRangeAt(0) : null;
  return {text: String(s), start: r && r.startContainer === window.__sel.s ? r.startOffset : null,
    end: r && r.endContainer === window.__sel.e ? r.endOffset : null, connected: window.__sel.s.isConnected && window.__sel.e.isConnected};
});

/** Counts what is added to or removed from the rows (a ticking clock's text aside) until `done` is called. */
const watchRows = page => page.evaluate(() => {
  window.__muts = 0;
  window.__mo = new MutationObserver(ms => {
    for (const m of ms) {
      const at = m.target.nodeType === 1 ? m.target : m.target.parentElement;
      if (at && at.closest('[data-elapsed], [data-until]')) continue;
      window.__muts += m.addedNodes.length + m.removedNodes.length + (m.type === 'characterData' ? 1 : 0);
    }
  });
  window.__mo.observe(document.getElementById('rows'), {childList: true, subtree: true, characterData: true});
});
const rowsChanged = page => page.evaluate(() => { window.__mo.disconnect(); return window.__muts; });

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: a redraw keeps a selection from a prompt into an answer: one that changes nothing in the rows touches nothing; one that changes a part keeps the rest`, opts, async () => {
    const t = await openPage({engine, width: 1000, height: 900});
    try {
      await setUp(t, conversation());
      const want = await select(t.page, '.row[data-key="u1"] .node-user', 12, '.row[data-key="a1"] p', 30);
      assert.ok(want.length > 40, 'a selection across the two rows: ' + JSON.stringify(want));
      // Copy selections as Markdown turned off: nothing in the rows changes.
      await watchRows(t.page);
      await t.page.evaluate(m => yahuiChat.setMeta(Object.assign({}, m, {copyMarkdown: false})), META);
      await t.frame(); await t.frame();
      assert.deepEqual(await selection(t.page), {text: want, start: 12, end: 30, connected: true}, 'the selection as it was');
      assert.equal(await rowsChanged(t.page), 0, 'nothing in the rows added or removed');
      // Show message times: a time under the prompt and the answer; their text stays the same nodes.
      await t.page.evaluate(() => { for (const k of ['u1', 'a1']) document.querySelector(`.row[data-key="${k}"] .transcript-node`).__probe = 1; });
      await t.page.evaluate(m => yahuiChat.setMeta(Object.assign({}, m, {copyMarkdown: false, showMessageTimes: true})), META);
      await t.frame(); await t.frame();
      const drawn = await t.page.evaluate(() => ['u1', 'a1'].map(k => {
        const row = document.querySelector(`.row[data-key="${k}"]`);
        return {times: row.querySelectorAll('.msg-t').length, same: row.querySelector('.transcript-node').__probe === 1};
      }));
      assert.deepEqual(drawn, [{times: 1, same: true}, {times: 1, same: true}], 'the times drawn, the messages kept');
      // Its ends where they were (the prompt's time, drawn between them, is in it now).
      const now = await selection(t.page);
      assert.deepEqual([now.start, now.end, now.connected], [12, 30, true], 'the selection\'s ends as they were: ' + JSON.stringify(now));
      assert.ok(now.text.startsWith(want.slice(0, 60)) && now.text.endsWith(want.slice(-40)), 'the same text at its ends: ' + JSON.stringify(now.text));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the sub-agent panel drawn again keeps a selection in a message; a setting that shows in it is drawn there`, opts, async () => {
    const t = await openPage({engine, width: 1400, height: 900});
    try {
      await setUp(t, conversation());
      await t.page.click('.wk-h');
      await t.frame();
      await t.page.click('.sa-open');
      // Its first turn's answer; then a second turn's.
      const turn = (id, n) => ({id, position: String(n * 256 - 128), revision: '1', state: 'ended', outcome: 'completed'});
      const msg = (id, n, s) => ({id, kind: 'assistant_message', phase: 'answer', final: true, turn_id: 'C' + n, position: String(n * 256), revision: '1',
        created_at: '2026-01-01T10:00:00Z', blocks: text(s)});
      await t.page.evaluate(([c, x]) => yahuiChat.child.apply({header: {turns: [c], info: {}, live: null, capabilities: {}, has_more: false},
        upserts: [JSON.stringify(x)]}), [turn('C1', 1), msg('cm', 1, LONG + '\n\n' + LONG)]);
      await t.frame();
      const want = await select(t.page, '#child .sa-rows p', 5, '#child .sa-rows p', 60);
      assert.equal(want.length, 55);
      await t.page.evaluate(([c, x]) => yahuiChat.child.apply({header: {turns: c}, upserts: [JSON.stringify(x)]}), [[turn('C1', 1), turn('C2', 2)], msg('cm2', 2, 'A later message.')]);
      await t.frame();
      assert.match(await t.page.textContent('#child .sa-rows'), /A later message\./);
      assert.deepEqual(await selection(t.page), {text: want, start: 5, end: 60, connected: true}, 'the selection as it was');
      // The agent's name, on the panel's way back: a setting the panel shows is drawn there too.
      await t.page.evaluate(m => yahuiChat.setMeta(Object.assign({}, m, {agentName: 'Codex Two'})), META);
      await t.frame();
      assert.match(await t.page.textContent('#child .sa-back'), /Codex Two/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: an open row of 40 notices of one task: each notice more draws one line, the earlier lines stay`, opts, async () => {
    const t = await openPage({engine, width: 800, height: 700, media: {reducedMotion: 'reduce'}});
    try {
      let p = 0;
      const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
      const note = i => at({id: 'n' + i, kind: 'task_notice', task_id: 'm1', state: 'waiting_background', summary: {text: 'check ' + i + ' passed'}});
      const items = [at({id: 'u1', kind: 'user_message', blocks: text('Watch the build')}),
        at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Watching it.')})];
      for (let i = 1; i <= 40; i++) items.push(note(i));
      const live = {activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [],
        tasks: [{id: 'm1', kind: 'monitor', state: 'waiting_background', title: 'Watch the build'}]};
      await setUp(t, {items, turns: [{id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}], live});
      const ROW = '#rows > .row[data-key="n1"]';
      await t.page.click(`${ROW} > .nl [data-act="ev"]`);
      await t.frame();
      for (const n of [41, 42]) {
        // Each line drawn now marked; then what the notice draws: the lines in what is added, and every element added.
        await t.page.$eval(ROW, row => {
          [...row.querySelectorAll('.nt-earlier > .nl')].forEach((l, i) => { l.__k = i + 1; });
          window.__drawn = {lines: 0, elements: 0};
          window.__mo = new MutationObserver(ms => {
            for (const m of ms) for (const x of m.addedNodes) {
              if (x.nodeType !== 1) continue;
              window.__drawn.lines += (x.matches('.nl') ? 1 : 0) + x.querySelectorAll('.nl').length;
              window.__drawn.elements += 1 + x.querySelectorAll('*').length;
            }
          });
          window.__mo.observe(row, {childList: true, subtree: true});
        });
        await t.page.evaluate(x => yahuiChat.apply({header: {}, upserts: [JSON.stringify(x)]}), note(n));
        await t.frame(); await t.frame();
        const r = await t.page.$eval(ROW, row => {
          window.__mo.disconnect();
          return {count: row.querySelector(':scope > .nl .yx-badge').textContent, kept: [...row.querySelectorAll('.nt-earlier > .nl')].map(l => l.__k || 0),
            last: row.querySelector('.nt-earlier > .nl:last-child').textContent, drawn: window.__drawn};
        });
        assert.equal(r.count, String(n), 'the count');
        assert.deepEqual(r.kept, [...Array(n - 2).keys()].map(i => i + 1).concat(0), `notice ${n}: the earlier lines the same elements, one new`);
        assert.match(r.last, new RegExp(`check ${n - 1} passed`));
        assert.equal(r.drawn.lines, 1, `notice ${n}: one line drawn (${JSON.stringify(r.drawn)})`);
        assert.ok(r.drawn.elements <= 12, `notice ${n}: a few elements drawn, not the row (${JSON.stringify(r.drawn)})`);
      }
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
