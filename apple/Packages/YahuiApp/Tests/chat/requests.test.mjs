// node --test apple/Packages/YahuiApp/Tests/chat/requests.test.mjs
// Request cards (Sources/ChatHost/Resources/Chat/requests.js) on requests
// shaped as the source builds them from the captured dialogs
// (core/yahui-agents/tests/fixtures/screens): options
// o1…oN in screen order with the screen's labels and descriptions, `esc`
// (Cancel) where the agent's Esc is a known cancel, a question also as
// questions[0], answer_in_terminal for what Yahui does not answer by keys.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {readFileSync} from 'node:fs';

const require = createRequire(import.meta.url);
const Q = require('../../Sources/ChatHost/Resources/Chat/requests.js');

const caps = {available: ['prompt.submit', 'request.answer'], unavailable: {'prompt.submit': 'request_pending'}};
const env = extra => Object.assign({agentName: 'Agent', readOnly: false, capabilities: caps, answer: {}, now: 1000}, extra);

const shell = {
  id: 'rq_shell', kind: 'permission', title: 'Would you like to run the following command?',
  message: {text: 'Reason: May I run `ls -la`?'}, subject: {command: 'ls -la'},
  options: [
    {id: 'o1', label: 'Yes, proceed (y)', kind: 'allow_once'},
    {id: 'o2', label: "Yes, and don't ask again for commands that start with `ls -la` (p)", kind: 'allow_always'},
    {id: 'o3', label: 'No, and tell the agent what to do differently (esc)', kind: 'reject_once'},
  ],
};
const ask = {
  id: 'rq_ask', kind: 'question', title: 'Ask',
  options: [
    {id: 'o1', label: 'Red', kind: 'submit'}, {id: 'o2', label: 'Green', kind: 'submit'}, {id: 'o3', label: 'Blue', kind: 'submit'},
    {id: 'o4', label: 'Other: type your own', kind: 'submit', takes_text: true},
    {id: 'esc', label: 'Cancel', kind: 'cancel', description: 'Esc'},
  ],
  questions: [{id: 'q1', text: 'Which color do you prefer?', options: [
    {id: 'o1', label: 'Red'}, {id: 'o2', label: 'Green'}, {id: 'o3', label: 'Blue'}, {id: 'o4', label: 'Other: type your own'}], multi_select: false, allows_text: true}],
};
const plan = {
  id: 'rq_plan', kind: 'plan_approval', title: 'Implement this plan?', tool_call: 'i_plan',
  options: [
    {id: 'o1', label: 'Yes, implement this plan', kind: 'other', description: 'Switch to Default and start coding'},
    {id: 'o2', label: 'Yes, clear context and implement', kind: 'other', description: 'Start a fresh thread'},
    {id: 'o3', label: 'No, stay in Plan mode', kind: 'reject_once', description: 'Continue planning with the model'},
  ],
};

test('a permission card draws exactly the source options, in order, answerable', () => {
  const c = Q.card(shell, env());
  assert.deepEqual(c.options.map(o => o.id), ['o1', 'o2', 'o3']);
  assert.deepEqual(c.options.map(o => o.label), shell.options.map(o => o.label), 'labels as the source gives them');
  assert.deepEqual(c.options.map(o => o.tone), ['primary', '', 'danger']);
  assert.ok(c.options.every(o => !o.disabled));
  assert.equal(c.kicker, 'Needs permission');
  assert.equal(c.flat, false);
});

test('a question: choices as radio rows with their descriptions, Cancel in the foot, Submit once chosen', () => {
  let c = Q.card(ask, env());
  assert.equal(c.kicker, 'Agent is asking');
  assert.deepEqual(c.options.filter(o => o.choice).map(o => o.id), ['o1', 'o2', 'o3', 'o4']);
  assert.deepEqual(c.options.filter(o => !o.choice).map(o => [o.id, o.tone]), [['esc', 'quiet']], 'the agent-offered Cancel stays');
  assert.equal(c.submit.disabled, true);
  c = Q.card(ask, env({selected: 'o2'}));
  assert.equal(c.submit.disabled, false);
  assert.equal(c.submit.option, 'o2');
  c = Q.card(ask, env({selected: 'o4'}));
  assert.equal(c.submit.terminal, true, 'a free-text choice stays visible and is answered in the terminal');
  assert.ok(c.options.find(o => o.id === 'o4').terminal);
});

// A request that takes every question together (`answer_by: questions`, 03.03 §6): the shape the
// source gives (core/yahui-protocol/tests/fixtures/agent/intents.json `questions_request`).
const together = {
  id: 'rq_all', kind: 'question', title: 'Questions', answer_by: 'questions',
  options: [{id: 'submit', label: 'Submit', kind: 'submit'}],
  questions: [
    {id: 'q0', header: 'Output', text: 'Where should verbose output go?', multi_select: false, allows_text: true,
      options: [{id: 'q0o0', label: 'stderr', description: 'Keeps stdout clean for pipes'}, {id: 'q0o1', label: 'stdout'}]},
    {id: 'q1', header: 'Levels', text: 'Should -v repeat for more detail?', multi_select: false,
      options: [{id: 'q1o0', label: 'No, one level'}, {id: 'q1o1', label: 'Yes, -vv adds debug output'}]},
  ],
};

