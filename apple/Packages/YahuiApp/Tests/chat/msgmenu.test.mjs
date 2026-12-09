// node --test apple/Packages/YahuiApp/Tests/chat/msgmenu.test.mjs
// A message's context menu (native) gets Copy for the whole message: the page tells
// the host which message the menu opens on before it opens (`contextMessage`: id, role, the text to
// copy, whether a selection lies in it); an agent's message as its Markdown, a user's as its text.
// The phone: a long press does the same; a moving finger does not. The item's created_at goes with it
// (`createdAt`): the host's first, disabled row with the message's time; none without one.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
function conversation() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  return {
    items: [
      at({id: 'u1', kind: 'user_message', blocks: text('Please **build** it')}),
      // No timestamp: no time row (the host gets no createdAt).
      at({id: 'm1', kind: 'assistant_message', phase: 'commentary', blocks: text('Building now.'), created_at: undefined}),
      at({id: 'c1', kind: 'tool_call', name: 'exec_command', tool_kind: 'execute', state: 'succeeded', call_id: 'k', locations: [], display: {type: 'shell', command: 'make', exit_code: 0}}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Built **it**.\n\n- one\n- two')}),
    ],
    turns: [{id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}],
  };
}
const ctxMsgs = t => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'contextMessage');

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: right click on a message tells the host what Copy copies; long press too`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 900, height: 900});
    try {
      await load(t.page, conversation());
      await t.frame();
      await t.page.click('.wk-h');
      await t.frame();
      t.posted.length = 0;
      await t.page.click('.row[data-key="a1"] li >> nth=0', {button: 'right'});
      await t.page.click('.node-user', {button: 'right'});
      await t.page.click('.wmsg', {button: 'right'});
      await t.page.click('.wk-h', {button: 'right'});
      assert.deepEqual(ctxMsgs(t).map(({type, ...m}) => m), [
        {id: 'a1', role: 'agent', text: 'Built **it**.\n\n- one\n- two', selection: false, how: 'contextmenu', createdAt: '2026-01-01T10:00:00Z'},
        {id: 'u1', role: 'user', text: 'Please **build** it', selection: false, how: 'contextmenu', createdAt: '2026-01-01T10:00:00Z'},
        {id: 'm1', role: 'agent', text: 'Building now.', selection: false, how: 'contextmenu'},
        {id: null, how: 'contextmenu'},
      ]);
      // No word is left selected by the right clicks (macOS WebKit selects the one under the pointer).
      assert.equal(await t.page.evaluate(() => getSelection().toString()), '');
      // A selection inside the message: said, so the system's Copy stays first.
      t.posted.length = 0;
      await t.page.evaluate(() => { const p = document.querySelector('.row[data-key="a1"] p'); const r = document.createRange(); r.selectNodeContents(p); getSelection().removeAllRanges(); getSelection().addRange(r); });
      // The event itself (a test's right button press moves the selection in WebKit; a real one keeps it).
      await t.page.dispatchEvent('.row[data-key="a1"] p', 'contextmenu', {button: 2});
      assert.equal(ctxMsgs(t).at(-1).selection, true);
      await t.page.evaluate(() => getSelection().removeAllRanges());
      // A long press (held still): the same; a finger that moves: nothing.
      t.posted.length = 0;
      const press = (sel, move) => t.page.evaluate(async ([sel, move]) => {
        const el = document.querySelector(sel);
        const ev = (type, y) => { const e = new Event(type, {bubbles: true}); Object.defineProperty(e, 'touches', {value: type === 'touchend' ? [] : [{clientX: 100, clientY: y}]}); el.dispatchEvent(e); };
        ev('touchstart', 100);
        if (move) ev('touchmove', 140);
        await new Promise(r => setTimeout(r, 600));
        ev('touchend', 140);
      }, [sel, move]);
      await press('.row[data-key="a1"] p', false);
      await press('.node-user', true);
      assert.deepEqual(ctxMsgs(t).map(m => [m.id, m.how, m.createdAt]), [['a1', 'longpress', '2026-01-01T10:00:00Z']]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // The Mac's contextual click, in any engine: the press, then the engine selects the word under the
  // pointer, then the menu event. The rule: no selection in the message before the press:
  // the word is let go and Copy is the whole message; a selection in it: kept as it was.
  test(`${engine}: a right click on a message lets go of the word the Mac selects under it; a selection made before stays`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine, width: 900, height: 900});
    try {
      await load(t.page, conversation());
      await t.frame();
      await t.page.click('.wk-h');
      await t.frame();
      const macRightClick = (sel, {before = null, ctrl = false} = {}) => t.page.evaluate(([sel, before, ctrl]) => {
        const s = getSelection();
        s.removeAllRanges();
        if (before) { const r = document.createRange(); r.selectNodeContents(document.querySelector(before)); s.addRange(r); }
        const el = document.querySelector(sel);
        el.dispatchEvent(new MouseEvent('mousedown', {bubbles: true, cancelable: true, button: ctrl ? 0 : 2, ctrlKey: ctrl}));
        // What WebKit does on the Mac: the first word under the pointer becomes the selection.
        const tn = document.createTreeWalker(el, NodeFilter.SHOW_TEXT).nextNode();
        const w = document.createRange(); w.setStart(tn, 0); w.setEnd(tn, Math.min(tn.length, 4));
        s.removeAllRanges(); s.addRange(w);
        el.dispatchEvent(new MouseEvent('contextmenu', {bubbles: true, cancelable: true, button: 2, ctrlKey: ctrl}));
        return s.toString();
      }, [sel, before, ctrl]);
      t.posted.length = 0;
      const left = [];
      left.push(await macRightClick('.node-user'));
      left.push(await macRightClick('.row[data-key="a1"] li', {ctrl: true}));
      left.push(await macRightClick('.wmsg'));
      assert.deepEqual(left, ['', '', ''], 'the word under the pointer is let go');
      assert.deepEqual(ctxMsgs(t).map(m => [m.id, m.selection]), [['u1', false], ['a1', false], ['m1', false]]);
      // A selection in the message before the press: kept (put back where the press moved it), said.
      t.posted.length = 0;
      const userText = await t.page.evaluate(() => { const r = document.createRange(); r.selectNodeContents(document.querySelector('.node-user')); return r.toString(); });
      assert.equal((await macRightClick('.node-user', {before: '.node-user'})).trim(), userText.trim());
      const p = await t.page.evaluate(() => document.querySelector('.row[data-key="a1"] p').textContent);
      assert.equal((await macRightClick('.row[data-key="a1"] li', {before: '.row[data-key="a1"] p'})).trim(), p.trim());
      assert.deepEqual(ctxMsgs(t).map(m => [m.id, m.selection]), [['u1', true], ['a1', true]]);
      // A selection in another message does not count for this one.
      t.posted.length = 0;
      assert.equal(await macRightClick('.node-user', {before: '.row[data-key="a1"] p'}), '');
      assert.deepEqual(ctxMsgs(t).map(m => [m.id, m.selection]), [['u1', false]]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
