// node --test apple/Packages/YahuiApp/Tests/chat/readingposition.test.mjs
// The reading position holds whatever changes around it, and what moves on the screen moves smoothly:
// - an earlier page arriving above keeps the row being read where it is on the screen (within 1px), at rest
//   and with a hand on the view (a finger down or its momentum: then without a single scroll write, which on
//   iOS would stop the momentum dead), several pages in a row of different heights included;
// - a row above the screen growing after it was drawn (an image, a code block) keeps it in the same frame, not one later;
//   so does the part above the view of the row the view's top is in: what is seen of it and below it does not move;
// - a control tapped on the screen (a tool opened in a fold whose header is above the view) stays where it was tapped;
// - a jump to a row (reveal) draws the rows where they belong at once: nothing slides after it; nor after the
//   user's own jump (a scroll bar dragged far up);
// - a message arriving at the bottom while the user reads above moves nothing;
// - following the bottom, a new message ends at the bottom, and the rows above slide up to make room over
//   several frames instead of jumping in one;
// - a fold opened or closed above keeps the row being read; one opened on the screen pushes the rows below
//   it down over several frames; with Reduce Motion nothing slides and everything is in place at once.
// Chromium and WebKit. The hand is simulated with the page's touch events (as bounce.test.mjs does); the real
// iOS momentum is not reproduced here (only a phone has it).
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
/** `n` turns of prompt, tool and answer from position `start`, answers of uneven length; `tag` names them. */
function turns(start, n, tag, long = 1) {
  const items = [], ts = [];
  let p = start;
  const add = x => { p += 256; items.push(Object.assign({position: String(p), revision: '1', created_at: '2026-01-01T10:00:00Z'}, x)); };
  for (let t = 0; t < n; t++) {
    const tid = tag + 'T' + t;
    ts.push({id: tid, position: String(p + 256), revision: '1', state: 'ended', outcome: 'completed', duration_ms: 3000});
    add({id: tag + 'p' + t, kind: 'user_message', turn_id: tid, blocks: text('Prompt ' + tag + t)});
    add({id: tag + 'c' + t, kind: 'tool_call', turn_id: tid, name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: tag + 'k' + t, locations: [],
      display: {type: 'shell', command: 'ls ' + t, exit_code: 0}});
    const body = 'Answer ' + tag + t + '\n\n' + 'Some text. '.repeat(Math.round((8 + (t * 37) % 70) * long)) +
      (t % 3 === 1 ? '\n\n```\n' + Array.from({length: 4 + t % 9}, (_, i) => 'line ' + i).join('\n') + '\n```\n' : '');
    add({id: tag + 'a' + t, kind: 'assistant_message', turn_id: tid, phase: 'answer', blocks: text(body)});
  }
  return {items, turns: ts};
}
const BASE = 5000000;
/** `n` turns as the surface view carries them (03.03 §8.1): prompt, the run of work as one `work` item, a
 *  one-line answer (every third with a code block): rows much shorter or taller than their estimates. */
function surfaceTurns(n) {
  const items = [], ts = [];
  for (let t = 0; t < n; t++) {
    const tid = 'sT' + t, at = k => String(BASE + (t * 8 + k) * 256), c = {revision: '1', turn_id: tid, created_at: '2026-01-01T10:00:00Z'};
    ts.push({id: tid, position: at(0), revision: '1', state: 'ended', outcome: 'completed', duration_ms: 4000});
    items.push(Object.assign({id: 'sp' + t, kind: 'user_message', position: at(0), blocks: text('Step ' + t)}, c));
    items.push(Object.assign({id: 'w:s' + t, kind: 'work', position: at(1), last_position: at(3), tool_calls: 2}, c));
    items.push(Object.assign({id: 'sa' + t, kind: 'assistant_message', phase: 'answer', position: at(6),
      blocks: text(t % 3 ? `Page ${t} is unchanged` : `Page ${t} changed:\n\n- key\n- budget\n\n\`\`\`go\nfunc page() {}\n\`\`\``)}, c));
  }
  return {items, turns: ts};
}

