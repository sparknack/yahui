// node --test apple/Packages/YahuiApp/Tests/chat/commands.test.mjs
// The composer's slash menu and chips (Sources/ChatHost/Resources/Chat/
// commands.js) on lists shaped as the source builds them (`agent.commands`:
// core/yahui-agents/src/commands.rs).
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';

const require = createRequire(import.meta.url);
const C = require('../../Sources/ChatHost/Resources/Chat/commands.js');

const list = {
  agent: 'pi', table_version: '1.6.1',
  commands: [
    {text: '/settings', description: 'Open settings menu', behavior: 'picker', origin: 'builtin', provenance: 'pi 1.6.1 command table', verified: true},
    {text: '/model', argument_hint: '<provider/model>', description: 'Select model (opens selector UI)', behavior: 'picker', origin: 'builtin', provenance: 'pi 1.6.1 command table'},
    {text: '/thinking', argument_hint: '<level>', description: 'Set thinking level', behavior: 'picker', origin: 'builtin', provenance: 'pi 1.6.1 command table'},
    {text: '/compact', argument_hint: '[instructions]', description: 'Manually compact the session context', behavior: 'plain', origin: 'builtin', provenance: 't'},
    {text: '/new', description: 'Start a new session', behavior: 'session_change', origin: 'builtin', provenance: 't'},
    {text: '/review', description: 'Review staged changes', behavior: 'plain', origin: 'user', provenance: '~/.pi/agent/prompts'},
    {text: '/skill:pdf-tools', description: 'Extract text from PDFs', behavior: 'plain', origin: 'skill', provenance: '~/.agents/skills'},
  ],
  settings: [
    {category: 'model', options: [{value: 'router/codex/gpt-6-luna', label: 'GPT-6-Luna'}], switch: 'command', terminal_command: '/model'},
    {category: 'effort', options: [{value: 'low'}, {value: 'medium'}], switch: 'command', terminal_command: '/thinking'},
  ],
};

test('every match is listed, not the first eight', () => {
  const many = { commands: Array.from({ length: 30 }, (_, i) => ({ text: '/c' + i, origin: 'builtin' })) };
  assert.equal(C.menu('/', many).rows.length, 30);
  assert.equal(C.menu('/c', many).rows.length, 30);
});

test('the menu opens on a command word at the start and filters as you type', () => {
  assert.equal(C.menu('hello', list), null);
  assert.equal(C.menu('/model x', list), null, 'closed once arguments follow');
  assert.equal(C.menu('see /model', list), null);
  const all = C.menu('/', list);
  assert.equal(all.total, 7);
  assert.equal(all.rows.length, 7);
  assert.deepEqual(all.rows.map(r => r.c.text).slice(0, 2), ['/settings', '/model'], "the source's order");
  const m = C.menu('/th', list);
  assert.deepEqual(m.rows.map(r => r.c.text), ['/thinking']);
  assert.deepEqual([m.rows[0].at, m.rows[0].len], [0, 2]);
  // Inside a name, then in a description; built-ins first at the same rank.
  assert.deepEqual(C.menu('/pdf', list).rows.map(r => r.c.text), ['/skill:pdf-tools']);
  // A description match: /new's "Start a new session" and /compact's "session context".
  assert.deepEqual(C.menu('/session', list).rows.map(r => r.c.text), ['/compact', '/new']);
  assert.ok(C.menu('/frob', list).empty);
  // Closed with Esc for this word; typing more opens it again.
  assert.equal(C.menu('/mo', list, '/mo'), null);
  assert.ok(C.menu('/mod', list, '/mo'));
});

test('loading and an agent without a list', () => {
  assert.ok(C.menu('/', null).loading);
  const u = C.menu('/', {commands: [], notes: ['Yahui has no command list for Claude Code']});
  assert.ok(u.unlisted && u.notes.length === 1);
});

test('choosing inserts the command; the warning says what the chat cannot show', () => {
  assert.equal(C.insertion(list.commands[0]), '/settings');
  assert.equal(C.insertion(list.commands[2]), '/thinking ');
  assert.equal(C.warning('/compact now', list, 'Pi'), null, 'plain');
  const s = C.warning('/new', list, 'Pi');
  assert.equal(s.kind, 'session');
  assert.match(s.text, /stays on the session Pi started with until Pi is restarted/);
  const p = C.warning('/thinking', list, 'Pi');
  assert.deepEqual([p.kind, p.terminal], ['picker', true]);
  assert.equal(C.warning('/thinking medium', list, 'Pi'), null, 'the direct form needs no picker');
  assert.equal(C.warning('/unknown', list, 'Pi'), null);
  // Answered only in the terminal: said with or without arguments; nothing to wait for once sent.
  const side = {commands: [{text: '/btw', argument_hint: '[question]', behavior: 'terminal_answer', origin: 'builtin', provenance: 't'}]};
  for (const d of ['/btw', '/btw why?']) {
    assert.deepEqual(C.warning(d, side, 'Pi'), {kind: 'terminal_answer', text: 'Pi answers /btw in its terminal', terminal: true});
  }
  assert.ok(C.answeredInTerminal('/btw why?', side));
  assert.ok(!C.answeredInTerminal('/thinking medium', list));
  assert.equal(C.provenance(list.commands[0]), 'pi 1.6.1 command table · seen in its menu');
});

