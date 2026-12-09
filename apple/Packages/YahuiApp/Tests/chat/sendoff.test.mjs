// node --test apple/Packages/YahuiApp/Tests/chat/sendoff.test.mjs
// Why Send is off: whenever `prompt.submit` is unavailable, one sentence says why, for every reason of the
// protocol's vocabulary (request-reasons.json `unavailable`, generated from the Rust enum), in the page's
// own words. The web composer (Mac, iPad): a line in the tray above the box, a warning with Open terminal
// where the terminal is the way out, else a quiet line. The native box (meta.nativeComposer): the page
// draws no such line; `composerState` carries it (`hint`) and the box draws it. Not said twice: a dialog
// (the placeholder and its card), a sign-in (the held row), its own send on its way or unknown (the
// spinner, "Result unknown" with Unblock), and for the terminal's write gate a write of this page's own
// (its entry). Constructed protocol data only. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {readFileSync} from 'node:fs';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const Q = require('../../Sources/ChatHost/Resources/Chat/requests.js');
const CODES = JSON.parse(readFileSync(new URL('./request-reasons.json', import.meta.url), 'utf8'));
// Said elsewhere: a dialog by the placeholder and its card, a sign-in by the held row (signin.test.mjs).
const ELSEWHERE = ['request_pending', 'signed_out'];
const SAID_HERE = CODES.unavailable.filter(r => !ELSEWHERE.includes(r));
const TEXT = 'Please also list the largest file.';
const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};
const META = {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''};
const entry = x => Object.assign({commandId: 'c1', kind: 'prompt.submit', text: TEXT, receipt: 'pending', resolved: false, unseen: false}, x);

