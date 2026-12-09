// node --test apple/Packages/YahuiApp/Tests/chat/questioncard.test.mjs
// A question card in the page: answered from here, a choice then Submit (↩) as
// the design's question cards do (a permission card's buttons answer at once;
// a question's choices are radio rows, so the answer is sent by Submit or
// Return). Answered in the terminal: the choices are a plain list to read,
// nothing that looks or acts like a control, and the card says why (with the
// reason's code when the page has no words for it). Where the source types
// text (`types_text`), a choice that takes text ("Other") is typed on the
// card: chosen, a text entry under its row; Submit sends the option and the
// text (Chromium and WebKit).
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const q = (extra) => Object.assign({
  id: 'rq_q', kind: 'question', title: 'Question',
  options: [{id: 'o1', label: 'Red', kind: 'submit'}, {id: 'o2', label: 'Green', kind: 'submit'}, {id: 'o3', label: 'Other', kind: 'submit', takes_text: true}],
  questions: [{id: 'q1', text: 'Which color?', options: [{id: 'o1', label: 'Red'}, {id: 'o2', label: 'Green'}, {id: 'o3', label: 'Other'}], multi_select: false, allows_text: true}],
}, extra);
const live = r => ({activity: {state: 'idle'}, requests: [r], queue: [], schedules: [], settings: [], tasks: []});
const answerable = {available: ['request.answer'], unavailable: {'prompt.submit': 'request_pending'}};
const inTerminal = {available: [], unavailable: {'prompt.submit': 'request_pending', 'request.answer': 'answer_in_terminal'}};
const answers = t => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'answer');

test('answered in the terminal: a read-only list, the reason in words, nothing chosen or sent', {skip}, async () => {
  const t = await openPage();
  try {
    await load(t.page, {items: [], turns: [], live: live(q({unavailable: 'answer_in_terminal', unavailable_detail: 'question_not_in_record'})), capabilities: inTerminal});
    await t.frame();
    const card = t.page.locator('#dock-activity .yx-card.req');
    assert.equal(await card.count(), 1);
    assert.equal(await card.locator('[role="radio"], .yx-choice, [data-act="pick"], [data-act="submit"], [data-act="answer"]').count(), 0, 'no controls for the choices');
    assert.deepEqual(await card.locator('.yx-ro-opts li').evaluateAll(ls => ls.map(l => l.textContent.trim())), ['Red', 'Green', 'Other · typed in the terminal']);
    assert.equal(await card.locator('.yx-ro-opts li').first().evaluate(l => getComputedStyle(l).cursor), 'default');
    assert.equal(await card.locator('.yx-ro-opts li[tabindex], .yx-ro-opts li button').count(), 0, 'not focusable');
    assert.match(await card.locator('.ronote').innerText(), /can't match this question to Codex's record yet/);
    assert.equal(await card.locator('[data-act="open-terminal"]').count(), 1);
    await card.locator('.yx-ro-opts li').first().click();
    await t.frame();
    assert.equal(answers(t).length, 0);
    // A reason the page has no words for: the generic line and the code.
    await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(q({unavailable: 'answer_in_terminal', unavailable_detail: 'brand_new_reason'})));
    await t.frame();
    assert.match(await card.locator('.ronote').innerText(), /Answer this in the terminal\s+brand_new_reason/);
    assert.equal(t.errors.length, 0, t.errors.join('\n'));
  } finally { await t.browser.close(); }
});