test("chips: the agent's value now, its label, and what a click does", () => {
  const info = {settings: [{category: 'model', value: 'router/codex/gpt-6-luna'}, {category: 'effort', value: 'low'}]};
  const m = C.chip('model', info, null, list);
  assert.deepEqual([m.label, m.from], ['GPT-6-Luna', 'record']);
  // The screen's status line wins over the record (Codex records at the next turn).
  const e = C.chip('effort', info, {settings: [{category: 'effort', value: 'medium'}]}, list);
  assert.deepEqual([e.value, e.from], ['medium', 'screen']);
  // A display name on the screen maps back to the value.
  const codex = {settings: [{category: 'model', options: [{value: 'gpt-6-luna', label: 'GPT-6-Luna'}], switch: 'command'}]};
  assert.equal(C.chip('model', {}, {settings: [{category: 'model', value: 'GPT-6-Luna'}]}, codex).value, 'gpt-6-luna');
  // Without a list: the raw value.
  assert.equal(C.chip('effort', info, null, null).label, 'low');
  assert.equal(C.chip('mode', info, null, list), null);
  // Nothing recorded or shown yet: the chip still offers the choices.
  const blank = C.chip('effort', {}, null, list);
  assert.deepEqual([blank.label, blank.value, C.chipAction(blank, true, true).kind], ['Effort', null, 'menu']);
  assert.equal(C.chipAction(e, true, true).kind, 'menu');
  assert.equal(C.chipAction(e, false, true).kind, 'none', 'not now (the capability says why)');
  const term = {category: 'model', value: 'x', choices: {switch: 'terminal', options: [], terminal_command: '/model'}};
  assert.deepEqual(C.chipAction(term, true, true), {kind: 'terminal', command: '/model'});
  assert.equal(C.chipAction(term, true, false).kind, 'none', 'nothing is typed while sending is off');
  assert.equal(C.chipAction(C.chip('effort', info, null, null), true, true).kind, 'none');
});

