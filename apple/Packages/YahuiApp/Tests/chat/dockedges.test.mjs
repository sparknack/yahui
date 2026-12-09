// node --test apple/Packages/YahuiApp/Tests/chat/dockedges.test.mjs
// The list's end and what sits at the dock's top edge:
// - the list, and so its scroll bar, ends at the top of what the dock draws (a strip floating above
//   the composer covered the scroll bar's end); a dock taller than the pane leaves the list a height
//   (it ends at the composer, the cards over it), so the page keeps drawing;
// - on the phone, Jump to latest sits just above the dock (it sat at the page's top, under the tab
//   capsule: a 44 pt touch rule made it position: relative);
// - over the iPhone's native composer, the dock leaves room under a strip for its shadow (the page
//   ended 8 px under it and the shadow was cut there, a hard band above the composer).
// Mac and phone layouts (the phone with the web composer and with the native one), Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};
// The strip: a task's (the work strip) or, with the native box, which draws no work strip (its tasks are the
// box's button), a plan's.
const liveWith = (strip, native = false) => ({activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [],
  tasks: strip && !native ? [{id: 's1', kind: 'subagent', state: 'running', title: 'helper', launched_by: 't:x'}] : [],
  plan: strip && native ? {kind: 'todo', entries: [{content: 'Read the shard', status: 'completed'}, {content: 'Warm the cache', status: 'in_progress'}]} : null});

