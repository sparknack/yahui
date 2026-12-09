// node --test apple/Packages/YahuiApp/Tests/chat/projection.test.mjs
// The chat projection (Sources/ChatHost/Resources/Chat/projection.js) on
// constructed items: folds, final answers, outcomes, dimming, the dock.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');

let pos = 0;
const it = (kind, extra) => Object.assign({id: kind[0] + (++pos), kind, position: String(pos * 256), revision: '1', turn_id: 't1'}, extra);
const tool = (state, extra) => it('tool_call', Object.assign({name: 'Bash', tool_kind: 'execute', state, call_id: 'c' + pos, locations: []}, extra));
const turn = (extra) => Object.assign({id: 't1', position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 62000}, extra);
const types = rows => rows.map(r => r.type);

test('an ended turn is prompt · one fold · final answer', () => {
  pos = 0;
  const items = [it('user_message', {blocks: []}), it('assistant_message', {blocks: [], phase: 'commentary'}), tool('succeeded'), it('reasoning', {visibility: 'full'}), tool('succeeded'),
    it('assistant_message', {blocks: [], phase: 'answer'})];
  const {rows} = P.project({items, turns: {t1: turn()}});
  assert.deepEqual(types(rows), ['top', 'user', 'fold', 'answer']);
  const fold = rows[2];
  assert.equal(fold.items.length, 4);
  assert.equal(fold.summary.text, 'Worked for 1m 02s · 2 tools');
  assert.ok(rows[3].final);
});

test('a running turn folds runs of tools and keeps work messages between them', () => {
  pos = 0;
  const items = [it('user_message', {blocks: []}), tool('succeeded'), it('assistant_message', {blocks: [], phase: 'commentary'}), tool('running')];
  const {rows} = P.project({items, turns: {t1: turn({state: 'running', outcome: null, duration_ms: null, started_at: '2026-01-01T00:00:00Z'})},
    live: {activity: {state: 'working'}, requests: [], queue: [], tasks: []}});
  assert.deepEqual(types(rows), ['top', 'user', 'fold', 'answer', 'fold']);
  assert.ok(rows[4].running);
  assert.equal(rows[4].current.id, items[3].id);
  assert.ok(rows[3].work);
});

test('working with no tool running shows the working row; only a prompt waits for the agent', () => {
  pos = 0;
  const items = [it('user_message', {blocks: []})];
  const {rows} = P.project({items, agentName: 'Claude', turns: {t1: turn({state: 'running', outcome: null})}, live: {activity: {state: 'working'}, requests: [], queue: [], tasks: []}});
  assert.equal(rows.at(-1).type, 'working');
  assert.equal(rows.at(-1).label, 'Waiting for Claude…');
});

test('interrupted and failed turns end with a marker; a truncated answer carries its own ending', () => {
  pos = 0;
  let r = P.project({items: [it('user_message', {blocks: []}), tool('interrupted')], turns: {t1: turn({outcome: 'interrupted'})}}).rows;
  assert.equal(r.at(-1).type, 'outcome');
  pos = 0;
  r = P.project({items: [it('user_message', {blocks: []}), it('assistant_message', {blocks: [], ending: 'max_tokens'})], turns: {t1: turn({outcome: 'truncated'})}}).rows;
  assert.notEqual(r.at(-1).type, 'outcome');
});

test('rows before the newest compaction are dimmed', () => {
  pos = 0;
  const items = [it('user_message', {blocks: [], turn_id: null}), it('compaction', {state: 'completed', turn_id: null}), it('user_message', {blocks: [], turn_id: null})];
  const {rows} = P.project({items, turns: {}});
  assert.equal(rows[1].dim, true);
  assert.ok(!rows[2].dim);
  assert.ok(!rows[3].dim);
});

test('the top row says loading, more or start; an empty conversation is one empty row', () => {
  assert.equal(P.project({items: [], turns: {}}).rows[0].type, 'empty');
  pos = 0;
  assert.equal(P.project({items: [it('user_message', {blocks: []})], turns: {}, hasMore: true, loadingEarlier: true}).rows[0].loading, true);
});

test('positions compare numerically; insertion keeps order', () => {
  const arr = [{id: 'a', position: '9'}, {id: 'b', position: '100'}];
  assert.equal(P.insertionIndex(arr, {id: 'c', position: '10'}), 1);
  assert.equal(P.insertionIndex(arr, {id: 'd', position: '1000'}), 2);
});