async function setUp(engine, o = {}) {
  const t = await openPage({engine, width: 800, height: 700, touch: engine === 'chromium', media: o.media});
  const c = o.conv || turns(BASE, 30, 'n');
  await t.page.evaluate(([c, more]) => {
    yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''});
    yahuiChat.reset({});
    yahuiChat.apply({header: {turns: c.turns, info: {}, live: null, capabilities: {}, has_more: more}, upserts: c.items.map(i => JSON.stringify(i))});
  }, [c, !!o.hasMore]);
  for (let i = 0; i < 3; i++) await t.frame();
  // Every scroll write the page makes is recorded.
  await t.page.evaluate(() => {
    const sc = document.getElementById('scroller');
    const d = Object.getOwnPropertyDescriptor(Element.prototype, 'scrollTop');
    window.__writes = [];
    Object.defineProperty(sc, 'scrollTop', {configurable: true, get() { return d.get.call(this); }, set(v) { window.__writes.push(v); d.set.call(this, v); }});
  });
  return t;
}
/** A row's top on the screen, from the scroller's top (null: not drawn). */
const topOf = (page, key) => page.evaluate(k => {
  const r = document.querySelector(`.row[data-key="${k}"]`);
  return r ? r.getBoundingClientRect().top - document.getElementById('scroller').getBoundingClientRect().top : null;
}, key);
const hand = (page, type = 'touchmove') => page.evaluate(type => document.dispatchEvent(new Event(type, {bubbles: true})), type);
const writes = page => page.evaluate(() => { const w = window.__writes; window.__writes = []; return w; });
/** The view on row `key`, at rest, the earlier page asked for (when `hasMore`). */
async function readAt(t, key) {
  await t.page.evaluate(k => yahuiChat.reveal(k), key);
  for (let i = 0; i < 3; i++) await t.frame();
  await t.page.waitForTimeout(50);
  await writes(t.page);
}
/** The host's answer to `loadEarlier`: page `j` (its own positions below everything so far), then has_more. */
const earlier = (page, j, n, more, long) => page.evaluate(([c, more]) => {
  yahuiChat.apply({header: {has_more: more, turns: c.turns}, upserts: c.items.map(i => JSON.stringify(i))});
  yahuiChat.setLoading(false);
}, [turns(BASE - (j + 1) * 100000, n, 'o' + j, long), more]);
const asked = t => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'loadEarlier').length;
const close = (a, b, what) => assert.ok(a != null && b != null && Math.abs(a - b) <= 1, `${what}: ${b} → ${a}`);
/** From now on every animation the page starts on a row is kept (`window.__slides`), so a slide can be read
 *  after it ended, however few frames the engine drew while it ran. */
const recordSlides = page => page.evaluate(() => {
  window.__slides = [];
  const animate = Element.prototype.animate;
  Element.prototype.animate = function (...args) {
    const anim = animate.apply(this, args);
    if (this.matches('.row')) window.__slides.push({key: this.dataset.key, anim});
    return anim;
  };
});
/** Waits until the page has drawn what changed and no row slides. */
async function atRest(t) {
  await t.frame();
  await t.page.waitForFunction(() => ![...document.querySelectorAll('#rows > .row')].some(r => r.getAnimations().length), null, {timeout: 5000});
}
/** Row `key`'s last slide (once at rest), read at fractions `at` of its own time: it is paused, set to each, and
 *  finished again. Its duration and the row's top on the screen at each fraction; null: it never slid. What is
 *  drawn at each moment of the slide, whatever the frames the engine happened to draw. */
