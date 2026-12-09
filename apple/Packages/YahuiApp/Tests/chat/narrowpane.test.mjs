// node --test apple/Packages/YahuiApp/Tests/chat/narrowpane.test.mjs
// A narrow pane (320 px, the window's minimum with two panes):
// - the empty composer: its placeholder is whole on one line, before the
//   controls when it fits there, else the controls go to a row of their own;
//   the text row is the box's (a click there focuses it), not the controls'. A short
//   placeholder in a wide pane keeps the controls on its line;
// - a request card's long option wraps inside the card;
// - a collapsed fold whose call waits for a request: the request's words and
//   the diff counts apart.
// Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
const info = {settings: [{category: 'model', value: 'Model-Y'}, {category: 'effort', value: 'high'}], context: {used_tokens: 157000, window_tokens: 272000},
  rate_limits: [{window: '300m', used_percent: 37, resets_at: '2030-01-01T16:00:00Z', observed_at: '2030-01-01T10:00:00Z'}]};
const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};
const ASKING = {mode: 'send', canSend: false, sendReason: 'request_pending', canStop: false, stopReason: 'not_working'};
const ago = s => new Date(Date.now() - s * 1000).toISOString();
const LONG = "Yes, and don't ask again for commands that start with `python -m pip install`";

/** A running turn whose call waits for a permission request: a command, or an edit with +4 −0. */
function waiting(kind) {
  const call = kind === 'edit'
    ? {name: 'apply_patch', tool_kind: 'edit', display: {type: 'diff', files: [{path: '/Users/example/demo/out.csv', op: 'add', added: 4, removed: 0, diff: {text: '@@ -0,0 +1,4 @@\n+a\n+b\n+c\n+d\n'}}]}}
    : {name: 'exec_command', tool_kind: 'execute', display: {type: 'shell', command: 'python -m pip install tablefmt==2.0'}};
  const items = [
    {id: 'u1', kind: 'user_message', turn_id: 'T1', position: '256', revision: '1', created_at: ago(7), blocks: text('Use the stdlib instead')},
    Object.assign({id: 'c1', kind: 'tool_call', turn_id: 'T1', position: '512', revision: '1', state: 'running', call_id: 'c1', locations: []}, call),
  ];
  const request = {id: 'rq1', kind: 'permission', title: 'Would you like to run the following command?', tool_call: 'c1',
    subject: kind === 'edit' ? {paths: ['/Users/example/demo/out.csv']} : {command: 'python -m pip install tablefmt==2.0'},
    options: [{id: 'o1', label: 'Yes, proceed', kind: 'allow_once'}, {id: 'o2', label: LONG, kind: 'allow_always'},
      {id: 'o3', label: 'No, and tell Codex what to do differently', kind: 'reject_once'}]};
  return {items, turns: [{id: 'T1', position: '256', revision: '1', state: 'running', started_at: ago(7)}], info,
    live: {activity: {state: 'working', since: ago(7)}, requests: [request], queue: [], schedules: [], settings: [], tasks: []},
    capabilities: {available: ['request.answer', 'setting.set'], unavailable: {'prompt.submit': 'request_pending'}}};
}