test('the dock: plan strip and one work strip for every task; a finished strip goes behind a running one', () => {
  const live = {activity: {state: 'working'}, requests: [], queue: [], tasks: [
    {id: 'a', kind: 'subagent', state: 'completed'}, {id: 'b', kind: 'background_shell', state: 'running'}],
    plan: {kind: 'todo', entries: [{content: 'x', status: 'completed'}, {content: 'y', status: 'in_progress'}]}};
  let d = P.project({items: [], turns: {}, live}).dock;
  assert.deepEqual(d.strips.map(s => s.kind), ['plan', 'work']);
  assert.deepEqual(d.strips[1].tasks.map(t => t.id), ['a', 'b']);
  assert.equal(d.strips.find(s => s.kind === 'plan').s.nowIdx, 1);
  live.tasks[1].state = 'completed';
  d = P.project({items: [], turns: {}, live}).dock;
  assert.deepEqual(d.strips.map(s => s.kind), ['work', 'plan']);
});

test('20,000 items project in well under a frame budget per change', () => {
  pos = 0;
  const items = [], turns = {};
  for (let t = 0; t < 3400; t++) {
    const tid = 't' + t;
    turns[tid] = {id: tid, position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 1000};
    items.push(it('user_message', {blocks: [], turn_id: tid}), it('reasoning', {visibility: 'full', turn_id: tid}), it('assistant_message', {blocks: [], phase: 'commentary', turn_id: tid}),
      tool('succeeded', {turn_id: tid}), tool('succeeded', {turn_id: tid}), it('assistant_message', {blocks: [], phase: 'answer', turn_id: tid}));
  }
  P.project({items, turns});
  const t0 = performance.now();
  const {rows} = P.project({items, turns});
  const ms = performance.now() - t0;
  assert.equal(items.length, 20400);
  assert.equal(rows.length, 1 + 3400 * 3);
  assert.ok(ms < 100, `projection took ${ms} ms`);
});

test('thinking is work: folded into Worked in an ended turn without tools, and with the tools while a turn runs', () => {
  // Ended: thinking and the answer, no tools.
  pos = 0;
  let items = [it('user_message', {blocks: []}), it('reasoning', {visibility: 'full', body: {text: 'a'}, duration_ms: 3000}), it('assistant_message', {blocks: [], phase: 'answer'})];
  let rows = P.project({items, turns: {t1: turn()}}).rows;
  assert.deepEqual(types(rows), ['top', 'user', 'fold', 'answer']);
  assert.deepEqual(rows[2].items.map(x => x.kind), ['reasoning']);
  assert.equal(rows[2].summary.text, 'Worked for 1m 02s');
  // Running: thinking, a tool, more thinking: one fold, no thinking rows.
  pos = 0;
  items = [it('user_message', {blocks: []}), it('reasoning', {visibility: 'full', body: {text: 'a'}}), tool('succeeded'), it('reasoning', {visibility: 'full', body: {text: 'b'}})];
  const live = {activity: {state: 'working'}, requests: [], queue: [], tasks: []};
  rows = P.project({items, live, turns: {t1: turn({state: 'running', outcome: null})}}).rows;
  assert.ok(!types(rows).includes('thinking'), types(rows).join(','));
  assert.deepEqual(types(rows).filter(x => x !== 'working'), ['top', 'user', 'fold']);
  assert.equal(rows[2].items.length, 3);
  // A commentary message between keeps splitting the runs, as before.
  pos = 0;
  items = [it('user_message', {blocks: []}), it('reasoning', {visibility: 'full'}), it('assistant_message', {blocks: [], phase: 'commentary'}), it('reasoning', {visibility: 'full'})];
  rows = P.project({items, live, turns: {t1: turn({state: 'running', outcome: null})}}).rows;
  assert.deepEqual(types(rows).filter(x => x !== 'working'), ['top', 'user', 'fold', 'answer', 'fold']);
});

