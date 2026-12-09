// node --test apple/Packages/YahuiApp/Tests/chat/bounce.test.mjs
// iOS rubber band (on a real iPhone the chat shook at the very bottom and the very
// top). While the view is past its ends (scrollTop below 0 or beyond the bottom: iOS reports these
// while it bounces) the page writes no scroll position and changes no height; with a finger down
// (or its momentum running) it does not move the view either, also while output streams in; once
// it settles it follows the bottom (or loads the earlier page) as before.
// Browsers clamp scrollTop, so the bounce is simulated: the scroller's scrollTop reports the bounce
// values and records every write the page makes. Not reproduced here: the real iOS bounce and
// momentum timing (only a real device has them).
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

async function setUp(engine, extra) {
  const t = await openPage({engine, touch: engine === 'chromium'});
  const c = longConversation(20);
  await load(t.page, Object.assign(c, extra));
  await t.frame(); await t.frame();
  await t.page.evaluate(() => {
    const sc = document.getElementById('scroller');
    const d = Object.getOwnPropertyDescriptor(Element.prototype, 'scrollTop');
    window.__fake = null; window.__writes = [];
    Object.defineProperty(sc, 'scrollTop', {configurable: true,
      get() { return window.__fake != null ? window.__fake : d.get.call(this); },
      set(v) { window.__writes.push(v); d.set.call(this, v); }});
  });
  return t;
}
const state = page => page.evaluate(() => {
  const sc = document.getElementById('scroller');
  return {writes: window.__writes.slice(), h: sc.scrollHeight, rows: [...document.querySelectorAll('#rows > .row')].map(r => r.dataset.key).join(' '),
    top: document.getElementById('top-spacer').style.height, bottom: document.getElementById('bottom-spacer').style.height};
});
const touch = (page, type) => page.evaluate(type => document.dispatchEvent(new Event(type, {bubbles: true})), type);
const bounceTo = (page, v) => page.evaluate(v => { window.__fake = v; document.getElementById('scroller').dispatchEvent(new Event('scroll')); }, v);
const grow = (page, n) => page.evaluate(n => {
  const text = s => [{type: 'text', body: {text: s}}];
  yahuiChat.apply({header: {turns: [{id: 'G' + n, position: String(1e7 + n * 1024), revision: '1', state: 'running'}]},
    upserts: [JSON.stringify({id: 'g' + n, kind: 'assistant_message', turn_id: 'G' + n, phase: 'answer', streaming: true, position: String(1e7 + n * 1024 + 256), revision: '1', blocks: text('More '.repeat(60 * (n + 1)))})]});
}, n);

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: bouncing past the bottom, output streaming: drawn, but no scroll writes; settled: at the bottom again`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      const max = await t.page.evaluate(() => { const sc = document.getElementById('scroller'); return sc.scrollHeight - sc.clientHeight; });
      await touch(t.page, 'touchstart');
      const before = await state(t.page);
      for (const v of [max + 12, max + 30, max + 48, max + 30]) {
        await bounceTo(t.page, v);
        await grow(t.page, 1);   // streaming while bouncing
        await t.frame();
      }
      await touch(t.page, 'touchend');
      // The rubber band returns to the end of the content as it is now (it grew meanwhile).
      const max2 = await t.page.evaluate(() => { const sc = document.getElementById('scroller'); return sc.scrollHeight - sc.clientHeight; });
      for (const v of [max2 + 20, max2 + 8, max2 + 2]) { await bounceTo(t.page, v); await t.frame(); }
      const during = await state(t.page);
      assert.deepEqual(during.writes, [], 'no scroll writes while the hand holds the view');
      assert.match(during.rows, /\bg1\b/, 'the streamed output is drawn meanwhile (drawing never waits): ' + during.rows);
      void before;
      // Settled (the bounce ends where the view was, no scroll event): the view follows the bottom again.
      await t.page.evaluate(() => { window.__fake = null; });
      // The hold ends 200 ms after the last hand event and one timer renders then; under a loaded runner
      // the timer can be late (a full two-engine run failed once at 400 ms), so the wait is generous.
      await t.page.waitForTimeout(900);
      await t.frame(); await t.frame();
      const d = await t.dbg();
      assert.equal(d.following, true);
      assert.ok(d.scrollHeight > before.h, 'the streamed output arrived');
      assert.ok(d.scrollHeight - d.scrollTop - d.clientHeight < 2, 'at the bottom');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: bouncing past the top: no scroll writes, no earlier page loaded, no height change until it settles`, {skip: sk}, async () => {
    const t = await setUp(engine, {has_more: true});
    try {
      await t.page.evaluate(() => yahuiChat.apply({header: {has_more: true}}));
      await t.page.evaluate(() => yahuiChat.scrollToTop());
      await t.page.waitForTimeout(300);
      // Whatever the page asked so far is not this test's.
      await t.page.evaluate(() => { window.__writes = []; });
      await touch(t.page, 'touchstart');
      // The page asked for the earlier page when it reached the top; its answer arrives while the finger is
      // down and the view is past the top (at the top, held but not past it, the page asks at once: what
      // arrives is taken up above the row being read, readingposition.test.mjs).
      await bounceTo(t.page, -10);
      await t.page.evaluate(() => yahuiChat.setLoading(false));
      await t.frame();
      t.posted.length = 0;
      const before = await state(t.page);
      for (const v of [-10, -35, -60, -35]) { await bounceTo(t.page, v); await t.frame(); }
      await touch(t.page, 'touchend');
      for (const v of [-20, -6]) { await bounceTo(t.page, v); await t.frame(); }
      const during = await state(t.page);
      assert.deepEqual(during.writes, [], 'no scroll writes while past the top');
      assert.equal(during.h, before.h);
      assert.equal(during.top, before.top);
      const asked = () => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'loadEarlier').length;
      assert.equal(asked(), 0, 'no earlier page while bouncing');
      await bounceTo(t.page, 0);
      await t.page.evaluate(() => { window.__fake = null; });
      await t.page.waitForTimeout(400);
      await t.frame();
      assert.equal(asked(), 1, 'settled at the top: the earlier page is asked for');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a finger down at the bottom while output streams: the view is not moved; released: it follows`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await touch(t.page, 'touchstart');
      await t.page.evaluate(() => { window.__writes = []; });
      for (let i = 0; i < 4; i++) { await grow(t.page, i); await t.frame(); }
      const held = await state(t.page);
      assert.deepEqual(held.writes, [], 'not moved under the finger');
      await touch(t.page, 'touchend');
      await t.page.waitForTimeout(400);
      await t.frame();
      const d = await t.dbg();
      assert.ok(d.following && d.scrollHeight - d.scrollTop - d.clientHeight < 2, 'released: at the bottom');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // A touch that never ends for the page (a native gesture took it over: touchstart, then neither
  // touchend nor touchcancel): drawing never waited for it; the page's own writes wait only while
  // the touch's events are recent, then the view follows the bottom again (seen on the iPhone).
  test(`${engine}: a touch that never ends holds no drawing and only briefly the writes`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await touch(t.page, 'touchstart');
      await t.page.evaluate(() => { window.__writes = []; });
      await grow(t.page, 1);
      await t.frame(); await t.frame();
      const fresh = await state(t.page);
      assert.match(fresh.rows, /\bg1\b/, 'drawn at once');
      assert.deepEqual(fresh.writes, [], 'no write while the touch is fresh');
      await t.page.waitForTimeout(1300);
      await t.frame(); await t.frame();
      const d = await t.dbg();
      assert.ok(d.following && d.scrollHeight - d.scrollTop - d.clientHeight < 2, 'then at the bottom again');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // iOS keeps an overflow view's offset while its content is drawn again (a reading position restored
  // before the rows were there, a page shown again): at rest past its end is no bounce. The page puts
  // the view back inside and draws (on the iPhone it waited for a bounce to end forever, the
  // list and the sub-agent sheet stayed blank until something resized the page).
  test(`${engine}: at rest past the end, no hand on it: the view comes back inside and new output is drawn`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      const max = await t.page.evaluate(() => { const sc = document.getElementById('scroller'); return sc.scrollHeight - sc.clientHeight; });
      await t.page.evaluate(v => { window.__fake = v; window.__writes = []; }, max + 900);
      await t.page.waitForTimeout(300);
      await grow(t.page, 1);
      await t.frame(); await t.frame();
      const s = await state(t.page);
      assert.ok(s.writes.length > 0, 'the view is put back inside its ends');
      assert.ok(s.writes.every(v => v <= max + 2000), JSON.stringify(s.writes));
      assert.match(s.rows, /\bg1\b/, 'the new output is drawn');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
