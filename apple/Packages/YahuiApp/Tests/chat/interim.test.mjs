// node --test apple/Packages/YahuiApp/Tests/chat/interim.test.mjs
// An agent's message is never dimmed: a running turn's interim messages and those in
// an opened "Worked" fold have the final message's text colour; their size and indent stay; the fold's
// summary and tool rows stay quiet.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip} from './pagekit.mjs';

const text = s => [{type: 'text', body: {text: s}}];
function conversation(state) {
  let p = 0;
  const at = (turn, x) => Object.assign({position: String(++p * 256), revision: '1', turn_id: turn, created_at: '2026-01-01T10:00:00Z'}, x);
  return {
    items: [
      at('T0', {id: 'u0', kind: 'user_message', blocks: text('Earlier')}),
      at('T0', {id: 'a0', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('An earlier final answer.')}),
      at('T1', {id: 'u1', kind: 'user_message', blocks: text('Build it')}),
      at('T1', {id: 'm1', kind: 'assistant_message', phase: 'commentary', blocks: text('Building now, then the tests.')}),
      at('T1', {id: 'c1', kind: 'tool_call', name: 'exec_command', tool_kind: 'execute', state: state === 'running' ? 'running' : 'succeeded',
        call_id: 'k', locations: [], display: {type: 'shell', command: 'make'}}),
    ],
    turns: [{id: 'T0', position: '1', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000},
      {id: 'T1', position: '600', revision: '1', state, outcome: state === 'ended' ? 'completed' : null}],
  };
}

test('an interim message has the final message\'s text colour while live; folded at the end, out of view', {skip}, async () => {
  const t = await openPage({width: 900, height: 900});
  try {
    await load(t.page, conversation('running'));
    await t.frame();
    const colour = sel => t.page.locator(sel).first().evaluate(e => getComputedStyle(e).color);
    const final = await colour('.row[data-key="a0"] .ans');
    const live = await colour('.row[data-key="m1"] .wmsg');
    assert.equal(live, final, 'the same text colour as a final message');
    const size = await t.page.locator('.row[data-key="m1"] .wmsg').evaluate(e => getComputedStyle(e).fontSize);
    assert.equal(size, '12.5px', 'its own size stays');
    // The turn ends: the message folds into "Worked" (closed by default); opened, still the same colour.
    await load(t.page, conversation('ended'));
    await t.frame();
    assert.equal(await t.page.locator('.wmsg').count(), 0, 'folded, closed');
    await t.page.click('.wk-h');
    await t.frame();
    assert.equal(await colour('.wk-b .wmsg'), final, 'in an opened fold too');
    // The fold's summary line stays quiet.
    assert.notEqual(await colour('.wk-h .meta, .wk-h'), final);
    assert.deepEqual(t.errors, []);
  } finally { await t.browser.close(); }
});