test('with a memo (kept across calls) the rows are the same as without, and a change projects only its groups', () => {
  // A conversation that exercises the state across groups: a compaction (dimming), a launched task,
  // turns split by items without a turn, hidden items, a running last turn.
  pos = 0;
  const items = [], turns = {};
  const mk = (kind, tid, extra) => { const x = it(kind, Object.assign({turn_id: tid}, extra)); items.push(x); return x; };
  for (let t = 0; t < 12; t++) {
    const tid = 't' + t;
    turns[tid] = {id: tid, position: '0', revision: '1', state: t === 11 ? 'running' : 'ended', outcome: t === 11 ? null : t === 4 ? 'interrupted' : 'completed', duration_ms: 1000, started_at: '2026-01-01T00:00:00Z'};
    mk('user_message', tid, {blocks: []});
    mk('reasoning', tid, {visibility: t === 3 ? 'encrypted' : 'full'});
    mk('tool_call', tid, {name: 'Bash', tool_kind: 'execute', state: t === 11 ? 'running' : 'succeeded', call_id: 'k' + t, locations: [],
      display: t % 3 ? {type: 'shell', command: 'ls'} : {type: 'diff', files: [{path: '/p/f' + t, added: 1, removed: 2}]}});
    if (t === 6) mk('compaction', null, {state: 'completed'});
    if (t === 7) mk('notice', null, {});
    mk('assistant_message', tid, {blocks: [], phase: t === 11 ? 'commentary' : 'answer'});
  }
  const live = {activity: {state: 'working'}, requests: [], queue: [], tasks: [{id: 'b', kind: 'background_shell', state: 'running', launched_by: items[2].id}]};
  // A new header each time: new turn objects, the same revisions.
  const turnList = () => Object.fromEntries(Object.entries(turns).map(([k, v]) => [k, Object.assign({}, v)]));
  const memo = {};
  const same = (state, what) => {
    const a = P.project(Object.assign({}, state, {memo})), b = P.project(state);
    assert.equal(JSON.stringify(a), JSON.stringify(b), what);
    return memo.projected;
  };
  const st = () => ({items: items.slice(), turns: turnList(), live, agentName: 'Codex'});
  same(st(), 'first');
  assert.ok(same(st(), 'unchanged') <= 1, 'nothing changed: only the last turn is projected again');
  // One item of an old turn changes: its group and the last turn's.
  items[8] = Object.assign({}, items[8], {revision: '2', state: 'failed'});
  assert.ok(same(st(), 'an old item changed') <= 2);
  // A turn's revision changes.
  turns.t2 = Object.assign({}, turns.t2, {revision: '2', outcome: 'failed'});
  assert.ok(same(st(), 'a turn changed') <= 2);
  // The launched task ends; then a new one; then hidden items shown and hidden again.
  live.tasks = [];
  same(st(), 'the task ended');
  live.tasks = [{id: 'c', kind: 'subagent', state: 'running', launched_by: items[10].id}];
  same(st(), 'a task launched');
  same(Object.assign(st(), {showUnrenderable: true}), 'hidden items shown');
  same(st(), 'hidden again');
  // A newer compaction moves the dimming; an item removed.
  items.splice(30, 0, it('compaction', {turn_id: null, state: 'completed', position: String(+items[29].position + 1)}));
  same(st(), 'a newer compaction');
  items.splice(5, 1);
  same(st(), 'an item removed');
  // An older page arrives above; an item appended to the last turn.
  turns.t0b = {id: 't0b', position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 500};
  items.unshift(it('user_message', {turn_id: 't0b', blocks: [], position: '1'}), it('tool_call', {turn_id: 't0b', name: 'Read', tool_kind: 'read', state: 'succeeded', call_id: 'kz', locations: [], position: '2'}));
  same(st(), 'an older page');
  items.push(it('tool_call', {turn_id: 't11', name: 'Read', tool_kind: 'read', state: 'running', call_id: 'ky', locations: []}));
  same(st(), 'appended to the last turn');
  // The last turn ends.
  turns.t11 = Object.assign({}, turns.t11, {revision: '2', state: 'ended', outcome: 'completed'});
  live.activity = {state: 'idle'};
  same(st(), 'the last turn ended');
});

test('durations: seconds, minutes, hours, and days and hours from a day on', () => {
  assert.equal(P.fmtDur(400), '<1s');
  assert.equal(P.fmtDur(185000), '3m 05s');
  assert.equal(P.fmtDur((23 * 3600 + 51 * 60) * 1000), '23h 51m');
  assert.equal(P.fmtDur(24 * 3600 * 1000), '1d 0h');
  assert.equal(P.fmtDur((8197 * 3600 + 18 * 60) * 1000), '341d 13h');
});