test('words after a setting change', () => {
  assert.equal(C.settingNote({receipt: 'delivered', result: {confirmed: true}}), null);
  assert.ok(C.settingNote({receipt: 'delivered', result: {confirmed: false}}, 'Codex').terminal);
  assert.match(C.settingNote({receipt: 'refused', reason: 'setting_value_unknown'}, 'Pi').text, /Pi doesn't offer/);
  // The agent's picker changed nothing: why, a rollback, and the terminal.
  const off = C.settingNote({receipt: 'delivered', result: {confirmed: false, reason: 'value_not_offered'}}, 'Pi');
  assert.deepEqual(off, {bad: true, text: "Pi's picker doesn't offer that now · nothing was changed", terminal: true, failed: true});
  const blind = C.settingNote({receipt: 'delivered', result: {confirmed: false, reason: 'picker_unreadable'}}, 'Pi');
  assert.deepEqual(blind, {bad: true, text: "Couldn't read Pi's picker · nothing was changed", terminal: true, failed: true});
  assert.ok(C.settingNote({receipt: 'delivered', result: {confirmed: false, reason: 'agent_busy'}}, 'Pi').failed, 'a newer word still rolls back');
  assert.ok(!C.settingNote({receipt: 'delivered', result: {confirmed: false}}, 'Pi').failed, 'without a reason: applied, not shown yet');
});

test("the agent refused its own command: its own line, else the words for a refusal; an unknown reason's message is not drawn", () => {
  const said = C.settingNote({receipt: 'delivered', result: {confirmed: false, observed: 'high', from: 'screen', reason: 'agent_refused', message: 'The effort is fixed by the environment'}}, 'Pi');
  assert.deepEqual(said, {bad: true, text: 'Pi refused: The effort is fixed by the environment', terminal: true, failed: true});
  const mute = C.settingNote({receipt: 'delivered', result: {confirmed: false, observed: 'high', from: 'screen', reason: 'agent_refused'}}, 'Pi');
  assert.deepEqual(mute, {bad: true, text: 'Pi refused the change · nothing was changed', terminal: true, failed: true});
  assert.equal(C.settingNote({receipt: 'delivered', result: {confirmed: false, reason: 'agent_refused', message: 'No'}}).text, 'The agent refused: No', 'no name: the agent');
  const newer = C.settingNote({receipt: 'delivered', result: {confirmed: false, reason: 'agent_away', message: 'Not now'}}, 'Pi');
  assert.deepEqual(newer, {bad: true, text: 'Pi changed nothing · check the terminal', terminal: true, failed: true});
});

test("efforts per model: the effort menu keeps the model's, [] offers none, absent offers all", () => {
  const l = {settings: [
    {category: 'model', options: [{value: 'p/a', label: 'A', efforts: ['low', 'high']}, {value: 'p/c', efforts: []}, {value: 'p/d'}], switch: 'command', scope: 'default'},
    {category: 'effort', options: [{value: 'low'}, {value: 'medium'}, {value: 'high'}], switch: 'command'},
  ]};
  assert.deepEqual(C.efforts(l, 'p/a'), ['low', 'high']);
  assert.deepEqual(C.efforts(l, 'A'), ['low', 'high'], 'a label names the option');
  assert.deepEqual(C.efforts(l, 'c'), [], 'a value without its provider prefix');
  assert.equal(C.efforts(l, 'p/d'), undefined);
  assert.equal(C.efforts(l, 'p/zz'), undefined);
  const e = C.chip('effort', {settings: [{category: 'effort', value: 'low'}]}, null, l);
  assert.deepEqual(C.chipAction(e, true, true, ['low', 'high']).options.map(o => o.value), ['low', 'high']);
  assert.deepEqual(C.chipAction(e, true, true, undefined).options.map(o => o.value), ['low', 'medium', 'high']);
  assert.deepEqual(C.chipAction(e, true, true, []), {kind: 'none', fixed: true});
  assert.equal(C.chipAction(e, true, true, []).fixed, true);
  assert.equal(C.chipAction(e, true, true, ['low']).note, undefined, 'no scope on the effort choices');
  // scope default: the model menu says so.
  const m = C.chip('model', {settings: [{category: 'model', value: 'p/a'}]}, null, l);
  assert.equal(C.chipAction(m, true, true).note, 'Also becomes the default for new sessions');
  // After a model change: keep the effort the model takes; else its first one the effort choices offer.
  assert.equal(C.effortAfter(l, 'p/a', 'high'), null);
  assert.equal(C.effortAfter(l, 'p/a', 'medium'), 'low');
  assert.equal(C.effortAfter(l, 'p/c', 'medium'), null, 'not adjustable');
  assert.equal(C.effortAfter(l, 'p/d', 'medium'), null, 'not known');
  assert.equal(C.effortAfter(l, 'p/a', null), null, 'the current effort not known');
});

test('a chip menu of ten options or more takes a filter; the filter keeps the options whose label or value holds every word, in order', () => {
  const opts = n => Array.from({length: n}, (_, i) => ({value: `provider/route/model-${i}`}));
  const chipOf = n => C.chip('model', {settings: [{category: 'model', value: 'provider/route/model-0'}]}, null,
    {settings: [{category: 'model', options: opts(n), switch: 'command'}]});
  assert.equal(C.chipAction(chipOf(9), true, true).filter, undefined, 'nine read at a glance');
  assert.equal(C.chipAction(chipOf(10), true, true).filter, true);
  const list = [
    {value: 'gateway/codex/gpt-6-luna', label: 'GPT-6 Luna'},
    {value: 'gateway/codex/gpt-6-terra'},
    {value: 'gateway/other/luna-mini', label: 'Luna Mini', description: 'not matched by its description: terra'},
    {value: 'builtin-fast'},
  ];
  const kept = q => C.filterOptions(list, q).map(o => o.value);
  assert.deepEqual(kept(''), list.map(o => o.value), 'no words: all');
  assert.deepEqual(kept('   '), list.map(o => o.value));
  assert.deepEqual(kept('LUNA'), ['gateway/codex/gpt-6-luna', 'gateway/other/luna-mini'], 'any case, the label or the value, in order');
  assert.deepEqual(kept('terra'), ['gateway/codex/gpt-6-terra'], 'not the description');
  assert.deepEqual(kept('codex luna'), ['gateway/codex/gpt-6-luna'], 'every word');
  assert.deepEqual(kept('6 luna'), ['gateway/codex/gpt-6-luna']);
  assert.deepEqual(kept('nothing-like-it'), []);
  assert.deepEqual(C.filterOptions(undefined, 'x'), []);
});