test('questions answered together: one block each, Submit with its label once each has a choice, one answer per question', () => {
  let c = Q.card(together, env());
  assert.equal(c.question, null, 'not the one-question card');
  assert.deepEqual(c.questions.map(q => [q.id, q.header, q.text, q.typed]),
    [['q0', 'Output', 'Where should verbose output go?', true], ['q1', 'Levels', 'Should -v repeat for more detail?', false]]);
  assert.deepEqual(c.questions[0].options.map(o => [o.id, o.label, o.description]), [['q0o0', 'stderr', 'Keeps stdout clean for pipes'], ['q0o1', 'stdout', null]]);
  assert.ok(c.questions.every(q => q.chosen.length === 0 && !q.answered && q.options.every(o => !o.disabled)));
  assert.ok(c.questions.every(q => q.entry === null), 'no text entry: the source does not type text');
  assert.deepEqual([c.submit.option, c.submit.label, c.submit.disabled, c.submit.answers], ['submit', 'Submit', true, null]);
  // One chosen, an id that is not that question's ignored.
  c = Q.card(together, env({chosen: {q0: {ids: ['q0o1']}, q1: {ids: ['q0o0']}}}));
  assert.deepEqual(c.questions.map(q => q.chosen), [['q0o1'], []]);
  assert.equal(c.submit.disabled, true);
  c = Q.card(together, env({chosen: {q1: {ids: ['q1o1']}, q0: {ids: ['q0o0']}, qz: {ids: ['x']}}}));
  assert.equal(c.submit.disabled, false);
  assert.deepEqual(c.submit.answers, [{question_id: 'q0', option_ids: ['q0o0']}, {question_id: 'q1', option_ids: ['q1o1']}], 'in the order of the questions');
  assert.equal(c.submit.summary, 'stderr · Yes, -vv adds debug output');
  // While it is sent: nothing to choose or press.
  const s = Q.reduce({}, {type: 'send', requestId: 'rq_all', optionId: 'submit', label: c.submit.summary, now: 0});
  c = Q.card(together, env({chosen: {q0: {ids: ['q0o0']}, q1: {ids: ['q1o1']}}, answer: s, now: 10}));
  assert.ok(c.busy && c.submit.disabled && c.questions.every(q => q.options.every(o => o.disabled)));
  assert.equal(c.status.text, 'Answering · stderr · Yes, -vv adds debug output…');
});

test('questions answered together, not from here: flat, every question kept to read, no choice counts', () => {
  const c = Q.card(together, env({readOnly: true, chosen: {q0: {ids: ['q0o0']}, q1: {ids: ['q1o0']}}}));
  assert.ok(c.flat && c.why === 'View only on this device');
  assert.equal(c.questions.length, 2);
  assert.ok(c.questions.every(q => q.chosen.length === 0 && !q.answered));
  assert.ok(c.submit.disabled && c.submit.answers === null);
});

// The same request where the source types text (`types_text`), with a question of several choices and a
// decline option (03.03 §6, §9: Claude Code's questions on tabs, "Chat about this").
const typing = {
  id: 'rq_typed', kind: 'question', title: 'Questions', answer_by: 'questions', types_text: true,
  options: [{id: 'submit', label: 'Submit', kind: 'submit'}, {id: 'chat', label: 'Chat about this', kind: 'decline'}],
  questions: [
    {id: 'q0', header: 'Output', text: 'Where should verbose output go?', multi_select: false, allows_text: true,
      options: [{id: 'q0o0', label: 'stderr'}, {id: 'q0o1', label: 'stdout'}]},
    {id: 'q1', header: 'Formats', text: 'Which formats?', multi_select: true, allows_text: true,
      options: [{id: 'q1o0', label: 'JSON'}, {id: 'q1o1', label: 'YAML'}, {id: 'q1o2', label: 'TOML'}]},
    {id: 'q2', header: 'Flag', text: 'Which flag name?', multi_select: false,
      options: [{id: 'q2o0', label: '--verbose'}, {id: 'q2o1', label: '--debug'}]},
  ],
};

test('questions together: a question of several choices takes any number of its options, in their order', () => {
  let c = Q.card(typing, env({chosen: {q0: {ids: ['q0o0']}, q1: {ids: ['q1o2', 'q1o0', 'q0o1']}, q2: {ids: ['q2o1']}}}));
  assert.deepEqual(c.questions.map(q => q.multi), [false, true, false]);
  assert.deepEqual(c.questions[1].chosen, ['q1o0', 'q1o2'], 'the options of the question, in its order');
  assert.deepEqual(c.questions[1].options.map(o => o.on), [true, false, true]);
  assert.equal(c.submit.disabled, false);
  assert.deepEqual(c.submit.answers, [{question_id: 'q0', option_ids: ['q0o0']}, {question_id: 'q1', option_ids: ['q1o0', 'q1o2']}, {question_id: 'q2', option_ids: ['q2o1']}]);
  assert.equal(c.submit.summary, 'stderr · JSON, TOML · --debug');
  // A question of one choice takes one, whatever the page holds.
  c = Q.card(typing, env({chosen: {q0: {ids: ['q0o1', 'q0o0']}}}));
  assert.deepEqual(c.questions[0].chosen, ['q0o0']);
  // Nothing ticked: no answer.
  c = Q.card(typing, env({chosen: {q0: {ids: ['q0o0']}, q1: {ids: []}, q2: {ids: ['q2o0']}}}));
  assert.ok(!c.questions[1].answered && c.submit.disabled && c.submit.why === 'Answer every question');
});

