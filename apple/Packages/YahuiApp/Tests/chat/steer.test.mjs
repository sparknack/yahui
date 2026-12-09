// node --test apple/Packages/YahuiApp/Tests/chat/steer.test.mjs
// A message sent while the agent works: on its way and
// delivered it is a user message in the transcript, never in the tray. Only
// once the agent holds it (the outbox's `queue`, or the agent's queue showing
// it first) is it in the tray: Queued (until its turn ends) with "Send now"
// where the agent has a steer gesture (`agent.steer`) → Steering ("Will be
// sent at the next opening": agy's alt+m does not send at once) → gone once
// the record shows it. A message the agent neither holds nor shows after its
// turn: "Not in the conversation" with Dismiss, under it in the transcript.
// Held messages the outbox shows are not listed twice in the dock; "Send now"
// is 44 pt tall on the phone.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: true, stopReason: null};
const TEXT = 'Please also list the largest file.';
const live = queue => ({activity: {state: 'working'}, requests: [], queue, schedules: [], settings: [], tasks: []});
const entry = x => Object.assign({commandId: 'c1', kind: 'prompt.submit', text: TEXT, receipt: 'delivered', resolved: false, unseen: false}, x);

async function setUp(engine, {phone = false, steer = true, claude = false} = {}) {
  const t = await openPage(phone ? {engine, width: 390, height: 800, touch: true} : {engine, width: 900, height: 800});
  if (phone) {
    await t.page.evaluate(() => new Promise(r => {
      document.getElementById('pane').classList.add('v-body', 'phone');
      const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
    }));
  }
  const c = longConversation(2);
  c.agentName = claude ? 'Claude Code' : 'Antigravity CLI';
  if (claude) c.provider = 'claude';
  c.live = live([{id: 'screen:0', text: {text: TEXT}, delivery: 'queued'}]);
  c.capabilities = {available: ['prompt.submit', 'agent.interrupt'].concat(steer ? ['agent.steer'] : []), unavailable: {}};
  await load(t.page, c);
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  await t.frame();
  const tray = () => t.page.$eval('#tray', e => e.innerText.replace(/\s+/g, ' ').trim());
  const set = async o => { await t.page.evaluate(o => yahuiChat.setOutbox(o), o); await t.frame(); };
  const posts = type => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === type);
  // The transcript's sends not recorded yet: [row key, state].
  const sent = () => t.page.evaluate(() => [...document.querySelectorAll('#rows [data-sent]')].map(e => [e.closest('.row').dataset.key, e.dataset.sent]));
  const agentQueue = q => t.page.evaluate(q => yahuiChat.apply({header: {live: {activity: {state: 'working'}, requests: [], queue: q, schedules: [], settings: [], tasks: []}}}), q);
  return Object.assign(t, {tray, set, posts, sent, agentQueue});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: on its way and delivered in the transcript → Queued with Send now → Steering → settled`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.agentQueue([]);
      await t.set([entry({receipt: 'pending'})]);
      assert.equal(await t.tray(), '');
      assert.deepEqual(await t.sent(), [['sent:c1', 'pending']]);
      // Typed, the agent's queue not seen yet: the user message.
      await t.set([entry({})]);
      assert.equal(await t.tray(), '');
      assert.deepEqual(await t.sent(), [['sent:c1', 'delivered']]);
      // The agent's queue shows it before the outbox says so: in the tray, not the transcript.
      await t.agentQueue([{id: 'screen:0', text: {text: TEXT}, delivery: 'queued'}]);
      await t.frame();
      assert.match(await t.tray(), /^Queued .*largest file\. Send now$/);
      assert.deepEqual(await t.sent(), []);
      await t.set([entry({queue: 'queued'})]);
      assert.match(await t.tray(), /^Queued .*largest file\. Send now$/);
      // Not listed twice: the dock leaves it to the tray.
      assert.equal(await t.page.locator('#dock-activity .yx-qi').count(), 0);
      await t.page.click('#tray .yx-steer');
      assert.equal(t.posts('steer').length, 1);
      await t.set([entry({queue: 'steer'})]);
      const s = await t.tray();
      assert.match(s, /^Steering .*Will be sent at the next opening$/);
      assert.doesNotMatch(s, /Send now|immediately/);
      // Recorded: the entry leaves; nothing held is left.
      await t.page.evaluate(() => yahuiChat.apply({header: {live: {activity: {state: 'working'}, requests: [], queue: [], schedules: [], settings: [], tasks: []}}}));
      await t.set([]);
      assert.equal(await t.tray(), '');
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: no steer gesture, no button; a message held by the agent from the terminal`, opts, async () => {
    const t = await setUp(engine, {steer: false});
    try {
      await t.set([entry({queue: 'queued'})]);
      assert.match(await t.tray(), /^Queued /);
      assert.equal(await t.page.locator('.yx-steer').count(), 0);
      // A message typed in the terminal (not Yahui's): the dock lists it.
      await t.set([]);
      assert.equal(await t.page.locator('#dock-activity .yx-qi').count(), 1);
      assert.equal(await t.page.locator('.yx-steer').count(), 0);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: a message the agent no longer holds nor shows can be dismissed`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.agentQueue([]);
      await t.set([entry({unseen: true})]);
      assert.equal(await t.tray(), '');
      const row = t.page.locator('#rows .row[data-key="sent:c1"]');
      assert.match((await row.innerText()).replace(/\s+/g, ' '), /largest file\. Not in the conversation · Antigravity CLI doesn't show it Open terminal Dismiss$/);
      await row.locator('[data-act="dismiss"]').click();
      assert.deepEqual(t.posts('dismiss').map(m => m.commandId), ['c1']);
      // Let go: gone at once, before the outbox says so.
      await t.frame();
      assert.deepEqual(await t.sent(), []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: Claude Code: Send now says it goes now; Queued → settled, never Steering`, opts, async () => {
    const t = await setUp(engine, {claude: true});
    try {
      await t.set([entry({queue: 'queued'})]);
      const title = await t.page.$eval('#tray .yx-steer', b => b.title);
      assert.match(title, /^Claude Code sends it now, into this turn/);
      assert.doesNotMatch(title, /next opening/);
      await t.page.click('#tray .yx-steer');
      assert.equal(t.posts('steer').length, 1);
      // ctrl+enter sends at once: the records settle it, no Steering state.
      await t.page.evaluate(() => yahuiChat.apply({header: {live: {activity: {state: 'working'}, requests: [], queue: [], schedules: [], settings: [], tasks: []}}}));
      await t.set([]);
      assert.equal(await t.tray(), '');
      assert.deepEqual(t.errors, []);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: agy: Send now says the next opening`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.set([entry({queue: 'queued'})]);
      assert.match(await t.page.$eval('#tray .yx-steer', b => b.title), /next opening/);
    } finally {
      await t.browser.close();
    }
  });

  test(`${engine}: phone: Send now is 44 pt tall`, opts, async () => {
    const t = await setUp(engine, {phone: true});
    try {
      await t.set([entry({queue: 'queued'})]);
      const b = await t.page.locator('#tray .yx-steer').boundingBox();
      assert.ok(b && b.height >= 44 && b.width >= 44, JSON.stringify(b));
    } finally {
      await t.browser.close();
    }
  });
}
