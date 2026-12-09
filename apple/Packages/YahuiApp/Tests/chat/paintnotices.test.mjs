// node --test apple/Packages/YahuiApp/Tests/chat/paintnotices.test.mjs
// Latency traces (protocol/latency-traces.md): with the host's switch on (yahuiChat.setLatencyTracing(true))
// the page posts `painted {what, …}` once the frame showing what a traced action waits for is drawn: the
// conversation after a load (`pane.open`), a send's record in the place of its outbox entry (`message.send`,
// its command), a request card gone (`request.answer`, its request), after Stop the agent no longer working
// (`agent.stop`), the older messages asked for (`history.older`, how many; 0 when none came). One per case;
// off (the default), none. Constructed protocol data only. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, longConversation, skip, skipWebKit} from './pagekit.mjs';

const TEXT = 'Please also list the largest file.';
const SEND = {mode: 'send', canSend: true, sendReason: null, canStop: true, stopReason: null};
const live = (state, requests) => ({activity: {state}, requests: requests || [], queue: [], schedules: [], settings: [], tasks: []});
const entry = x => Object.assign({commandId: 'c1', kind: 'prompt.submit', text: TEXT, receipt: 'pending', resolved: false, unseen: false}, x);
const question = {
  id: 'rq_q', kind: 'question', title: 'Question',
  options: [{id: 'o1', label: 'Red', kind: 'submit'}, {id: 'o2', label: 'Green', kind: 'submit'}],
  questions: [{id: 'q1', text: 'Which color?', options: [{id: 'o1', label: 'Red'}, {id: 'o2', label: 'Green'}], multi_select: false, allows_text: false}],
};
const text = s => [{type: 'text', body: {text: s}}];

async function setUp(engine) {
  const t = await openPage({engine, width: 900, height: 700});
  const parse = m => typeof m === 'string' ? JSON.parse(m) : m;
  const posts = type => t.posted.map(parse).filter(m => m.type === type);
  const painted = () => posts('painted').map(({type, ...m}) => m);
  const ev = async (fn, arg) => { await t.page.evaluate(fn, arg); await t.frame(); };
  return Object.assign(t, {posts, painted, ev});
}

/** Every traced moment the page sees, in turn; `seen(n)`: the notices after each step (checked when on). */
async function walk(t, seen) {
  const conv = longConversation(2);
  conv.live = live('idle');
  conv.capabilities = {available: ['prompt.submit', 'agent.interrupt'], unavailable: {}};
  // A load: its first frame.
  await load(t.page, conv);
  await t.frame();
  await seen(['pane.open']);
  await t.ev(c => yahuiChat.setComposer(c), SEND);

  // A send: its entry drawn as delivered, then the agent's record in its place.
  await t.page.fill('#composer-input', TEXT);
  await t.page.press('#composer-input', 'Enter');
  await t.frame();
  await t.ev(o => yahuiChat.setOutbox(o), [entry({})]);
  await t.ev(r => yahuiChat.sendResult(r), {receipt: 'pending', commandId: 'c1'});
  await t.ev(o => yahuiChat.setOutbox(o), [entry({receipt: 'delivered'})]);
  assert.ok(await t.page.locator('#rows .row[data-key="sent:c1"]').count(), 'the entry is drawn');
  await seen([]);
  await t.ev(text => {
    yahuiChat.apply({header: {}, upserts: [JSON.stringify({id: 'u9', kind: 'user_message', position: String(99 * 256), revision: '1', turn_id: 'T1', blocks: [{type: 'text', body: {text}}]})]});
    yahuiChat.setOutbox([]);
  }, TEXT);
  await t.frame();
  await seen([{what: 'message.send', commandId: 'c1'}]);

  // A request: its card drawn, then gone (answered anywhere).
  await t.ev(l => yahuiChat.apply({header: {live: l, capabilities: {available: ['request.answer'], unavailable: {'prompt.submit': 'request_pending'}}}}), live('idle', [question]));
  assert.equal(await t.page.locator('#dock-activity .yx-card.req').count(), 1);
  await seen([]);
  await t.ev(l => yahuiChat.apply({header: {live: l, capabilities: {available: ['prompt.submit', 'agent.interrupt'], unavailable: {}}}}), live('idle'));
  await t.frame();
  await seen([{what: 'request.answer', requestId: 'rq_q'}]);

  // Stop: pressed while the agent works; its end is the frame that shows it no longer working.
  await t.ev(l => yahuiChat.apply({header: {live: l}}), live('working'));
  await t.page.click('#composer-send');
  await t.frame();
  assert.equal(t.posts('stop').length, 1);
  await seen([]);
  await t.ev(l => yahuiChat.apply({header: {live: l}}), live('idle'));
  await t.frame();
  await seen(['agent.stop']);

  // Older messages: asked for at the top, three came; asked again, none came.
  await t.ev(() => { yahuiChat.apply({header: {has_more: true}}); yahuiChat.scrollToTop(); });
  await t.frame();
  assert.equal(t.posts('loadEarlier').length, 1);
  await seen([]);
  await t.ev(turns => {
    const older = [16, 32, 48].map((p, i) => JSON.stringify({id: 'o' + i, kind: 'user_message', position: String(p), revision: '1', turn_id: 'Told', blocks: [{type: 'text', body: {text: 'Older ' + i}}]}));
    yahuiChat.apply({header: {has_more: false, turns: [{id: 'Told', position: '8', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000}, ...turns]}, upserts: older});
    yahuiChat.setLoading(false);
  }, conv.turns);
  await t.frame();
  await seen([{what: 'history.older', items: 3}]);
  await t.ev(() => { yahuiChat.apply({header: {has_more: true}}); yahuiChat.scrollToTop(); });
  await t.frame();
  assert.equal(t.posts('loadEarlier').length, 2);
  await t.ev(() => yahuiChat.setLoading(false));
  await t.frame();
  await seen([{what: 'history.older', items: 0}]);

  // An empty conversation loaded: its first frame too.
  await load(t.page, {items: [], turns: [], live: live('idle'), capabilities: {available: ['prompt.submit'], unavailable: {}}});
  await t.frame();
  await seen(['pane.open']);
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: off (the default): no notices`, opts, async () => {
    const t = await setUp(engine);
    try {
      await walk(t, async () => {});
      assert.deepEqual(t.painted(), []);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: on: one notice per traced moment, after the frame that shows it`, opts, async () => {
    const t = await setUp(engine);
    try {
      await t.page.evaluate(() => yahuiChat.setLatencyTracing(true));
      let n = 0;
      await walk(t, async want => {
        const all = t.painted();
        assert.deepEqual(all.slice(n), want.map(w => typeof w === 'string' ? {what: w} : w));
        n = all.length;
      });
      // Off again: nothing more.
      await t.page.evaluate(() => yahuiChat.setLatencyTracing(false));
      await load(t.page, longConversation(1));
      await t.frame();
      assert.equal(t.painted().length, n);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