test('questions together, types_text: a typed answer is the answer of a question of one choice once chosen, as typed', () => {
  let c = Q.card(typing, env());
  assert.deepEqual(c.questions.map(q => q.entry && [q.entry.value, q.entry.on]), [['', false], ['', false], null], 'an entry where the question allows_text');
  // Typed, then an option chosen again: the option is the answer, the text kept.
  c = Q.card(typing, env({chosen: {q0: {ids: ['q0o1'], text: 'a file', other: false}}}));
  assert.deepEqual([c.questions[0].chosen, c.questions[0].entry.value, c.questions[0].entry.on, c.questions[0].said], [['q0o1'], 'a file', false, null]);
  // The text chosen but blank: no answer.
  c = Q.card(typing, env({chosen: {q0: {ids: ['q0o1'], text: '  \n ', other: true}}}));
  assert.deepEqual([c.questions[0].chosen, c.questions[0].entry.on, c.questions[0].answered], [[], true, false]);
  // The text chosen: no option, the text as typed (line breaks kept); the pending line its first line.
  const text = '  stderr, and\na log file  ';
  c = Q.card(typing, env({chosen: {q0: {ids: ['q0o1'], text, other: true}, q1: {ids: ['q1o1']}, q2: {ids: ['q2o0']}}}));
  assert.equal(c.submit.disabled, false);
  assert.deepEqual(c.submit.answers[0], {question_id: 'q0', option_ids: [], text});
  assert.equal(c.submit.summary, 'stderr, and · YAML · --verbose');
});

test('questions together, types_text: on a question of several choices the text is one more choice, ticked while not blank', () => {
  let c = Q.card(typing, env({chosen: {q0: {ids: ['q0o0']}, q1: {ids: ['q1o1'], text: ' '}, q2: {ids: ['q2o0']}}}));
  assert.equal(c.questions[1].entry.on, false);
  assert.deepEqual(c.submit.answers[1], {question_id: 'q1', option_ids: ['q1o1']}, 'blank: no text');
  c = Q.card(typing, env({chosen: {q0: {ids: ['q0o0']}, q1: {ids: ['q1o1', 'q1o2'], text: 'INI'}, q2: {ids: ['q2o0']}}}));
  assert.equal(c.questions[1].entry.on, true);
  assert.deepEqual(c.submit.answers[1], {question_id: 'q1', option_ids: ['q1o1', 'q1o2'], text: 'INI'});
  assert.equal(c.submit.summary, 'stderr · YAML, TOML, INI · --verbose');
  // The text alone answers it.
  c = Q.card(typing, env({chosen: {q0: {ids: ['q0o0']}, q1: {text: 'INI'}, q2: {ids: ['q2o0']}}}));
  assert.deepEqual(c.submit.answers[1], {question_id: 'q1', option_ids: [], text: 'INI'});
});

test('questions together without types_text: no entry, typed text never sent (as before)', () => {
  const r = Object.assign({}, typing, {types_text: undefined});
  const c = Q.card(r, env({chosen: {q0: {ids: ['q0o0'], text: 'x', other: true}, q1: {ids: ['q1o0'], text: 'y'}, q2: {ids: ['q2o0']}}}));
  assert.ok(c.questions.every(q => q.entry === null));
  assert.deepEqual(c.questions.map(q => q.typed), [true, true, false]);
  assert.deepEqual(c.submit.answers, [{question_id: 'q0', option_ids: ['q0o0']}, {question_id: 'q1', option_ids: ['q1o0']}, {question_id: 'q2', option_ids: ['q2o0']}]);
});

test('questions together: answering held or busy: entries disabled; view only: nothing counts', () => {
  const s = Q.reduce({}, {type: 'send', requestId: 'rq_typed', optionId: 'submit', label: 'x', now: 0});
  let c = Q.card(typing, env({chosen: {q0: {text: 'a', other: true}}, answer: s, now: 10}));
  assert.ok(c.busy && c.questions.filter(q => q.entry).every(q => q.entry.disabled));
  c = Q.card(typing, env({readOnly: true, chosen: {q0: {text: 'a', other: true}}}));
  assert.ok(c.flat && c.questions[0].entry.value === '' && !c.questions[0].answered);
});

test('a decline on a question reads quiet, never danger; on a permission it is still danger', () => {
  let c = Q.card(typing, env());
  assert.deepEqual(c.options.map(o => [o.id, o.tone]), [['submit', 'primary'], ['chat', 'quiet']]);
  c = Q.card(Object.assign({}, shell, {options: [...shell.options, {id: 'd', label: 'Decline', kind: 'decline'}]}), env());
  assert.equal(c.options.find(o => o.id === 'd').tone, 'danger');
});

