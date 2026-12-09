// node --test apple/Packages/YahuiApp/Tests/chat/usage.test.mjs
// Token usage and cost (`turn.usage`, `info.usage`: 03.03 §8, #27), drawn where the page already
// gives a turn's and the session's facts, each only when the source reports it:
// - an ended turn's Worked line ends with its tokens and cost ("· 10k tokens · $0.21"): the
//   source's total, else its input and output added; every known part in the tooltip. A turn
//   without work (no Worked line) gives them under its answer. A running turn: nothing yet.
// The session's totals (`info.usage`) are not drawn: the composer shows no cost and no token count
// of the session, on the Mac and on the iPhone; a turn's usage stays on the turn.
// No usage: nothing anywhere. CONSTRUCTED data, Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
let p = 0;
const at = (turn, x) => Object.assign({position: String(++p * 256), revision: '1', turn_id: turn, created_at: '2026-01-01T10:00:00Z'}, x);
const shell = (turn, id, cmd) => at(turn, {id, kind: 'tool_call', name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'k' + id, locations: [], display: {type: 'shell', command: cmd, exit_code: 0}});
const USAGE = {input_tokens: 8200, output_tokens: 1900, cache_read_tokens: 110000, cache_write_tokens: 4000, reasoning_tokens: 2400, cost: {amount: 0.21, currency: 'USD'}};