const slideOf = (page, key, at = [0, 0.25, 0.5, 0.75, 1]) => page.evaluate(([key, at]) => {
  const s = window.__slides.filter(x => x.key === key && x.anim.playState !== 'idle').pop();
  if (!s) return null;
  const a = s.anim, el = a.effect.target, sc = document.getElementById('scroller');
  const dur = a.effect.getComputedTiming().duration;
  a.pause();
  const tops = at.map(f => { a.currentTime = f * dur; return el.getBoundingClientRect().top - sc.getBoundingClientRect().top; });
  a.finish();
  return {dur, tops, slides: window.__slides.filter(x => x.key === key).length};
}, [key, at]);

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: an earlier page arriving above keeps the row being read, at rest`, {skip: sk}, async () => {
    const t = await setUp(engine, {hasMore: true});
    try {
      await readAt(t, 'np2');
      assert.ok(asked(t) >= 1, 'near the top: the earlier page asked for');
      const y0 = await topOf(t.page, 'np2');
      await earlier(t.page, 0, 8, true);
      await t.frame();
      close(await topOf(t.page, 'np2'), y0, 'np2 on the screen');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: an earlier page arriving under a finger or its momentum: not one scroll write, the row stays, and stays after`, {skip: sk}, async () => {
    const t = await setUp(engine, {hasMore: true});
    try {
      await readAt(t, 'np2');
      const y0 = await topOf(t.page, 'np2');
      await hand(t.page, 'touchstart');
      await earlier(t.page, 0, 8, true);
      await t.frame(); await t.frame();
      close(await topOf(t.page, 'np2'), y0, 'held: np2 on the screen');
      assert.deepEqual(await writes(t.page), [], 'no scroll write while held');
      await hand(t.page, 'touchend');
      // The hold ends 200 ms after the last hand event; the lead goes back into the scroll position.
      await t.page.waitForTimeout(700);
      await t.frame(); await t.frame();
      close(await topOf(t.page, 'np2'), y0, 'released: np2 on the screen');
      assert.ok((await t.dbg()).scrollTop > 300, 'the earlier page is above the view, reachable');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  for (const held of [false, true]) {
    test(`${engine}: several earlier pages of different heights in a row${held ? ', held' : ''}: the row stays each time`, {skip: sk}, async () => {
      const t = await setUp(engine, {hasMore: true});
      try {
        await readAt(t, 'np1');
        const y0 = await topOf(t.page, 'np1');
        if (held) await hand(t.page, 'touchstart');
        const sizes = [[3, 0.3], [12, 1.6], [1, 4], [6, 0.1]];
        for (let j = 0; j < sizes.length; j++) {
          if (held) await hand(t.page);
          await earlier(t.page, j, sizes[j][0], j < sizes.length - 1, sizes[j][1]);
          await t.frame();
          close(await topOf(t.page, 'np1'), y0, `page ${j}: np1 on the screen`);
          // A message arriving at the bottom meanwhile changes nothing up here.
          if (j === 1) await t.page.evaluate(() => yahuiChat.apply({upserts: [JSON.stringify({id: 'late', kind: 'notice', text: 'late\n\n\n', position: '9000000', revision: '1'})]}));
        }
        if (held) assert.deepEqual(await writes(t.page), [], 'no scroll write while held');
        if (held) await hand(t.page, 'touchend');
        await t.page.waitForTimeout(held ? 700 : 100);
        await t.frame(); await t.frame();
        close(await topOf(t.page, 'np1'), y0, 'after the last page: np1 on the screen');
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }

  test(`${engine}: a jump to a row far above draws it where it belongs at once: nothing slides`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      // From the bottom: the rows on the way are measured on arrival (their heights were estimated).
      await t.page.evaluate(() => yahuiChat.reveal('np20'));
      await t.frame();
      const y0 = await topOf(t.page, 'np20');
      const sliding = await t.page.evaluate(() => document.getAnimations().filter(a => a.effect && a.effect.target && a.effect.target.closest('.row')).length);
      assert.equal(sliding, 0, 'no row slides after the jump');
      await t.page.waitForTimeout(300);
      await t.frame();
      close(await topOf(t.page, 'np20'), y0, 'np20 where the jump put it');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the user's own jump far up (a scroll bar dragged): the rows drawn there are where they belong at once, nothing slides`, {skip: sk}, async () => {
    // Short rows of the surface view: the top of the list is not quite two screens above the rows drawn at
    // the bottom (drawn one screen beyond the view), so measuring the rows there moves those by less than a
    // screen (a move of a screen or more never slides).
    const t = await setUp(engine, {conv: surfaceTurns(12)});
    try {
      const d = await t.dbg();
      assert.ok(d.following && d.scrollTop > d.clientHeight * 1.5, `at the bottom, well above the top ${JSON.stringify([d.scrollTop, d.clientHeight])}`);
      // One scroll write of screens, then every frame from the one after the page drew the new place. The
      // rows there were never drawn (their heights estimated); measured, they keep the row being read, and the
      // rows drawn before, now off the screen below, lend them no slide.
      const frames = await t.page.evaluate(() => new Promise(done => {
        const sc = document.getElementById('scroller'), out = [];
        sc.scrollTop = 200;
        let n = 0;
        const tick = () => {
          const s = sc.getBoundingClientRect();
          const seen = [...document.querySelectorAll('#rows > .row')].filter(x => { const b = x.getBoundingClientRect(); return b.bottom > s.top && b.top < s.bottom; });
          out.push({anims: seen.filter(x => x.getAnimations().length).map(x => x.dataset.key),
            tops: Object.fromEntries(seen.map(x => [x.dataset.key, Math.round(x.getBoundingClientRect().top - s.top)]))});
          if (++n < 20) requestAnimationFrame(tick); else done(out);
        };
        requestAnimationFrame(() => requestAnimationFrame(tick));
      }));
      assert.deepEqual(frames.flatMap(f => f.anims), [], 'no row on the screen slides');
      const first = frames[0].tops, last = frames[frames.length - 1].tops;
      const keys = Object.keys(first).filter(k => k in last);
      assert.ok(keys.length >= 5, `rows on the screen: ${JSON.stringify(first)}`);
      for (const k of keys) close(last[k], first[k], `${k} from the first frame on`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a row above growing after it was drawn (an image decoded) keeps the row being read in the same frame`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await readAt(t, 'np20');
      // np20 sits 8px below the view's top (reveal's headroom). The row that grows here is the fold before
      // na19, wholly above the view (the top row growing is the next test).
      const r = await t.page.evaluate(() => new Promise(done => requestAnimationFrame(() => {
        const sc = document.getElementById('scroller'), row = document.querySelector('.row[data-key="np20"]');
        const above = document.querySelector('.row[data-key="fold:nc19"]');
        const y0 = row.getBoundingClientRect().top - sc.getBoundingClientRect().top;
        const wholly = !!above && above.getBoundingClientRect().bottom <= sc.getBoundingClientRect().top + 0.5;
        const img = document.createElement('div');
        img.style.height = '320px';
        above.appendChild(img);
        // The next frame's first callback: what the frame before it painted.
        requestAnimationFrame(() => done({y0, y1: row.getBoundingClientRect().top - sc.getBoundingClientRect().top, wholly}));
      })));
      assert.ok(r.wholly, 'the row that grows is drawn, wholly above the view');
      close(r.y1, r.y0, 'np20 in the frame the row grew');
      await t.frame();
      close(await topOf(t.page, 'np20'), r.y0, 'np20 after');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: an image above the view inside the top row, of which only the end is seen, grows: nothing seen moves`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await readAt(t, 'np14');
      // The view's top halfway into na13 (an answer with a code block): its start above the view, its end on it.
      await t.page.evaluate(() => {
        const sc = document.getElementById('scroller'), row = document.querySelector('.row[data-key="na13"]');
        sc.scrollTop -= Math.round(row.getBoundingClientRect().height / 2);
      });
      for (let i = 0; i < 3; i++) await t.frame();
      await t.page.waitForTimeout(50);
      const r = await t.page.evaluate(() => new Promise(done => requestAnimationFrame(() => {
        const sc = document.getElementById('scroller'), top = sc.getBoundingClientRect().top;
        const row = document.querySelector('.row[data-key="na13"]'), below = document.querySelector('.row[data-key="np14"]');
        const b = row.getBoundingClientRect();
        const split = b.top < top - 20 && b.bottom > top + 20;
        const y0 = below.getBoundingClientRect().top - top, end0 = b.bottom - top;
        // An image decoded at the start of the row, above the view: shorter than the part of the row above it.
        const img = document.createElement('div');
        img.style.height = Math.floor((top - b.top) / 2) + 'px';
        row.firstElementChild.before(img);
        const above = img.getBoundingClientRect().bottom <= top + 0.5;
        requestAnimationFrame(() => done({split, above, y0, end0, y1: below.getBoundingClientRect().top - top, end1: row.getBoundingClientRect().bottom - top}));
      })));
      assert.ok(r.split, 'na13 starts above the view and ends on it');
      assert.ok(r.above, 'the image is above the view');
      close(r.end1, r.end0, 'the end of na13 in the frame it grew');
      close(r.y1, r.y0, 'np14 in the frame na13 grew');
      await t.frame();
      close(await topOf(t.page, 'np14'), r.y0, 'np14 after');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a tool opened by tapping it in a fold whose header is above the view: the tapped row stays where it was tapped`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      await readAt(t, 'fold:nc14');
      await t.page.evaluate(() => document.querySelector('.row[data-key="fold:nc14"] .wk-h[data-act="fold"]').click());
      for (let i = 0; i < 3; i++) await t.frame();
      await t.page.waitForTimeout(400);
      // The fold's header just above the view, its tool row (right under the header) on the screen.
      await t.page.evaluate(() => {
        const sc = document.getElementById('scroller');
        const h = document.querySelector('.row[data-key="fold:nc14"] .wk-h[data-act="fold"]');
        sc.scrollTop += Math.ceil(h.getBoundingClientRect().bottom - sc.getBoundingClientRect().top) + 2;
      });
      for (let i = 0; i < 3; i++) await t.frame();
      await t.page.waitForTimeout(50);
      const tool = '.row[data-key="fold:nc14"] .wk-r[data-act="tool"]';
      const s = await t.page.evaluate(tool => {
        const top = document.getElementById('scroller').getBoundingClientRect().top;
        const row = document.querySelector('.row[data-key="fold:nc14"]'), r = document.querySelector(tool);
        const head = row.querySelector('.wk-h[data-act="fold"]').getBoundingClientRect();
        return {headAbove: head.bottom <= top + 0.5, toolTop: r ? r.getBoundingClientRect().top - top : null,
          toolSeen: r ? r.getBoundingClientRect().bottom - top : null, h: row.getBoundingClientRect().height};
      }, tool);
      assert.ok(s.headAbove, `the fold's header is above the view ${JSON.stringify(s)}`);
      assert.ok(s.toolTop != null && s.toolTop > -10 && s.toolSeen >= 20, `its tool row is on the screen ${JSON.stringify(s)}`);
      await t.page.evaluate(tool => document.querySelector(tool).click(), tool);
      await t.frame(); await t.frame();
      await t.page.waitForTimeout(400);
      await t.frame();
      close(await t.page.evaluate(tool => document.querySelector(tool).getBoundingClientRect().top - document.getElementById('scroller').getBoundingClientRect().top, tool), s.toolTop, 'the tapped tool row on the screen');
      const h1 = await t.page.evaluate(() => document.querySelector('.row[data-key="fold:nc14"]').getBoundingClientRect().height);
      assert.ok(h1 > s.h + 10, `the tool opened: ${s.h} → ${h1}`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  for (const held of [false, true]) {
    test(`${engine}: a message at the bottom while reading above${held ? ', held' : ''}: the view does not move`, {skip: sk}, async () => {
      const t = await setUp(engine);
      try {
        await readAt(t, 'np12');
        const y0 = await topOf(t.page, 'np12');
        if (held) await hand(t.page, 'touchstart');
        for (let i = 0; i < 3; i++) {
          await t.page.evaluate(i => yahuiChat.apply({header: {turns: [{id: 'G' + i, position: String(8000000 + i * 1024), revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1}]},
            upserts: [JSON.stringify({id: 'g' + i, kind: 'assistant_message', turn_id: 'G' + i, phase: 'answer', position: String(8000000 + i * 1024 + 256), revision: '1', blocks: [{type: 'text', body: {text: 'New '.repeat(200)}}]})]}), i);
          await t.frame();
          close(await topOf(t.page, 'np12'), y0, `message ${i}: np12 on the screen`);
        }
        assert.deepEqual(await writes(t.page), [], 'no scroll write');
        const d = await t.dbg();
        assert.equal(d.following, false);
        assert.ok(d.newCount > 0);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }

  test(`${engine}: following the bottom, a new message slides the rows up over several frames and ends at the bottom`, {skip: sk}, async () => {
    const t = await setUp(engine);
    try {
      let d = await t.dbg();
      assert.ok(d.following && d.scrollHeight - d.scrollTop - d.clientHeight < 2);
      const y0 = await topOf(t.page, 'na29');
      await recordSlides(t.page);
      await t.page.evaluate(() => yahuiChat.apply({header: {turns: [{id: 'G', position: '8000000', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1}]},
        upserts: [JSON.stringify({id: 'g', kind: 'assistant_message', turn_id: 'G', phase: 'answer', position: '8000256', revision: '1', blocks: [{type: 'text', body: {text: 'New '.repeat(120)}}]})]}));
      await atRest(t);
      // Not in one frame: na29 slides from where it was, through the places between, only up, to where it ends.
      const s = await slideOf(t.page, 'na29');
      assert.ok(s, 'na29 slides');
      const ys = s.tops, end = ys[ys.length - 1], seen = `${ys.map(Math.round).join(' ')} over ${s.dur} ms (${s.slides} slides)`;
      assert.ok(s.dur >= 100, `over several frames: ${seen}`);
      close(ys[0], y0, `starts where it was: ${seen}`);
      assert.ok(end < y0 - 40, `moved up: ${y0} → ${end}`);
      assert.ok(ys.slice(1, -1).every(y => y < y0 - 1 && y > end + 1), `between: ${seen}`);
      for (let i = 1; i < ys.length; i++) assert.ok(ys[i] <= ys[i - 1] + 0.5, `only up: ${seen}`);
      close(await topOf(t.page, 'na29'), end, 'na29 where the slide ended');
      d = await t.dbg();
      assert.ok(d.following && d.scrollHeight - d.scrollTop - d.clientHeight < 2, 'at the bottom');
      // Settled: no transform left on any row.
      assert.equal(await t.page.evaluate(() => [...document.querySelectorAll('#rows > .row')].filter(r => r.getAnimations().length).length), 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  for (const held of [false, true]) {
    test(`${engine}: a fold opened and closed above the row being read${held ? ', held' : ''} keeps it`, {skip: sk}, async () => {
      const t = await setUp(engine);
      try {
        await readAt(t, 'np15');
        const y0 = await topOf(t.page, 'np15');
        const fold = await t.page.evaluate(() => {
          const h = document.querySelector('.row[data-key="fold:nc14"] .wk-h[data-act="fold"]');
          return h ? h.dataset.target : null;
        });
        assert.equal(fold, 'fold:nc14', 'the fold above is drawn');
        for (const step of ['open', 'close']) {
          if (held) await hand(t.page, 'touchstart');
          await t.page.evaluate(() => document.querySelector('.row[data-key="fold:nc14"] .wk-h[data-act="fold"]').click());
          await t.frame(); await t.frame();
          close(await topOf(t.page, 'np15'), y0, `${step}: np15 on the screen`);
          // Released, the lead goes back into the scroll position with one write; it is not the next step's.
          if (held) { assert.deepEqual(await writes(t.page), [], 'no scroll write while held'); await hand(t.page, 'touchend'); await t.page.waitForTimeout(600); await t.frame(); await writes(t.page); }
          close(await topOf(t.page, 'np15'), y0, `${step}, at rest: np15 on the screen`);
        }
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }

  for (const reduce of [false, true]) {
    test(`${engine}: a fold opened on the screen pushes the rows below ${reduce ? 'at once with Reduce Motion' : 'down over several frames'}, the row being read stays`, {skip: sk}, async () => {
      const t = await setUp(engine, reduce ? {media: {reducedMotion: 'reduce'}} : {});
      try {
        await readAt(t, 'np10');
        const y0 = await topOf(t.page, 'np10'), below0 = await topOf(t.page, 'na10');
        await recordSlides(t.page);
        await t.page.evaluate(() => document.querySelector('.row[data-key="fold:nc10"] .wk-h[data-act="fold"]').click());
        await atRest(t);
        const end = await topOf(t.page, 'na10');
        assert.ok(end > below0 + 20, `the answer below moved down: ${below0} → ${end}`);
        close(await topOf(t.page, 'np10'), y0, 'np10 on the screen');
        const slid = await t.page.evaluate(() => window.__slides.map(x => x.key));
        if (reduce) {
          assert.deepEqual(slid, [], 'nothing animated: in place at once');
        } else {
          // Not in one frame: na10 slides from where it was, through the places between, only down.
          const s = await slideOf(t.page, 'na10');
          assert.ok(s, `na10 slides (rows that slid: ${slid.join(' ')})`);
          const ys = s.tops, seen = `${ys.map(Math.round).join(' ')} over ${s.dur} ms (${s.slides} slides)`;
          assert.ok(s.dur >= 100, `over several frames: ${seen}`);
          close(ys[0], below0, `starts where it was: ${seen}`);
          close(ys[ys.length - 1], end, `ends where it is: ${seen}`);
          assert.ok(ys.slice(1, -1).every(y => y > below0 + 1 && y < end - 1), `between: ${seen}`);
          for (let i = 1; i < ys.length; i++) assert.ok(ys[i] >= ys[i - 1] - 0.5, `only down: ${seen}`);
        }
        // Closed again: back where it was.
        await t.page.evaluate(() => document.querySelector('.row[data-key="fold:nc10"] .wk-h[data-act="fold"]').click());
        await atRest(t);
        close(await topOf(t.page, 'na10'), below0, 'closed: na10 back');
        close(await topOf(t.page, 'np10'), y0, 'closed: np10 on the screen');
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }
}