test('one question, types_text: a choice that takes text is typed on the card; Submit waits for the text', () => {
  const r = Object.assign({}, ask, {types_text: true});
  let c = Q.card(r, env());
  const other = c.options.find(o => o.id === 'o4');
  assert.deepEqual([other.entry, other.terminal], [true, false]);
  c = Q.card(r, env({selected: 'o4'}));
  assert.deepEqual([c.submit.disabled, c.submit.why, c.submit.terminal, c.submit.text], [true, 'Type your answer', false, null]);
  c = Q.card(r, env({selected: 'o4', texts: {o4: '  '}}));
  assert.equal(c.submit.disabled, true, 'blank');
  c = Q.card(r, env({selected: 'o4', texts: {o4: 'Teal\nor cyan'}}));
  assert.deepEqual([c.submit.disabled, c.submit.option, c.submit.text], [false, 'o4', 'Teal\nor cyan']);
  // Another choice: no text with it.
  c = Q.card(r, env({selected: 'o2', texts: {o4: 'Teal'}}));
  assert.deepEqual([c.submit.disabled, c.submit.option, c.submit.text], [false, 'o2', null]);
  // Without types_text: typed in the terminal, as before.
  c = Q.card(ask, env({selected: 'o4', texts: {o4: 'Teal'}}));
  assert.deepEqual([c.options.find(o => o.id === 'o4').entry, c.submit.terminal, c.submit.text], [false, true, null]);
  // A permission's option that takes text stays in the terminal, types_text or not.
  const perm = Object.assign({}, shell, {types_text: true, options: [...shell.options, {id: 'o4', label: 'No, and say why', kind: 'reject_once', takes_text: true}]});
  assert.deepEqual(['entry', 'terminal'].map(k => Q.card(perm, env()).options.find(o => o.id === 'o4')[k]), [false, true]);
});

test('plan options keep their descriptions', () => {
  const c = Q.card(plan, env());
  assert.deepEqual(c.options.map(o => o.description), plan.options.map(o => o.description));
  assert.equal(c.options[2].tone, 'danger');
});