/** A turn with work (two tools, then the answer); `state` and `usage` of its turn as given. */
function worked(state, usage) {
  p = 0;
  const items = [at('T1', {id: 'u1', kind: 'user_message', blocks: text('Anchor the menu.')}), shell('T1', 'c1', 'rg menu'), shell('T1', 'c2', 'make test'),
    at('T1', {id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Done.')})];
  const turn = Object.assign({id: 'T1', position: '256', revision: '1', state, started_at: '2026-01-01T10:00:00Z'},
    state === 'ended' ? {outcome: 'completed', duration_ms: 62000} : {}, usage ? {usage} : {});
  return {items, turns: [turn]};
}
/** A turn with no work: the prompt and the answer. */
function plain(usage) {
  p = 0;
  return {items: [at('T1', {id: 'u1', kind: 'user_message', blocks: text('Hi')}), at('T1', {id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Hello.')})],
    turns: [Object.assign({id: 'T1', position: '256', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 3000}, usage ? {usage} : {})]};
}

const foldLine = page => page.evaluate(() => {
  const h = document.querySelector('.wk-h'), u = h && h.querySelector('.tt .use');
  return h && {text: h.querySelector('.tt').textContent, use: u && {text: u.textContent, title: u.title}, aria: h.getAttribute('aria-label')};
});
/** What the composer says of the session's usage: its words, and every title and label in it. */
const composerUse = page => page.evaluate(() => {
  const box = document.getElementById('composer');
  const said = [...box.querySelectorAll('*')].flatMap(e => [e.getAttribute('title'), e.getAttribute('aria-label')]).filter(Boolean).join('\n');
  return {nodes: box.querySelectorAll('.mc-use').length, text: box.textContent, said};
});

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: an ended turn's Worked line ends with its tokens and cost, parts in the tooltip; none without usage or while running`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, worked('ended', USAGE));
      await t.frame();
      const a = await foldLine(t.page);
      assert.equal(a.text, 'Worked for 1m 02s · 2 tools · 10k tokens · $0.21', 'input and output added when the source gives no total');
      assert.equal(a.use.text, '10k tokens · $0.21');
      assert.deepEqual(a.use.title.split('\n'), ['Input 8k', 'Output 2k', 'Cache read 110k', 'Cache write 4k', 'Thinking 2k', 'Cost $0.21']);
      assert.match(a.aria, /^Worked for 1m 02s, 2 tools, 10k tokens, \$0\.21, collapsed$/);

      // The source's own total wins; a part it does not give is not in the tooltip; no cost: none drawn.
      await load(t.page, worked('ended', {input_tokens: 2900000, output_tokens: 200000, total_tokens: 3100000}));
      await t.frame();
      const b = await foldLine(t.page);
      assert.equal(b.use.text, '3.1M tokens');
      assert.deepEqual(b.use.title.split('\n'), ['Input 2.9M', 'Output 200k', 'Total 3.1M']);

      // Cost alone; a cost under a cent is not "$0.00"; a unit that is no currency code is kept as given.
      await load(t.page, worked('ended', {cost: {amount: 0.003, currency: 'USD'}}));
      await t.frame();
      assert.equal((await foldLine(t.page)).use.text, '<$0.01');
      await load(t.page, worked('ended', {cost: {amount: 12.5, currency: 'credits'}}));
      await t.frame();
      assert.equal((await foldLine(t.page)).use.text, '12.5 credits');

      await load(t.page, worked('ended', null));
      await t.frame();
      const c = await foldLine(t.page);
      assert.equal(c.text, 'Worked for 1m 02s · 2 tools', 'no usage: the line as before');
      assert.equal(c.use, null);

      // Running: the turn's usage is drawn when it ends (sources add to it at every step).
      await load(t.page, worked('running', USAGE));
      await t.frame();
      assert.equal(await t.page.evaluate(() => document.querySelectorAll('.use').length), 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a turn without work gives its usage under its answer; none without usage`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, plain({input_tokens: 1200, output_tokens: 300, cost: {amount: 0.02, currency: 'USD'}}));
      await t.frame();
      const foot = () => t.page.evaluate(() => {
        const f = document.querySelector('.row[data-key="a1"] .msg-f'), u = f && f.querySelector('.use');
        return f && {use: u && {text: u.textContent, title: u.title}};
      });
      const a = await foot();
      assert.ok(a && a.use, 'a footer with the usage');
      assert.equal(a.use.text, '2k tokens · $0.02');
      assert.deepEqual(a.use.title.split('\n'), ['Input 1k', 'Output 300', 'Cost $0.02']);
      assert.equal(await t.page.evaluate(() => document.querySelectorAll('.wk-h').length), 0, 'no Worked line');

      // The ended turn's usage changes (a new revision): the answer's footer follows.
      await t.page.evaluate(() => yahuiChat.apply({header: {turns: [{id: 'T1', position: '256', revision: '2', state: 'ended', outcome: 'completed', duration_ms: 3000,
        usage: {input_tokens: 1200, output_tokens: 900, cost: {amount: 0.03, currency: 'USD'}}}]}}));
      await t.frame();
      assert.deepEqual((await foot()).use, {text: '2k tokens · $0.03', title: 'Input 1k\nOutput 900\nCost $0.03'});

      await load(t.page, plain(null));
      await t.frame();
      assert.equal(await foot(), null, 'no usage (and no time or copy): no footer');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the composer shows no session totals, on the Mac and on the iPhone; the turn's usage stays`, {skip: sk}, async () => {
    for (const phone of [false, true]) {
      const t = await openPage(phone ? {width: 390, height: 800, engine, touch: true} : {engine});
      try {
        if (phone) await t.page.evaluate(() => new Promise(r => {
          document.getElementById('pane').classList.add('v-body', 'phone');
          document.documentElement.dataset.platform = 'phone';
          const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
        }));
        const where = phone ? 'iPhone' : 'Mac';
        await load(t.page, Object.assign(worked('ended', USAGE), {info: {settings: [{category: 'model', value: 'model-a'}, {category: 'effort', value: 'high'}],
          context: {used_tokens: 122000, window_tokens: 200000},
          usage: {input_tokens: 412000, output_tokens: 48000, cache_read_tokens: 3100000, total_tokens: 86000000, cost: {amount: 4.86, currency: 'USD'}}}}));
        await t.page.evaluate(() => yahuiChat.setComposer({mode: 'send', canSend: true, canStop: false}));
        await t.frame();
        const a = await composerUse(t.page);
        assert.equal(a.nodes, 0, `${where}: no session usage element`);
        assert.doesNotMatch(a.text, /tokens|\$|86M/, `${where}: no session total in the composer`);
        assert.doesNotMatch(a.said, /Session usage|tokens|\$4\.86|Input 412k/, `${where}: none in a tooltip or label`);
        assert.equal((await foldLine(t.page)).use.text, '10k tokens · $0.21', `${where}: the turn's usage is drawn`);

        // Totals that grow: still nothing.
        await t.page.evaluate(() => yahuiChat.apply({header: {info: {context: {used_tokens: 122000, window_tokens: 200000}, usage: {total_tokens: 91000000}}}}));
        await t.frame();
        assert.doesNotMatch((await composerUse(t.page)).text, /tokens|91M/, `${where}: still nothing`);
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    }
  });
}
