// node --test apple/Packages/YahuiApp/Tests/chat/questionanswers.test.mjs
// A question tool call with its recorded answers (`display.question.answers`,
// `RecordedAnswer`): the row ends with the answer (one question) or how many
// are answered; opened, each question with what was chosen under it. An
// answer goes with the question its `question_id` names, else the one whose
// text it repeats, else the question at its place. A secret answer says
// "Hidden" and never its words; a question without an answer says so. No
// answers yet: the call's output as before. Constructed protocol data.
// Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const R = require('../../Sources/ChatHost/Resources/Chat/render.js');

const qs = [
  {id: 'qa', text: 'Which cache should the reader use?', header: 'Cache', options: [{id: 'o1', label: 'In memory'}, {id: 'o2', label: 'On disk'}]},
  {id: 'qb', text: 'Keep the old reader behind a flag?', header: 'Flag', options: [{id: 'o3', label: 'Yes'}, {id: 'o4', label: 'No'}]},
  {id: 'qc', text: 'Token for the test server', header: 'Token', secret: true},
  {id: 'qd', text: 'Anything else?', header: 'More'},
];

test('pairing: by question_id, else by the question\'s text, else by place; the rest follow', () => {
  const pairs = R.questionAnswers({questions: qs, answers: [
    {question: 'Keep the old reader behind a flag?', answers: ['No']},
    {question_id: 'qa', answers: ['On disk']},
    {question_id: 'zz', question: 'A question no longer asked', answers: ['x']},
  ]});
  assert.deepEqual(pairs.map(x => [x.q, x.a && x.a.answers[0]]), [
    ['Which cache should the reader use?', 'On disk'], ['Keep the old reader behind a flag?', 'No'],
    ['Token for the test server', null], ['Anything else?', null], ['A question no longer asked', 'x']]);
  const byPlace = R.questionAnswers({questions: qs.slice(0, 2), answers: [{answers: ['In memory']}, {answers: ['Yes']}]});
  assert.deepEqual(byPlace.map(x => x.a.answers[0]), ['In memory', 'Yes']);
});

const text = s => [{type: 'text', body: {text: s}}];
function conversation(display, extra) {
  let p = 0;
  const at = x => Object.assign({position: String(++p * 256), revision: '1', turn_id: 'T1', created_at: '2026-01-01T10:00:00Z'}, x);
  return {
    items: [
      at({id: 'u1', kind: 'user_message', blocks: text('Ask me')}),
      at(Object.assign({id: 'q1', kind: 'tool_call', name: 'AskUserQuestion', tool_kind: 'other', state: 'succeeded', call_id: 'q1', locations: [], display}, extra)),
      at({id: 'a1', kind: 'assistant_message', phase: 'answer', final: true, blocks: text('Thanks.')}),
    ],
    turns: [{id: 'T1', position: '256', revision: '1', state: 'ended', outcome: 'completed', duration_ms: 2000}],
  };
}
// A tool's row and its detail (the next sibling), in its turn's fold (opened first).
async function openTool(t, id) {
  if (!await t.page.locator(`.wk-r[data-target="${id}"]`).count()) {
    await t.page.evaluate(() => { for (const k of JSON.parse(yahuiChat.rowKeys('fold'))) yahuiChat.act('fold', k); });
    await t.frame();
  }
  await t.page.evaluate(id => yahuiChat.act('tool', id), id);
  await t.frame();
  return {row: t.page.locator(`.wk-r[data-target="${id}"]`), detail: t.page.locator(`.wk-r[data-target="${id}"] + .wk-d`)};
}

for (const engine of ['chromium', 'webkit']) {
  const sk = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: a question tool shows each question and the answers chosen`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conversation({type: 'question', questions: qs, answers: [
        {question_id: 'qa', answers: ['On disk']},
        {question_id: 'qb', answers: ['No', 'remove it next release']},
        {question_id: 'qc', secret: true, answers: ['s3cr3t-token']},
      ]}));
      await t.frame();
      const {row, detail} = await openTool(t, 'q1');
      assert.equal((await row.locator('code').textContent()).trim(), 'Which cache should the reader use?', 'the first question as the row\'s argument');
      assert.equal((await row.locator('.end').textContent()).trim(), '3 of 4 answered');
      const secs = await detail.locator('.gb .sec.qa').evaluateAll(ss => ss.map(s => ({
        q: s.querySelector('.qa-q').textContent, a: [...s.querySelectorAll('.qa-a li')].map(l => l.textContent), none: s.querySelectorAll('.qa-none').length,
      })));
      assert.deepEqual(secs, [
        {q: 'Which cache should the reader use?', a: ['On disk'], none: 0},
        {q: 'Keep the old reader behind a flag?', a: ['No', 'remove it next release'], none: 0},
        {q: 'Token for the test server', a: ['Hidden'], none: 1},
        {q: 'Anything else?', a: ['No answer recorded'], none: 1},
      ]);
      assert.doesNotMatch(await row.textContent() + await detail.textContent(), /s3cr3t/, 'a secret answer is never drawn');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: one question: the answer at the row's end; none recorded: the output as before`, {skip: sk}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conversation({type: 'question', questions: qs.slice(0, 1), answers: [{question: 'Which cache should the reader use?', answers: ['On disk']}]}));
      await t.frame();
      let {row, detail} = await openTool(t, 'q1');
      const end = row.locator('.end .qa-end');
      assert.equal(await end.textContent(), 'On disk');
      assert.equal(await end.getAttribute('title'), 'On disk');
      assert.deepEqual(await detail.locator('.qa-a li').allTextContents(), ['On disk']);

      await load(t.page, conversation({type: 'question', questions: qs.slice(0, 1)}, {output: {text: 'User chose: On disk'}}));
      await t.frame();
      ({row, detail} = await openTool(t, 'q1'));
      assert.equal(await row.locator('.end .qa-end').count(), 0);
      assert.deepEqual(await detail.locator('.qa-a li').allTextContents(), ['No answer recorded']);
      assert.match(await detail.locator('.gb').textContent(), /User chose: On disk/, 'the output');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