test('not answerable: view only, answer in the terminal, a capability reason, not listed', () => {
  let c = Q.card(shell, env({readOnly: true}));
  assert.ok(c.flat && !c.terminal && c.why === 'View only on this device');
  c = Q.card(Object.assign({}, ask, {unavailable: 'answer_in_terminal', unavailable_detail: 'multiple_questions'}), env());
  assert.ok(c.flat && c.terminal && /several questions/.test(c.why));
  // Not "one at a time": several questions are answered together (`answer_by: questions`) while the
  // terminal shows them at their start; this reason is for the rest (03.03 §9).
  assert.doesNotMatch(c.why, /one question at a time/);
  assert.match(c.why, /as the terminal shows them now/);
  c = Q.card(shell, env({capabilities: {available: [], unavailable: {'request.answer': 'input_busy'}}}));
  assert.ok(!c.flat && c.options.every(o => o.disabled) && c.why === 'Sending the previous message…');
  c = Q.card(shell, env({capabilities: {available: [], unavailable: {}}}));
  assert.ok(c.options.every(o => o.disabled) && /can't be answered from Yahui/.test(c.why));
});

// Not answered here: every question to read (`read`), one or several, answered together or not; on a card
// answered here, none.
test('not answerable: every question to read, in its order, with its header, text and choices', () => {
  const terminal = r => Object.assign({}, r, {unavailable: 'answer_in_terminal', unavailable_detail: 'unknown_dialog'});
  const ro = q => [q.header, q.text, q.options.map(o => [o.label, o.description, o.terminal])];
  // One question: a choice the request takes as text is typed in the terminal; none where the question takes no text.
  let c = Q.card(terminal(ask), env());
  assert.deepEqual(c.read.map(ro), [[null, 'Which color do you prefer?', [['Red', null, false], ['Green', null, false], ['Blue', null, false], ['Other: type your own', null, true]]]]);
  const noText = Object.assign({}, ask, {questions: [Object.assign({}, ask.questions[0], {allows_text: false})]});
  assert.deepEqual(Q.card(terminal(noText), env()).read[0].options.map(o => o.label), ['Red', 'Green', 'Blue']);
  // Several, as the record gives them (no options of the request's own, no answer_by).
  const several = terminal({id: 'rq_rec', kind: 'question', options: [], questions: together.questions});
  c = Q.card(several, env());
  assert.deepEqual(c.read.map(ro), [
    ['Output', 'Where should verbose output go?', [['stderr', 'Keeps stdout clean for pipes', false], ['stdout', null, false]]],
    ['Levels', 'Should -v repeat for more detail?', [['No, one level', null, false], ['Yes, -vv adds debug output', null, false]]],
  ]);
  assert.equal(c.questions, null, 'not the form of questions answered together');
  // Answered together, view only: the same list.
  assert.deepEqual(Q.card(together, env({readOnly: true})).read.map(ro), c.read.map(ro));
  // Answered here: none.
  assert.equal(Q.card(ask, env()).read, null);
  assert.equal(Q.card(together, env()).read, null);
  assert.equal(Q.card(terminal(shell), env()).read, null, 'a permission asks no question');
});

test('an answer in flight disables the card until the request leaves; then the card is gone (nothing remembered)', () => {
  let s = Q.reduce({}, {type: 'send', requestId: 'rq_shell', optionId: 'o1', label: 'Yes, proceed (y)', now: 0});
  let c = Q.card(shell, env({answer: s, now: 10}));
  assert.ok(c.busy && c.options.every(o => o.disabled) && c.options[0].busy);
  assert.equal(c.status.kind, 'sending');
  s = Q.reduce(s, {type: 'result', requestId: 'rq_shell', commandId: 'c1', receipt: 'delivered', now: 100});
  c = Q.card(shell, env({answer: s, now: 200}));
  assert.ok(c.busy, 'keys pressed: waiting for the agent');
  c = Q.card(shell, env({answer: s, now: 100 + Q.CONFIRM_WAIT + 1}));
  assert.ok(!c.busy && /not confirmed/.test(c.status.text), 'still asking after the keys: not confirmed, answerable again');
  s = Q.reduce(s, {type: 'live', requests: [], now: 300});
  assert.equal(s.inflight, null);
  assert.ok(!s.note);
});

test('a refusal is shown in words on the card; request_changed holds the new request for settle-linger', () => {
  let s = Q.reduce({}, {type: 'send', requestId: 'rq_shell', optionId: 'o1', label: 'Yes', now: 0});
  s = Q.reduce(s, {type: 'result', requestId: 'rq_shell', receipt: 'refused', reason: 'option_gone', now: 50});
  let c = Q.card(shell, env({answer: s, now: 60}));
  assert.equal(c.status.text, Q.REASONS.option_gone);
  assert.ok(!c.busy && c.options.every(o => !o.disabled));

  const next = Object.assign({}, shell, {id: 'rq_rm', subject: {command: 'rm -rf build/'}});
  s = Q.reduce({}, {type: 'send', requestId: 'rq_shell', optionId: 'o1', label: 'Yes', now: 0});
  s = Q.reduce(s, {type: 'result', requestId: 'rq_shell', receipt: 'refused', reason: 'request_changed', now: 100});
  s = Q.reduce(s, {type: 'live', requests: [next], now: 120});
  c = Q.card(next, env({answer: s, now: 200}));
  assert.ok(c.held && c.options.every(o => o.disabled), 'buttons held: a second tap cannot answer what was not read');
  assert.match(c.status.text, /different request/);
  c = Q.card(next, env({answer: s, now: 100 + Q.SETTLE_LINGER + 1}));
  assert.ok(!c.held && c.options.every(o => !o.disabled));

  s = Q.reduce({}, {type: 'send', requestId: 'rq_shell', optionId: 'o1', label: 'Yes', now: 0});
  s = Q.reduce(s, {type: 'result', requestId: 'rq_shell', receipt: 'refused', reason: 'request_gone', now: 10});
  s = Q.reduce(s, {type: 'live', requests: [], now: 20});
  assert.equal(s.note, null, 'gone: the card goes, no message remains');
});

test('a pending receipt is followed by the outbox, matched by command id', () => {
  let s = Q.reduce({}, {type: 'send', requestId: 'rq_ask', optionId: 'o2', label: 'Green', now: 0});
  s = Q.reduce(s, {type: 'result', requestId: 'rq_ask', commandId: 'c9', receipt: 'pending', now: 5});
  s = Q.reduce(s, {type: 'result', commandId: 'other', receipt: 'refused', reason: 'x', now: 6});
  assert.ok(s.inflight && !s.note, 'another command does not touch it');
  s = Q.reduce(s, {type: 'result', commandId: 'c9', receipt: 'unknown', now: 7});
  assert.equal(s.note.reason, 'outcome_unknown');
});

test('the composer says why it cannot send, with Open terminal where the terminal helps', () => {
  assert.equal(Q.composerHint(null), null);
  // Every reason says itself; Open terminal only where the terminal resolves it.
  const busy = Q.composerHint('input_busy', 'Codex');
  assert.deepEqual([busy.text, busy.terminal], ['Sending the previous message…', false]);
  assert.deepEqual([Q.composerHint('offline', 'X').text, Q.composerHint('offline', 'X').terminal], ['Offline', false]);
  assert.equal(Q.composerHint('some_new_reason', 'X').text, "Can't send from here right now", 'a reason this page does not know: a plain sentence');
  const d = Q.composerHint('draft_present', 'Codex');
  assert.ok(d.terminal && /Codex's input box/.test(d.text));
  assert.ok(Q.composerHint('menu_open', 'X').terminal && Q.composerHint('screen_unknown', 'X').terminal);
  assert.equal(Q.composerHint('request_pending', 'X').terminal, false, 'the card is the way: answer it');
});

test('the tool row a request is about says what it waits for', () => {
  assert.equal(Q.asking([shell, Object.assign({}, shell, {tool_call: 'i1'})], 'i1'), 'Needs approval');
  assert.equal(Q.asking([plan], 'i_plan'), 'Waiting for your answer');
  assert.equal(Q.asking([plan], 'nope'), null);
});

test('no agent names in the card logic', () => {
  const src = require('node:fs').readFileSync(new URL('../../Sources/ChatHost/Resources/Chat/requests.js', import.meta.url), 'utf8');
  assert.ok(!/codex|claude|\bomp\b|\bpi\b|opencode/i.test(src));
});

test('a session the chat does not show: the composer says so with the terminal', () => {
  for (const r of ['session_moved', 'session_unclear', 'session_unverified']) {
    const h = Q.composerHint(r, 'Codex');
    assert.ok(h && h.terminal && /Codex/.test(h.text), r);
  }
});

test('a session proved from the agent file is read-only: the words name the integration and a restart', () => {
  const h = Q.composerHint('session_unverified', 'pi');
  assert.ok(h && /integration/.test(h.text) && /restart pi/.test(h.text));
});

// Every reason code the source can give a request card (generated from the Rust constants and
// checked there: yahui-source agent_screen.rs `the_chat_page_gets_every_request_reason`).
const CODES = JSON.parse(readFileSync(new URL('./request-reasons.json', import.meta.url), 'utf8'));
const inTerminal = (d, extra) => Q.card(Object.assign({}, ask, {unavailable: 'answer_in_terminal', unavailable_detail: d}), env(Object.assign({agentName: 'Codex'}, extra)));

test('every reason the source can give has its own words on the page', () => {
  assert.ok(CODES.unavailable.length > 20 && CODES.not_sent.length > 5 && CODES.answer_in_terminal.length > 5);
  for (const code of [...CODES.unavailable, ...CODES.not_sent]) assert.ok(Q.REASONS[code], `no words for ${code}`);
  for (const code of CODES.answer_in_terminal) assert.ok(Q.IN_TERMINAL[code], `no words for answer_in_terminal / ${code}`);
  // Each detail its own sentence, saying it is answered in the terminal, naming the agent.
  const cards = CODES.answer_in_terminal.map(d => inTerminal(d));
  assert.equal(new Set(cards.map(c => c.why)).size, cards.length, 'one sentence each');
  for (const c of cards) assert.ok(c.flat && c.terminal && c.code === null && /^Answer in the terminal: /.test(c.why) && !/\{agent\}/.test(c.why), c.why);
});

test('every reason Send can be off for is a hint above the box, in its own words', () => {
  for (const code of CODES.unavailable) {
    const h = Q.composerHint(code, 'Codex');
    assert.ok(h, `no hint for ${code}`);
    assert.equal(h.text, Q.words(code, 'Codex'), code);
    assert.equal(h.terminal, code !== 'request_pending' && Q.helpsInTerminal(code), code);
  }
});

test('answer-in-terminal sentences say why', () => {
  const why = d => inTerminal(d).why;
  assert.match(why('draft_in_input'), /Codex's input box has text you haven't sent. Send or clear it to answer here/);
  assert.match(why('question_not_in_record'), /can't match this question to Codex's record yet/);
  assert.match(why('open_key_unknown'), /doesn't know the key that opens this question in Codex/);
  assert.match(why('input_unreadable'), /can't tell whether Codex's input box is empty/);
  assert.match(why('menu_open'), /a menu is open over Codex's input box/);
  assert.match(why('no_options'), /typed answer/);
  assert.match(why('multi_select'), /several choices/);
  // A code this page does not know: the generic line, and the code to report.
  const c = inTerminal('brand_new_reason');
  assert.equal(c.why, 'Answer this in the terminal');
  assert.equal(c.code, 'brand_new_reason');
  const u = Q.card(Object.assign({}, ask, {unavailable: 'brand_new_unavailable'}), env());
  assert.ok(u.why === "Can't answer this here" && u.code === 'brand_new_unavailable');
});

test('a question answered in the terminal: its choices cannot be chosen, a pick from before does not count', () => {
  const c = inTerminal('question_not_in_record', {selected: 'o1'});
  assert.ok(c.flat && c.options.filter(o => o.choice).every(o => o.disabled));
  assert.ok(c.submit.disabled && c.submit.option === null);
});

// A launch (03.03 §2.2; protocol/agent-launch.md): what the page draws for `Terminal.launch`, from its state alone.
const LAUNCH_REASONS = ['signed_out', 'first_run_setup', 'screen_unknown', 'launch_timeout', 'command_not_found', 'agent_exited'];
const folderTrust = {
  id: 'rq_8f2a61', kind: 'trust', title: 'Accessing workspace',
  message: {text: 'The agent will read, edit and run files in this folder.'}, subject: {paths: ['/Users/example/src/app']},
  options: [{id: 'o1', label: 'No, exit', kind: 'decline'}, {id: 'o2', label: 'Yes, I trust this folder', kind: 'allow_always'}],
};
const yolo = {
  id: 'rq_y1', kind: 'yolo_confirm', title: 'Bypass Permissions mode',
  message: {text: 'Claude Code will not ask before running commands.'},
  options: [{id: 'o1', label: 'No, exit', kind: 'decline'}, {id: 'o2', label: 'Yes, I accept', kind: 'allow_once'}],
};
// What the page gives a launch's ask (chat.js cardEnv): answered by keys, no conversation capabilities.
const launchEnv = extra => env(Object.assign({agentName: 'Claude Code', capabilities: {available: ['request.answer'], unavailable: {}}}, extra));

test('a launch: the view of each state', () => {
  assert.equal(Q.launchView(null, 'Claude Code'), null);
  const v = state => Q.launchView({id: 'ln-1', agent: 'claude', state}, 'Claude Code');
  assert.deepEqual(v('starting'), {view: 'start', holds: true, ready: false, final: false, text: 'Starting Claude Code…'});
  assert.deepEqual(v('ready'), {view: 'start', holds: true, ready: true, final: false, text: 'Starting Claude Code…'});
  // A state word this page does not know: still starting (a message waits, nothing goes).
  assert.deepEqual(v('warming_up'), {view: 'start', holds: true, ready: false, final: false, text: 'Starting Claude Code…'});
  assert.deepEqual(Q.launchView({id: 'ln-1', agent: 'claude', state: 'asking', ask: folderTrust}, 'Claude Code'), {view: 'ask', holds: true, ready: false, final: false});
  // Asking without its ask: nothing to answer, drawn as starting.
  assert.equal(v('asking').view, 'start');
  assert.equal(Q.launchView({id: 'ln-1', state: 'starting'}, '').text, 'Starting the agent…');
});

test('a launch that needs the terminal: one sentence per reason, the screen line, final reasons', () => {
  const v = (reason, detail) => Q.launchView({id: 'ln-1', agent: 'claude', state: 'needs_terminal', reason, detail}, 'Claude Code');
  const texts = LAUNCH_REASONS.map(r => v(r).text);
  assert.equal(new Set(texts).size, LAUNCH_REASONS.length, 'one sentence each');
  for (const [i, r] of LAUNCH_REASONS.entries()) {
    const x = v(r);
    assert.ok(Q.REASONS[r], `no words for ${r}`);
    assert.ok(x.text.includes('Claude Code') && !/\{agent\}/.test(x.text), x.text);
    assert.equal(x.view, r === 'signed_out' ? 'signin' : 'terminal', r);
    assert.equal(x.holds, false, 'messages do not wait while the terminal is needed');
    assert.equal(x.final, r === 'command_not_found' || r === 'agent_exited', r);
    assert.equal(x.reason, r);
    assert.equal(texts[i], x.text);
  }
  assert.equal(v('command_not_found').text, "Claude Code wasn't found on this machine");
  assert.equal(v('agent_exited').text, 'Claude Code ended: the terminal is back at its shell');
  assert.equal(v('first_run_setup').text, 'Claude Code shows its first-run setup: finish it in the terminal');
  assert.equal(v('launch_timeout').text, 'Claude Code is taking longer than expected to start');
  // The screen's line, one line; none: null.
  assert.equal(v('command_not_found', 'zsh: command not found: claude\nmore').detail, 'zsh: command not found: claude');
  assert.equal(v('launch_timeout').detail, null);
  // A reason this page has no words for: a plain sentence.
  assert.equal(v('brand_new_reason').text, 'Claude Code needs you in the terminal');
  assert.equal(v('brand_new_reason').view, 'terminal');
});

test('an answer or a message for a launch that ended has its own words', () => {
  assert.equal(Q.words('launch_ended', 'Claude Code'), 'Claude Code is no longer starting in this terminal');
  // An answer refused launch_ended: the card says so (as any refusal on a request card).
  let s = Q.reduce({}, {type: 'send', requestId: folderTrust.id, optionId: 'o2', label: 'Yes, I trust this folder', now: 1000});
  s = Q.reduce(s, {type: 'result', requestId: folderTrust.id, receipt: 'refused', reason: 'launch_ended', now: 1100});
  const c = Q.card(folderTrust, launchEnv({answer: s, now: 1200}));
  assert.equal(c.status.text, 'Claude Code is no longer starting in this terminal');
});

test("a launch's asks: kicker words, the agent's options in its order, decline in the danger tone", () => {
  const c = Q.card(folderTrust, launchEnv());
  assert.equal(c.kicker, 'Trust');
  assert.equal(c.title, 'Accessing workspace');
  assert.deepEqual(c.options.map(o => [o.id, o.label, o.tone, o.disabled]), [
    ['o1', 'No, exit', 'danger', false], ['o2', 'Yes, I trust this folder', 'primary', false]]);
  const y = Q.card(yolo, launchEnv());
  assert.equal(y.kicker, 'YOLO mode');
  assert.deepEqual(y.options.map(o => [o.id, o.tone]), [['o1', 'danger'], ['o2', 'primary']]);
  // A decline the source added after the agent's own option (an agent without a way back): still last, still danger.
  const codex = Object.assign({}, folderTrust, {options: [{id: 'o1', label: 'Trust and continue', kind: 'allow_always'}, {id: 'exit', label: 'No, exit', kind: 'decline'}]});
  assert.deepEqual(Q.card(codex, launchEnv({agentName: 'Codex'})).options.map(o => [o.id, o.tone]), [['o1', 'primary'], ['exit', 'danger']]);
  // View only: readable, not answerable.
  const ro = Q.card(folderTrust, launchEnv({readOnly: true}));
  assert.ok(ro.flat && ro.options.every(o => o.disabled));
});

// Trust prompts (03.03 §2.2, §6): one kind for a folder and for hooks; `open` options show another view of the
// same dialog (the hook review's "Review hooks", the hooks panel's rows).
const hooksPrompt = {
  id: 'rq_5b0e2c', kind: 'trust', title: 'Hooks need review',
  message: {text: '3 hooks are new or changed.\nHooks can run outside the sandbox after you trust them.'},
  options: [{id: 'o1', label: 'Review hooks', kind: 'open'}, {id: 'o2', label: 'Trust all and continue', kind: 'allow_always'},
    {id: 'o3', label: "Continue without trusting (hooks won't run)", kind: 'skip'}],
};
const hooksList = {
  id: 'rq_91d0aa', kind: 'trust', title: 'Hooks', blocking: true,
  message: {text: 'Lifecycle hooks from config and enabled plugins.\n\n3 hooks need review before they can run.'},
  options: [{id: 'o6', label: 'SessionStart', kind: 'open', description: 'When a new session starts'},
    {id: 'o8', label: 'UserPromptSubmit', kind: 'open', description: 'When the user submits a prompt'},
    {id: 'more', label: 'Show more', kind: 'open'}, {id: 't', label: 'Trust all', kind: 'allow_always'}, {id: 'esc', label: 'Close', kind: 'skip'}],
};

test('trust kicker', () => {
  assert.equal(Q.card(folderTrust, launchEnv()).kicker, 'Trust');
  assert.equal(Q.card(hooksPrompt, launchEnv({agentName: 'Codex'})).kicker, 'Trust');
  assert.equal(Q.card(hooksList, env({agentName: 'Codex'})).kicker, 'Trust');
});

test('open never primary: a list apart from the buttons, plain; the first option that grants is primary', () => {
  let c = Q.card(hooksPrompt, launchEnv({agentName: 'Codex'}));
  assert.deepEqual(c.opens.map(o => [o.id, o.label, o.kind, o.tone, o.disabled]), [['o1', 'Review hooks', 'open', '', false]]);
  assert.deepEqual(c.options.map(o => [o.id, o.tone]), [['o2', 'primary'], ['o3', 'quiet']]);
  c = Q.card(hooksList, env({agentName: 'Codex'}));
  assert.deepEqual(c.opens.map(o => [o.id, o.label, o.description, o.tone]), [
    ['o6', 'SessionStart', 'When a new session starts', ''], ['o8', 'UserPromptSubmit', 'When the user submits a prompt', ''], ['more', 'Show more', null, '']]);
  assert.deepEqual(c.options.map(o => [o.id, o.tone]), [['t', 'primary'], ['esc', 'quiet']]);
  // Only views to open: none is primary.
  const views = Object.assign({}, hooksList, {options: hooksList.options.filter(o => o.kind === 'open')});
  assert.ok(Q.card(views, env()).opens.every(o => o.tone === ''));
  assert.deepEqual(Q.card(views, env()).options, []);
  // An answer in flight: busy and disabled as the other options.
  const s = Q.reduce({}, {type: 'send', requestId: hooksList.id, optionId: 'o6', label: 'SessionStart', now: 0});
  c = Q.card(hooksList, env({answer: s, now: 10}));
  assert.ok(c.opens[0].busy && [...c.opens, ...c.options].every(o => o.disabled));
  assert.equal(c.status.text, 'Answering · SessionStart…');
  // Not answered here: flat, the rows kept to read.
  c = Q.card(hooksList, env({readOnly: true}));
  assert.ok(c.flat && c.opens.length === 3 && c.opens.every(o => o.disabled));
});

test('send anyway: the refusal names the agent version when given, the question says what is typed, a launch says whether it may be forced', () => {
  // With the agent's version (diagnosis.agent_version): the version, a patch of 0 left out; else the reason's words.
  const diag = {screen_shape: 'rule(─,full) / prompt(›,bold)', agent_version: '0.174.0'};
  assert.equal(Q.refusalWords({reason: 'screen_unknown', diagnosis: diag}, 'Codex'), "Yahui doesn't support Codex 0.174 yet");
  assert.equal(Q.refusalWords({reason: 'screen_unknown', diagnosis: {screen_shape: 'x', agent_version: '2.1.3'}}, 'Claude Code'), "Yahui doesn't support Claude Code 2.1.3 yet");
  assert.equal(Q.refusalWords({reason: 'screen_unknown', diagnosis: {screen_shape: 'x'}}, 'Codex'), "Yahui doesn't recognise Codex's screen right now");
  assert.equal(Q.refusalWords({reason: 'screen_unknown'}, 'Codex'), "Yahui doesn't recognise Codex's screen right now");
  assert.equal(Q.refusalWords({reason: 'unheard_of', message: 'as the source said'}, 'Codex'), 'as the source said');
  // The question: one sentence; a draft in the terminal: the text is added to it.
  assert.equal(Q.anywayWords('screen_unknown', 'Codex'), "Yahui can't check Codex's screen, so the text is typed into the terminal as is.");
  assert.equal(Q.anywayWords('menu_open', 'Codex'), Q.anywayWords('screen_unknown', 'Codex'));
  assert.equal(Q.anywayWords('draft_present', 'Codex'), "Yahui can't check Codex's screen, so the text is typed as is, added to what is already in the terminal's input box.");
  // A launch: Send anyway by its `overridable`, never by the reason word; its diagnosis for the Details.
  const l = x => Q.launchView(Object.assign({id: 'ln-6', agent: 'codex', state: 'needs_terminal', reason: 'screen_unknown'}, x), 'Codex');
  assert.deepEqual([l({}).anyway, l({}).diagnosis, l({}).text], [false, null, "Yahui doesn't recognise Codex's screen right now"]);
  const u = l({overridable: true, diagnosis: diag});
  assert.deepEqual([u.anyway, u.diagnosis, u.text], [true, diag, "Yahui doesn't support Codex 0.174 yet"]);
  assert.equal(l({reason: 'launch_timeout', overridable: true}).anyway, true);
  assert.equal(l({reason: 'first_run_setup'}).anyway, false);
});
