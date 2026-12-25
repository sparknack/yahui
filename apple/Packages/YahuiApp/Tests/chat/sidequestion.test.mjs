// node --test apple/Packages/YahuiApp/Tests/chat/sidequestion.test.mjs
// A side question (03.03 §3 `side_question`): a question the user asked beside the conversation and its answer, in
// no turn. Drawn where it sits as a quiet block of its own: "Aside", the question in the user's words, the answer as
// Markdown; never a user bubble nor the agent's answer, never in a work fold, no actions of its own. Inside a turn it
// does not cut the turn in two (one fold, one working line, the turn's reply still its reply).
// CONSTRUCTED items, Chromium and WebKit. YAHUI_SHOTS=<dir> saves a screenshot of the conversation, light and dark.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
globalThis.marked = require('../../Sources/ChatHost/Resources/Chat/vendor/marked.min.js');
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');
const R = require('../../Sources/ChatHost/Resources/Chat/render.js');

let pos = 0;
const it = (kind, extra) => Object.assign({id: kind[0] + (++pos), kind, position: String(pos * 256), revision: '1', created_at: '2026-01-01T12:48:00Z'}, extra);
const text = s => [{type: 'text', body: {text: s}}];
const LONG = 'The cache is keyed by the runtime epoch, so a restart drops it. '.repeat(14) + '\n\n- `pages.go` reads it\n- `cache.go` holds it';
const aside = (id, extra) => it('side_question', Object.assign({id, state: 'completed', asked_at: '2026-01-01T12:47:30Z'}, extra));

/** Ended turn T1 with an aside between its tools; running turn T2 whose ask call waits, asides between its two
 *  messages and after its last item; an aside with the answer only, a running one, a long one. */
function conversation() {
  pos = 0;
  const items = [
    it('user_message', {turn_id: 'T1', blocks: text('Tidy the page cache.')}),
    it('tool_call', {turn_id: 'T1', name: 'read', tool_kind: 'read', state: 'succeeded', call_id: 'c1', locations: [], display: {type: 'read', path: 'cache.go'}}),
    aside('sq1', {question: {text: 'Where does the cache live?'}, answer: {text: 'In `cache.go`, behind **one** lock.'}}),
    it('tool_call', {turn_id: 'T1', name: 'edit', tool_kind: 'edit', state: 'succeeded', call_id: 'c2', locations: []}),
    it('assistant_message', {turn_id: 'T1', phase: 'answer', final: true, blocks: text('Done: one lock now.')}),
    aside('sq2', {answer: {text: 'It runs on the main branch.'}}),
    it('user_message', {turn_id: 'T2', blocks: text('Now the keys.')}),
    it('assistant_message', {turn_id: 'T2', phase: 'commentary', blocks: text('One choice first.')}),
    it('tool_call', {turn_id: 'T2', name: 'ask', tool_kind: 'other', state: 'running', call_id: 'c3', locations: []}),
    aside('sq3', {question: {text: 'Why one lock?'}, answer: {text: LONG}}),
    it('assistant_message', {turn_id: 'T2', phase: 'commentary', blocks: text('Waiting for your choice.')}),
    aside('sq4', {state: 'running', question: {text: 'And the old keys?'}}),
  ];
  const turns = {T1: {id: 'T1', position: '256', revision: '1', state: 'ended', outcome: 'completed'},
    T2: {id: 'T2', position: '1792', revision: '1', state: 'running', started_at: '2026-01-01T12:48:00Z'}};
  return {items, turns};
}
const live = {activity: {state: 'working', since: '2026-01-01T12:48:00Z'}};

test('projection: each aside a row of its own where it sits; neither turn cut in two', () => {
  const c = conversation();
  const {rows} = P.project({items: c.items, turns: c.turns, live});
  const types = rows.map(r => r.type);
  assert.deepEqual(types.filter(t => t !== 'top'), ['user', 'fold', 'side_question', 'answer', 'side_question', 'user', 'answer', 'fold', 'side_question', 'answer', 'side_question', 'working']);
  // The ended turn: one fold holding both tools, the aside after it, the reply still the reply.
  const fold = rows.find(r => r.type === 'fold');
  assert.deepEqual(fold.items.map(x => x.id), ['t2', 't4']);
  assert.ok(rows.find(r => r.key === 'a5').final, 'the turn reply');
  // One working line for the running turn, after its last aside; keys unique.
  assert.equal(rows.filter(r => r.type === 'working').length, 1);
  assert.equal(new Set(rows.map(r => r.key)).size, rows.length);
  assert.ok(!rows.some(r => (r.items || []).some(x => x.kind === 'side_question')), 'never in a fold');
});