test('a section of a running turn shows only its own edits, not the whole turn\'s changes; the ended turn shows them all', () => {
  pos = 0;
  const live = {activity: {state: 'working'}, requests: [], queue: [], tasks: []};
  const edit = (path, added, removed) => tool('succeeded', {name: 'Edit', tool_kind: 'edit', display: {type: 'diff', files: [{path, added, removed}]}});
  const say = () => it('assistant_message', {blocks: [], phase: 'commentary'});
  // Progress updates split the work: an edit, then only status checks and waiting, then another edit.
  const items = [it('user_message', {blocks: []}), tool('succeeded'), say(), edit('a.rs', 16, 2), say(), tool('succeeded'), tool('succeeded'), say(), edit('b.rs', 3, 1), tool('running')];
  const summary = {files_changed: 2, added_lines: 19, removed_lines: 3};
  const running = turn({state: 'running', outcome: null, duration_ms: null, started_at: '2026-01-01T00:00:00Z', summary});
  const folds = P.project({items, live, turns: {t1: running}}).rows.filter(r => r.type === 'fold');
  assert.equal(folds.length, 4);
  const marks = folds.map(f => [f.summary.text.includes('edited') ? f.summary.text.slice(f.summary.text.indexOf('edited')) : null, f.summary.add, f.summary.del]);
  assert.deepEqual(marks, [[null, null, null], ['edited 1 file', 16, 2], [null, null, null], ['edited 1 file', 3, 1]]);
  // The record ended while live work runs on (a partial section): still its own edits only.
  const partial = turn({summary});
  const items2 = items.slice();
  const folds2 = P.project({items: items2, live, turns: {t1: partial}}).rows.filter(r => r.type === 'fold');
  assert.deepEqual(folds2.map(f => f.summary.add), [null, 16, null, 3]);
  // Ended: one fold for the whole turn with the turn's totals, and the Changes row.
  const items3 = items.slice(0, 9).concat([tool('succeeded'), it('assistant_message', {blocks: [], phase: 'answer'})]);
  const rows = P.project({items: items3, turns: {t1: turn({summary})}}).rows;
  const fold = rows.find(r => r.type === 'fold');
  assert.match(fold.summary.text, /edited 2 files$/);
  assert.deepEqual([fold.summary.add, fold.summary.del], [19, 3]);
  const ch = rows.find(r => r.type === 'changes');
  assert.deepEqual([ch.files_changed, ch.add, ch.del], [2, 19, 3]);
});

// The surface view (03.03 §8.1): each run of work is one `work` item; members come beside it as heads.
const at = (id, kind, p, extra) => Object.assign({id, kind, position: String(p), revision: '1', turn_id: 't1'}, extra);
const work = (id, p, last, extra) => at(id, 'work', p, Object.assign({last_position: String(last)}, extra));
const head = (id, p, extra) => at(id, 'tool_call', p, Object.assign({head: true, name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'c' + id}, extra));

test('surface view: an ended turn\'s runs are its one fold, counted from the work items, keyed by the first run', () => {
  const items = [at('p1', 'user_message', 100, {blocks: []}), work('w:i2', 200, 400, {revision: '4', tool_calls: 2, reasoning: 1, files_changed: 1, added_lines: 3, removed_lines: 3}),
    at('a5', 'assistant_message', 500, {blocks: [], phase: 'commentary'}), work('w:i6', 600, 600, {revision: '6', tool_calls: 1, messages: 1}),
    at('a7', 'assistant_message', 700, {blocks: [], phase: 'answer'})];
  const {rows} = P.project({items, turns: {t1: turn()}});
  assert.deepEqual(types(rows), ['top', 'user', 'fold', 'answer']);
  const fold = rows[2];
  assert.equal(fold.key, 'fold:w:i2');
  assert.deepEqual(fold.runs, ['w:i2', 'w:i6']);
  assert.equal(fold.summary.text, 'Worked for 1m 02s · 3 tools · 1 message · edited 1 file');
  assert.deepEqual([fold.summary.add, fold.summary.del], [3, 3]);
  assert.ok(rows[3].final, 'the answer after the runs is the turn\'s answer');
  // Its members read (heads): the same fold, the same counts (a member a run counts is not counted again).
  const more = items.concat([head('i2', 200), at('i3', 'reasoning', 300, {head: true, visibility: 'full'}), head('i4', 400), head('i6', 600)]);
  const again = P.project({items: more, turns: {t1: turn()}}).rows;
  const f2 = again.find(r => r.type === 'fold');
  assert.equal(f2.key, 'fold:w:i2');
  assert.equal(f2.summary.text, fold.summary.text);
  assert.ok(f2.items.some(m => m.id === 'i3'));
  // A head becoming whole draws the fold again (same revision, other version).
  const whole = more.map(m => m.id === 'i4' ? Object.assign({}, m, {head: undefined, input: {command: 'ls'}}) : m);
  assert.notEqual(P.project({items: whole, turns: {t1: turn()}}).rows.find(r => r.type === 'fold').ver, f2.ver);
});