async function setUp(engine, native = false) {
  const t = await openPage(native ? {engine, width: 390, height: 700, touch: engine === 'chromium'} : {engine, width: 900, height: 700});
  if (native) {
    await t.page.evaluate(() => new Promise(r => {
      document.getElementById('pane').classList.add('v-body', 'phone');
      document.documentElement.dataset.platform = 'phone';
      const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
    }));
  }
  const c = longConversation(2);
  c.live = {activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [], tasks: []};
  c.capabilities = {available: ['prompt.submit'], unavailable: {}};
  await load(t.page, c);
  if (native) await t.page.evaluate(m => yahuiChat.setMeta(m), Object.assign({nativeComposer: true}, META));
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  await t.frame();
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  /** Sending off for `r`, as the source says it (the capabilities) and the host passes it on (the composer). */
  const off = async r => {
    await t.page.evaluate(r => {
      yahuiChat.apply({header: {capabilities: {available: [], unavailable: {'prompt.submit': r}}}});
      yahuiChat.setComposer({mode: 'send', canSend: false, sendReason: r, canStop: false, stopReason: 'not_working'});
    }, r);
    await t.frame();
  };
  const on = async () => {
    await t.page.evaluate(c => { yahuiChat.apply({header: {capabilities: {available: ['prompt.submit'], unavailable: {}}}}); yahuiChat.setComposer(c); }, SEND);
    await t.frame();
  };
  /** The tray's lines saying why Send is off: their sentence, warning look, Open terminal. */
  const hints = () => t.page.evaluate(() => [...document.querySelectorAll('#tray .tb.hint')].map(e => ({
    text: (e.querySelector(':scope > b, :scope > span:not(.ki):not(.sp)') || {}).textContent || '',
    warn: e.classList.contains('warn'), terminal: !!e.querySelector('[data-act="open-terminal"]')})));
  const set = async o => { await t.page.evaluate(o => yahuiChat.setOutbox(o), o); await t.frame(); };
  const result = async r => { await t.page.evaluate(r => yahuiChat.sendResult(r), r); await t.frame(); };
  const state = async () => { await t.frame(); const all = posts('composerState'); assert.ok(all.length, 'the page posted its state'); return JSON.parse(all.at(-1).json); };
  const call = async (fn, ...args) => { await t.page.evaluate(([fn, args]) => yahuiChat.composer[fn](...args), [fn, args]); await t.frame(); };
  return Object.assign(t, {posts, off, on, hints, set, result, state, call});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: the web composer: every reason Send is off for is one sentence above the box`, opts, async () => {
    const t = await setUp(engine);
    try {
      assert.ok(SAID_HERE.length > 15);
      await t.page.fill('#composer-input', TEXT);
      for (const r of SAID_HERE) {
        await t.off(r);
        const words = Q.words(r, 'Codex'), term = Q.helpsInTerminal(r);
        assert.ok(words && !/\{agent\}/.test(words), r);
        assert.deepEqual(await t.hints(), [{text: words, warn: term, terminal: term}], r);
        // The arrow is off and its tooltip is the same sentence.
        assert.deepEqual(await t.page.$eval('#composer-send', b => [b.disabled, b.title]), [true, words], r);
      }
      await t.on();
      assert.deepEqual(await t.hints(), [], 'sending again: the line goes');
      assert.equal(await t.page.$eval('#composer-send', b => b.disabled), false);
      // Said elsewhere, not here: a dialog (the placeholder) and a sign-in (the held row).
      await t.off('request_pending');
      assert.deepEqual(await t.hints(), []);
      assert.match(await t.page.$eval('#composer-input', ta => ta.placeholder), /^Answer the request above first/);
      await t.off('signed_out');
      assert.deepEqual(await t.hints(), []);
      // A reason this page has no words for: a plain sentence all the same.
      await t.off('some_new_reason');
      assert.deepEqual(await t.hints(), [{text: "Can't send from here right now", warn: false, terminal: false}]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the terminal's write gate: said when another device holds it, not for a write of this page's own`, opts, async () => {
    const t = await setUp(engine);
    try {
      // Another device's send has an unknown result: nothing here says so but the line.
      await t.page.fill('#composer-input', TEXT);
      await t.off('outcome_unknown');
      assert.deepEqual(await t.hints(), [{text: "An earlier message's result is unknown", warn: false, terminal: false}]);
      await t.off('input_busy');
      assert.deepEqual(await t.hints(), [{text: 'Sending the previous message…', warn: false, terminal: false}]);
      // This page's own stop on its way holds the gate: its entry says it.
      await t.set([{commandId: 's1', kind: 'agent.interrupt', receipt: 'pending', resolved: false, unseen: false}]);
      assert.deepEqual(await t.hints(), []);
      await t.set([]);
      await t.on();

      // Its own send's result unknown: "Result unknown" with Unblock says it; Unblock lets it go, and until the
      // capabilities free the gate nothing flashes.
      await t.page.press('#composer-input', 'Enter');
      await t.frame();
      await t.set([entry({receipt: 'unknown'})]);
      await t.result({receipt: 'unknown', commandId: 'c1'});
      await t.off('outcome_unknown');
      assert.deepEqual(await t.hints(), []);
      assert.match(await t.page.$eval('#composer-st', e => e.innerText), /Result unknown/);
      await t.page.click('#composer-st [data-act="resolve"]');
      await t.set([]);
      assert.deepEqual(await t.hints(), [], 'let go here: the gate is this page\'s until the capabilities say otherwise');
      await t.on();
      assert.deepEqual(await t.hints(), []);
      // Later, another device's: said again.
      await t.off('outcome_unknown');
      assert.deepEqual((await t.hints()).map(h => h.text), ["An earlier message's result is unknown"]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the native box: the page draws no line; composerState carries it, with Open terminal where it helps`, opts, async () => {
    const t = await setUp(engine, true);
    try {
      await t.call('input', TEXT);
      assert.equal((await t.state()).hint, null, 'sending is possible: no hint');
      for (const r of SAID_HERE) {
        await t.off(r);
        const words = Q.words(r, 'Codex'), term = Q.helpsInTerminal(r);
        const s = await t.state();
        assert.deepEqual(s.hint, {text: words, terminal: term, note: null, acts: term ? [{act: 'open-terminal', label: 'Open terminal'}] : []}, r);
        assert.equal(s.send.enabled, false, r);
        assert.deepEqual(await t.hints(), [], `${r}: not in the page as well`);
      }
      // The box's Open terminal goes to the page as the status line's acts do.
      await t.off('draft_present');
      await t.call('act', 'open-terminal');
      assert.equal(t.posts('openTerminal').length, 1);
      // A dialog: the placeholder says it, no hint.
      await t.off('request_pending');
      let s = await t.state();
      assert.deepEqual([s.hint, s.placeholder], [null, 'Answer the request above first']);
      await t.on();
      assert.equal((await t.state()).hint, null);
      // Its own send's result unknown: the status line says it, not the hint.
      await t.call('send');
      await t.set([entry({receipt: 'unknown'})]);
      await t.result({receipt: 'unknown', commandId: 'c1'});
      await t.off('outcome_unknown');
      s = await t.state();
      assert.deepEqual([s.hint, s.status && s.status.head], [null, 'Result unknown']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