async function setUp(engine, {phone = false, native = false, strip = true} = {}) {
  const t = await openPage(phone ? {engine, width: 390, height: 800} : {engine, width: 900, height: 700});
  if (phone) {
    await t.page.evaluate(() => new Promise(r => {
      document.getElementById('pane').classList.add('v-body', 'phone');
      document.documentElement.dataset.platform = 'phone';
      const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
    }));
  }
  const c = Object.assign(longConversation(20), {live: liveWith(strip, native)});
  await t.page.evaluate(([c, native]) => {
    yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '', nativeComposer: native});
    yahuiChat.reset({});
    yahuiChat.apply({header: {turns: c.turns, info: {}, live: c.live, capabilities: {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))});
  }, [c, native]);
  await t.page.evaluate(s => yahuiChat.setComposer(s), SEND);
  for (let i = 0; i < 4; i++) await t.frame();
  return t;
}
const geo = t => t.page.evaluate(() => {
  const r = s => { const e = document.querySelector(s); if (!e) return null; const b = e.getBoundingClientRect(); return b.height ? {t: b.top, b: b.bottom} : null; };
  return {scroller: r('#scroller'), strip: r('#dock-activity .tb'), composer: r('#composer'), dock: r('#dock'), latest: r('#latest'), vh: innerHeight};
});
const LAYOUTS = [['mac', {}], ['phone', {phone: true}], ['phone, native composer', {phone: true, native: true}]];

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;
  for (const [name, o] of LAYOUTS) {
    test(`${engine} ${name}: the list and its scroll bar end above the strip; without one, at the composer`, {skip: sk}, async () => {
      const t = await setUp(engine, o);
      try {
        const at = async () => { const g = await geo(t); const d = JSON.stringify(g); assert.ok(g.strip, d); assert.ok(g.scroller.b <= g.strip.t + 0.5, `the list ends above the strip ${d}`); };
        await at();
        await t.page.evaluate(() => yahuiChat.scrollBy(-1500));
        for (let i = 0; i < 3; i++) await t.frame();
        await at();
        // The strip gone: the list ends at the composer (the native one: the page's bottom).
        await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), liveWith(false, o.native));
        for (let i = 0; i < 4; i++) await t.frame();
        const g = await geo(t), d = JSON.stringify(g);
        assert.equal(g.strip, null, d);
        if (o.native) assert.ok(Math.abs(g.scroller.b - g.vh) < 0.5, `to the page's bottom ${d}`);
        else assert.ok(Math.abs(g.scroller.b - g.composer.t) < 0.5, `to the composer ${d}`);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }

  for (const native of [false, true]) {
    test(`${engine} phone${native ? ', native composer' : ''}: Jump to latest sits just above the dock`, {skip: sk}, async () => {
      const t = await setUp(engine, {phone: true, native});
      try {
        await t.page.evaluate(() => yahuiChat.scrollBy(-3000));
        for (let i = 0; i < 4; i++) await t.frame();
        const g = await geo(t), d = JSON.stringify(g);
        assert.ok(g.latest, `shown ${d}`);
        assert.ok(g.latest.b <= g.dock.t && g.latest.b >= g.dock.t - 16, `just above the dock ${d}`);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }

  // Request cards and a strip taller than the pane: the list keeps a height (it ends at the composer, the
  // cards over it). A list of no height read as hidden, and the page then drew nothing, so the dock kept
  // the answered cards.
  test(`${engine} a dock taller than the pane: the list keeps a height, the dock still follows the live state`, {skip: sk}, async () => {
    const t = await openPage({engine, width: 320, height: 400});
    try {
      const LONG = 'Run the full integration suite against the reader shard after the cache warm-up step finishes';
      const tall = Object.assign(liveWith(true), {requests: [
        {id: 'rq1', kind: 'permission', title: LONG, subject: {command: LONG}, options: [{id: 'o1', label: 'Yes, proceed', kind: 'allow_once'},
          {id: 'o2', label: 'Yes, and don\'t ask again for ' + LONG, kind: 'allow_always'}, {id: 'o3', label: 'No', kind: 'reject_once'}]},
        {id: 'rq2', kind: 'question', title: LONG, subject: {}, question: {text: LONG}, options: [{id: 'a', label: LONG}, {id: 'b', label: 'Keep it'}]}]});
      const c = longConversation(20);
      await t.page.evaluate(([c, live]) => {
        yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''});
        yahuiChat.reset({});
        yahuiChat.apply({header: {turns: c.turns, info: {}, live, capabilities: {available: ['request.answer'], unavailable: {}}, has_more: false},
          upserts: c.items.map(i => JSON.stringify(i))});
      }, [c, tall]);
      await t.page.evaluate(s => yahuiChat.setComposer(s), SEND);
      for (let i = 0; i < 4; i++) await t.frame();
      let g = await geo(t), d = JSON.stringify(g);
      assert.ok(g.dock.b - g.dock.t > g.vh, `the dock is taller than the pane ${d}`);
      assert.ok(g.scroller && g.scroller.b - g.scroller.t >= 1, `the list keeps a height ${d}`);
      assert.ok(Math.abs(g.scroller.b - g.composer.t) < 0.5, `it ends at the composer ${d}`);
      // The requests answered: the dock draws without them, and the list ends above the strip again.
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), liveWith(true));
      for (let i = 0; i < 4; i++) await t.frame();
      g = await geo(t); d = JSON.stringify(g);
      assert.equal(await t.page.locator('#dock-activity .yx-card.req').count(), 0, `the answered cards are gone ${d}`);
      assert.ok(g.strip && g.scroller && g.scroller.b <= g.strip.t + 0.5, `the list ends above the strip ${d}`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine} phone, native composer: room under the strip for its shadow`, {skip: sk}, async () => {
    const t = await setUp(engine, {phone: true, native: true});
    try {
      const g = await t.page.evaluate(() => {
        const s = document.querySelector('#dock-activity .tb'), b = s.getBoundingClientRect();
        // "rgba(0, 0, 0, 0.13) 0px 3px 12px 0px": how far it reaches below the strip.
        const px = (getComputedStyle(s).boxShadow.match(/(-?[\d.]+)px/g) || []).map(parseFloat);
        return {room: innerHeight - b.bottom, reach: px.length >= 3 ? Math.max(0, px[1] + px[2]) : 0, shadow: getComputedStyle(s).boxShadow};
      });
      assert.ok(g.reach > 0, JSON.stringify(g));
      assert.ok(g.room >= g.reach, `the shadow fades out in the page ${JSON.stringify(g)}`);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
