// node --test apple/Packages/YahuiApp/Tests/chat/foldspinner.test.mjs
// One spinner says a turn runs: the Working fold's head spins only when no row
// drawn under it spins already (a running call, Thinking, thinking that
// streams). Collapsed with a running call or Thinking: the head shows its
// disclosure; open with a running row: the disclosure; open with nothing
// spinning (the agent thinks before writing anything): the head spins.
// Constructed items through projection.js and render.js, in node.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');
const R = require('../../Sources/ChatHost/Resources/Chat/render.js');

let pos = 0;
const it = (kind, extra) => Object.assign({id: kind[0] + (++pos), kind, position: String(pos * 256), revision: '1', turn_id: 't1', created_at: '2026-01-01T00:00:00Z'}, extra);
const tool = (state, extra) => it('tool_call', Object.assign({name: 'Bash', tool_kind: 'execute', state, call_id: 'c' + pos, locations: []}, extra));
const live = {activity: {state: 'working'}, requests: [], queue: [], tasks: []};
const turns = {t1: {id: 't1', position: '0', revision: '1', state: 'running', started_at: '2026-01-01T00:00:00Z'}};

function draw(items, open) {
  const fold = P.project({items, live, turns}).rows.filter(r => r.type === 'fold').at(-1);
  const html = R.renderRow(fold, {ui: {isOpen: k => open && k === fold.key}, live});
  const head = html.slice(0, html.indexOf('</div>') + 6);
  const spinners = (html.match(/class="(yx-)?spin[ "]/g) || []).length;
  return {fold, head, spinners, headSpins: /class="spin[ "]/.test(head)};
}

test('collapsed with a running call: the call spins, the head shows its disclosure', () => {
  pos = 0;
  const d = draw([it('user_message', {blocks: []}), tool('succeeded'), tool('running')], false);
  assert.ok(d.fold.running);
  assert.equal(d.headSpins, false, d.head);
  assert.match(d.head, /class="dis"/);
  assert.equal(d.spinners, 1);
});

test('collapsed while the agent thinks: the Thinking row spins, the head does not', () => {
  pos = 0;
  const d = draw([it('user_message', {blocks: []}), tool('succeeded'), it('reasoning', {visibility: 'full', body: {text: 'Plan'}})], false);
  assert.ok(d.fold.thinking);
  assert.equal(d.headSpins, false, d.head);
  assert.equal(d.spinners, 1);
});

test('open with a running call: the call spins, the head keeps its disclosure', () => {
  pos = 0;
  const d = draw([it('user_message', {blocks: []}), tool('succeeded'), tool('running')], true);
  assert.equal(d.headSpins, false);
  assert.match(d.head, /class="dis open"/);
  assert.equal(d.spinners, 1);
});

test('open while the agent thinks before writing anything: no row spins, so the head does', () => {
  pos = 0;
  const d = draw([it('user_message', {blocks: []}), tool('succeeded'), it('reasoning', {visibility: 'full', body: {text: 'Plan'}})], true);
  assert.ok(d.fold.running);
  assert.equal(d.headSpins, true, d.head);
  assert.equal(d.spinners, 1);
});

test('open with thinking that streams: its row spins, the head keeps its disclosure', () => {
  pos = 0;
  const d = draw([it('user_message', {blocks: []}), tool('succeeded'), it('reasoning', {visibility: 'full', streaming: true, body: {text: 'Plan'}})], true);
  assert.equal(d.headSpins, false, d.head);
  assert.equal(d.spinners, 1);
});