/** The empty composer: the placeholder's one-line width, the room the text has, where the controls are. */
const composerFacts = page => page.evaluate(() => {
  const ta = document.getElementById('composer-input'), box = ta.closest('#composer'), cs = getComputedStyle(ta);
  const probe = document.createElement('span');
  probe.style.cssText = `position:absolute;visibility:hidden;white-space:pre;font:${cs.font};letter-spacing:${cs.letterSpacing}`;
  probe.textContent = ta.placeholder;
  document.body.appendChild(probe);
  const need = probe.getBoundingClientRect().width;
  probe.remove();
  const r = ta.getBoundingClientRect(), k = box.querySelector('.mc-ctl').getBoundingClientRect();
  const left = r.left + ta.clientLeft + parseFloat(cs.paddingLeft);
  const room = ta.clientWidth - parseFloat(cs.paddingLeft) - parseFloat(cs.paddingRight);
  const lh = parseFloat(cs.lineHeight);
  return {placeholder: ta.placeholder, need, room, below: box.classList.contains('below'), boxH: box.getBoundingClientRect().height,
    // The first text row's middle, a little in from the text's start: where a click to type goes.
    click: {x: left + 8, y: r.top + parseFloat(cs.paddingTop) + lh / 2},
    textRowOverlapsControls: k.top < r.top + parseFloat(cs.paddingTop) + lh && k.left < left + need};
});

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: 320 px, empty composer: the placeholder whole on one line, the controls clear of it, a click focuses the box`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 320, height: 600});
    try {
      await load(t.page, {items: [], turns: [], info, capabilities: {available: ['prompt.submit', 'setting.set'], unavailable: {}}});
      for (const [state, data, comp] of [['idle', null, SEND], ['asking', waiting('shell'), ASKING]]) {
        if (data) await load(t.page, data);
        await t.page.evaluate(c => yahuiChat.setComposer(c), comp);
        await t.frame(); await t.frame();
        const f = await composerFacts(t.page);
        assert.ok(f.need <= f.room + 0.5, `${state}: "${f.placeholder}" (${f.need.toFixed(1)} px) fits the text's ${f.room.toFixed(1)} px: ${JSON.stringify(f)}`);
        assert.ok(!f.textRowOverlapsControls, `${state}: the controls are not on the placeholder: ${JSON.stringify(f)}`);
        assert.equal(await t.page.evaluate(p => { const e = document.elementFromPoint(p.x, p.y); return e && e.id; }, f.click), 'composer-input', `${state}: the text row is the box's`);
        if (comp === SEND) {
          // (While a request waits the box is off: nothing to focus.)
          await t.page.evaluate(() => document.activeElement && document.activeElement.blur());
          await t.page.mouse.click(f.click.x, f.click.y);
          assert.equal(await t.page.evaluate(() => document.activeElement && document.activeElement.id), 'composer-input', `${state}: a click focuses the box`);
        }
      }
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a wide pane: a short placeholder keeps the controls on its line`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 800, height: 600});
    try {
      await load(t.page, {items: [], turns: [], info, capabilities: {available: ['prompt.submit', 'setting.set'], unavailable: {}}});
      await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
      await t.frame(); await t.frame();
      const f = await composerFacts(t.page);
      assert.equal(f.below, false, JSON.stringify(f));
      assert.ok(!f.textRowOverlapsControls, JSON.stringify(f));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: 320 px: a request card's long option wraps inside the card`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 320, height: 700});
    try {
      await load(t.page, waiting('shell'));
      await t.frame();
      const m = await t.page.evaluate(() => {
        const card = document.querySelector('#dock-activity .yx-card.req'), c = card.getBoundingClientRect(), cs = getComputedStyle(card);
        const inner = c.right - parseFloat(cs.borderRightWidth) - parseFloat(cs.paddingRight);
        return [...card.querySelectorAll('[data-act="answer"]')].map(b => ({opt: b.dataset.opt, over: b.getBoundingClientRect().right - inner,
          clipped: b.scrollWidth - b.clientWidth, h: b.getBoundingClientRect().height}));
      });
      assert.equal(m.length, 3);
      for (const b of m) {
        assert.ok(b.over <= 0.5, `option ${b.opt} ends inside the card: ${JSON.stringify(m)}`);
        assert.ok(b.clipped <= 1, `option ${b.opt} shows its whole label: ${JSON.stringify(m)}`);
      }
      assert.ok(m.find(b => b.opt === 'o2').h > m.find(b => b.opt === 'o1').h, 'the long label takes more than one line');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a collapsed fold waiting for a request: "Needs approval" and the diff counts apart`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 320, height: 700});
    try {
      await load(t.page, waiting('edit'));
      await t.frame();
      const m = await t.page.evaluate(() => {
        const h = document.querySelector('.wk-h'), w = h.querySelector('.meta .end'), add = h.querySelector('.meta .yx-add');
        return {text: h.querySelector('.meta').textContent, gap: add.getBoundingClientRect().left - w.getBoundingClientRect().right};
      });
      assert.match(m.text, /^Needs approval\+4 −0$/, JSON.stringify(m));
      assert.ok(m.gap >= 4, `a gap between the words and the counts: ${JSON.stringify(m)}`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
