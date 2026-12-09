// node --test apple/Packages/YahuiApp/Tests/chat/jitter.test.mjs
// Scrolling up from the bottom in small steps moves the view up, steadily
// (at the bottom a slow scroll up shook and did not move; on
// the iPhone it could not be scrolled at all). Wheel and trackpad steps of a
// few pixels, a touch drag (Chromium: a real touch scroll gesture; WebKit:
// the scroll positions a touch produces, with touch events), and the same
// while the conversation grows below. Sampled every frame: where the
// content is on screen (the last answer's top), which must only move down
// (the view moving up); not scrollTop, which the list also changes to keep
// the content still when a row above is first measured.
// Runs in Chromium, and in WebKit when Playwright's WebKit is installed
// (pagekit `skipWebKit`).
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

async function setUp(o) {
  const t = await openPage(Object.assign({width: 800, height: 700}, o));
  await load(t.page, longConversation(30));
  await t.frame();
  await t.frame();
  const d = await t.dbg();
  assert.equal(d.following, true);
  assert.ok(d.scrollHeight - d.scrollTop - d.clientHeight < 2, 'at the bottom');
  return t;
}

/** Samples, every frame until `stop()`, how far the view is above the content's end:
 * the last answer's top on screen, minus where it was. Grows as the view moves up. */
async function sampler(page) {
  await page.evaluate(() => {
    const row = document.querySelector('.row[data-key="a29"]');
    const y0 = row.getBoundingClientRect().top;
    window.__tops = [0];
    window.__sampling = true;
    const tick = () => {
      if (!window.__sampling) return;
      window.__tops.push(row.isConnected ? row.getBoundingClientRect().top - y0 : NaN);
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
  return async () => page.evaluate(() => { window.__sampling = false; return window.__tops; });
}

function assertMonotonicUp(ups, minMove, what) {
  ups = ups.filter(x => !Number.isNaN(x));
  for (let i = 1; i < ups.length; i++) {
    assert.ok(ups[i] >= ups[i - 1] - 0.5, `${what}: the content moved back up at sample ${i}: ${ups[i - 1]} → ${ups[i]} (${ups.slice(Math.max(0, i - 4), i + 4).map(Math.round).join(', ')})`);
  }
  assert.ok(ups[ups.length - 1] >= minMove, `${what}: moved only ${ups[ups.length - 1]}px`);
}

/** A new prompt and answer at the end (the conversation growing while the user reads). */
function grow(page, n) {
  return page.evaluate(n => {
    const text = s => [{type: 'text', body: {text: s}}];
    const tid = 'G' + n, pos = 1e6 + n * 1024;
    yahuiChat.apply({header: {turns: [{id: tid, position: String(pos), revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}]},
      upserts: [
        {id: 'gp' + n, kind: 'user_message', turn_id: tid, position: String(pos + 256), revision: '1', created_at: '2026-01-01T10:00:00Z', blocks: text('More ' + n)},
        {id: 'ga' + n, kind: 'assistant_message', turn_id: tid, phase: 'answer', position: String(pos + 512), revision: '1', created_at: '2026-01-01T10:00:00Z',
          blocks: text('Growing ' + n + ' ' + 'more text. '.repeat(20))},
      ].map(x => JSON.stringify(x))});
  }, n);
}

for (const engine of ['chromium', 'webkit']) {
  const skipIt = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: wheel / trackpad steps of 3px from the bottom move the view up steadily`, {skip: skipIt}, async () => {
    const t = await setUp({engine});
    try {
      await t.page.mouse.move(400, 300);
      const stop = await sampler(t.page);
      for (let i = 0; i < 40; i++) { await t.page.mouse.wheel(0, -3); await t.frame(); }
      // Momentum: decreasing steps.
      for (const dy of [-8, -6, -4, -3, -2, -1, -1]) { await t.page.mouse.wheel(0, dy); await t.frame(); }
      await t.frame();
      assertMonotonicUp(await stop(), 100, 'wheel');
      const d = await t.dbg();
      assert.equal(d.following, false, 'not following once moved up');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: slow steps up while the conversation grows below: steady, nothing pulls the view down`, {skip: skipIt}, async () => {
    const t = await setUp({engine});
    try {
      await t.page.mouse.move(400, 300);
      const stop = await sampler(t.page);
      for (let i = 0; i < 30; i++) {
        await t.page.mouse.wheel(0, -2);
        if (i % 5 === 2) await grow(t.page, i);
        await t.frame();
      }
      assertMonotonicUp(await stop(), 40, 'wheel while growing');
      const d = await t.dbg();
      assert.equal(d.following, false);
      assert.ok(d.newCount > 0, 'what arrived is counted as new');
      // Back to the bottom by scrolling down: following again.
      for (let i = 0; i < 20 && !(await t.dbg()).following; i++) { await t.page.mouse.wheel(0, 2000); await t.page.waitForTimeout(50); }
      const e = await t.dbg();
      assert.equal(e.following, true, `at ${e.scrollHeight - e.scrollTop - e.clientHeight}px from the bottom`);
    } finally { await t.browser.close(); }
  });

  test(`${engine} touch: a slow drag up from the bottom scrolls, steadily`, {skip: skipIt}, async () => {
    const t = await setUp({engine, touch: true});
    try {
      const stop = await sampler(t.page);
      if (engine === 'chromium') {
        // A real touch drag (the browser scrolls it), a finger moving down
        // 4px a frame: the content follows it, the view moves up.
        const cdp = await t.page.context().newCDPSession(t.page);
        let y = 200;
        await cdp.send('Input.dispatchTouchEvent', {type: 'touchStart', touchPoints: [{x: 400, y}]});
        for (let i = 0; i < 60; i++) { y += 4; await cdp.send('Input.dispatchTouchEvent', {type: 'touchMove', touchPoints: [{x: 400, y}]}); await t.frame(); }
        await cdp.send('Input.dispatchTouchEvent', {type: 'touchEnd', touchPoints: []});
      } else {
        // WebKit has no touch scroll to synthesize: the scroll positions a
        // finger produces (a few pixels a frame), with its touch events, and
        // a short momentum after it lifts.
        await t.page.evaluate(async () => {
          const sc = document.getElementById('scroller');
          const frame = () => new Promise(r => requestAnimationFrame(r));
          // Desktop WebKit has no Touch constructor: events of the touch types.
          const touch = (type) => sc.dispatchEvent(new Event(type, {bubbles: true, cancelable: false}));
          let y = 300;
          touch('touchstart');
          for (let i = 0; i < 60; i++) { y += 3; touch('touchmove'); sc.scrollTop -= 3; await frame(); }
          touch('touchend');
          for (let v = 6; v > 0; v -= 0.5) { sc.scrollTop -= v; await frame(); }
        });
      }
      await t.frame();
      assertMonotonicUp(await stop(), 120, 'touch');
      assert.equal((await t.dbg()).following, false);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
