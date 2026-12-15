// node --test apple/Packages/YahuiApp/Tests/chat/finalanswer.test.mjs
// A reply the agent's record marks as final (`final`: Codex final_answer,
// Claude Code end_turn, opencode / pi stop) stays the turn's visible reply
// when work of the same turn is recorded after it (a background command
// ending a few seconds later, a late tool start, several late events, a
// task finishing): the late work joins the turn's one Worked fold above the
// reply, its count updated. Without a mark the positional rule stays (the
// last answer after the last tool). Made-up items; the live part in
// headless Chromium.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');

let pos = 0;
const it = (kind, extra) => Object.assign({id: kind[0] + (++pos), kind, position: String(pos * 256), revision: '1', turn_id: 't1'}, extra);
const tool = (state, extra) => it('tool_call', Object.assign({name: 'Bash', tool_kind: 'execute', state, call_id: 'c' + pos, locations: []}, extra));
const turn = extra => Object.assign({id: 't1', position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 62000}, extra);
const reply = extra => it('assistant_message', Object.assign({blocks: [], phase: 'answer', final: true}, extra));
const types = rows => rows.map(r => r.type);
const finalRow = rows => rows.find(r => r.final);

test('a marked reply stays the reply when a tool completes after it', () => {
  pos = 0;
  const items = [it('user_message', {blocks: []}), tool('succeeded'), reply(), tool('succeeded')];
  const {rows} = P.project({items, turns: {t1: turn()}});
  assert.deepEqual(types(rows), ['top', 'user', 'fold', 'answer']);
  assert.equal(finalRow(rows).item.id, 'a3');
  assert.equal(rows[2].items.length, 2, 'the late tool is in the fold');
  assert.match(rows[2].summary.text, /2 tools$/);
});

test('late starts, several late events and a task notice: fold above, reply last of the content', () => {
  pos = 0;
  const items = [it('user_message', {blocks: []}), tool('succeeded'), reply(), tool('running'), it('reasoning', {visibility: 'full', body: {text: 'hm'}}), tool('succeeded'),
    it('task_notice', {task_id: 'x', state: 'completed', title: 'build'})];
  const {rows} = P.project({items, turns: {t1: turn()}});
  assert.deepEqual(types(rows), ['top', 'user', 'fold', 'answer', 'task_notice']);
  assert.equal(rows[2].items.length, 4);
  // The turn has ended; the late call still runs: what runs, not Working.
  assert.equal(rows[2].summary.text, 'Worked · 3 tools · 1 running');
});

test('a reply with no tools before it and a late tool after: the fold goes above the reply', () => {
  pos = 0;
  const items = [it('user_message', {blocks: []}), reply(), tool('succeeded')];
  const {rows} = P.project({items, turns: {t1: turn()}});
  assert.deepEqual(types(rows), ['top', 'user', 'fold', 'answer']);
  assert.ok(rows[3].final);
});

test('a running turn: late work is drawn above the marked reply', () => {
  pos = 0;
  const items = [it('user_message', {blocks: []}), tool('succeeded'), reply(), tool('running')];
  const live = {activity: {state: 'working'}, requests: [], queue: [], tasks: []};
  const {rows} = P.project({items, live, turns: {t1: turn({state: 'running', outcome: null})}});
  const t = types(rows).filter(x => x !== 'working');
  assert.deepEqual(t, ['top', 'user', 'fold', 'answer']);
  assert.equal(rows[2].items.length, 2, 'one run: the tool before the reply and the late one');
});

test('Claude Code, opencode and pi marks work the same; an unmarked answer keeps the positional rule', () => {
  for (const kind of ['claude', 'opencode', 'pi']) {
    pos = 0;
    const items = [it('user_message', {blocks: []}), tool('succeeded', {name: kind}), reply(), tool('succeeded')];
    assert.deepEqual(types(P.project({items, turns: {t1: turn()}}).rows), ['top', 'user', 'fold', 'answer'], kind);
  }
  // No mark (agy, older Codex): the answer before the last tool is work.
  pos = 0;
  const items = [it('user_message', {blocks: []}), tool('succeeded'), reply({final: undefined}), tool('succeeded')];
  const {rows} = P.project({items, turns: {t1: turn()}});
  assert.deepEqual(types(rows), ['top', 'user', 'fold']);
  assert.equal(rows[2].items.length, 3);
  // Two marked replies (a reply, more work, a second reply): the last is the reply.
  pos = 0;
  const two = [it('user_message', {blocks: []}), tool('succeeded'), reply(), tool('succeeded'), reply()];
  const r2 = P.project({items: two, turns: {t1: turn()}}).rows;
  assert.deepEqual(types(r2), ['top', 'user', 'fold', 'answer']);
  assert.equal(finalRow(r2).item.id, 'a5');
});

test('the page: a late tool arriving while the reply is read leaves the reply visible and in place', {skip}, async () => {
  const {browser, page, errors, frame, dbg} = await openPage({width: 800, height: 600});
  try {
    const text = s => [{type: 'text', body: {text: s}}];
    let p = 0;
    const at = x => Object.assign({position: String(++p * 256), revision: '1', created_at: '2026-01-01T10:00:00Z', turn_id: 'T1'}, x);
    const items = [
      at({id: 'u1', kind: 'user_message', blocks: text('Run the build')}),
      at({id: 'c1', kind: 'tool_call', name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'k1', locations: [], display: {type: 'shell', command: 'make &', exit_code: 0}}),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('The build is running in the background.\n\n' + 'Details. '.repeat(60))}),
    ];
    const turns = [{id: 'T1', position: '256', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 3000}];
    await load(page, {items, turns});
    await page.evaluate(() => yahuiChat.reveal('a1'));
    await frame();
    const top = () => page.evaluate(() => { const r = document.querySelector('.row[data-key="a1"]'); return r ? r.getBoundingClientRect().top : null; });
    const y0 = await top();
    assert.ok(y0 != null);
    assert.match(await page.textContent('.wk-h'), /1 tool/);
    // The background command ends a few seconds later (a new record of the same turn).
    await page.evaluate(x => yahuiChat.apply({upserts: [JSON.stringify(x)]}),
      at({id: 'c2', kind: 'tool_call', name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'k2', locations: [], display: {type: 'shell', command: 'make', exit_code: 0}}));
    const d = await dbg();
    assert.ok(!d.types.fold || d.types.fold === 1, 'one fold');
    assert.match(await page.textContent('.wk-h'), /2 tools/);
    const y1 = await top();
    assert.ok(y1 != null, 'the reply is still a row of its own (not folded)');
    assert.ok(Math.abs(y1 - y0) < 2, `the reply did not move (${y1 - y0}px)`);
    assert.ok(await page.isVisible('.row[data-key="a1"]'));
    assert.deepEqual(errors, []);
  } finally {
    await browser.close();
  }
});
