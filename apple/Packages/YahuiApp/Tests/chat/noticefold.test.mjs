// node --test apple/Packages/YahuiApp/Tests/chat/noticefold.test.mjs
// Notices of the same task drawn next to each other are one row (03.03 §3, `task_notice`): the latest notice and,
// from two on, how many there are; opened, the earlier ones in their order. Next to each other at the level where
// they are drawn: a row drawn between them separates them (a fold, an answer, a working message drawn as a row,
// another task's notice, a turn's origin line); what is drawn only inside a fold (an ended turn's tools and working
// messages) or not drawn at all does not. A row keeps its key while any of its notices is held (the caller's
// `noticeKeys`): a notice arriving at either end adds to it in place; two rows that become one keep the earlier's
// key. Constructed protocol data through projection.js and render.js, in node; the page (opening it, a notice
// arriving while it is open, an earlier page arriving under an open row, the reading position):
// noticefold-page.test.mjs.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');
const R = require('../../Sources/ChatHost/Resources/Chat/render.js');

const text = s => [{type: 'text', body: {text: s}}];
let pos = 0;
const at = x => Object.assign({position: String(1000 + ++pos * 16), revision: '1', created_at: '2026-01-01T09:00:00Z', turn_id: 't1'}, x);
const TURNS = {
  t1: {id: 't1', position: '0', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 4000, started_at: '2026-01-01T09:00:00Z'},
  t2: {id: 't2', position: '9000', revision: '1', state: 'ended', outcome: 'completed', started_at: '2026-01-01T09:10:00Z', origin: {kind: 'background_task'}},
};
const TASK = {id: 'a1', kind: 'subagent', state: 'waiting_background', title: 'Run the suite', launched_by: 'L1', child_conversation: 'conv-a1'};
const live = {activity: {state: 'idle'}, requests: [], queue: [], schedules: [], settings: [], tasks: [TASK]};
/** One ended turn: a prompt, the launch, the answer; then `after`. */
function items(after) {
  pos = 0;
  return [at({id: 'u1', kind: 'user_message', blocks: text('run the suite')}),
    at({id: 'L1', kind: 'tool_call', name: 'Agent', tool_kind: 'agent', state: 'succeeded', call_id: 'L1', locations: [], display: {type: 'task', task_id: 'a1'}}),
    at({id: 'a', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Started.')}),
    ...after.map(at)];
}
const note = (id, summary, extra) => Object.assign({id, kind: 'task_notice', task_id: 'a1', state: 'waiting_background', summary: {text: summary}}, extra);
const rows = (its, extra) => P.project(Object.assign({items: its, turns: TURNS, live}, extra)).rows;
const notices = rs => rs.filter(r => r.type === 'task_notice').map(r => [r.key, r.items.map(i => i.id)]);
const ctx = open => ({ui: {isOpen: k => open.includes(k)}, live, agentName: 'Claude Code', content: () => null, task: () => TASK});
const plain = html => html.replace(/<[^>]+>/g, ' ').replace(/\s+/g, ' ').trim();

test('one notice: one row, as before: no count, nothing to open', () => {
  const rs = rows(items([note('n1', 'first report')]));
  assert.deepEqual(notices(rs), [['n1', ['n1']]]);
  const html = R.renderRow(rs.find(r => r.type === 'task_notice'), ctx(['ev:n1']));
  assert.match(plain(html), /^Run the suite · Waiting on background work · first report Open/);
  assert.doesNotMatch(html, /data-act="ev"/, 'nothing to open');
  assert.doesNotMatch(html, /yx-badge/);
});

test('a notice of a task over with no outcome recorded (ended): "<title> · Result unknown · <summary> · <duration>", a dash in the neutral ring', () => {
  const rs = rows(items([note('n1', 'invented output line', {state: 'ended', duration_ms: 81234})]));
  const html = R.renderRow(rs.find(r => r.type === 'task_notice'), ctx([]));
  assert.match(plain(html), /^Run the suite · Result unknown · invented output line · 1m 21s Open/);
  assert.match(html, /<span class="st-ic st-int st-end" aria-hidden="true">/);
});

test('two notices of one task in a row: one row keyed by the first, the latest drawn, 2; opened, the earlier one', () => {
  const rs = rows(items([note('n1', 'first report'), note('n2', 'second report')]));
  assert.deepEqual(notices(rs), [['n1', ['n1', 'n2']]]);
  const row = rs.find(r => r.type === 'task_notice');
  assert.equal(row.item.id, 'n2', 'the latest notice');
  let html = R.renderRow(row, ctx([]));
  assert.match(plain(html), /^Run the suite · Waiting on background work · second report Open 2 /);
  assert.doesNotMatch(html, /first report/, 'closed: the earlier one is not drawn');
  assert.match(html, /data-act="ev" data-target="n1"[^>]*aria-expanded="false"/);
  html = R.renderRow(row, ctx(['ev:n1']));
  assert.match(html, /data-act="ev" data-target="n1"[^>]*aria-expanded="true"/);
  assert.deepEqual([...html.matchAll(/(first|second) report/g)].map(m => m[1]), ['second', 'first'], 'the latest, then the earlier one');
});

test('many notices of one task in a row: one row, the count; opened, every earlier one in its order', () => {
  const n = 25;
  const rs = rows(items(Array.from({length: n}, (_, i) => note('n' + i, 'report ' + i))));
  assert.equal(rs.filter(r => r.type === 'task_notice').length, 1);
  const row = rs.find(r => r.type === 'task_notice');
  assert.equal(row.key, 'n0');
  const closed = R.renderRow(row, ctx([]));
  assert.match(closed, /<span class="yx-badge">25<\/span>/);
  assert.equal([...closed.matchAll(/report \d+/g)].length, 1, 'closed: the latest only');
  const open = R.renderRow(row, ctx(['ev:n0']));
  assert.deepEqual([...open.matchAll(/report (\d+)/g)].map(m => +m[1]), [24, ...Array.from({length: 24}, (_, i) => i)]);
});

const tool = id => ({id, kind: 'tool_call', name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: id, locations: [], display: {type: 'shell', command: 'ls'}});
const RUNNING = {t1: Object.assign({}, TURNS.t1, {state: 'running', outcome: undefined, duration_ms: undefined})};
/** A turn from its prompt: `its` after it, in order. */
function turn(its) {
  pos = 0;
  return [at({id: 'u1', kind: 'user_message', blocks: text('run the suite')}), ...its.map(at)];
}

test('a row drawn between: a new row (a fold, an answer, a message drawn as a row, another task\'s notice); an item not drawn: still one', () => {
  let rs = rows(turn([note('n1', 'a'), note('n2', 'b'), tool('c1'), note('n3', 'c'), {id: 'a', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Done.')}]));
  assert.deepEqual(rs.map(r => r.type), ['top', 'user', 'task_notice', 'fold', 'task_notice', 'answer'], 'the ended turn\'s fold drawn at its first tool');
  assert.deepEqual(notices(rs), [['n1', ['n1', 'n2']], ['n3', ['n3']]], 'a fold between');
  rs = rows(turn([note('n1', 'a'), note('n2', 'b'), tool('c1'), note('n3', 'c')]), {turns: RUNNING});
  assert.deepEqual(notices(rs), [['n1', ['n1', 'n2']], ['n3', ['n3']]], 'a running turn: its tool call\'s fold between');
  rs = rows(items([note('n1', 'a'), note('n2', 'b', {task_id: 'b1'}), note('n3', 'c')]));
  assert.deepEqual(notices(rs), [['n1', ['n1']], ['n2', ['n2']], ['n3', ['n3']]], 'another task\'s notice between');
  rs = rows(items([note('n1', 'a', {task_id: ''}), note('n2', 'b', {task_id: ''})]));
  assert.deepEqual(notices(rs), [['n1', ['n1']], ['n2', ['n2']]], 'notices that name no task are of no task: not one row');
  rs = rows(turn([note('n1', 'a'), {id: 'm', kind: 'assistant_message', phase: 'commentary', blocks: text('Noted.')}, note('n2', 'b'), note('n3', 'c')]), {turns: RUNNING});
  assert.deepEqual(notices(rs), [['n1', ['n1']], ['n2', ['n2', 'n3']]], 'a running turn: a working message between, drawn as a row');
  rs = rows(turn([note('n1', 'a'), {id: 'm', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Noted.')}, note('n2', 'b')]));
  assert.deepEqual(notices(rs), [['n1', ['n1']], ['n2', ['n2']]], 'the answer between');
  // An item Yahui can't display, hidden (the default): it leaves nothing behind.
  const hidden = {id: 'x', kind: 'unsupported', label: 'odd_record', size: 10};
  rs = rows(items([note('n1', 'a'), hidden, note('n2', 'b')]));
  assert.deepEqual(notices(rs), [['n1', ['n1', 'n2']]]);
  rs = rows(items([note('n1', 'a'), hidden, note('n2', 'b')]), {showUnrenderable: true});
  assert.deepEqual(notices(rs), [['n1', ['n1']], ['n2', ['n2']]], 'drawn, it separates them');
});

test('the start of a turn separates them; notices outside any turn in a row are one row', () => {
  let rs = rows(items([note('n1', 'a'), note('n2', 'b', {turn_id: 't2', position: '9000'})]));
  assert.deepEqual(notices(rs), [['n1', ['n1']], ['n2', ['n2']]]);
  assert.ok(rs.some(r => r.type === 'origin' && r.turn.id === 't2'), 'the turn\'s origin line between them');
  pos = 0;
  rs = rows([at({id: 'n1', kind: 'task_notice', task_id: 'a1', state: 'running', turn_id: undefined}), at({id: 'n2', kind: 'task_notice', task_id: 'a1', state: 'waiting_background', turn_id: undefined})]);
  assert.deepEqual(notices(rs), [['n1', ['n1', 'n2']]]);
});

test('a notice arriving: the same row (its key), drawn again (its version), the open state kept by that key', () => {
  const two = items([note('n1', 'a'), note('n2', 'b')]);
  const three = two.concat([at(note('n3', 'c'))]);
  const before = rows(two).find(r => r.type === 'task_notice'), after = rows(three).find(r => r.type === 'task_notice');
  assert.equal(after.key, before.key);
  assert.notEqual(after.ver, before.ver);
  assert.deepEqual(after.items.map(i => i.id), ['n1', 'n2', 'n3']);
  // A notice revised in place (the same id, a later revision): drawn again too.
  const revised = rows(two.map(i => i.id === 'n2' ? Object.assign({}, i, {revision: '2', summary: {text: 'b, revised'}}) : i)).find(r => r.type === 'task_notice');
  assert.equal(revised.key, before.key);
  assert.notEqual(revised.ver, before.ver);
});

// What separates two notices is what is drawn between them, at the level where they are drawn.
test('an ended turn draws its tools and working messages inside its fold: notices with only those between them are one row', () => {
  const rs = rows(turn([tool('c1'), note('n1', 'a'), tool('c2'), note('n2', 'b'), {id: 'm', kind: 'assistant_message', phase: 'commentary', blocks: text('Noted.')},
    note('n3', 'c'), {id: 'a', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Done.')}]));
  assert.deepEqual(rs.map(r => r.type), ['top', 'user', 'fold', 'task_notice', 'answer']);
  assert.deepEqual(notices(rs), [['n1', ['n1', 'n2', 'n3']]]);
});

test('a running turn draws work recorded after its marked answer above it: notices after the answer with a tool between them are one row', () => {
  const rs = rows(turn([{id: 'a', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Started.')}, note('n1', 'a'), tool('c1'), note('n2', 'b')]), {turns: RUNNING});
  assert.deepEqual(rs.map(r => r.type), ['top', 'user', 'fold', 'answer', 'task_notice']);
  assert.deepEqual(notices(rs), [['n1', ['n1', 'n2']]]);
});

// A row keeps its key for as long as any of its notices is held (the caller's `noticeKeys`, kept across projections).
const N = (id, p, extra) => Object.assign({id, kind: 'task_notice', task_id: 'a1', state: 'waiting_background', summary: {text: id + ' report'}, position: String(p), revision: '1',
  created_at: '2026-01-01T09:00:00Z', turn_id: 't1'}, extra);

test('a row keeps its key: an earlier page before its first notice, a late notice at its head, the notice that gave the key gone', () => {
  const keys = new Map();
  const proj = its => P.project({items: its, turns: TURNS, live, noticeKeys: keys}).rows;
  // The held page starts in the middle of the run.
  assert.deepEqual(notices(proj([N('n3', 300), N('n4', 400)])), [['n3', ['n3', 'n4']]]);
  // The earlier page brings the run's first notices.
  assert.deepEqual(notices(proj([N('n1', 100), N('n2', 200), N('n3', 300), N('n4', 400)])), [['n3', ['n1', 'n2', 'n3', 'n4']]]);
  // A notice that lands late at the head.
  assert.deepEqual(notices(proj([N('n0', 50), N('n1', 100), N('n2', 200), N('n3', 300), N('n4', 400)])), [['n3', ['n0', 'n1', 'n2', 'n3', 'n4']]]);
  // The notice whose key the row has is no longer held: the row keeps the key while any of its notices is.
  assert.deepEqual(notices(proj([N('n0', 50), N('n2', 200), N('n4', 400)])), [['n3', ['n0', 'n2', 'n4']]]);
  // Opened under that key, it stays open (render.js draws the row's key on its disclosure).
  const row = proj([N('n0', 50), N('n2', 200), N('n4', 400)]).find(r => r.type === 'task_notice');
  const html = R.renderRow(row, ctx(['ev:n3']));
  assert.match(html, /data-act="ev" data-target="n3"[^>]*aria-expanded="true"/);
  assert.deepEqual([...html.matchAll(/(n\d) report/g)].map(m => m[1]), ['n4', 'n0', 'n2']);
});

test('the keys keep only the notices held: notices taken out of the held window leave them; the rows left keep their keys', () => {
  const keys = new Map();
  const proj = its => P.project({items: its, turns: TURNS, live, noticeKeys: keys}).rows;
  const held = () => [...keys.keys()].sort();
  const a = [N('n1', 100), N('n2', 200), N('n3', 300), N('n4', 400)], b = [N('m1', 500, {task_id: 'b1'}), N('m2', 600, {task_id: 'b1'})];
  assert.deepEqual(notices(proj([...a, ...b])), [['n1', ['n1', 'n2', 'n3', 'n4']], ['m1', ['m1', 'm2']]]);
  assert.deepEqual(held(), ['m1', 'm2', 'n1', 'n2', 'n3', 'n4']);
  // The held window moves on: the first two notices leave it; the row keeps its key through the others.
  assert.deepEqual(notices(proj([...a.slice(2), ...b])), [['n1', ['n3', 'n4']], ['m1', ['m1', 'm2']]]);
  assert.deepEqual(held(), ['m1', 'm2', 'n3', 'n4']);
  // A whole row leaves; the other keeps its key.
  assert.deepEqual(notices(proj(a.slice(2))), [['n1', ['n3', 'n4']]]);
  assert.deepEqual(held(), ['n3', 'n4']);
  // No notice held: nothing kept.
  proj([]);
  assert.deepEqual(held(), []);
});

test('two rows become one when the turn ends and its tools fold: the earlier row\'s key and its open state; one row becomes two: the first keeps it, every key once', () => {
  const keys = new Map();
  const its = turn([tool('c1'), note('n1', 'a'), note('n2', 'b'), tool('c2'), note('n3', 'c'), note('n4', 'd')]);
  const proj = (items, turns) => P.project({items, turns, live, noticeKeys: keys}).rows;
  // Running: each tool call is a fold of its own, drawn between the notices.
  let rs = proj(its, RUNNING);
  assert.deepEqual(rs.map(r => r.type), ['top', 'user', 'fold', 'task_notice', 'fold', 'task_notice']);
  assert.deepEqual(notices(rs), [['n1', ['n1', 'n2']], ['n3', ['n3', 'n4']]]);
  // The turn ends: one fold for its work, the notices next to each other: one row, the earlier row's key.
  rs = proj(its, TURNS);
  assert.deepEqual(rs.map(r => r.type), ['top', 'user', 'fold', 'task_notice']);
  assert.deepEqual(notices(rs), [['n1', ['n1', 'n2', 'n3', 'n4']]]);
  const html = R.renderRow(rs.find(r => r.type === 'task_notice'), ctx(['ev:n1']));
  assert.match(html, /data-target="n1"[^>]*aria-expanded="true"/, 'the earlier row was open: still open');
  assert.match(html, /<span class="yx-badge">4<\/span>/);
  assert.equal((html.match(/class="nl"/g) || []).length, 4, 'the latest and the three earlier ones');
  // Another task's notice lands between n2 and n3: two rows again; the first keeps the key, the second has its own.
  const other = Object.assign(at(note('x1', 'other', {task_id: 'b1'})), {position: String(+its.find(i => i.id === 'n2').position + 1)});
  rs = proj(its.concat([other]).sort(P.cmpItem), TURNS);
  assert.deepEqual(notices(rs).map(([k, ids]) => [ids.join(' '), k === 'n1']), [['n1 n2', true], ['x1', false], ['n3 n4', false]]);
  const ks = rs.map(r => r.key);
  assert.equal(new Set(ks).size, ks.length, 'every key once: ' + ks.join(' '));
  // It goes again: one row, the earlier's key.
  assert.deepEqual(notices(proj(its, TURNS)), [['n1', ['n1', 'n2', 'n3', 'n4']]]);
});
