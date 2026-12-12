// node --test apple/Packages/YahuiApp/Tests/chat/recordquestion.test.mjs
// A question only the record shows (03.03 §6): the terminal waits at a dialog the source cannot read,
// and the record's turn has one open question call. The request is of kind `question`, its questions
// from the record (one question: that question's options as the request's own; several: none), answered
// in the terminal (`unavailable: answer_in_terminal`, `unavailable_detail: unknown_dialog`, no
// `answer_by`). The card shows the questions and their choices to read, nothing that sends an answer,
// the reason in words and Open terminal (Chromium and WebKit). The page is not changed for it: what it
// does not draw yet is a `todo` test.
import test from 'node:test';
import assert from 'node:assert/strict';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const question = (i, header, text, options) => ({id: `q${i}`, header, text, multi_select: false, allows_text: true,
  options: options.map(([label, description], j) => ({id: `q${i}o${j}`, label, description}))});
const colour = question(0, 'Colour', 'Which colour should the banner use?', [['Red', 'Warm'], ['Green', 'Calm']]);
const output = question(0, 'Output', 'Where should verbose output go?', [['stderr', 'Keeps stdout clean for pipes'], ['stdout', 'Mixed with the normal output']]);
const levels = question(1, 'Levels', 'Should -v repeat for more detail?', [['No, one level', 'Only -v'], ['Yes, -vv adds debug output', '-v for steps, -vv for debug output']]);
const fromRecord = (questions, options) => ({id: 'rq_rec', kind: 'question', created_at: '2026-01-01T00:00:01Z', tool_call: 'tc:ask', blocking: true,
  options, questions, unavailable: 'answer_in_terminal', unavailable_detail: 'unknown_dialog'});
const one = fromRecord([colour], colour.options.map(o => Object.assign({kind: 'submit'}, o)));
const several = fromRecord([output, levels], []);
const live = r => ({activity: {state: 'waiting'}, requests: [r], queue: [], schedules: [], settings: [], tasks: []});
const caps = {available: [], unavailable: {'prompt.submit': 'at_terminal_prompt', 'request.answer': 'answer_in_terminal'}};
const conv = r => ({items: [], turns: [], live: live(r), capabilities: caps, agentName: 'Claude Code', provider: 'claude'});
const posts = t => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m);
const answers = t => posts(t).filter(m => m.type === 'answer');
const SENDS = '[role="radio"], [role="checkbox"], .yx-choice, textarea, input, [data-act="pick"], [data-act="qpick"], [data-act="submit"], [data-act="answer"]';
const REASON = "Answer in the terminal: Yahui doesn't know this dialog";
const choices = q => q.options.map(o => [o.label, o.description]);

/** The card answered in the terminal: nothing on it sends an answer (a click anywhere on it sends none),
 * its reason in words without a code, and Open terminal, which opens the terminal. */
async function inTerminal(t, card) {
  assert.equal(await card.count(), 1);
  assert.match(await card.getAttribute('class'), /\bro\b/, 'drawn flat, as a card answered in the terminal');
  assert.match(await card.locator('.yx-kicker').innerText(), /Claude Code is asking/);
  assert.equal(await card.locator(SENDS).count(), 0, 'no control that answers');
  assert.deepEqual(await card.locator('button').evaluateAll(bs => bs.map(b => b.dataset.act)), ['open-terminal'], 'its only button opens the terminal');
  assert.equal(await card.locator('.ronote .tx').innerText(), REASON);
  assert.equal(await card.locator('.ronote .code').count(), 0, 'a reason with words of its own: no code');
  for (const el of await card.locator('.yx-q, .yx-q li, .ronote .tx, .yx-kicker').all()) await el.click();
  await t.frame();
  assert.equal(answers(t).length, 0, 'a click on the card sends no answer');
  await card.locator('[data-act="open-terminal"]').click();
  await t.frame();
  assert.equal(posts(t).filter(m => m.type === 'openTerminal').length, 1);
  assert.equal(answers(t).length, 0);
}

for (const engine of ['chromium', 'webkit']) {
  const skipped = engine === 'webkit' ? skipWebKit : skip;

  test(`${engine}: one question: its text and choices to read, no answer that sends, the reason, Open terminal`, {skip: skipped}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conv(one));
      await t.frame();
      const card = t.page.locator('#dock-activity .yx-card.req');
      assert.equal(await card.locator('.yx-q.ro .legend').innerText(), colour.text);
      assert.deepEqual(await card.locator('.yx-ro-opts li').evaluateAll(ls => ls.map(l => [l.firstChild.textContent, l.querySelector('small').textContent])), choices(colour));
      await inTerminal(t, card);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: several questions: no answer that sends, the reason, Open terminal`, {skip: skipped}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conv(several));
      await t.frame();
      await inTerminal(t, t.page.locator('#dock-activity .yx-card.req'));
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // The page draws the questions of a card answered in the terminal only for one question, or for
  // questions answered together (`answer_by: questions`); this card has neither.
  test(`${engine}: several questions: each question with its choices to read`, {skip: skipped, todo: 'the page draws no question of a flat card of several questions without answer_by'}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conv(several));
      await t.frame();
      const card = t.page.locator('#dock-activity .yx-card.req');
      const blocks = card.locator('.yx-q');
      assert.equal(await blocks.count(), 2, 'one block per question');
      for (const [i, q] of [output, levels].entries()) {
        const b = blocks.nth(i);
        assert.match(await b.innerText(), new RegExp(`${q.header}[\\s\\S]*${q.text.replace(/[.?*+()[\]\\]/g, '\\$&')}`));
        assert.deepEqual(await b.locator('li').evaluateAll(ls => ls.map(l => [l.firstChild.textContent, l.querySelector('small').textContent])), choices(q));
      }
      assert.equal(await card.locator(SENDS).count(), 0);
    } finally { await t.browser.close(); }
  });

  // The record's question takes a typed answer (`allows_text`); a card of several questions answered
  // here says so, the flat card of one question does not (it says so only for an option with `takes_text`).
  test(`${engine}: one question that takes a typed answer: says it is typed in the terminal`, {skip: skipped, todo: 'the flat card of one question does not use allows_text'}, async () => {
    const t = await openPage({engine});
    try {
      await load(t.page, conv(one));
      await t.frame();
      assert.match(await t.page.locator('#dock-activity .yx-card.req').innerText(), /type your own answer in the terminal/i);
    } finally { await t.browser.close(); }
  });
}
