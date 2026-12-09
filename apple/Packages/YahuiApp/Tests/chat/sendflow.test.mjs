// node --test apple/Packages/YahuiApp/Tests/chat/sendflow.test.mjs
// Sending from the composer. Until the send is delivered its
// text stays in the composer, read-only, and Send shows its spinner; nothing
// is drawn in the tray. Delivered: the composer is cleared and the message is
// a user message in the transcript (the outbox's entry, until the agent's
// record shows it). Only a message the agent turns out to hold (`queue`) goes
// to the tray, with Send now. Refused: the text is editable again and the
// reason is said in the composer. Result unknown and Couldn't confirm
// delivery: the text stays in the composer with Check status / Unblock, or
// Retry / Dismiss; nothing is sent again by itself. The tray is watched for
// every change, so a row that shows for one render fails the test.
// Constructed protocol data only.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: true, stopReason: null};
const TEXT = 'Please also list the largest file.';
const live = (state, queue) => ({activity: {state}, requests: [], queue: queue || [], schedules: [], settings: [], tasks: []});
const entry = x => Object.assign({commandId: 'c1', kind: 'prompt.submit', text: TEXT, receipt: 'pending', resolved: false, unseen: false}, x);

async function setUp(engine, {phone = false, working = false, caps = ['prompt.submit', 'agent.interrupt']} = {}) {
  const t = await openPage(phone ? {engine, width: 390, height: 800, touch: true} : {engine, width: 900, height: 800});
  if (phone) {
    await t.page.evaluate(() => new Promise(r => {
      document.getElementById('pane').classList.add('v-body', 'phone');
      const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
    }));
  }
  const c = longConversation(2);
  c.agentName = 'Codex';
  c.live = live(working ? 'working' : 'idle');
  c.capabilities = {available: caps, unavailable: {}};
  await load(t.page, c);
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  await t.frame();
  // Every state the tray passes through, not only the last one.
  await t.page.evaluate(() => {
    window.__tray = [];
    const tray = document.querySelector('#tray');
    new MutationObserver(() => { const s = tray.innerText.replace(/\s+/g, ' ').trim(); if (s) window.__tray.push(s); })
      .observe(tray, {childList: true, subtree: true, characterData: true});
  });
  const set = async o => { await t.page.evaluate(o => yahuiChat.setOutbox(o), o); await t.frame(); };
  const result = async r => { await t.page.evaluate(r => yahuiChat.sendResult(r), r); await t.frame(); };
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  const composer = () => t.page.evaluate(() => {
    const ta = document.querySelector('#composer-input'), b = document.querySelector('#composer-send'), st = document.querySelector('#composer-st');
    return {value: ta.value, readOnly: ta.readOnly, disabled: ta.disabled, sending: b.classList.contains('sending'), sendDisabled: b.disabled,
      label: b.getAttribute('aria-label'), status: st && !st.hidden ? st.innerText.replace(/\s+/g, ' ').trim() : ''};
  });
  const tray = () => t.page.$eval('#tray', e => e.innerText.replace(/\s+/g, ' ').trim());
  const trayLog = () => t.page.evaluate(() => window.__tray);
  // The transcript's rows of user messages: [key, text, state of a send not yet recorded].
  const users = () => t.page.evaluate(() => [...document.querySelectorAll('#rows .row')].filter(r => r.querySelector('.node-user'))
    .map(r => [r.dataset.key, r.querySelector('.node-user').innerText.trim(), (r.querySelector('[data-sent]') || {dataset: {}}).dataset.sent || null]));
  const typeAndSend = async () => {
    await t.page.fill('#composer-input', TEXT);
    await t.page.press('#composer-input', 'Enter');
    await t.frame();
  };
  return Object.assign(t, {set, result, posts, composer, tray, trayLog, users, typeAndSend});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: sending keeps the text in a read-only composer; delivered, it is the user message; the tray stays empty`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.typeAndSend();
      assert.deepEqual(t.posts('send').map(m => m.text), [TEXT]);
      let c = await t.composer();
      assert.equal(c.value, TEXT, 'the text stays');
      assert.equal(c.readOnly, true, 'read-only while sending');
      assert.ok(c.sending && c.sendDisabled, 'Send shows its spinner and is off');
      assert.equal(c.label, 'Sending');
      // The host's outbox has the entry before the submission returns: not drawn anywhere else.
      await t.set([entry({})]);
      assert.deepEqual(await t.users(), [['p0', 'Prompt number 0', null], ['p1', 'Prompt number 1', null]]);
      await t.result({receipt: 'pending', commandId: 'c1'});
      c = await t.composer();
      assert.ok(c.value === TEXT && c.readOnly && c.sending, 'still sending until the receipt is final: ' + JSON.stringify(c));
      // Typing does nothing while it is read-only.
      await t.page.press('#composer-input', 'x');
      assert.equal((await t.composer()).value, TEXT);
      // Delivered: the composer is cleared, the message is in the transcript.
      await t.set([entry({receipt: 'delivered'})]);
      c = await t.composer();
      assert.deepEqual([c.value, c.readOnly, c.sending, c.status], ['', false, false, '']);
      assert.equal(t.posts('draft').at(-1).text, '', 'the saved draft is cleared');
      assert.deepEqual((await t.users()).at(-1), ['sent:c1', TEXT, 'delivered']);
      // The agent's record shows it: its own row takes the place of the outbox's.
      await t.page.evaluate(text => {
        yahuiChat.apply({header: {}, upserts: [JSON.stringify({id: 'u9', kind: 'user_message', position: String(99 * 256), revision: '1', turn_id: 'T9', blocks: [{type: 'text', body: {text}}]})]});
        yahuiChat.setOutbox([]);
      }, TEXT);
      await t.frame();
      const u = await t.users();
      assert.deepEqual(u.at(-1), ['u9', TEXT, null]);
      assert.equal(u.filter(x => x[1] === TEXT).length, 1, 'shown once');
      assert.deepEqual(await t.trayLog(), [], 'the tray never showed anything');
      assert.equal(t.posts('send').length, 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: delivered when the submission returns: no second copy while the receipt is on its way`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.typeAndSend();
      // The outbox push comes before the receipt: the text is in the composer only.
      await t.set([entry({receipt: 'delivered'})]);
      assert.equal((await t.composer()).value, TEXT);
      assert.equal((await t.users()).filter(x => x[1] === TEXT).length, 0, 'not in the transcript yet');
      await t.result({receipt: 'delivered', commandId: 'c1'});
      assert.equal((await t.composer()).value, '');
      assert.deepEqual((await t.users()).at(-1), ['sent:c1', TEXT, 'delivered']);
      // A delivered message the agent neither holds nor shows after its turn: said under it, dismissable.
      await t.set([entry({receipt: 'delivered', unseen: true})]);
      const row = t.page.locator('#rows .row[data-key="sent:c1"]');
      assert.match((await row.innerText()).replace(/\s+/g, ' '), /Not in the conversation · Codex doesn't show it Open terminal Dismiss/);
      await row.locator('[data-act="dismiss"]').click();
      assert.deepEqual(t.posts('dismiss').map(m => m.commandId), ['c1']);
      assert.deepEqual(await t.trayLog(), []);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: sent while the agent works and held by it: only then in the tray, with Send now`, opts, async () => {
    const t = await setUp(engine, {working: true, caps: ['prompt.submit', 'agent.interrupt', 'agent.steer']});
    try {
      await t.typeAndSend();
      await t.set([entry({receipt: 'delivered'})]);
      await t.result({receipt: 'delivered', commandId: 'c1'});
      assert.equal(await t.tray(), '', 'not queued (yet): no tray row');
      assert.deepEqual((await t.users()).at(-1), ['sent:c1', TEXT, 'delivered']);
      // The agent's queue shows it: the tray row, and not the transcript.
      await t.page.evaluate(text => yahuiChat.apply({header: {live: {activity: {state: 'working'}, requests: [], queue: [{id: 'q0', text: {text}, delivery: 'queued'}], schedules: [], settings: [], tasks: []}}}), TEXT);
      await t.set([entry({receipt: 'delivered', queue: 'queued'})]);
      assert.match(await t.tray(), /^Queued Please also list the largest file\. Send now$/);
      assert.equal((await t.users()).filter(x => x[0] === 'sent:c1').length, 0);
      await t.page.click('#tray [data-act="steer"]');
      assert.equal(t.posts('steer').length, 1);
      // Taken and recorded: gone from the tray.
      await t.page.evaluate(text => {
        yahuiChat.apply({header: {live: {activity: {state: 'working'}, requests: [], queue: [], schedules: [], settings: [], tasks: []}},
          upserts: [JSON.stringify({id: 'u9', kind: 'user_message', position: String(99 * 256), revision: '1', blocks: [{type: 'text', body: {text}}]})]});
        yahuiChat.setOutbox([]);
      }, TEXT);
      await t.frame();
      assert.equal(await t.tray(), '');
      const log = await t.trayLog();
      assert.ok(log.length > 0 && log.every(s => /^Queued /.test(s)), 'the tray showed the queued row and nothing else: ' + JSON.stringify(log));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: refused: the text is editable again and the reason is said in the composer`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.typeAndSend();
      await t.set([entry({receipt: 'refused', reason: 'binding_changed', message: 'x'})]);
      await t.result({receipt: 'refused', reason: 'binding_changed', message: 'x', commandId: 'c1'});
      let c = await t.composer();
      assert.deepEqual([c.value, c.readOnly, c.sending, c.sendDisabled], [TEXT, false, false, false]);
      assert.equal(c.status, 'Not sent · The agent or its session changed Dismiss');
      // The composer says it: the outbox's entry for it is let go (one line, not two).
      assert.deepEqual(t.posts('dismiss').map(m => m.commandId), ['c1']);
      await t.set([]);
      assert.equal((await t.users()).filter(x => x[1] === TEXT).length, 0);
      // Editable: the user changes it and sends again.
      await t.page.press('#composer-input', 'End');
      await t.page.keyboard.type(' Now.');
      assert.equal((await t.composer()).value, TEXT + ' Now.');
      await t.page.click('#composer-st [data-act="dismiss-receipt"]');
      assert.equal((await t.composer()).status, '');
      // A receipt that was pending and is refused later, from the outbox.
      await t.page.press('#composer-input', 'Enter');
      await t.set([entry({commandId: 'c2', text: TEXT + ' Now.'})]);
      await t.result({receipt: 'pending', commandId: 'c2'});
      assert.equal((await t.composer()).readOnly, true);
      await t.set([entry({commandId: 'c2', text: TEXT + ' Now.', receipt: 'refused', reason: 'input_busy', message: 'x'})]);
      c = await t.composer();
      assert.deepEqual([c.value, c.readOnly, c.sending], [TEXT + ' Now.', false, false]);
      assert.match(c.status, /^Not sent · /);
      assert.deepEqual(t.posts('dismiss').map(m => m.commandId), ['c1', 'c2']);
      assert.deepEqual(await t.trayLog(), []);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: result unknown: the text stays with Check status and Unblock; nothing is sent again`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.typeAndSend();
      await t.set([entry({receipt: 'unknown'})]);
      await t.result({receipt: 'unknown', commandId: 'c1'});
      // The write gate holds sending (capability outcome_unknown).
      await t.page.evaluate(() => yahuiChat.setComposer({canSend: false, sendReason: 'outcome_unknown'}));
      await t.frame();
      let c = await t.composer();
      assert.deepEqual([c.value, c.readOnly, c.sending, c.sendDisabled], [TEXT, true, false, true]);
      assert.equal(c.status, 'Result unknown · may or may not have reached Codex Check status Unblock');
      await t.page.click('#composer-st [data-act="check"]');
      assert.deepEqual(t.posts('check').map(m => m.commandId), ['c1']);
      // Still unknown after the check: as it was.
      await t.set([entry({receipt: 'unknown'})]);
      assert.match((await t.composer()).status, /^Result unknown/);
      await t.page.click('#composer-st [data-act="resolve"]');
      assert.deepEqual(t.posts('resolve').map(m => m.commandId), ['c1']);
      // Resolved: the entry leaves; the text is the user's again, editable, not sent.
      await t.set([]);
      await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
      await t.frame();
      c = await t.composer();
      assert.deepEqual([c.value, c.readOnly, c.status, c.sendDisabled], [TEXT, false, '', false]);
      assert.equal(t.posts('send').length, 1, 'never sent again by itself');
      assert.equal((await t.users()).filter(x => x[1] === TEXT).length, 0);
      // Unknown, then Check status finds it delivered: the composer is cleared, the message is in the transcript.
      await t.page.press('#composer-input', 'Enter');
      await t.result({receipt: 'unknown', commandId: 'c2'});
      await t.set([entry({commandId: 'c2', receipt: 'unknown'})]);
      await t.set([entry({commandId: 'c2', receipt: 'delivered'})]);
      assert.equal((await t.composer()).value, '');
      assert.deepEqual((await t.users()).at(-1), ['sent:c2', TEXT, 'delivered']);
      assert.deepEqual(await t.trayLog(), []);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the outbox and the record reach the page apart, either first: the message is drawn once throughout`, opts, async () => {
    const t = await setUp(engine);
    try {
      // How many user messages have this text, after every change of the transcript.
      await t.page.evaluate(() => {
        window.__seen = {};
        const rows = document.querySelector('#rows');
        new MutationObserver(() => {
          for (const e of rows.querySelectorAll('.node-user')) window.__seen[e.innerText.trim()] = 0;
          for (const e of rows.querySelectorAll('.node-user')) { const k = e.innerText.trim(); window.__seen[k]++; (window.__counts = window.__counts || []).push(k + '=' + window.__seen[k]); }
        }).observe(rows, {childList: true, subtree: true, characterData: true});
      });
      const counts = text => t.page.evaluate(text => (window.__counts || []).filter(s => s.startsWith(text + '=')).map(s => Number(s.slice(text.length + 1))), text);
      const record = (id, text, n) => t.page.evaluate(([id, text, n]) => yahuiChat.apply({header: {}, upserts: [JSON.stringify({id, kind: 'user_message', position: String(n * 256), revision: '1', blocks: [{type: 'text', body: {text}}]})]}), [id, text, n]);
      // The outbox first: the entry leaves before the record is drawn; the message stays until it is.
      await t.typeAndSend();
      await t.set([entry({receipt: 'delivered'})]);
      await t.result({receipt: 'delivered', commandId: 'c1'});
      await t.set([]);
      await t.frame();
      assert.deepEqual((await t.users()).at(-1), ['sent:c1', TEXT, 'delivered']);
      await record('u9', TEXT, 99);
      await t.frame();
      assert.deepEqual((await t.users()).at(-1), ['u9', TEXT, null]);
      // The record first: the entry is not drawn as a second copy.
      const T2 = 'And the smallest one.';
      await t.page.fill('#composer-input', T2);
      await t.page.press('#composer-input', 'Enter');
      await t.set([entry({commandId: 'c2', text: T2, receipt: 'delivered'})]);
      await t.result({receipt: 'delivered', commandId: 'c2'});
      assert.deepEqual((await t.users()).at(-1), ['sent:c2', T2, 'delivered']);
      await record('u10', T2, 100);
      await t.frame();
      assert.deepEqual((await t.users()).at(-1), ['u10', T2, null]);
      await t.set([]);
      assert.deepEqual((await t.users()).at(-1), ['u10', T2, null]);
      for (const x of [TEXT, T2]) {
        const c = await counts(x);
        assert.ok(c.length && c.every(n => n === 1), `${x}: drawn once at every change: ${c}`);
      }
      // Left the outbox and no record comes (another page let it go): not drawn for long.
      const T3 = 'One more.';
      await t.page.fill('#composer-input', T3);
      await t.page.press('#composer-input', 'Enter');
      await t.set([entry({commandId: 'c3', text: T3, receipt: 'delivered'})]);
      await t.result({receipt: 'delivered', commandId: 'c3'});
      await t.set([]);
      assert.deepEqual((await t.users()).at(-1), ['sent:c3', T3, 'delivered']);
      await t.page.waitForTimeout(2300);
      await t.frame();
      assert.deepEqual((await t.users()).at(-1), ['u10', T2, null]);
      assert.deepEqual(await t.trayLog(), []);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the page made again while its send's result is unknown: the composer follows it again`, opts, async () => {
    const t = await setUp(engine);
    try {
      // What the host gives a new page: the saved draft (the text sent), then its outbox.
      await t.page.evaluate(([c, text]) => {
        yahuiChat.reset({draftKey: 'k2', draft: text});
        yahuiChat.apply({header: {turns: c.turns, info: {}, live: null, capabilities: {available: ['prompt.submit'], unavailable: {}}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))});
      }, [longConversation(2), TEXT]);
      await t.set([entry({receipt: 'unknown'})]);
      let c = await t.composer();
      assert.deepEqual([c.value, c.readOnly], [TEXT, true]);
      assert.match(c.status, /^Result unknown · may or may not have reached Codex Check status Unblock$/);
      assert.equal((await t.users()).filter(x => x[1] === TEXT).length, 0);
      // Another text in the composer: not its send; the message is in the transcript with what is known.
      await t.page.evaluate(() => yahuiChat.reset({draftKey: 'k3', draft: 'something else'}));
      await t.page.evaluate(c => yahuiChat.apply({header: {turns: c.turns, info: {}, live: null, capabilities: {}, has_more: false}, upserts: c.items.map(i => JSON.stringify(i))}), longConversation(2));
      await t.set([entry({receipt: 'unknown'})]);
      c = await t.composer();
      assert.deepEqual([c.value, c.readOnly, c.status], ['something else', false, '']);
      assert.deepEqual((await t.users()).at(-1), ['sent:c1', TEXT, 'unknown']);
      assert.match(await t.page.locator('#rows .row[data-key="sent:c1"] .unkb').innerText(), /^Result unknown/);
      assert.equal(t.posts('send').length, 0);
      assert.deepEqual(await t.trayLog(), []);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a stop on its way dims Stop, no tray row; refused, the tray says it, not the composer`, opts, async () => {
    const t = await setUp(engine, {working: true});
    try {
      await t.page.click('#composer-send');
      assert.equal(t.posts('stop').length, 1);
      const stop = {commandId: 's1', kind: 'agent.interrupt', text: null, receipt: 'pending', resolved: false, unseen: false};
      await t.set([stop]);
      assert.deepEqual(await t.page.$eval('#composer-send', b => [b.getAttribute('aria-label'), b.classList.contains('stopping')]), ['Stop response', true]);
      await t.set([Object.assign({}, stop, {receipt: 'delivered'})]);
      assert.equal(await t.page.$eval('#composer-send', b => b.classList.contains('stopping')), true);
      assert.equal(await t.tray(), '');
      // Refused before there was a command: "Not sent" with the tray's lines, the composer's own line stays empty.
      await t.set([]);
      await t.result({receipt: 'refused', reason: 'not_working', message: 'x', stop: true});
      assert.match(await t.tray(), /^Not sent · /);
      assert.equal((await t.composer()).status, '');
      assert.equal(await t.page.$eval('#composer-send', b => b.classList.contains('stopping')), false);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: phone: the spinner, the status inside the composer, the message in the transcript, no tray`, opts, async () => {
    const t = await setUp(engine, {phone: true});
    try {
      await t.typeAndSend();
      let c = await t.composer();
      assert.ok(c.readOnly && c.sending, JSON.stringify(c));
      const b = await t.page.locator('#composer-send').boundingBox();
      assert.ok(b && b.width >= 32 && b.height >= 32, 'Send keeps its size: ' + JSON.stringify(b));
      await t.set([entry({receipt: 'unknown'})]);
      await t.result({receipt: 'unknown', commandId: 'c1'});
      const box = await t.page.locator('#composer').boundingBox(), st = await t.page.locator('#composer-st').boundingBox(),
        ta = await t.page.locator('#composer-input').boundingBox();
      assert.ok(st.x >= box.x - 0.5 && st.x + st.width <= box.x + box.width + 0.5 && st.y >= box.y - 0.5, 'inside the composer: ' + JSON.stringify([st, box]));
      assert.ok(st.y + st.height <= ta.y + 1, 'above the text: ' + JSON.stringify([st, ta]));
      for (const a of ['check', 'resolve']) {
        const r = await t.page.evaluate(a => { const e = document.querySelector(`#composer-st [data-act="${a}"]`), s = getComputedStyle(e, '::after'); return [parseFloat(s.width), parseFloat(s.height)]; }, a);
        assert.ok(r[0] >= 44 && r[1] >= 44, `${a}: a 44 pt target: ${r}`);
      }
      await t.page.click('#composer-st [data-act="resolve"]');
      await t.set([]);
      c = await t.composer();
      assert.deepEqual([c.value, c.readOnly, c.status], [TEXT, false, '']);
      await t.page.press('#composer-input', 'Enter');
      await t.result({receipt: 'delivered', commandId: 'c2'});
      await t.set([entry({commandId: 'c2', receipt: 'delivered'})]);
      assert.equal((await t.composer()).value, '');
      assert.deepEqual((await t.users()).at(-1), ['sent:c2', TEXT, 'delivered']);
      assert.deepEqual(await t.trayLog(), []);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