test('surface view: a running run is one fold with its carried live call; no second working row beside it', () => {
  const running = {t1: turn({state: 'running', outcome: null, duration_ms: null, started_at: '2026-01-01T00:00:00Z'})};
  const live = {activity: {state: 'working'}, requests: [], queue: [], tasks: []};
  // One member, carried as a head: the work item sorts after it at the same position.
  let items = [at('p1', 'user_message', 100, {blocks: []}), work('w:i10', 1000, 1000, {revision: '10', tool_calls: 1}), head('i10', 1000, {state: 'running'})];
  let rows = P.project({items, turns: running, live}).rows;
  assert.deepEqual(types(rows), ['top', 'user', 'fold']);
  assert.ok(rows[2].running);
  assert.equal(rows[2].current.id, 'i10');
  assert.equal(rows[2].key, 'fold:w:i10');
  // Its last member is thinking: the fold's live step is "Thinking".
  items = [at('p1', 'user_message', 100, {blocks: []}), work('w:i2', 200, 300, {revision: '3', tool_calls: 1, reasoning: 1}), at('i3', 'reasoning', 300, {head: true, visibility: 'full'})];
  rows = P.project({items, turns: running, live}).rows;
  assert.deepEqual(types(rows), ['top', 'user', 'fold']);
  assert.ok(rows[2].thinking);
  assert.equal(rows[2].summary.tools, 1);
});

test('wholeAhead: an open fold\'s members still heads, once per revision; a closed fold none', () => {
  const asked = {runs: new Map(), whole: new Map()};
  const open = new Set(['fold:w:i2']);
  const isOpen = k => open.has(k);
  const items = [work('w:i2', 200, 400, {revision: '4', tool_calls: 2}), head('i2', 200, {revision: '2'}), at('i3', 'reasoning', 300, {revision: '3', visibility: 'full'}), head('i4', 400, {revision: '4'})];
  const row = {key: 'fold:w:i2', type: 'fold', items, runs: ['w:i2']};
  assert.deepEqual(P.wholeAhead(row, isOpen, asked), ['i2', 'i4'], 'heads only (i3 is whole)');
  assert.deepEqual(P.wholeAhead(row, isOpen, asked), [], 'asked once');
  open.clear();
  const row2 = {key: 'fold:w:i9', type: 'fold', items: [work('w:i9', 900, 900, {tool_calls: 1}), head('i9', 900)], runs: ['w:i9']};
  assert.deepEqual(P.wholeAhead(row2, isOpen, asked), [], 'closed: nothing');
});

test('loadNeeds: an open fold reads its runs once, again since the newest held when a run moves, and an open head row its whole item', () => {
  const asked = {runs: new Map(), whole: new Map()};
  const open = new Set();
  const isOpen = k => open.has(k);
  const fold = (items, live) => ({key: 'fold:w:i2', type: 'fold', items, runs: items.filter(m => m.kind === 'work').map(m => m.id), live: live || []});
  const w = work('w:i2', 200, 400, {revision: '4', tool_calls: 2});
  assert.deepEqual(P.loadNeeds([fold([w])], isOpen, asked), {runs: [], since: [], ids: []}, 'closed: nothing');
  open.add('fold:w:i2');
  assert.deepEqual(P.loadNeeds([fold([w])], isOpen, asked), {runs: ['w:i2'], since: [], ids: []});
  assert.deepEqual(P.loadNeeds([fold([w])], isOpen, asked), {runs: [], since: [], ids: []}, 'asked once');
  // Members held; one row open while it is a head: its whole item.
  const ms = [head('i2', 200, {revision: '2'}), head('i4', 400, {revision: '4'})];
  open.add('tool:i4');
  assert.deepEqual(P.loadNeeds([fold([w, ...ms])], isOpen, asked), {runs: [], since: [], ids: ['i4']});
  // The run moved: its members again above the newest held.
  const w5 = Object.assign({}, w, {revision: '5'});
  assert.deepEqual(P.loadNeeds([fold([w5, ...ms])], isOpen, asked), {runs: [], since: [{run: 'w:i2', since: '4'}], ids: []});
  // Collapsed, a live call's row open under it: its whole item; the runs are not read.
  open.delete('fold:w:i2');
  const liveHead = head('i9', 900, {revision: '9', state: 'running'});
  open.add('tool:i9');
  const w9 = work('w:i9', 900, 900, {revision: '9', tool_calls: 1});
  assert.deepEqual(P.loadNeeds([fold([w9, liveHead], [liveHead])], isOpen, asked), {runs: [], since: [], ids: ['i9']});
});
