// node --test apple/Packages/YahuiApp/Tests/chat/notsubmitted.test.mjs
// A send whose text was typed into the agent's input box and whose submit key was not pressed (03.03 §7.3: the
// command ends `outcome_unknown` with details {failed_step: "submit", typed: true}; the outbox entry carries
// `typed`): the page says the text waits in the terminal, with Open terminal and Unblock, wherever it says an
// unknown result (the composer's own send, a send in the transcript, the native box's status line). The draft
// behaves as for "Result unknown". A send refused at delivery keeps its text with "Not sent · reason" and the
// way out. On the native box, a greyed arrow says why next to the box (`send.why`) where nothing else does.
// Constructed protocol data only. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const TEXT = 'Please also list the largest file.';
const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};
const META = {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''};
const entry = x => Object.assign({commandId: 'c1', kind: 'prompt.submit', text: TEXT, receipt: 'pending', resolved: false, unseen: false}, x);
const TYPED_LINE = "Typed, not submitted · still in Codex's input box in the terminal";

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
  await t.page.evaluate(m => yahuiChat.setMeta(m), Object.assign(native ? {nativeComposer: true} : {}, META));
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  await t.frame();
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  const set = async o => { await t.page.evaluate(o => yahuiChat.setOutbox(o), o); await t.frame(); };
  const result = async r => { await t.page.evaluate(r => yahuiChat.sendResult(r), r); await t.frame(); };
  const state = async () => { await t.frame(); const all = posts('composerState'); assert.ok(all.length, 'the page posted its state'); return JSON.parse(all.at(-1).json); };
  const call = async (fn, ...args) => { await t.page.evaluate(([fn, args]) => yahuiChat.composer[fn](...args), [fn, args]); await t.frame(); };
  const flat = s => s.replace(/\s+/g, ' ').trim();
  const said = async () => { await t.frame(); return (await t.page.$$eval('#composer-st:not([hidden]), #rows .unkb, #tray .unkb', es => es.map(e => e.innerText))).map(flat); };
  return Object.assign(t, {posts, set, result, state, call, said});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: the composer's own send typed and not submitted: said so, with Open terminal and Unblock; the text stays`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.page.fill('#composer-input', TEXT);
      await t.page.press('#composer-input', 'Enter');
      await t.set([entry({receipt: 'unknown', typed: true})]);
      await t.result({receipt: 'unknown', commandId: 'c1'});
      assert.deepEqual(await t.said(), [`${TYPED_LINE} Open terminal Unblock`]);
      // As for "Result unknown": the text stays in the composer, read-only, until it is let go.
      assert.deepEqual(await t.page.$eval('#composer-input', ta => [ta.value, ta.readOnly]), [TEXT, true]);
      await t.page.click('#composer-st [data-act="open-terminal"]');
      assert.equal(t.posts('openTerminal').length, 1);
      await t.page.click('#composer-st [data-act="resolve"]');
      assert.deepEqual(t.posts('resolve').map(m => m.commandId), ['c1']);
      await t.set([]);
      assert.deepEqual(await t.said(), []);
      assert.deepEqual(await t.page.$eval('#composer-input', ta => [ta.value, ta.readOnly]), [TEXT, false], 'let go: the text is the user\'s again, never resent');
      assert.equal(t.posts('send').length, 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a send in the transcript typed and not submitted; an unknown result without typed is still "Result unknown"`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.set([entry({commandId: 'c9', receipt: 'unknown', typed: true})]);
      assert.deepEqual(await t.said(), [`${TYPED_LINE} Open terminal Unblock`]);
      assert.deepEqual(await t.page.$$eval('#rows .unkb [data-act]', as => as.map(a => [a.dataset.act, a.dataset.target])), [['open-terminal', 'c9'], ['resolve', 'c9']]);
      // Resolved: no Unblock.
      await t.set([entry({commandId: 'c9', receipt: 'unknown', typed: true, resolved: true})]);
      assert.deepEqual(await t.said(), [`${TYPED_LINE} Open terminal`]);
      // A device that cannot open the terminal: Unblock only.
      await t.page.evaluate(m => yahuiChat.setMeta(m), Object.assign({canOpenTerminal: false}, META));
      await t.set([entry({commandId: 'c9', receipt: 'unknown', typed: true})]);
      assert.deepEqual(await t.said(), [`${TYPED_LINE} Unblock`]);
      // Any other unknown result: as before.
      await t.set([entry({commandId: 'c9', receipt: 'unknown'})]);
      assert.deepEqual(await t.said(), ['Result unknown · may or may not have reached Codex Check status Unblock']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a send refused at delivery keeps its text: "Not sent · reason" with Open terminal`, opts, async () => {
    for (const native of [false, true]) {
      const t = await setUp(engine, native);
      try {
        const refused = {receipt: 'refused', reason: 'screen_unknown', message: "the agent's screen is not recognised; nothing was typed", commandId: 'c1'};
        if (native) { await t.call('input', TEXT); await t.call('send'); } else { await t.page.fill('#composer-input', TEXT); await t.page.press('#composer-input', 'Enter'); }
        await t.result(refused);
        await t.set([entry(refused)]);
        if (native) {
          const s = await t.state();
          assert.deepEqual(s.status, {bad: true, head: 'Not sent', words: "Yahui doesn't recognise Codex's screen right now",
            acts: [{act: 'open-terminal', label: 'Open terminal'}, {act: 'dismiss-receipt', label: 'Dismiss'}]});
          assert.deepEqual([s.text, s.locked, s.editable, s.send.enabled], [TEXT, false, true, true], 'the text is the user\'s to send again');
        } else {
          assert.deepEqual(await t.said(), ["Not sent · Yahui doesn't recognise Codex's screen right now Open terminal Dismiss"]);
          assert.deepEqual(await t.page.$eval('#composer-input', ta => [ta.value, ta.readOnly]), [TEXT, false]);
          assert.equal(await t.page.$eval('#composer-send', b => b.disabled), false);
        }
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    }
  });

  test(`${engine}: the native box: its own send typed and not submitted is its status line`, opts, async () => {
    const t = await setUp(engine, true);
    try {
      await t.call('input', TEXT);
      await t.call('send');
      await t.set([entry({receipt: 'unknown', typed: true})]);
      await t.result({receipt: 'unknown', commandId: 'c1'});
      const s = await t.state();
      assert.deepEqual(s.status, {bad: false, head: 'Typed, not submitted', words: "still in Codex's input box in the terminal",
        acts: [{act: 'open-terminal', label: 'Open terminal'},
          {act: 'resolve', label: 'Unblock', title: "Takes input again. Nothing is resent; the text stays in the terminal's input box until you send or clear it there."}]});
      assert.deepEqual([s.text, s.locked], [TEXT, true]);
      await t.call('act', 'open-terminal');
      assert.equal(t.posts('openTerminal').length, 1);
      await t.call('act', 'resolve');
      assert.deepEqual(t.posts('resolve').map(m => m.commandId), ['c1']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the native box: a greyed arrow carries why (send.why) where nothing else says it`, opts, async () => {
    const t = await setUp(engine, true);
    try {
      // Empty box: off, nothing to explain.
      let s = await t.state();
      assert.deepEqual([s.send.enabled, s.send.why, s.hint], [false, null, null]);
      // Text and sending on: on, no reason.
      await t.call('input', TEXT);
      s = await t.state();
      assert.deepEqual([s.send.enabled, s.send.why], [true, null]);
      // Sending off for a capability reason: the hint says it, not send.why (said once).
      await t.page.evaluate(() => {
        yahuiChat.apply({header: {capabilities: {available: [], unavailable: {'prompt.submit': 'menu_open'}}}});
        yahuiChat.setComposer({mode: 'send', canSend: false, sendReason: 'menu_open', canStop: false, stopReason: 'not_working'});
      });
      s = await t.state();
      assert.deepEqual([s.send.enabled, s.send.why, s.hint && s.hint.text], [false, null, "A menu is open in Codex's terminal"]);
      // An attachment that failed: the arrow is off and says why.
      await t.page.evaluate(c => { yahuiChat.apply({header: {capabilities: {available: ['prompt.submit'], unavailable: {}}}}); yahuiChat.setComposer(c); }, SEND);
      await t.page.evaluate(() => yahuiChat.setAttachments({policy: {mimeTypes: ['*/*'], maxBytes: 20 << 20, maxCount: 10},
        chips: [{id: 'a1', name: 'notes.txt', size: 10, state: 'failed', error: 'Upload failed'}]}));
      s = await t.state();
      assert.deepEqual([s.send.enabled, s.send.why, s.hint], [false, 'Remove or retry the attachment that failed', null]);
      await t.page.evaluate(() => yahuiChat.setAttachments({policy: {mimeTypes: ['*/*'], maxBytes: 20 << 20, maxCount: 10}, chips: []}));
      // The agent works, the box is empty, Stop unavailable (its status unknown): Send, off with nothing to explain,
      // never a greyed Stop (03.03 §7.3).
      await t.call('input', '');
      await t.page.evaluate(() => {
        yahuiChat.apply({header: {live: {activity: {state: 'working'}, requests: [], queue: [], schedules: [], settings: [], tasks: []},
          capabilities: {available: ['prompt.submit'], unavailable: {'agent.interrupt': 'status_unknown'}}}});
        yahuiChat.setComposer({mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'status_unknown'});
      });
      s = await t.state();
      assert.deepEqual([s.send.kind, s.send.enabled, s.send.why], ['send', false, null]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
