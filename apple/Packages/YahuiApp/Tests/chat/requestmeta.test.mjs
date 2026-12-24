// node --test apple/Packages/YahuiApp/Tests/chat/requestmeta.test.mjs
// What a request card says besides its question (03.03 §6):
// - `deadline`: the time left, counting down; on the option the source then
//   chooses by itself (`default_option`), else in the card's kicker; the time
//   it falls due in the tooltip. A default without a deadline draws nothing.
// - `blocking: false` (the agent keeps working while it waits): the kicker's
//   quiet dot, and the tool call it is about is not marked as waiting.
// - `RequestOption.scope` / `rule`: under an "always" option, what it saves
//   and where; on a card answered in the terminal, the scope after the label.
// Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, firstMessage, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const Q = require('../../Sources/ChatHost/Resources/Chat/requests.js');

const caps = {available: ['request.answer'], unavailable: {'prompt.submit': 'request_pending'}};
const inTerminal = {available: [], unavailable: {'prompt.submit': 'request_pending', 'request.answer': 'answer_in_terminal'}};
const env = extra => Object.assign({agentName: 'Agent', readOnly: false, capabilities: caps, answer: {}, now: 1000}, extra);
const soon = s => new Date(Date.now() + s * 1000).toISOString();

const question = extra => Object.assign({
  id: 'rq_q', kind: 'question', title: 'Cache size',
  questions: [{id: 'q1', text: 'How large may the cache grow?', options: [{id: 'small', label: '64 MB'}, {id: 'big', label: '512 MB'}]}],
  options: [{id: 'small', label: '64 MB', kind: 'submit'}, {id: 'big', label: '512 MB', kind: 'submit'}],
}, extra);
const permission = extra => Object.assign({
  id: 'rq_p', kind: 'permission', title: 'Bash', subject: {command: 'make proto'},
  options: [{id: 'y', label: 'Yes', kind: 'allow_once'},
    {id: 'ya', label: "Yes, and don't ask again", kind: 'allow_always', description: 'For this command', scope: 'This project', rule: 'Bash(make:*)'},
    {id: 'n', label: 'No', kind: 'reject_once'}],
}, extra);

test('card: the deadline, the option chosen at it, blocking, an option\'s scope and rule', () => {
  let c = Q.card(question({deadline: '2030-01-01T10:00:00Z', default_option: 'small'}), env());
  assert.equal(c.deadline, '2030-01-01T10:00:00Z');
  assert.deepEqual(c.options.map(o => o.deflt), [true, false]);
  assert.equal(c.blocking, true, 'a request blocks unless it says otherwise');
  c = Q.card(question({default_option: 'small', blocking: false}), env());
  assert.deepEqual(c.options.map(o => o.deflt), [false, false], 'no deadline: nothing is chosen by itself');
  assert.equal(c.deadline, null);
  assert.equal(c.blocking, false);
  c = Q.card(permission(), env());
  assert.deepEqual(c.options.map(o => [o.scope, o.rule]), [[null, null], ['This project', 'Bash(make:*)'], [null, null]]);
});

test('a request that does not block leaves its tool call unmarked', () => {
  const r = question({tool_call: 'c1'});
  assert.equal(Q.asking([r], 'c1'), 'Waiting for your answer');
  assert.equal(Q.asking([Object.assign({}, r, {blocking: false})], 'c1'), null);
});

