// node --test apple/Packages/YahuiApp/Tests/chat/signin.test.mjs
// Sign-in, tier A (03.03 §7 `live.auth`; design `logincard`): the card above the
// composer while the live state says the agent needs a sign-in, gone when it
// does not; its one action switches the pane to the terminal (`openTerminal`).
// A message sent while sending is off for `signed_out` is held ("Held until
// sign-in", Edit, Dismiss), never sent by itself: once sending is possible
// again the row says "Signed in" with Send, and only that tap sends it. The
// held text is in the saved draft (a restart makes it a draft). Constructed
// protocol data only.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SIGNED_OUT = {mode: 'send', canSend: false, sendReason: 'signed_out', canStop: false, stopReason: 'not_working'};
const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};
const live = auth => Object.assign({activity: {state: 'idle', observed_at: '2026-12-03T10:00:00Z', freshness: 'live'}}, auth ? {auth} : {});
const OUT = {state: 'signed_out', detail: 'Login expired · Please run /login'};
const TEXT = 'Continue with the migration.';

async function setUp(engine, {phone = false, zoom = 1, auth = OUT, composer = SIGNED_OUT, readOnly = false} = {}) {
  const t = await openPage(phone ? {engine, width: 390, height: 800, touch: engine === 'chromium'} : {engine, width: 900, height: 800});
  if (phone) {
    await t.page.evaluate(z => new Promise(r => {
      document.getElementById('pane').classList.add('v-body', 'phone');
      document.documentElement.dataset.platform = 'phone';
      document.documentElement.style.zoom = String(z);
      const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
    }), zoom);
  }
  const c = longConversation(2);
  c.agentName = 'Claude';
  c.provider = 'claude';
  c.live = live(auth);
  c.capabilities = composer.canSend ? {available: ['prompt.submit'], unavailable: {}} : {available: [], unavailable: {'prompt.submit': 'signed_out'}};
  await load(t.page, c);
  if (readOnly) await t.page.evaluate(() => yahuiChat.setMeta({agentName: 'Claude', agentKind: 'claude', provider: 'claude', machine: 'm', readOnly: true}));
  await t.page.evaluate(c => yahuiChat.setComposer(c), composer);
  await t.frame();
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  const text = sel => t.page.$eval(sel, e => e.innerText.replace(/\s+/g, ' ').trim()).catch(() => null);
  // A new live state (and the capabilities and composer the host derives from it).
  const setAuth = async (auth, comp) => {
    await t.page.evaluate(([a, caps]) => yahuiChat.apply({header: {live: a, capabilities: caps}, upserts: []}),
      [live(auth), comp.canSend ? {available: ['prompt.submit'], unavailable: {}} : {available: [], unavailable: {'prompt.submit': 'signed_out'}}]);
    await t.page.evaluate(c => yahuiChat.setComposer(c), comp);
    await t.frame();
  };
  const type = async s => { await t.page.fill('#composer-input', s); await t.page.press('#composer-input', 'Enter'); await t.frame(); };
  return Object.assign(t, {posts, text, setAuth, type});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: the card shows with the state and goes when it clears`, opts, async () => {
    const t = await setUp(engine);
    try {
      assert.equal(await t.page.locator('#dock-activity .yx-card.auth').count(), 1);
      const card = await t.text('#dock-activity .yx-card.auth');
      assert.match(card, /Claude is signed out/);
      assert.match(card, /Claude needs you to sign in/);
      assert.match(card, /Login expired · Please run \/login/);
      assert.match(card, /Open terminal/);
      // The agent's flow runs in the terminal: the card waits.
      await t.setAuth({state: 'signing_in'}, SIGNED_OUT);
      const wait = await t.text('#dock-activity .yx-card.auth');
      assert.match(wait, /Waiting for sign-in in the terminal/);
      assert.match(wait, /Show terminal/);
      assert.doesNotMatch(wait, /Login expired/);
      // Signed in: no card.
      await t.setAuth(null, SEND);
      assert.equal(await t.page.locator('.yx-card.auth').count(), 0);
      // Reserved fields are not shown.
      await t.setAuth({state: 'signed_out', url: 'https://login.example.com/device', code: 'ABCD-EFGH'}, SIGNED_OUT);
      const r = await t.text('#dock-activity .yx-card.auth');
      assert.doesNotMatch(r, /example\.com|ABCD/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: Open terminal asks the host to switch the pane to the terminal`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.page.click('#dock-activity .yx-card.auth button');
      assert.equal(t.posts('openTerminal').length, 1);
    } finally { await t.browser.close(); }
    const ro = await setUp(engine, {readOnly: true});
    try {
      assert.equal(await ro.page.locator('.yx-card.auth button').count(), 0, 'a view-only device reads, no action');
      assert.match(await ro.text('.yx-card.auth'), /Claude is signed out on m/);
    } finally { await ro.browser.close(); }
  });

  test(`${engine}: a message sent while signed out is held, then sent only by its Send`, opts, async () => {
    const t = await setUp(engine);
    try {
      assert.equal(await t.page.locator('#composer-send').isDisabled(), true, 'empty: nothing to hold');
      await t.type(TEXT);
      assert.equal(t.posts('send').length, 0, 'not sent');
      assert.equal(await t.page.$eval('#composer-input', ta => ta.value), '');
      assert.equal(await t.text('#tray'), `Held until sign-in ${TEXT} Edit Dismiss`);
      assert.equal(t.posts('draft').at(-1).text, TEXT, 'kept in the saved draft (a restart makes it a draft)');
      // Signed in: nothing is sent by itself.
      await t.setAuth(null, SEND);
      await t.page.waitForTimeout(100);
      assert.equal(t.posts('send').length, 0, 'never sent without the tap');
      assert.equal(await t.text('#tray'), `Signed in ${TEXT} Send Edit Dismiss`);
      await t.page.click('#tray [data-act="send-held"]');
      assert.deepEqual(t.posts('send').map(m => m.text), [TEXT]);
      await t.page.evaluate(() => yahuiChat.sendResult({receipt: 'delivered'}));
      await t.frame();
      assert.equal(await t.text('#tray'), '');
      assert.equal(t.posts('draft').at(-1).text, '');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a held message's Edit and Dismiss; a refused Send keeps it`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.type(TEXT);
      await t.type('Second one.');
      await t.page.fill('#composer-input', 'my draft');
      await t.page.locator('#tray [data-act="edit-held"]').first().click();
      assert.equal(await t.page.$eval('#composer-input', ta => ta.value), `${TEXT}\nmy draft`);
      assert.equal(t.posts('draft').at(-1).text, `Second one.\n${TEXT}\nmy draft`);
      await t.page.click('#tray [data-act="dismiss-held"]');
      assert.equal(await t.page.locator('#tray .yx-qi.held').count(), 0);
      assert.equal(t.posts('draft').at(-1).text, `${TEXT}\nmy draft`);
      assert.equal(t.posts('send').length, 0);
      // Held again, signed in, Send refused: the row stays with the refusal.
      await t.page.fill('#composer-input', '');
      await t.type(TEXT);
      await t.setAuth(null, SEND);
      await t.page.click('#tray [data-act="send-held"]');
      await t.page.evaluate(() => yahuiChat.sendResult({receipt: 'refused', reason: 'input_busy', message: 'x'}));
      await t.frame();
      assert.match(await t.text('#tray'), /Not sent/);
      assert.equal(await t.page.locator('#tray .yx-qi.held').count(), 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: after a restart the held text is a draft the user can send`, opts, async () => {
    const t = await setUp(engine, {composer: SEND, auth: null});
    try {
      // What the host gives a new page: the saved draft.
      await t.page.evaluate(() => yahuiChat.setDraft('Continue with the migration.'));
      await t.frame();
      assert.equal(await t.page.$eval('#composer-input', ta => ta.value), TEXT);
      assert.equal(await t.page.locator('#composer-send').isDisabled(), false);
    } finally { await t.browser.close(); }
  });

  for (const zoom of [0.85, 1, 1.5]) {
    test(`${engine} phone, zoom ${zoom}: 44 pt targets, nothing off screen`, opts, async () => {
      const t = await setUp(engine, {phone: true, zoom});
      try {
        await t.type('A longer message that the phone has to cut short on one line.');
        await t.setAuth(OUT, SEND);
        // The page's convention for the phone's 44 pt: 44 CSS px (offsetHeight is unaffected by the root's zoom).
        const boxes = await t.page.evaluate(() => [...document.querySelectorAll('.yx-card.auth button, #tray .yx-qi.held button')].map(b =>
          ({t: b.textContent.trim(), h: b.offsetHeight, w: b.offsetWidth})));
        assert.equal(boxes.length, 4, JSON.stringify(boxes));
        for (const b of boxes) assert.ok(b.h >= 44 && b.w >= 44, JSON.stringify(b));
        // Every control and the held text inside the pane; nothing sideways.
        const g = await t.page.evaluate(() => {
          const pane = document.getElementById('pane').getBoundingClientRect();
          const els = [...document.querySelectorAll('.yx-card.auth, .yx-card.auth button, #tray .yx-qi.held, #tray .yx-qi.held button, #tray .yx-qi.held .tx')];
          return {pane: [pane.left, pane.right], out: els.filter(e => { const r = e.getBoundingClientRect(); return r.left < pane.left - 1 || r.right > pane.right + 1 || r.width < 1; }).map(e => e.className || e.tagName),
            over: document.documentElement.scrollWidth - document.documentElement.clientWidth};
        });
        assert.deepEqual(g.out, [], JSON.stringify(g));
        assert.ok(g.over <= 1, `no sideways scroll ${JSON.stringify(g)}`);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }
}
