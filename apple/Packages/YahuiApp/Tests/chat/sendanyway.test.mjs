// node --test apple/Packages/YahuiApp/Tests/chat/sendanyway.test.mjs
// Send anyway (03.03 §9 "Send anyway"): a message Yahui held back on its own reading of the screen or state
// may be sent with `force`. The page offers it by the field, never by the reason word: a refusal's
// `overridable` (the composer's "Not sent", a refused message in the transcript), `capabilities.overridable`
// listing `prompt.submit` (the line above the box), a launch's `overridable` (the needs-terminal card). It asks
// once (one sentence: the screen not checked, the text typed as is; for `draft_present`, added to what is in the
// terminal's box), then sends a new command with `force`. With the agent's version (`diagnosis.agent_version`)
// the sentence names it; the screen's shape is in the refusal's Details and nowhere else. A device that may only
// view gets no Send anyway, and an answer card never offers it.
// Constructed protocol data only. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const TEXT = 'Also run the linter.';
const SHAPE = 'rule(─,full) / prompt(›,bold, faint text) / rule(─,full) / status(coloured) / hints';
const DIAG = {screen_shape: SHAPE, agent_version: '0.174.0'};
const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: false, stopReason: 'not_working'};
const META = {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''};
const UNKNOWN = {receipt: 'refused', reason: 'screen_unknown', message: "the agent's screen is not recognised; nothing was typed", commandId: 'c1'};
const GENERIC = "Yahui can't check Codex's screen, so the text is typed into the terminal as is.";
const DRAFT = "Yahui can't check Codex's screen, so the text is typed as is, added to what is already in the terminal's input box.";
const entry = x => Object.assign({commandId: 'c1', kind: 'prompt.submit', text: TEXT, receipt: 'pending', resolved: false, unseen: false}, x);