const live = (...requests) => ({activity: {state: 'idle'}, requests, queue: [], schedules: [], settings: [], tasks: []});
const secs = s => { const m = /^(\d+):(\d{2})$/.exec(s || ''); return m ? +m[1] * 60 + +m[2] : NaN; };

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: a deadline counts down on the option chosen at it, else in the kicker`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {...firstMessage(), live: live(question({deadline: soon(95), default_option: 'small'})), capabilities: caps});
      await t.frame();
      const card = t.page.locator('#dock-activity .yx-card.req');
      const due = card.locator('.yx-choice[data-opt="small"] .rq-due');
      assert.equal(await due.count(), 1, 'on the default choice');
      assert.equal(await card.locator('.rq-due').count(), 1, 'only there');
      assert.match(await due.getAttribute('title'), /^64 MB at \d{1,2}:\d{2} unless you answer$/, 'the choice\'s label');
      const first = secs(await due.locator('[data-until]').textContent());
      assert.ok(first > 85 && first <= 95, 'the time left: ' + first);
      await t.page.waitForTimeout(2200);
      const later = secs(await due.locator('[data-until]').textContent());
      assert.ok(later < first, `counts down: ${first} → ${later}`);
      // The choice with the countdown is as tall as the one without it.
      const hs = await card.locator('.yx-choice').evaluateAll(cs => cs.map(c => Math.round(c.getBoundingClientRect().height)));
      assert.equal(hs[0], hs[1], 'heights ' + hs);

      // A permission: on the button the source then presses.
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(permission({deadline: soon(30), default_option: 'n'})));
      await t.frame();
      assert.equal(await card.locator('[data-act="answer"][data-opt="n"] .rq-due [data-until]').count(), 1);
      assert.equal(await card.locator('.yx-kicker .rq-due').count(), 0);

      // No default: in the kicker, its time in the tooltip.
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(permission({deadline: soon(30)})));
      await t.frame();
      const k = card.locator('.yx-kicker .rq-due');
      assert.equal(await k.count(), 1);
      assert.match(await k.getAttribute('title'), /^Until \d{1,2}:\d{2}$/);
      assert.match(await k.locator('[data-until]').textContent(), /^0:[0-3]\d$/);

      // A default without a deadline: nothing counts.
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(permission({default_option: 'n'})));
      await t.frame();
      assert.equal(await card.locator('.rq-due').count(), 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a request that does not block has the quiet dot; its tool call is not waiting`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      const text = s => [{type: 'text', body: {text: s}}];
      const items = [
        {id: 'u1', kind: 'user_message', turn_id: 'T1', position: '256', revision: '1', blocks: text('Go')},
        {id: 'c1', kind: 'tool_call', turn_id: 'T1', position: '512', revision: '1', name: 'AskUserQuestion', tool_kind: 'other', state: 'running', call_id: 'c1', locations: [], display: {type: 'question', questions: [{id: 'q1', text: 'How large may the cache grow?'}]}},
      ];
      const turns = [{id: 'T1', position: '256', revision: '1', state: 'running', started_at: soon(-10)}];
      const conv = blocking => ({items, turns, live: Object.assign(live(question(Object.assign({tool_call: 'c1'}, blocking === false ? {blocking} : {}))), {activity: {state: 'working', since: soon(-10)}}), capabilities: caps});
      const dot = () => t.page.locator('#dock-activity .yx-card.req .yx-kicker .yx-dot').getAttribute('class');
      const toolEnd = () => t.page.evaluate(() => { const r = document.querySelector('.wk-r[data-target="c1"]'); return r ? r.textContent : ''; });

      await load(t.page, conv(true));
      await t.frame();
      assert.equal(await dot(), 'yx-dot');
      assert.match(await toolEnd(), /Waiting for your answer/);

      await load(t.page, conv(false));
      await t.frame();
      assert.equal(await dot(), 'yx-dot idle');
      assert.doesNotMatch(await toolEnd(), /Waiting for your answer/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: an "always" option says what it saves and where`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {...firstMessage(), live: live(permission()), capabilities: caps});
      await t.frame();
      const card = t.page.locator('#dock-activity .yx-card.req');
      const small = card.locator('[data-act="answer"][data-opt="ya"] small');
      assert.equal(await small.textContent(), 'For this command · This project · Bash(make:*)');
      assert.equal(await small.locator('code.rule').textContent(), 'Bash(make:*)');
      assert.equal(await card.locator('[data-act="answer"][data-opt="y"] small').count(), 0, 'nothing under an option without them');

      // Answered in the terminal: the scope after the option's label.
      await load(t.page, {...firstMessage(), live: live(permission({unavailable: 'answer_in_terminal'})), capabilities: inTerminal});
      await t.frame();
      assert.equal(await card.locator('.why').first().textContent(), "Yes · Yes, and don't ask again (This project) · No");
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