test('projection: an aside last while the turn only waits on its prompt keeps "Waiting for"', () => {
  pos = 0;
  const items = [it('user_message', {turn_id: 'T1', blocks: text('Go.')}), aside('sq', {state: 'running', question: {text: 'Quick one?'}})];
  const {rows} = P.project({items, turns: {T1: {id: 'T1', position: '256', revision: '1', state: 'running'}}, live, agentName: 'omp'});
  assert.equal(rows[rows.length - 1].label, 'Waiting for omp…');
});

const ctx = {ui: {isOpen: () => false, more: () => 0}, agentName: 'omp', content: () => null, request() {}, md: new Map()};
const html = item => R.renderRow({key: item.id, type: 'side_question', ver: '1', item}, ctx);

test('render: "Aside", the question as words, the answer as Markdown; no bubble, no answer box, no actions', () => {
  const h = html({id: 'sq1', kind: 'side_question', state: 'completed', question: {text: 'Where <b>?'}, answer: {text: 'In `cache.go`, **one** lock.'}, asked_at: '2026-01-01T12:47:30Z'});
  assert.match(h, /^<div class="side-q" role="note" aria-label="Aside"><div class="sq-h"><b>Aside<\/b><span class="sp"><\/span><span class="t">[^<]+<\/span><\/div>/);
  assert.match(h, /<div class="sq-q">Where &lt;b&gt;\?<\/div>/);
  assert.match(h, /<div class="sq-a assistant-markdown">.*<code>cache\.go<\/code>.*<strong>one<\/strong>/s);
  assert.doesNotMatch(h, /node-user|class="ans|data-item|<button|data-act/);
});

test('render: answer only, running without an answer, failed', () => {
  const only = html({id: 'a', kind: 'side_question', state: 'completed', answer: {text: 'Yes.'}});
  assert.doesNotMatch(only, /sq-q/);
  assert.match(only, /sq-a/);
  const running = html({id: 'b', kind: 'side_question', state: 'running', question: {text: 'Why?'}});
  assert.match(running, /<span class="sq-st"><span class="dots"[^>]*>(<i><\/i>){3}<\/span>Answering…<\/span>/);
  assert.doesNotMatch(running, /sq-a/);
  const failed = html({id: 'c', kind: 'side_question', state: 'failed', question: {text: 'Why?'}});
  assert.match(failed, /^<div class="side-q bad"/);
  assert.match(failed, /No answer/);
  assert.doesNotMatch(html({id: 'd', kind: 'side_question', state: 'unknown', answer: {text: 'x'}}), /sq-st/);
});

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: the asides drawn in place, apart from the turn, the long answer wrapped in the pane`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    for (const colorScheme of ['light', 'dark']) {
      const t = await openPage({engine, width: 560, height: 1400, media: {colorScheme}});
      try {
        const c = conversation();
        await load(t.page, Object.assign({provider: 'omp', agentName: 'omp', live}, {items: c.items, turns: Object.values(c.turns)}));
        await t.page.evaluate(s => document.documentElement.dataset.theme = s, colorScheme);
        await t.frame(); await t.frame();
        const got = await t.page.evaluate(() => [...document.querySelectorAll('#rows .side-q')].map(b => {
          const r = b.getBoundingClientRect(), a = b.querySelector('.sq-a');
          return {label: b.querySelector('.sq-h b').textContent, q: b.querySelector('.sq-q') && b.querySelector('.sq-q').textContent,
            a: a && a.innerText.trim().slice(0, 20).trim(), inFold: !!b.closest('.wk'), bubble: !!b.closest('.node-user, .ans'),
            actions: b.querySelectorAll('button, a.lnk, [data-act]').length, wraps: b.scrollWidth <= b.clientWidth + 1, h: r.height,
            rule: getComputedStyle(b).borderLeftStyle};
        }));
        assert.equal(got.length, 4);
        assert.deepEqual(got.map(g => g.q), ['Where does the cache live?', null, 'Why one lock?', 'And the old keys?']);
        assert.deepEqual(got.map(g => g.a), ['In cache.go, behind', 'It runs on the main', 'The cache is keyed b', null]);
        for (const g of got) {
          assert.equal(g.label, 'Aside');
          assert.ok(!g.inFold && !g.bubble, 'not in a fold, not a bubble or an answer');
          assert.equal(g.actions, 0, 'no actions of its own');
          assert.ok(g.wraps, 'nothing wider than the pane');
          assert.equal(g.rule, 'solid');
        }
        assert.ok(got[2].h > got[0].h * 3, 'the long answer is drawn whole');
        // The selection copies the words like other text.
        const sel = await t.page.evaluate(() => { const q = document.querySelector('#rows .side-q .sq-q'); const r = document.createRange(); r.selectNodeContents(q); getSelection().removeAllRanges(); getSelection().addRange(r); return String(getSelection()); });
        assert.equal(sel, 'Where does the cache live?');
        if (process.env.YAHUI_SHOTS) await t.page.screenshot({path: `${process.env.YAHUI_SHOTS}/sidequestion-${engine}-${colorScheme}.png`, fullPage: true});
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    }
  });
}
