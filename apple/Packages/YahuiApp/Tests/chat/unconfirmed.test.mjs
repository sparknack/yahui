// node --test apple/Packages/YahuiApp/Tests/chat/unconfirmed.test.mjs
// A send whose delivery the client could not confirm (the outbox entry's
// `unconfirmed`, 03.03 §9: the client stopped following the command without
// a final record) says "Couldn't confirm delivery", where it used to read
// "Sending" forever: the composer's own send in the composer, its text kept;
// a message in the transcript under it; a stop or an edit in
// the tray. It is not a failure ("Not delivered") and does not disappear by
// itself: Retry asks the host to send the same text again as a new command
// (once per click; the composer follows the new one), Dismiss lets it go (the
// composer's text is the user's again). The agent's state settling it: it was
// delivered. An edit of held messages or an answer offers Dismiss only; a
// view-only page offers no Retry. Constructed protocol data only.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: true, stopReason: null};
const TEXT = 'Please also list the largest file.';
const entry = x => Object.assign({commandId: 'c1', kind: 'prompt.submit', text: TEXT, receipt: 'pending', resolved: false, unseen: false}, x);

async function setUp(engine) {
  const t = await openPage({engine, width: 900, height: 800});
  const c = longConversation(2);
  c.agentName = 'Codex';
  c.capabilities = {available: ['prompt.submit', 'agent.interrupt'], unavailable: {}};
  await load(t.page, c);
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  await t.frame();
  const tray = () => t.page.$eval('#tray', e => e.innerText.replace(/\s+/g, ' ').trim());
  const set = async o => { await t.page.evaluate(o => yahuiChat.setOutbox(o), o); await t.frame(); };
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  const result = async r => { await t.page.evaluate(r => yahuiChat.sendResult(r), r); await t.frame(); };
  const composer = () => t.page.evaluate(() => {
    const ta = document.querySelector('#composer-input'), b = document.querySelector('#composer-send'), st = document.querySelector('#composer-st');
    return {value: ta.value, readOnly: ta.readOnly, sending: b.classList.contains('sending'), status: st && !st.hidden ? st.innerText.replace(/\s+/g, ' ').trim() : ''};
  });
  const sent = () => t.page.evaluate(() => [...document.querySelectorAll('#rows [data-sent]')].map(e => [e.closest('.row').dataset.key, e.dataset.sent]));
  const typeAndSend = async () => { await t.page.fill('#composer-input', TEXT); await t.page.press('#composer-input', 'Enter'); await t.frame(); };
  return Object.assign(t, {tray, set, posts, result, composer, sent, typeAndSend});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: the composer's send unconfirmed: its text stays with Retry and Dismiss; Retry follows the new command`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.typeAndSend();
      await t.set([entry({})]);
      await t.result({receipt: 'pending', commandId: 'c1'});
      await t.set([entry({unconfirmed: 'source_lost'})]);
      let c = await t.composer();
      assert.deepEqual([c.value, c.readOnly, c.sending], [TEXT, true, false]);
      assert.equal(c.status, "Couldn't confirm delivery · Codex may not have it Retry Dismiss");
      // Retry: the host sends it again as a new command; the composer follows that one.
      await t.page.click('#composer-st [data-act="retry"]');
      assert.deepEqual(t.posts('retry').map(m => m.commandId), ['c1']);
      assert.equal(t.posts('send').length, 1, 'not a second send from the composer');
      c = await t.composer();
      assert.deepEqual([c.value, c.readOnly, c.sending, c.status], [TEXT, true, true, '']);
      await t.set([entry({commandId: 'c2'})]);
      await t.result({retry: true, receipt: 'pending', commandId: 'c2'});
      assert.deepEqual(await t.sent(), [], 'the old entry and the new one: in the composer only');
      await t.set([entry({commandId: 'c2', receipt: 'delivered'})]);
      c = await t.composer();
      assert.deepEqual([c.value, c.readOnly], ['', false]);
      assert.deepEqual(await t.sent(), [['sent:c2', 'delivered']]);
      // Another one: Dismiss lets it go; the text is the user's again, not sent.
      await t.set([]);
      await t.typeAndSend();
      await t.set([entry({commandId: 'c3', unconfirmed: 'limit_passed'})]);
      await t.result({receipt: 'pending', commandId: 'c3'});
      assert.match((await t.composer()).status, /^Couldn't confirm delivery/);
      await t.page.click('#composer-st [data-act="dismiss"]');
      assert.deepEqual(t.posts('dismiss').map(m => m.commandId), ['c3']);
      await t.set([]);
      c = await t.composer();
      assert.deepEqual([c.value, c.readOnly, c.status], [TEXT, false, '']);
      // Another one: the agent's state settles it (03.03 §9): it was delivered, the record shows it.
      await t.page.press('#composer-input', 'Enter');
      await t.set([entry({commandId: 'c4', unconfirmed: 'client_stopped'})]);
      await t.result({receipt: 'pending', commandId: 'c4'});
      await t.set([]);
      assert.equal((await t.composer()).value, '');
      assert.equal(t.posts('send').length, 3);
      assert.equal(await t.tray(), '');
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: a message in the transcript unconfirmed: said under it, Retry once per click, Dismiss`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.set([entry({commandId: 'c1', unconfirmed: 'source_lost'})]);
      assert.equal(await t.tray(), '');
      const row = t.page.locator('#rows .row[data-key="sent:c1"]');
      assert.match((await row.innerText()).replace(/\s+/g, ' '), /largest file\. Couldn't confirm delivery · Codex may not have it Retry Dismiss$/);
      assert.deepEqual(await t.sent(), [['sent:c1', 'unconfirmed']]);
      await row.locator('[data-act="retry"]').click();
      await row.locator('[data-act="retry"]').click();
      assert.deepEqual(t.posts('retry').map(m => m.commandId), ['c1']);
      assert.equal(t.posts('send').length, 0, 'not a send from the composer');
      // The new command takes its place, then the record shows it.
      await t.set([entry({commandId: 'c2'})]);
      assert.deepEqual(await t.sent(), [['sent:c2', 'pending']]);
      await t.set([entry({commandId: 'c2', receipt: 'delivered'})]);
      assert.deepEqual(await t.sent(), [['sent:c2', 'delivered']]);
      await t.set([entry({commandId: 'c3', unconfirmed: 'limit_passed'})]);
      await t.page.locator('#rows .row[data-key="sent:c3"] [data-act="dismiss"]').click();
      assert.deepEqual(t.posts('dismiss').map(m => m.commandId), ['c3']);
      assert.equal(await t.tray(), '');
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: a stop and an edit unconfirmed; a view-only page has no Retry`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.set([entry({commandId: 's1', kind: 'agent.interrupt', text: null, unconfirmed: 'machine_removed'}),
        entry({commandId: 'e1', kind: 'agent.edit_queued', text: null, unconfirmed: 'source_lost'})]);
      const rows = await t.page.$$eval('#tray [data-unconfirmed]', rs => rs.map(r => r.innerText.replace(/\s+/g, ' ').trim()));
      assert.deepEqual(rows, [
        "Couldn't confirm delivery · Stop · Codex may not have it Retry Dismiss",
        "Couldn't confirm delivery · Edit queued message · Codex may not have it Dismiss",
      ]);
      await t.page.click('#tray [data-act="retry"][data-target="s1"]');
      assert.deepEqual(t.posts('retry').map(m => m.commandId), ['s1']);
      await t.page.evaluate(() => yahuiChat.setMeta({agentName: 'Codex', readOnly: true}));
      await t.set([entry({unconfirmed: 'client_stopped'})]);
      assert.match(await t.page.locator('#rows .row[data-key="sent:c1"] .unkb').innerText(), /^Couldn't confirm delivery[^]*\sDismiss$/);
      assert.equal(await t.page.locator('[data-act="retry"]').count(), 0);
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });
}
