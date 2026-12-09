// node --test apple/Packages/YahuiApp/Tests/chat/turnorigin.test.mjs
// A turn that started without a prompt (`Turn.origin`): one line above the
// turn, as the design's "Scheduled run" note: what started it, its label, the
// turn's start time. A schedule, a background task, another session, a hook, a
// goal, a limit reset, a `!` shell command the user ran; a word the page does
// not know only with a label (the label is then the line). A prompt, a queued message, `unknown` and an
// unlabelled unknown word draw nothing. Once per turn, also when the turn's
// items are split. Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const P = require('../../Sources/ChatHost/Resources/Chat/projection.js');

test('projection: which origins get a line, and its words', () => {
  const line = origin => P.originLine({id: 'T', origin});
  for (const kind of ['schedule', 'background_task', 'peer', 'hook', 'goal', 'limit_reset', 'shell']) assert.ok(line({kind}), kind);
  for (const kind of ['prompt', 'queued', 'unknown']) assert.equal(line({kind, label: 'x'}), null, kind);
  assert.equal(line({kind: 'webhook'}), null, 'an unknown word without a label');
  assert.deepEqual(line({kind: 'shell'}), {mark: '!', head: 'You ran a shell command', label: ''});
  assert.equal(line({kind: 'toString'}), null, 'not a word of the table');
  assert.deepEqual(line({kind: 'schedule', label: 'nightly-review'}), {mark: '◷', head: 'Scheduled run', label: 'nightly-review'});
  assert.deepEqual(line({kind: 'webhook', label: 'deploy finished'}), {mark: '▸', head: 'deploy finished', label: ''}, 'an unknown word: its label is the line');
  assert.equal(line(undefined), null);
});

const text = s => [{type: 'text', body: {text: s}}];
function conversation() {
  let p = 0;
  const at = (turn, x) => Object.assign({position: String(++p * 256), revision: '1', created_at: '2026-01-01T10:00:00Z'}, turn ? {turn_id: turn} : {}, x);
  const items = [
    at('T1', {id: 'u1', kind: 'user_message', blocks: text('Hello')}),
    at('T1', {id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Hi.')}),
    at('T2', {id: 'c2', kind: 'tool_call', name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'k2', locations: [], display: {type: 'shell', command: 'make review', exit_code: 0}}),
    // Something outside the turn in the middle of it: the turn's items come in two groups.
    at(null, {id: 'b2', kind: 'boundary', reason: 'resumed'}),
    at('T2', {id: 'a2', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Nothing new.')}),
    at('T3', {id: 'n3', kind: 'task_notice', task_id: 'bg1', state: 'completed', title: 'make build'}),
    at('T3', {id: 'a3', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('The build passed.')}),
    at('T4', {id: 'a4', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Deployed.')}),
    at('T5', {id: 'c5', kind: 'tool_call', name: 'Bash', tool_kind: 'execute', state: 'succeeded', call_id: 'k5', locations: [], display: {type: 'shell', command: 'git status', exit_code: 0}}),
    at('T6', {id: 'a6', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Done.')}),
  ];
  const turn = (id, origin, n) => ({id, position: String(n * 256), revision: '1', state: 'ended', outcome: 'completed', duration_ms: 2000, origin, started_at: '2026-01-01T10:' + String(n).padStart(2, '0') + ':00Z'});
  const turns = [
    turn('T1', {kind: 'prompt', item_id: 'u1'}, 1),
    turn('T2', {kind: 'schedule', label: 'nightly-review'}, 3),
    turn('T3', {kind: 'background_task', item_id: 'n3', task_id: 'bg1'}, 6),
    turn('T4', {kind: 'webhook', label: 'deploy finished'}, 8),
    turn('T5', {kind: 'shell'}, 9),
    turn('T6', {kind: 'webhook'}, 10),
  ];
  return {items, turns};
}

for (const engine of ['chromium', 'webkit']) {
  test(`${engine}: a turn started without a prompt says what started it, once, above the turn`, {skip: engine === 'webkit' ? skipWebKit : skip}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conversation());
      await t.frame();
      const lines = await t.page.evaluate(() => [...document.querySelectorAll('.row .nl.origin')].map(n => ({
        key: n.closest('.row').dataset.key, kind: n.dataset.origin, role: n.getAttribute('role'),
        head: n.querySelector('b').textContent, rest: n.querySelector('b + span').textContent, time: n.querySelector('.t').textContent,
      })));
      assert.deepEqual(lines.map(l => [l.key, l.kind]), [['origin:T2', 'schedule'], ['origin:T3', 'background_task'], ['origin:T4', 'webhook'], ['origin:T5', 'shell']],
        'prompt, and an unknown word without a label: no line; a turn in two groups: one line');
      assert.equal(lines[0].head, 'Scheduled run');
      assert.equal(lines[0].rest, '· nightly-review');
      assert.equal(lines[1].head, 'Started by a background task');
      assert.equal(lines[1].rest, '');
      assert.equal(lines[2].head, 'deploy finished', 'an unknown word: its label is the line');
      assert.equal(lines[3].head, 'You ran a shell command');
      for (const l of lines) { assert.equal(l.role, 'note'); assert.match(l.time, /^\d{1,2}:\d{2}$/, 'the turn\'s start time'); }

      // Above the turn: after the previous turn's answer, before the turn's first row.
      const keys = await t.page.evaluate(() => [...document.querySelectorAll('.row')].map(r => r.dataset.key));
      const at = k => keys.indexOf(k);
      assert.ok(at('a1') < at('origin:T2'), keys.join(' '));
      const firstT2 = keys.findIndex(k => k !== 'origin:T2' && k.includes('T2') || k === 'c2' || k === 'a2');
      assert.ok(at('origin:T2') < firstT2, keys.join(' '));
      assert.ok(at('a2') < at('origin:T3') && at('origin:T3') < at('n3'), keys.join(' '));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
