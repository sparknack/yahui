// node --test apple/Packages/YahuiApp/Tests/chat/settings.test.mjs
// The chat's settings (Settings › Chat; in the page's meta), each off by
// default:
// - showMessageTimes: the time under each message (user, answer, a work
//   message in the fold);
// - showCopyFinal: Copy after the turn's final answer and after each interim
//   answer (live, or in an open Worked), copying it as Markdown ("Copy as
//   Markdown" on hover);
// - scrollToBottomOnSend: after sending, the view goes to the bottom and
//   follows it (off: it stays where the user reads, as before);
// - keepInnerScroll: a wheel gesture that starts in a tool's output stays
//   there at its end; a new gesture after a pause moves the conversation.
// Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const BASE = {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''};
const meta = (page, extra) => page.evaluate(m => yahuiChat.setMeta(m), Object.assign({}, BASE, extra));
const text = s => [{type: 'text', body: {text: s}}];

function conversation() {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:07:00Z'}, x);
  const out = Array.from({length: 80}, (_, i) => 'output line ' + i).join('\n');
  return {
    items: [
      at({id: 'u1', kind: 'user_message', blocks: text('Build it')}),
      at({id: 'm1', kind: 'assistant_message', phase: 'commentary', blocks: text('Building.')}),
      at({id: 'c1', kind: 'tool_call', name: 'exec_command', tool_kind: 'execute', state: 'succeeded', call_id: 'k', locations: [], display: {type: 'shell', command: 'make', exit_code: 0}, output: {text: out}}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Built **it**.\n\n- one\n- two')}),
    ],
    turns: [{id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 3000}],
  };
}

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: message times and Copy after the final answer, off by default`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conversation());
      await t.frame();
      assert.equal(await t.page.locator('.msg-t').count(), 0, 'no times by default');
      assert.equal(await t.page.locator('.msg-copy').count(), 0, 'no copy button by default');
      await meta(t.page, {showMessageTimes: true, showCopyFinal: true});
      await t.frame();
      await t.page.click('.wk-h');
      await t.frame();
      const times = await t.page.$$eval('.msg-t', ts => ts.map(x => ({text: x.textContent, row: x.closest('.row').dataset.key})));
      // User, work message (in the fold), answer: date and time (not today).
      assert.equal(times.length, 3, JSON.stringify(times));
      for (const x of times) assert.match(x.text, /Jan 1, \d\d:07/);
      assert.deepEqual(await t.page.$$eval('.msg-copy', bs => bs.map(b => b.dataset.target)), ['m1', 'a1'], 'after the interim message in the fold and the final answer');
      const copy = t.page.locator('.row[data-key="a1"] .msg-copy');
      assert.equal(await copy.getAttribute('title'), 'Copy as Markdown');
      t.posted.length = 0;
      await copy.click();
      const copied = t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'copy');
      assert.deepEqual(copied, [{type: 'copy', text: 'Built **it**.\n\n- one\n- two'}], 'the Markdown as written');
      // Off again: gone (the kept answer's DOM is redrawn).
      await meta(t.page, {showMessageTimes: false, showCopyFinal: false});
      await t.frame();
      assert.equal(await t.page.locator('.msg-t, .msg-copy').count(), 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: today's messages show the time alone, older ones the date too; redrawn when the date changes`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      // The page's clock: today 23:58 local.
      const now = new Date(); now.setHours(23, 58, 0, 0);
      await t.page.clock.setFixedTime(now);   // the date only: timers and frames stay real
      const at = (id, d, pos) => ({id, kind: 'user_message', turn_id: 'T' + id, position: String(pos), revision: '1', created_at: d.toISOString(), blocks: text(id)});
      const yesterday = new Date(now.getTime() - 24 * 3600e3);
      await load(t.page, {items: [at('old', yesterday, 256), at('new', new Date(now.getTime() - 60e3), 512)],
        turns: [{id: 'Told', position: '128', revision: '1', state: 'ended', outcome: 'completed'}, {id: 'Tnew', position: '384', revision: '1', state: 'ended', outcome: 'completed'}]});
      await meta(t.page, {showMessageTimes: true});
      await t.page.waitForFunction(() => document.querySelectorAll('.msg-t').length === 2);
      const labels = () => t.page.$$eval('.msg-t', ts => ts.map(x => x.textContent));
      let l = await labels();
      assert.equal(l[1], '23:57', 'today: the time alone ' + JSON.stringify(l));
      assert.match(l[0], /^[A-Z][a-z]{2} \d{1,2}, 23:58$/, 'yesterday: with the date');
      // Past midnight: the same message is yesterday's now.
      await t.page.clock.setFixedTime(new Date(now.getTime() + 3 * 60e3));
      await t.page.waitForTimeout(1500);   // the page's interval runs on real time (registered before the clock)
      await t.frame();
      l = await labels();
      assert.match(l[1], /^[A-Z][a-z]{2} \d{1,2}, 23:57$/, `after midnight: ${l[1]}`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: scroll to the bottom after sending only when set`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, longConversation(30));
      await t.page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: true}));
      await t.frame();
      const sendFrom = async () => {
        await t.page.evaluate(() => yahuiChat.reveal('p5'));
        for (let i = 0; i < 3; i++) await t.frame();
        await t.page.fill('#composer-input', 'hello');
        await t.page.click('#composer-send');
        for (let i = 0; i < 3; i++) await t.frame();
        await t.page.evaluate(() => yahuiChat.sendResult({receipt: 'delivered'}));
        return t.dbg();
      };
      let d = await sendFrom();
      assert.equal(d.following, false, 'off (default): stays where the user reads');
      await meta(t.page, {scrollToBottomOnSend: true});
      d = await sendFrom();
      assert.equal(d.following, true);
      assert.ok(d.scrollHeight - d.scrollTop - d.clientHeight < 2, 'at the bottom');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: scrolling a tool's output stays there at its end; a new gesture moves the conversation`, {skip: sk}, async () => {
    const t = await openPage({engine, height: 600});
    try {
      const c = conversation();
      // More turns below, so the conversation can scroll on.
      const more = longConversation(8);
      await load(t.page, {items: [...c.items, ...more.items.map(i => Object.assign({}, i, {id: 'x' + i.id, turn_id: 'x' + i.turn_id, position: String(100000 + Number(i.position))}))],
        turns: [...c.turns, ...more.turns.map(x => Object.assign({}, x, {id: 'x' + x.id, position: String(100000 + Number(x.position))}))]});
      await t.frame();
      await t.page.evaluate(() => yahuiChat.reveal('u1'));
      for (let i = 0; i < 3; i++) await t.frame();
      await t.page.click('.row[data-key="fold:m1"] .wk-h');
      await t.frame();
      await t.page.click('.wk-r[data-target="c1"]');
      await t.frame();
      await t.page.evaluate(() => { const r = document.querySelector('.yx-tterm pre'); r.scrollIntoView({block: 'center'}); });
      await t.frame();
      // The output opened with a slide that reveals it (a clip on its row). Chromium hit-tests the row with an
      // earlier clip than the one drawn until the row is painted again, so the wheel would pass to the
      // conversation: the gesture comes once no row slides.
      await t.page.waitForFunction(() => ![...document.querySelectorAll('#rows > .row')].some(r => r.getAnimations().length), null, {timeout: 5000});
      const state = () => t.page.evaluate(() => {
        const pre = document.querySelector('.yx-tterm pre'), sc = document.getElementById('scroller');
        // The output's row may be out of the DOM once the conversation moved far (virtual list).
        if (!pre) return {pre: null, preEnd: null, main: sc.scrollTop};
        return {pre: pre.scrollTop, preEnd: pre.scrollTop + pre.clientHeight >= pre.scrollHeight - 1, main: sc.scrollTop};
      });
      const box = await t.page.locator('.yx-tterm pre').boundingBox();
      await t.page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
      const gesture = async n => { for (let i = 0; i < n; i++) { await t.page.mouse.wheel(0, 60); await t.page.waitForTimeout(30); } };
      // On: one gesture longer than the output.
      await meta(t.page, {keepInnerScroll: true});
      let s0 = await state();
      await gesture(40);
      await t.frame();
      let s1 = await state();
      assert.ok(s1.preEnd, 'the output scrolled to its end');
      assert.ok(Math.abs(s1.main - s0.main) <= 1, `the conversation stayed (${s1.main - s0.main}px)`);
      // A pause, then scroll again: the conversation moves.
      await t.page.waitForTimeout(400);
      await gesture(4);
      await t.frame();
      const s2 = await state();
      assert.ok(s2.main > s1.main + 20, `a new gesture moves the conversation (${s2.main - s1.main}px)`);
      // Off (the default): the same long gesture passes on to the conversation at the output's end.
      await meta(t.page, {keepInnerScroll: false});
      await t.page.evaluate(() => yahuiChat.reveal('u1'));
      for (let i = 0; i < 3; i++) await t.frame();
      await t.page.evaluate(() => { document.querySelector('.yx-tterm pre').scrollTop = 0; document.querySelector('.yx-tterm pre').scrollIntoView({block: 'center'}); });
      await t.page.waitForTimeout(400);
      const b2 = await t.page.locator('.yx-tterm pre').boundingBox();
      await t.page.mouse.move(b2.x + b2.width / 2, b2.y + b2.height / 2);
      s0 = await state();
      await gesture(40);
      await t.frame();
      s1 = await state();
      assert.ok(s1.main > s0.main + 20, `off: the conversation moves on (${s1.main - s0.main}px)`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}

// The same with a finger (on the phone the scroll passed on). A real touch scroll in
// Chromium (CDP touch events); desktop WebKit has no touch scrolling, the iPhone is checked on the
// device. A drag down a fresh output (at its top) to past its end stays in it; lifted, then dragged
// again at its end: the conversation moves.
test('chromium touch: a drag in a tool output stays there at its end; a new drag at its end moves the conversation', {skip}, async () => {
  const t = await openPage({engine: 'chromium', width: 700, height: 600, touch: true});
  try {
    const c = conversation();
    // An output a finger can scroll through within the screen (about 340px for 150 shown).
    c.items.find(i => i.id === 'c1').output = {text: Array.from({length: 20}, (_, i) => 'output line ' + i).join('\n')};
    const more = longConversation(8);
    await load(t.page, {items: [...c.items, ...more.items.map(i => Object.assign({}, i, {id: 'x' + i.id, turn_id: 'x' + i.turn_id, position: String(100000 + Number(i.position))}))],
      turns: [...c.turns, ...more.turns.map(x => Object.assign({}, x, {id: 'x' + x.id, position: String(100000 + Number(x.position))}))]});
    await t.frame();
    await meta(t.page, {keepInnerScroll: true});
    await t.page.evaluate(() => yahuiChat.reveal('u1'));
    for (let i = 0; i < 3; i++) await t.frame();
    await t.page.click('.row[data-key="fold:m1"] .wk-h');
    await t.frame();
    await t.page.click('.wk-r[data-target="c1"]');
    await t.frame();
    await t.page.evaluate(() => document.querySelector('.yx-tterm pre').scrollIntoView({block: 'center'}));
    await t.page.waitForTimeout(300);
    const state = () => t.page.evaluate(() => { const pre = document.querySelector('.yx-tterm pre'), sc = document.getElementById('scroller');
      return {preEnd: !!pre && pre.scrollTop + pre.clientHeight >= pre.scrollHeight - 1, main: sc.scrollTop}; });
    const box = await t.page.locator('.yx-tterm pre').boundingBox();
    const cdp = await t.page.context().newCDPSession(t.page);
    const drag = async distance => {
      let y = box.y + box.height - 10;
      const x = box.x + box.width / 2;
      await cdp.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x, y}]});
      for (let i = 0; i < 40; i++) { y -= distance / 40; await cdp.send('Input.dispatchTouchEvent', {type: 'touchMove', touchPoints: [{x, y}]}); await t.frame(); }
      await cdp.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
      await t.page.waitForTimeout(500);
    };
    const s0 = await state();
    await drag(380);   // more than the output holds
    const s1 = await state();
    assert.ok(s1.preEnd, 'the output scrolled to its end');
    assert.ok(Math.abs(s1.main - s0.main) <= 1, `the conversation stayed (${s1.main - s0.main}px)`);
    await drag(200);
    const s2 = await state();
    assert.ok(s2.main > s1.main + 20, `a new drag at its end moves the conversation (${s2.main - s1.main}px)`);
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});

// The footer under a message (time, Copy after the final answer) shows on hover or keyboard focus,
// keeps its height when hidden (nothing shifts), and is always shown in the phone layout.
test('chromium: a message footer shows on hover and focus, keeps its height, always shown on the phone', {skip}, async () => {
  for (const phone of [false, true]) {
    const t = await openPage(phone ? {width: 390, height: 800, touch: true} : {width: 900, height: 800});
    try {
      if (phone) {
        await t.page.evaluate(() => new Promise(r => {
          document.documentElement.dataset.input = 'touch';
          r();
        }));
      }
      await load(t.page, conversation());
      await meta(t.page, {showMessageTimes: true, showCopyFinal: true});
      await t.frame();
      const foot = () => t.page.evaluate(() => {
        const f = document.querySelector('.msg-copy').closest('.msg-f');
        return {op: +getComputedStyle(f).opacity, h: f.getBoundingClientRect().height, row: f.closest('.row').getBoundingClientRect().height};
      });
      if (phone) {
        assert.equal((await foot()).op, 1, 'the phone: always shown');
        continue;
      }
      await t.page.mouse.move(2, 2);
      await t.page.waitForTimeout(250);
      const off = await foot();
      assert.equal(off.op, 0, 'hidden without the pointer');
      assert.ok(off.h > 0, 'but it keeps its height');
      await t.page.hover('.row:has(.msg-copy) .ans');
      await t.page.waitForTimeout(250);
      const on = await foot();
      assert.equal(on.op, 1, 'shown on hover');
      assert.equal(on.row, off.row, 'no layout shift');
      await t.page.mouse.move(2, 2);
      await t.page.focus('.msg-copy');
      await t.page.waitForTimeout(250);
      assert.equal((await foot()).op, 1, 'shown while the keyboard is in it');
      await t.page.evaluate(() => { document.activeElement.blur(); document.querySelector('.msg-copy').classList.add('done'); });
      await t.page.waitForTimeout(250);
      assert.equal((await foot()).op, 1, 'shown while Copy shows its check');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  }
});

// dimCompacted (Settings › Chat › Grey out compacted messages; on by default, the look before the
// setting): what came before the last compaction is drawn lighter; off, in the same colour as the rest.
// The page had no such setting: those messages were always greyed.
for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: compacted messages greyed by default, as the rest with dimCompacted off`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      let p = 0;
      const at = (turn, x) => Object.assign({position: String(++p * 256), revision: '1', turn_id: turn, created_at: '2026-01-01T10:07:00Z'}, x);
      const items = [
        at('T1', {id: 'u1', kind: 'user_message', blocks: text('Before')}),
        at('T1', {id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Answer before')}),
        at('T2', {id: 'k1', kind: 'compaction', state: 'completed'}),
        at('T2', {id: 'u2', kind: 'user_message', blocks: text('After')}),
        at('T2', {id: 'a2', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Answer after')}),
      ];
      const turns = [{id: 'T1', position: '128', revision: '1', state: 'ended', outcome: 'completed'}, {id: 'T2', position: '640', revision: '1', state: 'ended', outcome: 'completed'}];
      await load(t.page, {items, turns});
      await t.frame();
      const look = () => t.page.evaluate(() => {
        const op = s => { const r = [...document.querySelectorAll('#rows .row')].find(x => x.textContent.includes(s)); return r ? getComputedStyle(r).opacity : null; };
        return {before: op('Answer before'), after: op('Answer after')};
      });
      const dim = await look();
      assert.equal(dim.after, '1', JSON.stringify(dim));
      assert.ok(Number(dim.before) < 1, `greyed by default ${JSON.stringify(dim)}`);
      await meta(t.page, {dimCompacted: false});
      await t.frame();
      assert.deepEqual(await look(), {before: '1', after: '1'}, 'off: as the rest');
      await meta(t.page, {dimCompacted: true});
      await t.frame();
      assert.deepEqual(await look(), dim, 'on again: greyed');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