test('answered from here: choose, then Submit or Return sends the choice', {skip}, async () => {
  const t = await openPage();
  try {
    await load(t.page, {items: [], turns: [], live: live(q()), capabilities: answerable});
    await t.frame();
    const card = t.page.locator('#dock-activity .yx-card.req');
    const submit = card.locator('[data-act="submit"]');
    assert.equal(await card.locator('[role="radio"]').count(), 3);
    assert.equal(await submit.isDisabled(), true, 'nothing chosen yet');
    assert.match(await submit.getAttribute('title'), /Choose an answer/);
    await card.locator('[role="radio"][data-opt="o2"]').click();
    await t.frame();
    assert.equal(await card.locator('[role="radio"][aria-checked="true"]').getAttribute('data-opt'), 'o2');
    assert.equal(answers(t).length, 0, 'a click chooses; it does not send');
    assert.equal(await submit.isDisabled(), false);
    assert.match(await submit.innerText(), /Submit/);
    // Return on the chosen row sends it.
    await card.locator('[role="radio"][data-opt="o2"]').focus();
    await t.page.keyboard.press('Enter');
    await t.frame();
    assert.deepEqual(answers(t).map(m => [m.requestId, m.optionId]), [['rq_q', 'o2']]);
    // "Other" is typed in the terminal: Submit says so and opens it.
    await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(q({id: 'rq_q2'})));
    await t.frame();
    await card.locator('[role="radio"][data-opt="o3"]').click();
    await t.frame();
    assert.match(await submit.innerText(), /Answer in terminal/);
    await submit.click();
    await t.frame();
    assert.ok(t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).some(m => m.type === 'openTerminal'));
    assert.equal(answers(t).length, 1, 'nothing more sent');
    assert.equal(t.errors.length, 0, t.errors.join('\n'));
  } finally { await t.browser.close(); }
});

