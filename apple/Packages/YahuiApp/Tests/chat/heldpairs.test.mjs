// node --test apple/Packages/YahuiApp/Tests/chat/heldpairs.test.mjs
// The agent's held messages (`live.queue`) and this page's sends are paired at most one to one. A held
// message that names its command (`command_id`) pairs with that send only; one that names none pairs by its
// exact text (white space run together, no prefix), with one send at most. So one send never hides several
// held messages of the same text, a held message whose text only starts the same never marks a send as held,
// a send the record already shows is never drawn again as Queued, and a held message whose `delivery` is
// neither `queued` nor `steer` is not drawn. Constructed protocol data only. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: true, stopReason: null};
const TEXT = 'Please also list the largest file.';
const entry = x => Object.assign({commandId: 'c1', kind: 'prompt.submit', text: TEXT, receipt: 'delivered', resolved: false, unseen: false}, x);
const live = queue => ({activity: {state: 'working'}, requests: [], queue, schedules: [], settings: [], tasks: []});

async function setUp(engine) {
  const t = await openPage({engine, width: 900, height: 800});
  const c = longConversation(2);
  c.live = live([]);
  c.capabilities = {available: ['prompt.submit', 'agent.interrupt'], unavailable: {}};
  await load(t.page, c);
  await t.page.evaluate(m => yahuiChat.setMeta(m), {agentName: 'Codex', agentKind: 'codex', provider: 'codex', machine: 'm', home: '/h', markHtml: ''});
  await t.page.evaluate(c => yahuiChat.setComposer(c), SEND);
  await t.frame();
  const flat = s => s.replace(/\s+/g, ' ').trim();
  const tray = async () => { await t.frame(); return flat(await t.page.$eval('#tray', e => e.innerText)); };
  const dock = async () => { await t.frame(); return t.page.$$eval('#dock-activity .yx-qi', es => es.map(e => e.querySelector('.state').textContent + ' ' + e.querySelector('.tx').textContent)); };
  const sent = async () => { await t.frame(); return t.page.evaluate(() => [...document.querySelectorAll('#rows [data-sent]')].map(e => [e.closest('.row').dataset.key, e.dataset.sent])); };
  const set = async o => { await t.page.evaluate(o => yahuiChat.setOutbox(o), o); await t.frame(); };
  const agentQueue = async q => { await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(q)); await t.frame(); };
  return Object.assign(t, {tray, dock, sent, set, agentQueue});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: two held messages of the same text and one send: the send takes one, the other stays in the dock`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.set([entry({})]);
      await t.agentQueue([{id: 'screen:0', text: {text: TEXT}, delivery: 'queued'}, {id: 'screen:1', text: {text: TEXT}, delivery: 'queued'}]);
      assert.match(await t.tray(), /^Queued Please also list the largest file\./);
      assert.deepEqual(await t.dock(), [`At agent ${TEXT}`]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a held message whose text only starts the same does not mark the send as held`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.set([entry({})]);
      await t.agentQueue([{id: 'screen:0', text: {text: 'Please also list'}, delivery: 'queued'}]);
      assert.equal(await t.tray(), '');
      assert.deepEqual(await t.sent(), [['sent:c1', 'delivered']]);
      assert.deepEqual(await t.dock(), ['At agent Please also list']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a held message that names a command pairs by it alone`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.set([entry({})]);
      // Another command's message with the same text: not this send's.
      await t.agentQueue([{id: 'q0', text: {text: TEXT}, delivery: 'queued', command_id: 'c-other'}]);
      assert.equal(await t.tray(), '');
      assert.deepEqual(await t.sent(), [['sent:c1', 'delivered']]);
      assert.deepEqual(await t.dock(), [`At agent ${TEXT}`]);
      // Its own, whatever text the agent shows: held, and not in the dock.
      await t.agentQueue([{id: 'q0', text: {text: 'Please also…'}, delivery: 'steer', command_id: 'c1'}]);
      assert.match(await t.tray(), /^Steering /);
      assert.deepEqual(await t.dock(), []);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a send the record already shows is not drawn again as Queued`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.set([entry({})]);
      assert.deepEqual(await t.sent(), [['sent:c1', 'delivered']]);
      // The record shows it; the agent's queue shows a message of the same text (another one, or a stale read).
      await t.page.evaluate(([text, l]) => yahuiChat.apply({header: {live: l},
        upserts: [JSON.stringify({id: 'u9', kind: 'user_message', position: String(99 * 256), revision: '1', blocks: [{type: 'text', body: {text}}]})]}),
        [TEXT, live([{id: 'screen:0', text: {text: TEXT}, delivery: 'queued'}])]);
      assert.equal(await t.tray(), '');
      assert.deepEqual(await t.sent(), [], 'the record\'s message stands for it');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a held message with a delivery word other than queued or steer is not drawn`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.agentQueue([{id: 'q0', text: {text: 'then run the linters'}, delivery: 'queue'}, {id: 'q1', text: {text: 'and the tests'}}]);
      assert.deepEqual(await t.dock(), []);
      // Nor does it mark a send as held.
      await t.set([entry({text: 'then run the linters'})]);
      assert.equal(await t.tray(), '');
      assert.deepEqual(await t.sent(), [['sent:c1', 'delivered']]);
      await t.agentQueue([{id: 'q0', text: {text: 'then run the linters'}, delivery: 'queued'}]);
      assert.match(await t.tray(), /^Queued then run the linters/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