async function setUp(engine, {native = false, readOnly = false} = {}) {
  const t = await openPage(native ? {engine, width: 390, height: 760, touch: engine === 'chromium'} : {engine, width: 900, height: 760});
  try {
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
    c.meta = Object.assign({}, native ? {nativeComposer: true} : {}, readOnly ? {readOnly: true} : {});
    await load(t.page, c);
    await t.page.evaluate(c => yahuiChat.setComposer(c), readOnly ? {mode: 'readonly', reason: 'View only on this device', canSend: false, sendReason: 'view_only', canStop: false} : SEND);
    await t.frame();
  } catch (err) { await t.browser.close(); throw err; }
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  const set = async o => { await t.page.evaluate(o => yahuiChat.setOutbox(o), o); await t.frame(); };
  const result = async r => { await t.page.evaluate(r => yahuiChat.sendResult(r), r); await t.frame(); };
  const caps = async (caps, composer) => {
    await t.page.evaluate(([c, k]) => { yahuiChat.apply({header: {capabilities: c}}); yahuiChat.setComposer(k); }, [caps, composer]);
    await t.frame();
  };
  const said = () => t.page.$$eval('#composer-st:not([hidden]), #rows .unkb, #tray .unkb, #tray .tb.hint',
    es => es.map(e => [...e.childNodes].filter(n => !(n.tagName === 'DETAILS')).map(n => n.textContent).join(' ').replace(/\s+/g, ' ').trim()));
  const anyways = () => t.page.$$eval('[data-act^="anyway"]', es => es.map(e => e.dataset.act));
  const confirm = () => t.page.$eval('#tray .tb.anyway', e => ({text: e.querySelector('span').textContent,
    buttons: [...e.querySelectorAll('button')].map(b => b.textContent)})).catch(() => null);
  const details = () => t.page.$$eval('details.why-d', es => es.map(e => ({summary: e.querySelector('summary').textContent,
    shape: (e.querySelector('.why-shape') || {}).textContent || null, version: (e.querySelector('.why-v') || {}).textContent || null, open: e.open})));
  const state = async () => { await t.frame(); const all = posts('composerState'); return all.length ? JSON.parse(all.at(-1).json) : null; };
  const call = async (fn, ...args) => { await t.page.evaluate(([fn, args]) => yahuiChat.composer[fn](...args), [fn, args]); await t.frame(); };
  const sendText = async s => { await t.page.fill('#composer-input', s); await t.page.press('#composer-input', 'Enter'); await t.frame(); };
  return Object.assign(t, {posts, set, result, caps, said, anyways, confirm, details, state, call, sendText});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: a refusal that may be overridden offers Send anyway; confirmed, the same text goes with force`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.sendText(TEXT);
      await t.result(Object.assign({}, UNKNOWN, {overridable: true}));
      await t.set([entry({receipt: 'refused', reason: 'screen_unknown', overridable: true})]);
      assert.deepEqual(await t.said(), ["Not sent · Yahui doesn't recognise Codex's screen right now Open terminal Send anyway Dismiss"]);
      assert.deepEqual(await t.anyways(), ['anyway'], 'beside Open terminal and Dismiss');
      await t.page.click('#composer-st [data-act="anyway"]');
      await t.frame();
      assert.deepEqual(await t.confirm(), {text: GENERIC, buttons: ['Cancel', 'Send anyway']}, 'asked once, one sentence');
      assert.deepEqual(t.posts('send').length, 1, 'nothing sent before the answer');
      // Cancel: nothing is sent, the refusal stays.
      await t.page.click('#tray [data-act="anyway-cancel"]');
      await t.frame();
      assert.equal(await t.confirm(), null);
      assert.equal(t.posts('send').length, 1);
      // Again, and Send anyway: a new prompt.submit with force, followed as any send.
      await t.page.click('#composer-st [data-act="anyway"]');
      await t.frame();
      await t.page.click('#tray [data-act="anyway-go"]');
      await t.frame();
      assert.deepEqual(t.posts('send').map(m => [m.text, m.force === true]), [[TEXT, false], [TEXT, true]]);
      assert.equal(await t.confirm(), null);
      assert.equal(await t.page.$eval('#composer-input', ta => ta.readOnly), true, 'its text stays, read-only, until delivered or refused');
      await t.set([entry({commandId: 'c2', receipt: 'pending'})]);
      await t.result({receipt: 'delivered', commandId: 'c2'});
      await t.set([]);
      assert.equal(await t.page.$eval('#composer-input', ta => ta.value), '', 'delivered: the composer is cleared');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a refusal that may not be overridden offers none; with the agent's version the sentence names it, Details hold the shape`, opts, async () => {
    const t = await setUp(engine);
    try {
      // Not overridable (the field absent), whatever the reason word.
      await t.sendText(TEXT);
      await t.result(UNKNOWN);
      assert.deepEqual(await t.anyways(), []);
      assert.deepEqual(await t.details(), []);
      await t.page.click('#composer-st [data-act="dismiss-receipt"]');
      // With a diagnosis: the version in the sentence, the shape only in the folded Details.
      await t.sendText(TEXT);
      await t.result(Object.assign({}, UNKNOWN, {commandId: 'c2', overridable: true, diagnosis: DIAG}));
      assert.deepEqual(await t.said(), ["Not sent · Yahui doesn't support Codex 0.174 yet Open terminal Send anyway Dismiss"]);
      assert.deepEqual(await t.details(), [{summary: 'Details', shape: SHAPE, version: 'Codex 0.174.0', open: false}]);
      assert.equal(await t.page.evaluate(s => document.body.innerText.split(s).length - 1, SHAPE), 0, 'folded: not shown until opened');
      await t.page.click('details.why-d summary');
      assert.equal((await t.details())[0].open, true);
      // A shape without a version: the reason's words, the shape in Details.
      await t.page.click('#composer-st [data-act="dismiss-receipt"]');
      await t.sendText(TEXT);
      await t.result(Object.assign({}, UNKNOWN, {commandId: 'c3', overridable: true, diagnosis: {screen_shape: SHAPE}}));
      assert.match((await t.said())[0], /^Not sent · Yahui doesn't recognise Codex's screen right now/);
      assert.deepEqual((await t.details()).map(d => [d.shape, d.version]), [[SHAPE, null]]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a refused message in the transcript: Send anyway, confirmed, sends it again by its command`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.set([entry({commandId: 'c9', receipt: 'refused', reason: 'draft_present', overridable: true, diagnosis: null})]);
      const under = () => t.page.$$eval('#rows .unkb', es => es.map(e => [...e.querySelectorAll('[data-act]')].map(a => a.dataset.act)));
      assert.deepEqual(await under(), [['open-terminal', 'anyway-entry', 'edit-local', 'dismiss']]);
      await t.page.click('#rows .unkb [data-act="anyway-entry"]');
      await t.frame();
      assert.deepEqual(await t.confirm(), {text: DRAFT, buttons: ['Cancel', 'Send anyway']}, 'a draft in the terminal: the text is added to it');
      await t.page.click('#tray [data-act="anyway-go"]');
      await t.frame();
      assert.deepEqual(t.posts('sendAnyway').map(m => m.commandId), ['c9']);
      assert.deepEqual(t.posts('send'), [], 'not the composer\'s send');
      assert.deepEqual(await under(), [['open-terminal', 'edit-local', 'dismiss']], 'on its way: not offered twice');
      // The host's answer: a refusal of the new command is said in the tray.
      await t.result({receipt: 'refused', reason: 'not_overridable', message: 'no longer', anyway: true});
      assert.match((await t.said()).join(' | '), /Not sent · no longer/);
      // Not overridable: no Send anyway on it.
      await t.set([entry({commandId: 'c10', receipt: 'refused', reason: 'session_moved'})]);
      assert.deepEqual(await under(), [['open-terminal', 'edit-local', 'dismiss']]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: Send off for a reason the capabilities let be overridden: the line offers Send anyway; a draft in the terminal says it`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.page.fill('#composer-input', TEXT);
      const off = {mode: 'send', canSend: false, sendReason: 'draft_present', canStop: false, stopReason: 'not_working'};
      // Not listed in `overridable`: the sentence alone.
      await t.caps({available: [], unavailable: {'prompt.submit': 'draft_present'}}, off);
      assert.deepEqual(await t.said(), ["Codex's input box in the terminal has text you haven't sent Open terminal"]);
      assert.deepEqual(await t.anyways(), []);
      // Listed: Send anyway beside Open terminal.
      await t.caps({available: [], unavailable: {'prompt.submit': 'draft_present'}, overridable: ['prompt.submit']}, off);
      assert.deepEqual(await t.said(), ["Codex's input box in the terminal has text you haven't sent Open terminal Send anyway"]);
      await t.page.click('#tray .tb.hint [data-act="anyway"]');
      await t.frame();
      assert.deepEqual(await t.confirm(), {text: DRAFT, buttons: ['Cancel', 'Send anyway']});
      await t.page.click('#tray [data-act="anyway-go"]');
      await t.frame();
      assert.deepEqual(t.posts('send').map(m => [m.text, m.force]), [[TEXT, true]]);
      // An empty box: nothing to send, nothing asked.
      await t.result({receipt: 'refused', reason: 'draft_present', message: 'x', commandId: 'c4'});
      await t.page.fill('#composer-input', '');
      await t.page.click('#tray .tb.hint [data-act="anyway"]');
      await t.frame();
      assert.equal(await t.confirm(), null);
      assert.equal(t.posts('send').length, 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a device that may only view gets no Send anyway`, opts, async () => {
    const t = await setUp(engine, {readOnly: true});
    try {
      await t.page.evaluate(() => yahuiChat.apply({header: {capabilities: {available: [], unavailable: {'prompt.submit': 'view_only'}, overridable: ['prompt.submit']}}}));
      await t.set([entry({commandId: 'c9', receipt: 'refused', reason: 'screen_unknown', overridable: true, diagnosis: DIAG})]);
      assert.deepEqual(await t.anyways(), []);
      await t.page.evaluate(() => yahuiChat.act('anyway-entry', 'c9'));
      await t.frame();
      assert.equal(await t.confirm(), null);
      assert.deepEqual(t.posts('sendAnyway'), []);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: an answer card offers no Send anyway`, opts, async () => {
    const t = await setUp(engine);
    try {
      const req = {id: 'rq1', kind: 'permission', title: 'Run a command', options: [{id: 'o1', label: 'Allow', kind: 'allow_once'}, {id: 'o2', label: 'Deny', kind: 'reject_once'}]};
      await t.page.evaluate(r => yahuiChat.apply({header: {
        live: {activity: {state: 'idle'}, requests: [r], queue: [], schedules: [], settings: [], tasks: []},
        capabilities: {available: [], unavailable: {'prompt.submit': 'request_pending', 'request.answer': 'answer_in_terminal'}, overridable: ['prompt.submit']}}}), req);
      await t.frame();
      assert.ok(await t.page.$('.yx-card.req'), 'the card is drawn');
      assert.deepEqual(await t.page.$$eval('.yx-card.req [data-act^="anyway"]', es => es.length), 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the native box: Send anyway is an act of the status line and the hint; the box asks; its answer sends with force`, opts, async () => {
    const t = await setUp(engine, {native: true});
    try {
      await t.call('input', TEXT);
      await t.call('send');
      await t.result(Object.assign({}, UNKNOWN, {overridable: true, diagnosis: DIAG}));
      let s = await t.state();
      assert.deepEqual(s.status, {bad: true, head: 'Not sent', words: "Yahui doesn't support Codex 0.174 yet",
        acts: [{act: 'open-terminal', label: 'Open terminal'}, {act: 'anyway', label: 'Send anyway'}, {act: 'dismiss-receipt', label: 'Dismiss'}],
        details: DIAG});
      assert.equal(s.confirm, null);
      await t.call('act', 'anyway');
      s = await t.state();
      assert.deepEqual(s.confirm, {text: GENERIC});
      assert.equal(await t.page.$('#tray .tb.anyway'), null, 'the box asks, not the page');
      await t.call('act', 'anyway-cancel');
      assert.equal((await t.state()).confirm, null);
      await t.call('act', 'anyway');
      await t.call('act', 'anyway-go');
      assert.deepEqual(t.posts('send').map(m => [m.text, m.force === true]), [[TEXT, false], [TEXT, true]]);
      assert.equal((await t.state()).confirm, null);
      // The hint: Send anyway while the capabilities let it be overridden.
      await t.set([entry({commandId: 'c2', receipt: 'delivered'})]);
      await t.result({receipt: 'delivered', commandId: 'c2'});
      await t.set([]);
      await t.call('input', TEXT);
      await t.caps({available: [], unavailable: {'prompt.submit': 'menu_open'}, overridable: ['prompt.submit']},
        {mode: 'send', canSend: false, sendReason: 'menu_open', canStop: false, stopReason: 'not_working'});
      s = await t.state();
      assert.deepEqual(s.hint.acts, [{act: 'open-terminal', label: 'Open terminal'}, {act: 'anyway', label: 'Send anyway'}]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a launch on a screen Yahui doesn't recognise: the card names the version, holds the shape in Details and offers Send anyway`, opts, async () => {
    const t = await openPage({engine, width: 900, height: 800});
    try {
      await t.page.evaluate(m => { yahuiChat.setMeta(m); yahuiChat.reset({draftKey: 'machine-a/pane-3', draft: ''}); }, META);
      const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
      const setLaunch = async l => { await t.page.evaluate(l => yahuiChat.setLaunch(l), l); await t.frame(); };
      const card = () => t.page.$eval('.yx-card.lc-term', e => ({title: e.querySelector('.yx-title').textContent,
        acts: [...e.querySelectorAll('.yx-actions button')].map(b => b.textContent),
        shape: (e.querySelector('details.why-d .why-shape') || {}).textContent || null}));
      // Needs the terminal, may not be overridden: Open terminal only.
      await setLaunch({id: 'ln-6', agent: 'codex', state: 'needs_terminal', reason: 'first_run_setup'});
      assert.deepEqual((await card()).acts, ['Open terminal']);
      // Overridable, with a diagnosis.
      await setLaunch({id: 'ln-6', agent: 'codex', state: 'needs_terminal', reason: 'screen_unknown', overridable: true, diagnosis: DIAG});
      assert.deepEqual(await card(), {title: "Yahui doesn't support Codex 0.174 yet", acts: ['Open terminal', 'Send anyway'], shape: SHAPE});
      // An empty composer: nothing to send, nothing asked.
      await t.page.click('.yx-card.lc-term [data-act="anyway-launch"]');
      await t.frame();
      assert.equal(await t.page.$('#tray .tb.anyway'), null);
      // Text: asked, then launch.send with force.
      await t.page.fill('#composer-input', TEXT);
      await t.page.click('.yx-card.lc-term [data-act="anyway-launch"]');
      await t.frame();
      assert.equal(await t.page.$eval('#tray .tb.anyway span', e => e.textContent), GENERIC);
      await t.page.click('#tray [data-act="anyway-go"]');
      await t.frame();
      const sent = posts('launchSend');
      assert.deepEqual(sent.map(m => [m.launch_id, m.text, m.force]), [['ln-6', TEXT, true]]);
      assert.equal(await t.page.$eval('#composer-input', ta => ta.value), '', 'the message is on its way');
      assert.deepEqual(await t.page.$$eval('#tray .yx-qi.held', es => es.map(e => e.dataset.q)), ['sending']);
      // Refused again (overridable): back in the composer with "Not sent" and Send anyway.
      await t.page.evaluate(([id, diagnosis]) => yahuiChat.launchSendResult({id, receipt: 'refused', reason: 'screen_unknown', message: 'x', overridable: true, diagnosis}), [sent[0].id, DIAG]);
      await t.frame();
      assert.equal(await t.page.$eval('#composer-input', ta => ta.value), TEXT);
      assert.match(await t.page.$eval('#composer-st', e => e.innerText.replace(/\s+/g, ' ')), /Not sent ?· Yahui doesn't support Codex 0.174 yet/);
      assert.ok(await t.page.$('#composer-st [data-act="anyway"]'));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
