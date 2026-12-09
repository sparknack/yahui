// node --test apple/Packages/YahuiApp/Tests/chat/gateunblock.test.mjs
// Another device's send holds the terminal (03.03 §7.3, `capabilities.gate_command`): while `prompt.submit`
// is unavailable for `outcome_unknown` and the command holding the gate is no command of this page, the
// sentence above the box offers Unblock, which posts `resolve` of that command (the host's command.resolve);
// nothing is resent. Not offered without `gate_command` (a source that does not name it, a device that may
// only view), not for `input_busy` (the send is still on its way), and not a second time when the gate is
// this page's own send (its entry has the Unblock). The native box gets it as the hint's act `resolve-gate`.
// Constructed protocol data only. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const TEXT = 'Please also list the largest file.';
const UNKNOWN = "An earlier message's result is unknown";
const TITLE = 'Takes input again. This will not resend and does not mean it succeeded.';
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
  /** Sending off for `r` as the source says it (the capabilities, with the gate's command when it names one)
   *  and the host passes it on (the composer). */
  const off = async (r, gate) => {
    await t.page.evaluate(([r, gate]) => {
      yahuiChat.apply({header: {capabilities: Object.assign({available: [], unavailable: {'prompt.submit': r}}, gate ? {gate_command: gate} : {})}});
      yahuiChat.setComposer({mode: 'send', canSend: false, sendReason: r, canStop: false, stopReason: 'not_working'});
    }, [r, gate]);
    await t.frame();
  };
  const on = async () => {
    await t.page.evaluate(c => { yahuiChat.apply({header: {capabilities: {available: ['prompt.submit'], unavailable: {}}}}); yahuiChat.setComposer(c); }, SEND);
    await t.frame();
  };
  /** The tray's lines saying why Send is off: their sentence and their Unblock (its tooltip), if any. */
  const hints = () => t.page.evaluate(() => [...document.querySelectorAll('#tray .tb.hint')].map(e => {
    const u = e.querySelector('[data-act="resolve-gate"]');
    return {text: (e.querySelector(':scope > b, :scope > span:not(.ki):not(.sp)') || {}).textContent || '', unblock: u ? {label: u.textContent, title: u.title} : null};
  }));
  /** Every Unblock the page draws (the line's, an entry's in the tray, the composer's status, the transcript's). */
  const unblocks = () => t.page.evaluate(() => document.querySelectorAll('[data-act="resolve-gate"], [data-act="resolve"], [data-act="launch-unblock"]').length);
  const set = async o => { await t.page.evaluate(o => yahuiChat.setOutbox(o), o); await t.frame(); };
  const result = async r => { await t.page.evaluate(r => yahuiChat.sendResult(r), r); await t.frame(); };
  const state = async () => { await t.frame(); const all = posts('composerState'); assert.ok(all.length, 'the page posted its state'); return JSON.parse(all.at(-1).json); };
  const call = async (fn, ...args) => { await t.page.evaluate(([fn, args]) => yahuiChat.composer[fn](...args), [fn, args]); await t.frame(); };
  return Object.assign(t, {posts, off, on, hints, unblocks, set, result, state, call});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: another device's send with its result unknown: the line offers Unblock, which resolves that command`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.page.fill('#composer-input', TEXT);
      await t.off('outcome_unknown', 'cmd-other');
      assert.deepEqual(await t.hints(), [{text: UNKNOWN, unblock: {label: 'Unblock', title: TITLE}}]);
      assert.equal(await t.unblocks(), 1, 'one Unblock in the page');
      await t.page.click('#tray [data-act="resolve-gate"]');
      await t.frame();
      assert.deepEqual(t.posts('resolve').map(m => m.commandId), ['cmd-other'], 'command.resolve of the gate\'s command, once');
      assert.deepEqual(t.posts('send'), [], 'nothing is resent');
      assert.equal(await t.page.inputValue('#composer-input'), TEXT, 'the draft stays');
      // Let go here: until the capabilities say otherwise, nothing more is said or offered.
      assert.deepEqual(await t.hints(), []);
      await t.on();
      assert.deepEqual(await t.hints(), []);
      // Another unknown send of another device later: offered again, for that command.
      await t.off('outcome_unknown', 'cmd-other-2');
      assert.deepEqual((await t.hints()).map(h => h.unblock && h.unblock.label), ['Unblock']);
      await t.page.click('#tray [data-act="resolve-gate"]');
      await t.frame();
      assert.deepEqual(t.posts('resolve').map(m => m.commandId), ['cmd-other', 'cmd-other-2']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: no Unblock without gate_command, nor while the send is on its way (input_busy)`, opts, async () => {
    const t = await setUp(engine);
    try {
      // A source that names no command (or a device that may only view, which never gets one): the sentence alone.
      await t.off('outcome_unknown');
      assert.deepEqual(await t.hints(), [{text: UNKNOWN, unblock: null}]);
      // Another device's send still being delivered: the sentence alone.
      await t.off('input_busy', 'cmd-other');
      assert.deepEqual(await t.hints(), [{text: 'Sending the previous message…', unblock: null}]);
      assert.equal(await t.unblocks(), 0);
      // A device that may only view: no line at all.
      await t.page.evaluate(() => {
        yahuiChat.setMeta({agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: '', readOnly: true});
        yahuiChat.apply({header: {capabilities: {available: [], unavailable: {'prompt.submit': 'view_only'}}}});
        yahuiChat.setComposer({mode: 'readonly', reason: 'View only', canSend: false, sendReason: 'view_only', canStop: false});
      });
      await t.frame();
      assert.equal(await t.unblocks(), 0);
      assert.deepEqual(t.posts('resolve'), []);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the gate held by this page's own send: its entry's Unblock only, and no flash once let go`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.page.fill('#composer-input', TEXT);
      await t.page.press('#composer-input', 'Enter');
      await t.frame();
      await t.set([entry({receipt: 'unknown'})]);
      await t.result({receipt: 'unknown', commandId: 'c1'});
      await t.off('outcome_unknown', 'c1');
      assert.deepEqual(await t.hints(), [], 'its entry says it');
      assert.match(await t.page.$eval('#composer-st', e => e.innerText), /Result unknown/);
      assert.equal(await t.unblocks(), 1, 'one Unblock: the entry\'s');
      await t.page.click('#composer-st [data-act="resolve"]');
      await t.set([]);
      // The entry is gone, the capabilities still name its command: still this page's, not another device's.
      assert.deepEqual(await t.hints(), []);
      assert.equal(await t.unblocks(), 0);
      assert.deepEqual(t.posts('resolve').map(m => m.commandId), ['c1']);
      // An entry of this page's own in the tray (a stop whose result is unknown): the same.
      await t.on();
      await t.set([{commandId: 's1', kind: 'agent.interrupt', receipt: 'unknown', resolved: false, unseen: false}]);
      await t.off('outcome_unknown', 's1');
      assert.deepEqual(await t.hints(), []);
      assert.equal(await t.unblocks(), 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the native box: the hint carries Unblock (resolve-gate); the box's act resolves the gate's command`, opts, async () => {
    const t = await setUp(engine, true);
    try {
      await t.call('input', TEXT);
      await t.off('outcome_unknown', 'cmd-other');
      let s = await t.state();
      assert.deepEqual(s.hint, {text: UNKNOWN, terminal: false, note: null, acts: [{act: 'resolve-gate', label: 'Unblock'}]});
      assert.deepEqual(await t.hints(), [], 'not in the page as well');
      await t.call('act', 'resolve-gate');
      assert.deepEqual(t.posts('resolve').map(m => m.commandId), ['cmd-other']);
      s = await t.state();
      assert.equal(s.hint, null, 'let go: nothing more until the capabilities change');
      // Without the gate's command: the sentence, no act; the act does nothing.
      await t.off('outcome_unknown');
      s = await t.state();
      assert.deepEqual(s.hint, {text: UNKNOWN, terminal: false, note: null, acts: []});
      await t.call('act', 'resolve-gate');
      assert.equal(t.posts('resolve').length, 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