// Codex 0.172's asynchronous question answered (in the terminal or from the card): the record's
// reply is an answer to the question, not a "Steer" message bubble.
test('an answered question is a compact line: Answered, the question dimmed, the answer', {skip}, async () => {
  const t = await openPage();
  try {
    const items = [
      {id: 'u:1', kind: 'user_message', turn_id: 'turn:1', position: '1', revision: '1', blocks: [{type: 'text', body: {text: 'ask me'}}]},
      {id: 'u:2', kind: 'request_record', turn_id: 'turn:1', position: '2', revision: '1', created_at: '2026-12-02T09:31:07Z',
        request_kind: 'question', decision: {outcome: 'answered', label: 'Blue'}, title: 'Pick a colour'},
    ];
    await load(t.page, {items, turns: [{id: 'turn:1', state: 'ended', outcome: 'completed', position: '1', revision: '1'}]});
    await t.frame();
    const line = t.page.locator('.nl.rq-ans');
    assert.equal(await line.count(), 1);
    assert.match(await line.innerText(), /Answered\s*Pick a colour · Blue/);
    const [qc, ac] = await Promise.all([line.locator('.rq-q').evaluate(e => getComputedStyle(e).color), line.locator('.rq-a').evaluate(e => getComputedStyle(e).color)]);
    assert.notEqual(qc, ac, 'the question dimmed, the answer not');
    assert.equal(await t.page.getByText('Steer').count(), 0, 'no Steer bubble');
    assert.equal(t.errors.length, 0, t.errors.join('\n'));
  } finally { await t.browser.close(); }
});

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: types_text: "Other" chosen opens a text entry in its row; Submit waits for text and sends the option with it`, opts, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: [], turns: [], live: live(q({types_text: true})), capabilities: answerable});
      await t.frame();
      const card = t.page.locator('#dock-activity .yx-card.req');
      const submit = card.locator('[data-act="submit"]');
      const entry = card.locator('.yq-text');
      const focus = () => t.page.evaluate(() => { const a = document.activeElement; return a ? (a.dataset.fk || a.tagName) : null; });
      assert.equal(await entry.count(), 0, 'no entry before it is chosen');
      assert.doesNotMatch(await card.innerText(), /terminal/i, 'nothing says it is typed in the terminal');
      await card.locator('[role="radio"][data-opt="o3"]').click();
      await t.frame(); await t.frame();
      assert.equal(await entry.count(), 1);
      assert.equal(await focus(), 't:o:o3', 'the keyboard goes into it');
      assert.deepEqual([await submit.isDisabled(), await submit.getAttribute('title')], [true, 'Type your answer']);
      assert.match(await submit.innerText(), /^Submit/);
      await t.page.keyboard.type('Teal');
      await t.page.keyboard.press('Shift+Enter');
      await t.page.keyboard.type('or cyan');
      await t.frame();
      assert.equal(await entry.inputValue(), 'Teal\nor cyan', 'Shift+Enter: a line break');
      assert.equal(await submit.isDisabled(), false);
      // Another choice: the entry goes, its text kept for when Other is chosen again.
      await card.locator('[role="radio"][data-opt="o1"]').click(); await t.frame();
      assert.equal(await entry.count(), 0);
      await card.locator('[role="radio"][data-opt="o3"]').click(); await t.frame(); await t.frame();
      assert.equal(await entry.inputValue(), 'Teal\nor cyan');
      // The card drawn again: the text, the keyboard and the caret stay.
      await entry.evaluate(x => { x.setSelectionRange(1, 3); x.__before = true; });
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(q({types_text: true})));
      await t.frame();
      assert.deepEqual(await entry.evaluate(x => ({same: !!x.__before, value: x.value, focused: document.activeElement === x, sel: [x.selectionStart, x.selectionEnd]})),
        {same: false, value: 'Teal\nor cyan', focused: true, sel: [1, 3]});
      // Enter sends: the option and the text, as typed.
      await t.page.keyboard.press('Enter');
      await t.frame();
      assert.deepEqual(answers(t), [{type: 'answer', requestId: 'rq_q', optionId: 'o3', text: 'Teal\nor cyan'}]);
      assert.equal(await card.locator('.ronote[role="status"]').innerText(), 'Answering · Teal…');
      assert.equal(await entry.isDisabled(), true, 'held while it is sent');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: types_text: blank text sends nothing; arrows leave the entry only at its ends; another choice sends without text`, opts, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: [], turns: [], live: live(q({types_text: true})), capabilities: answerable});
      await t.frame();
      const card = t.page.locator('#dock-activity .yx-card.req');
      const submit = card.locator('[data-act="submit"]');
      const focus = () => t.page.evaluate(() => { const a = document.activeElement; return a ? (a.dataset.fk || a.tagName) : null; });
      const press = async k => { await t.page.keyboard.press(k); await t.frame(); await t.frame(); };
      await card.locator('[role="radio"][data-opt="o3"]').click();
      await t.frame(); await t.frame();
      await t.page.keyboard.type('  ');
      await press('Enter');
      assert.deepEqual([answers(t).length, await submit.isDisabled()], [0, true], 'blank: nothing sent');
      await press('ArrowUp');
      assert.equal(await focus(), 't:o:o3', 'the caret is not at the start: Up is the caret\'s');
      await card.locator('.yq-text').evaluate(x => x.setSelectionRange(0, 0));
      await press('ArrowUp');
      assert.equal(await focus(), 'o:o2', 'at the start: the choice above, chosen');
      assert.equal(await card.locator('[role="radio"][aria-checked="true"]').getAttribute('data-opt'), 'o2');
      await press('Enter');
      assert.deepEqual(answers(t), [{type: 'answer', requestId: 'rq_q', optionId: 'o2'}]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: types_text on a card answered in the terminal: the choices as text, "Other" typed in the terminal`, opts, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, {items: [], turns: [], live: live(q({types_text: true, unavailable: 'answer_in_terminal', unavailable_detail: 'question_not_in_record'})), capabilities: inTerminal});
      await t.frame();
      const card = t.page.locator('#dock-activity .yx-card.req');
      assert.equal(await card.locator('textarea, [role="radio"], [data-act="submit"]').count(), 0);
      assert.deepEqual(await card.locator('.yx-ro-opts li').evaluateAll(ls => ls.map(l => l.textContent.trim())), ['Red', 'Green', 'Other · typed in the terminal']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
