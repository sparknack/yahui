// node --test apple/Packages/YahuiApp/Tests/chat/hookevents.test.mjs
// Settings › Appearance › Chat › "Show hook events" (off by default; `showHooks` in the
// projection's state and the page's meta): `hook` items are left out at display time and leave
// nothing behind; the folds of a running turn a hook split stay one; a hidden blocked Stop hook
// still makes the answer it stopped after interim; fold counts do not change. Constructed
// protocol data; the projection only (the page: hookevents-page.test.mjs).
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');

let pos = 0;
const at = x => Object.assign({position: String(++pos * 256), revision: '1', turn_id: 't1'}, x);
const tool = (id, state) => at({id, kind: 'tool_call', name: 'Bash', tool_kind: 'execute', state, call_id: 'k' + id, locations: []});
const hook = (id, extra) => at(Object.assign({id, kind: 'hook', event: 'PostToolUse', name: 'lint', outcome: 'passed'}, extra));
const turn = extra => Object.assign({id: 't1', position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 62000}, extra);
const running = turn({state: 'running', outcome: null, duration_ms: null, started_at: '2026-01-01T00:00:00Z'});
const live = {activity: {state: 'working'}, requests: [], queue: [], tasks: []};
const types = rows => rows.map(r => r.type);
const keys = rows => rows.map(r => r.key);

test('a hook item is a hook event; nothing else is', () => {
  pos = 0;
  assert.ok(P.isHook(hook('h1')));
  assert.ok(P.isHook(hook('h2', {outcome: 'blocked', event: 'Stop'})));
  for (const x of [tool('c1', 'succeeded'), at({id: 'n1', kind: 'notice', text: 'x'}), at({id: 'u1', kind: 'user_message', blocks: []})]) assert.ok(!P.isHook(x), x.kind);
});

test('an ended turn: off (the default) no hook row; on, in place; the Worked count is the same', () => {
  pos = 0;
  const items = [at({id: 'u1', kind: 'user_message', blocks: []}), tool('c1', 'succeeded'), hook('h1', {target: 'c1'}), tool('c2', 'succeeded'),
    at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: []})];
  const off = P.project({items, turns: {t1: turn()}});
  assert.deepEqual(types(off.rows), ['top', 'user', 'fold', 'answer']);
  assert.equal(off.hidden, 1);
  const on = P.project({items, turns: {t1: turn()}, showHooks: true});
  assert.deepEqual(types(on.rows), ['top', 'user', 'fold', 'hook', 'answer']);
  assert.equal(on.hidden, 0);
  assert.equal(off.rows[2].summary.text, 'Worked for 1m 02s · 2 tools');
  assert.equal(on.rows[2].summary.text, off.rows[2].summary.text);
  assert.equal(off.rows[2].key, on.rows[2].key, 'the same fold row either way');
});

test('a running turn: off, the folds a hook split are one Working fold listing every step', () => {
  pos = 0;
  const items = [at({id: 'u1', kind: 'user_message', blocks: []}), tool('c1', 'succeeded'), hook('h1', {event: 'PreToolUse', target: 'c2'}), tool('c2', 'running')];
  const off = P.project({items, turns: {t1: running}, live});
  assert.deepEqual(keys(off.rows), ['top', 'u1', 'fold:c1']);
  const fold = off.rows[2];
  assert.ok(fold.running);
  assert.deepEqual(fold.items.map(x => x.id), ['c1', 'c2'], 'no hook among the steps');
  assert.equal(fold.summary.tools, 2);
  assert.equal(fold.current.id, 'c2');
  const on = P.project({items, turns: {t1: running}, live, showHooks: true});
  assert.deepEqual(keys(on.rows), ['top', 'u1', 'fold:c1', 'h1', 'fold:c2']);
  assert.equal(on.rows[2].summary.tools + on.rows[4].summary.tools, 2, 'the same tools, in two folds');
});

test('a hook alone leaves no row, no group and no working gap', () => {
  pos = 0;
  const items = [at({id: 'u1', kind: 'user_message', blocks: []}), hook('h1', {event: 'UserPromptSubmit', outcome: 'running'})];
  const off = P.project({items, turns: {t1: running}, live});
  assert.deepEqual(types(off.rows), ['top', 'user', 'working']);
  // A hook outside any turn (a SessionStart hook) is its own group when shown, nothing when hidden.
  pos = 0;
  const lone = [hook('h0', {turn_id: null, event: 'SessionStart'})];
  assert.deepEqual(types(P.project({items: lone, turns: {}}).rows), ['empty']);
  assert.deepEqual(types(P.project({items: lone, turns: {}, showHooks: true}).rows), ['top', 'hook']);
});

test('a hidden blocked Stop hook still makes the answer it stopped after interim', () => {
  pos = 0;
  const items = [at({id: 'u1', kind: 'user_message', blocks: []}), tool('c1', 'succeeded'),
    at({id: 'a1', kind: 'assistant_message', phase: 'answer', blocks: []}),
    hook('h1', {event: 'Stop', name: 'require-tests', outcome: 'blocked', exit_code: 2, target: 'a1'})];
  // Running: the interrupted answer is drawn as work, not as the turn's answer.
  const off = P.project({items, turns: {t1: running}, live});
  const a1 = off.rows.find(r => r.key === 'a1');
  assert.ok(a1 && a1.work && !a1.final, JSON.stringify(a1 && {work: a1.work, final: a1.final}));
  assert.ok(!off.rows.some(r => r.key === 'h1'));
  // Ended with a later answer that is not marked final: still not the interrupted one.
  const done = [...items, at({id: 'a2', kind: 'assistant_message', phase: 'answer', blocks: []})];
  const ended = P.project({items: done, turns: {t1: turn()}});
  assert.deepEqual(keys(ended.rows), ['top', 'u1', 'fold:c1', 'a2']);
  assert.ok(ended.rows[3].final);
  assert.deepEqual(ended.rows[2].items.map(x => x.id), ['c1', 'a1'], 'the interrupted answer is in the fold');
});

test('with a memo: toggling the setting projects again; a hidden hook arriving re-projects its group', () => {
  pos = 0;
  const memo = {};
  const t1 = [at({id: 'u1', kind: 'user_message', blocks: []}), tool('c1', 'succeeded'), at({id: 'a1', kind: 'assistant_message', phase: 'answer', blocks: []})];
  // The hook sits in t1 after its answer (positions as recorded); t2 comes after.
  const h = hook('h1', {event: 'Stop', outcome: 'blocked', target: 'a1'});
  const t2 = [at({id: 'u2', kind: 'user_message', turn_id: 't2', blocks: []}), at({id: 'a3', kind: 'assistant_message', turn_id: 't2', phase: 'answer', final: true, blocks: []})];
  const turns = {t1: turn(), t2: turn({id: 't2', position: '1'})};
  const st = (items, showHooks) => P.project({memo, items, turns, showHooks});
  const items = [...t1, h, ...t2].sort(P.cmpItem);
  let r = st(items, false);
  assert.ok(!r.rows.some(x => x.key === 'h1'));
  r = st(items, true);
  assert.ok(r.rows.some(x => x.key === 'h1'), 'turned on: drawn (the memo is not reused across the setting)');
  r = st(items, false);
  assert.ok(!r.rows.some(x => x.key === 'h1'));
  // t1 (not the last turn, so memoised) without the hook, then with it: a1 becomes interim.
  const memo2 = {};
  const without = [...t1, ...t2].sort(P.cmpItem);
  let a = P.project({memo: memo2, items: without, turns}).rows.find(x => x.key === 'a1');
  assert.ok(a && a.final, 'a1 is t1\'s answer while no hook stopped it');
  a = P.project({memo: memo2, items, turns}).rows.find(x => x.key === 'a1');
  assert.ok(!a || !a.final, 'the hidden hook that arrived made it interim');
});
