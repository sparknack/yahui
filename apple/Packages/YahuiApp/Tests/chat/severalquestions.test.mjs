// node --test apple/Packages/YahuiApp/Tests/chat/severalquestions.test.mjs
// A request that takes every question together (`answer_by: questions`,
// 03.03 §6, §9): one block per question (its header, its text, its options
// with their descriptions as radio rows), one button with the submit
// option's label, enabled once every question has a choice; it sends one
// `answer` with an entry per question. Without `types_text` no text field:
// where a question `allows_text`, a short note says a typed answer goes in
// the terminal. With it: a text entry per such question (in
// place of an option on a question of one choice, one more choice on one of
// several), checkbox rows for `multi_select`, a decline answered alone.
// Keyboard: arrows within a question, Tab between questions, Enter on the
// button (Enter on a choice chooses it and goes on). Choices survive the
// card being drawn again. Sending: the pending state of a question card; a
// refusal: its reason in words. 320 px and the phone. View only: the
// questions as text. Constructed protocol data. Chromium and WebKit.
import test from 'node:test';
import assert from 'node:assert/strict';
import {createRequire} from 'node:module';
import {openPage, load, skip, skipWebKit} from './pagekit.mjs';

const require = createRequire(import.meta.url);
const Q = require('../../Sources/ChatHost/Resources/Chat/requests.js');

const LONG = 'Write it to logs_folder_for_the_verbose_output_of_every_single_run_kept_for_a_week.log';
const together = extra => Object.assign({
  id: 'rq_all', kind: 'question', title: 'Questions', answer_by: 'questions', blocking: true,
  options: [{id: 'submit', label: 'Submit answers', kind: 'submit'}],
  questions: [
    {id: 'q0', header: 'Output', text: 'Where should verbose output go?', multi_select: false, allows_text: true,
      options: [{id: 'q0o0', label: 'stderr', description: 'Keeps stdout clean for pipes'}, {id: 'q0o1', label: 'stdout', description: 'Mixed with the normal output'}]},
    {id: 'q1', header: 'Levels', text: 'Should -v repeat for more detail?', multi_select: false, allows_text: true,
      options: [{id: 'q1o0', label: 'No, one level'}, {id: 'q1o1', label: 'Yes, -vv adds debug output', description: '-v for steps, -vv for debug output'}]},
    {id: 'q2', header: 'Flag', text: 'Which flag name?', multi_select: false,
      options: [{id: 'q2o0', label: '--verbose'}, {id: 'q2o1', label: '--debug'}, {id: 'q2o2', label: '--trace'}]},
  ],
}, extra);
// Where the source types text (`types_text`): a question of several choices (`multi_select`), text entries
// where a question `allows_text`, and a decline option beside the submit option.
const typing = extra => together(Object.assign({
  id: 'rq_typed', types_text: true,
  options: [{id: 'submit', label: 'Submit answers', kind: 'submit'}, {id: 'chat', label: 'Chat about this', kind: 'decline'}],
  questions: [
    {id: 'q0', header: 'Output', text: 'Where should verbose output go?', multi_select: false, allows_text: true,
      options: [{id: 'q0o0', label: 'stderr'}, {id: 'q0o1', label: 'stdout'}]},
    {id: 'q1', header: 'Formats', text: 'Which formats?', multi_select: true, allows_text: true,
      options: [{id: 'q1o0', label: 'JSON'}, {id: 'q1o1', label: 'YAML'}, {id: 'q1o2', label: 'TOML'}]},
    {id: 'q2', header: 'Flag', text: 'Which flag name?', multi_select: false,
      options: [{id: 'q2o0', label: '--verbose'}, {id: 'q2o1', label: '--debug'}]},
  ],
}, extra));
const live = (r, state = 'working') => ({activity: {state}, requests: r ? [r] : [], queue: [], schedules: [], settings: [], tasks: []});
const ANSWERABLE = {available: ['request.answer'], unavailable: {'prompt.submit': 'request_pending'}};
const answers = t => t.posted.map(m => typeof m === 'string' ? JSON.parse(m) : m).filter(m => m.type === 'answer');
const each = (...ids) => ids.map((o, i) => ({question_id: 'q' + i, option_ids: [o]}));

async function setUp(engine, {width = 800, height = 800, phone = false, request = together(), readOnly = false} = {}) {
  const t = await openPage(phone ? {engine, width: 390, height: 844, touch: true} : {engine, width, height});
  if (phone) {
    // As ChatPhoneHost does: the phone layout and phone.css.
    await t.page.evaluate(() => new Promise(r => {
      document.getElementById('pane').classList.add('v-body', 'phone');
      document.documentElement.dataset.platform = 'phone';
      const l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; l.onload = r; document.head.appendChild(l);
    }));
  }
  await load(t.page, {items: [], turns: [], agentName: 'Claude Code', provider: 'claude', live: live(request), capabilities: ANSWERABLE});
  if (readOnly) await t.page.evaluate(() => yahuiChat.setMeta({agentName: 'Claude Code', agentKind: 'claude', provider: 'claude', machine: 'm', readOnly: true}));
  await t.frame();
  const card = t.page.locator('#dock-activity .yx-card.req');
  const row = (q, o) => card.locator(`.yx-choice[data-q="${q}"][data-opt="${o}"]`);
  const submit = card.locator('[data-act="submit"]');
  const focus = () => t.page.evaluate(() => { const a = document.activeElement; return a ? (a.dataset.fk || a.id || a.tagName) : null; });
  const checked = () => card.locator('.yx-choice[aria-checked="true"]').evaluateAll(xs => xs.map(x => x.dataset.opt));
  return Object.assign(t, {card, row, submit, focus, checked});
}

for (const engine of ['chromium', 'webkit']) {
  const opts = {skip: engine === 'webkit' ? skipWebKit : skip};

  test(`${engine}: every question is drawn: header, text, options with descriptions as radio rows; one button with the submit option's label; no text field`, opts, async () => {
    const t = await setUp(engine);
    try {
      const blocks = t.card.locator('.yx-q');
      assert.equal(await blocks.count(), 3);
      assert.deepEqual(await blocks.locator('.yq-h').evaluateAll(xs => xs.map(x => x.textContent.trim())), ['Output', 'Levels', 'Flag']);
      const legends = await blocks.locator('legend').evaluateAll(xs => xs.map(x => x.textContent));
      ['Where should verbose output go?', 'Should -v repeat for more detail?', 'Which flag name?'].forEach((q, i) => assert.ok(legends[i].includes(q), legends[i]));
      for (const [i, n] of [[0, 2], [1, 2], [2, 3]]) {
        assert.equal(await blocks.nth(i).locator('[role="radiogroup"] [role="radio"]').count(), n, `question ${i}: its options as radio rows`);
      }
      assert.deepEqual(await blocks.nth(0).locator('.yx-choice small').evaluateAll(xs => xs.map(x => x.textContent)), ['Keeps stdout clean for pipes', 'Mixed with the normal output']);
      assert.deepEqual(await blocks.nth(1).locator('.yx-choice small').evaluateAll(xs => xs.map(x => x.textContent)), ['-v for steps, -vv for debug output']);
      assert.equal(await t.checked().then(x => x.length), 0, 'nothing chosen for the user');
      assert.equal(await t.card.locator('input, textarea, [contenteditable]').count(), 0, 'no text field');
      assert.equal(await t.submit.count(), 1);
      assert.equal((await t.submit.innerText()).trim(), 'Submit answers');
      assert.equal(await t.card.locator('[data-act="answer"]').count(), 0, 'the submit option is the one button, not an option button too');
      assert.equal(await t.card.locator('.ronote').count(), 0, 'nothing says it cannot be answered here');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: Submit waits for a choice in every question; it sends every answer in one message; choices survive the card drawn again`, opts, async () => {
    const t = await setUp(engine);
    try {
      assert.equal(await t.submit.isDisabled(), true, 'nothing chosen');
      assert.match(await t.submit.getAttribute('title'), /every question/);
      await t.row('q0', 'q0o1').click();
      await t.frame();
      assert.equal(await t.submit.isDisabled(), true, 'one of three');
      assert.equal(answers(t).length, 0, 'a click chooses; it does not send');
      // The live state drawn again (the same request, the activity changed): the choice stays.
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(together(), 'waiting'));
      await t.frame();
      assert.deepEqual(await t.checked(), ['q0o1']);
      await t.row('q1', 'q1o0').click();
      await t.frame();
      assert.equal(await t.submit.isDisabled(), true, 'two of three');
      await t.row('q2', 'q2o2').click();
      await t.frame();
      assert.equal(await t.submit.isDisabled(), false, 'every question has a choice');
      // A choice changed: one per question.
      await t.row('q0', 'q0o0').click();
      await t.frame();
      assert.deepEqual(await t.checked(), ['q0o0', 'q1o0', 'q2o2']);
      await t.submit.click();
      await t.frame();
      assert.deepEqual(answers(t), [{type: 'answer', requestId: 'rq_all', optionId: 'submit', answers: each('q0o0', 'q1o0', 'q2o2')}]);
      // The pending state a question card shows: the choices in words, nothing to press meanwhile.
      const status = t.card.locator('.ronote[role="status"]');
      assert.equal(await status.innerText(), 'Answering · stderr · No, one level · --trace…');
      assert.equal(await t.submit.isDisabled(), true);
      assert.equal(await t.card.locator('.yx-choice.off').count(), 7, 'every choice held while it is sent');
      await t.row('q1', 'q1o1').click({force: true});
      await t.frame();
      assert.deepEqual(await t.checked(), ['q0o0', 'q1o0', 'q2o2'], 'not changed while sending');
      await t.page.evaluate(() => yahuiChat.answerResult({requestId: 'rq_all', optionId: 'submit', commandId: 'c1', receipt: 'delivered'}));
      await t.frame();
      assert.equal(await status.innerText(), 'stderr · No, one level · --trace · sent, waiting for Claude Code…');
      await t.submit.click({force: true});
      assert.equal(answers(t).length, 1, 'sent once');
      // Answered: the request leaves the live state and its card goes.
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(null));
      await t.frame();
      assert.equal(await t.card.count(), 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a refusal says why in words; the choices stay and it can be sent again`, opts, async () => {
    const t = await setUp(engine);
    try {
      for (const [q, o] of [['q0', 'q0o0'], ['q1', 'q1o1'], ['q2', 'q2o0']]) { await t.row(q, o).click(); await t.frame(); }
      await t.submit.click();
      await t.frame();
      await t.page.evaluate(() => yahuiChat.answerResult({requestId: 'rq_all', optionId: 'submit', commandId: 'c1', receipt: 'refused', reason: 'option_gone', message: 'answers do not fit'}));
      await t.frame();
      const status = t.card.locator('.ronote[role="status"]');
      assert.match(await status.innerText(), new RegExp('^' + Q.REASONS.option_gone));
      assert.equal(await status.locator('[data-act="open-terminal"]').count(), 0);
      assert.deepEqual(await t.checked(), ['q0o0', 'q1o1', 'q2o0'], 'the choices stay');
      assert.equal(await t.submit.isDisabled(), false, 'answerable again');
      await t.submit.click();
      await t.frame();
      await t.page.evaluate(() => yahuiChat.answerResult({requestId: 'rq_all', optionId: 'submit', commandId: 'c2', receipt: 'refused', reason: 'text_unsupported'}));
      await t.frame();
      assert.match(await status.innerText(), new RegExp('^' + Q.REASONS.text_unsupported));
      assert.equal(await status.locator('[data-act="open-terminal"]').count(), 1, 'the terminal helps: Open terminal');
      assert.equal(answers(t).length, 2);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: allows_text: a short note that a typed answer goes in the terminal, only on those questions`, opts, async () => {
    const t = await setUp(engine);
    try {
      const notes = await t.card.locator('.yx-q').evaluateAll(bs => bs.map(b => { const n = b.querySelector('.yq-typed'); return n ? n.textContent.trim() : null; }));
      assert.equal(notes.length, 3);
      assert.ok(notes[0] && /typ.*in the terminal/i.test(notes[0]), notes[0]);
      assert.equal(notes[1], notes[0]);
      assert.equal(notes[2], null, 'a question that takes no typed answer says nothing');
      assert.equal(await t.card.locator('.yq-typed[tabindex], .yq-typed button, .yq-typed [data-act]').count(), 0, 'a note, not a control');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: keyboard: arrows within a question, Tab between questions, Enter on the button`, opts, async () => {
    const t = await setUp(engine);
    try {
      const press = async k => { await t.page.keyboard.press(k); await t.frame(); await t.frame(); };
      await press('Alt+Meta+ArrowDown');
      assert.equal(await t.focus(), 'q:q0:q0o0', 'into the card: the first question');
      await press('ArrowDown');
      assert.deepEqual([await t.focus(), await t.checked()], ['q:q0:q0o1', ['q0o1']], 'an arrow chooses within the question');
      await press('ArrowDown');
      assert.deepEqual([await t.focus(), await t.checked()], ['q:q0:q0o0', ['q0o0']], 'and wraps inside it, never into the next');
      await press('ArrowUp');
      assert.deepEqual([await t.focus(), await t.checked()], ['q:q0:q0o1', ['q0o1']]);
      await press('Tab');
      assert.deepEqual([await t.focus(), await t.checked()], ['q:q1:q1o0', ['q0o1']], 'Tab: the next question, nothing chosen by it');
      await press('ArrowRight');
      assert.deepEqual([await t.focus(), await t.checked()], ['q:q1:q1o1', ['q0o1', 'q1o1']]);
      await press('Tab');
      assert.equal(await t.focus(), 'q:q2:q2o0');
      await press('Shift+Tab');
      assert.equal(await t.focus(), 'q:q1:q1o1', 'Shift+Tab: back to the chosen row of the question before');
      await press('Tab');
      await press(' ');
      assert.deepEqual(await t.checked(), ['q0o1', 'q1o1', 'q2o0'], 'Space chooses');
      await press('Tab');
      assert.equal(await t.focus(), 'submit', 'Tab from the last question: the button');
      await press('Shift+Tab');
      assert.equal(await t.focus(), 'q:q2:q2o0');
      await press('Tab');
      assert.equal(answers(t).length, 0);
      await press('Enter');
      assert.deepEqual(answers(t).map(m => m.answers), [each('q0o1', 'q1o1', 'q2o0')]);

      // Enter on a choice chooses it and goes on: the next question without a choice, then the button.
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(together({id: 'rq_next'})));
      await t.frame();
      await press('Alt+Meta+ArrowDown');
      assert.equal(await t.focus(), 'q:q0:q0o0');
      await press('Enter');
      assert.deepEqual([await t.focus(), await t.checked()], ['q:q1:q1o0', ['q0o0']]);
      await press('ArrowDown');
      await press('Enter');
      assert.deepEqual([await t.focus(), await t.checked()], ['q:q2:q2o0', ['q0o0', 'q1o1']]);
      await press('Enter');
      assert.equal(await t.focus(), 'submit', 'every question chosen: the button, not sent yet');
      assert.equal(answers(t).length, 1);
      await press('Enter');
      assert.deepEqual(answers(t).map(m => [m.requestId, m.answers]), [['rq_all', each('q0o1', 'q1o1', 'q2o0')], ['rq_next', each('q0o0', 'q1o1', 'q2o0')]]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: 320 px: every block, row and the button stay inside the card; long words wrap`, opts, async () => {
    const r = together();
    r.questions[0].text = 'Where should the output of ' + LONG.slice(12) + ' go?';
    r.questions[0].options[1].label = LONG;
    const t = await setUp(engine, {width: 320, height: 900, request: r});
    try {
      const m = await t.page.evaluate(() => {
        const card = document.querySelector('#dock-activity .yx-card.req'), c = card.getBoundingClientRect(), cs = getComputedStyle(card);
        // The rows' hover reaches into the card's padding (design: margin 0 -8px); their words and the rest stay inside it.
        const edge = c.right - parseFloat(cs.borderRightWidth) + 0.5, inner = edge - parseFloat(cs.paddingRight);
        const out = (sel, at) => [...card.querySelectorAll(sel)].filter(x => x.getBoundingClientRect().right > at).map(x => x.className || x.tagName);
        const over = [...out('.yx-choice', edge), ...out('.yx-q, legend, .yx-choice > span, .yx-choice > small, .yq-typed, [data-act="submit"]', inner)];
        return {over, scroll: card.scrollWidth - card.clientWidth, long: card.querySelector('[data-opt="q0o1"]').getBoundingClientRect().height,
          short: card.querySelector('[data-opt="q0o0"]').getBoundingClientRect().height};
      });
      assert.deepEqual(m.over, [], JSON.stringify(m));
      assert.ok(m.scroll <= 1, JSON.stringify(m));
      assert.ok(m.long > m.short, 'the long label takes more than one line');
      await t.row('q0', 'q0o1').click();
      await t.frame();
      assert.deepEqual(await t.checked(), ['q0o1']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the phone: 44 pt rows and button, a tap chooses, the card fits the screen`, opts, async () => {
    const t = await setUp(engine, {phone: true});
    try {
      const m = await t.page.evaluate(() => {
        const card = document.querySelector('#dock-activity .yx-card.req'), c = card.getBoundingClientRect();
        return {rows: [...card.querySelectorAll('.yx-choice')].map(x => x.getBoundingClientRect().height),
          button: card.querySelector('[data-act="submit"]').getBoundingClientRect().height,
          inside: c.left >= 0 && c.right <= innerWidth + 0.5, scroll: card.scrollWidth - card.clientWidth};
      });
      assert.ok(m.rows.length === 7 && m.rows.every(h => h >= 44 - 0.5), JSON.stringify(m));
      assert.ok(m.button >= 44 - 0.5, JSON.stringify(m));
      assert.ok(m.inside && m.scroll <= 1, JSON.stringify(m));
      for (const [q, o] of [['q0', 'q0o1'], ['q1', 'q1o0'], ['q2', 'q2o1']]) { await t.row(q, o).tap(); await t.frame(); }
      assert.deepEqual(await t.checked(), ['q0o1', 'q1o0', 'q2o1']);
      await t.submit.tap();
      await t.frame();
      assert.deepEqual(answers(t).map(m => m.answers), [each('q0o1', 'q1o0', 'q2o1')]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // Four questions of four options each (the most the agent asks at once): taller than a phone's
  // screen or a short pane. The card keeps its kicker and its button on the screen; the questions scroll.
  const four = () => together({questions: [0, 1, 2, 3].map(i => ({id: 'q' + i, header: 'Part ' + (i + 1), text: `Question number ${i + 1}: which one?`, multi_select: false, allows_text: true,
    options: [0, 1, 2, 3].map(j => ({id: `q${i}o${j}`, label: `Choice ${j + 1} of question ${i + 1}`, description: 'What this choice means, in one line'}))}))});
  for (const [where, setup] of [['the phone', {phone: true}], ['a short pane', {width: 800, height: 520}]]) {
    test(`${engine}: four questions of four options on ${where}: kicker and button on the screen, the questions scroll`, opts, async () => {
      const t = await setUp(engine, Object.assign({request: four()}, setup));
      try {
        const box = sel => t.page.evaluate(s => { const r = document.querySelector('#dock-activity .yx-card.req ' + s).getBoundingClientRect(); return {top: r.top, bottom: r.bottom, h: innerHeight}; }, sel);
        const k = await box('.yx-kicker'), b = await box('[data-act="submit"]');
        assert.ok(k.top >= 0 && b.bottom <= b.h, JSON.stringify({k, b}));
        // The last question is reached by scrolling the questions, and chosen there.
        const last = t.row('q3', 'q3o3');
        await last.scrollIntoViewIfNeeded();
        const l = await box('[data-opt="q3o3"]');
        assert.ok(l.top >= 0 && l.bottom <= l.h, JSON.stringify(l));
        if (setup.phone) await last.tap(); else await last.click();
        await t.frame();
        assert.deepEqual(await t.checked(), ['q3o3']);
        // Keyboard: Tab to a question below the fold brings it into view.
        await t.page.keyboard.press('Alt+Meta+ArrowDown');
        for (let i = 0; i < 3; i++) await t.page.keyboard.press('Tab');
        await t.frame();
        assert.equal(await t.focus(), 'q:q3:q3o3');
        const f = await box('[data-opt="q3o3"]');
        assert.ok(f.top >= 0 && f.bottom <= f.h, JSON.stringify(f));
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    });
  }

  test(`${engine}: view only: every question as text to read, no control, no button`, opts, async () => {
    const t = await setUp(engine, {readOnly: true});
    try {
      assert.equal(await t.card.evaluate(c => c.classList.contains('ro')), true);
      assert.equal(await t.card.locator('[role="radio"], .yx-choice, [data-act="submit"], [data-act="answer"], button:not([data-act="open-terminal"])').count(), 0);
      const qs = await t.card.locator('.yx-q.ro').evaluateAll(bs => bs.map(b => [b.querySelector('.legend').textContent, [...b.querySelectorAll('li')].map(l => l.firstChild.textContent)]));
      assert.equal(qs.length, 3);
      assert.ok(qs[0][0].includes('Output') && qs[0][0].includes('Where should verbose output go?'), qs[0][0]);
      assert.deepEqual(qs.map(q => q[1]), [['stderr', 'stdout'], ['No, one level', 'Yes, -vv adds debug output'], ['--verbose', '--debug', '--trace']]);
      assert.doesNotMatch(await t.card.innerText(), /Submit answers/, 'the submit option is not listed as a choice');
      assert.match(await t.card.locator('.ronote').innerText(), /View only on this device/);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  // ---- Where the source types text (`types_text`): a question of several choices, typed answers, and a
  // decline option answered alone ("Chat about this", 03.03 §6, §9).
  const typed = async (o = {}) => {
    const t = await setUp(engine, Object.assign({request: typing()}, o));
    const entry = q => t.card.locator(`.yq-text[data-q="${q}"]`);
    const other = q => t.card.locator(`.yx-q[data-q="${q}"] .yq-other`);
    const on = loc => loc.evaluate(x => x.classList.contains('on'));
    const press = async k => { await t.page.keyboard.press(k); await t.frame(); await t.frame(); };
    const status = () => t.card.locator('.ronote[role="status"]').innerText();
    return Object.assign(t, {entry, other, on, press, status, mark: q => t.card.locator(`[data-act="qtext"][data-q="${q}"]`)});
  };

  test(`${engine}: several choices: checkbox rows, any number ticked by a click or Space, arrows move without ticking; one answer names every one`, opts, async () => {
    const t = await typed();
    try {
      const q1 = t.card.locator('.yx-q[data-q="q1"]');
      assert.equal(await q1.locator('fieldset').getAttribute('role'), 'group');
      assert.equal(await q1.locator('[role="checkbox"]').count(), 3);
      assert.equal(await q1.locator('[role="radio"]').count(), 0);
      assert.equal(await t.card.locator('.yx-q[data-q="q0"] [role="radiogroup"] [role="radio"]').count(), 2, 'a question of one choice keeps its radio rows');
      await t.row('q1', 'q1o0').click(); await t.frame();
      await t.row('q1', 'q1o2').click(); await t.frame();
      assert.deepEqual(await t.checked(), ['q1o0', 'q1o2']);
      await t.row('q1', 'q1o0').click(); await t.frame();
      assert.deepEqual(await t.checked(), ['q1o2'], 'a second click unticks');
      await t.row('q1', 'q1o2').focus();
      await t.press('ArrowUp');
      assert.deepEqual([await t.focus(), await t.checked()], ['q:q1:q1o1', ['q1o2']], 'an arrow moves, it does not tick');
      await t.press(' ');
      await t.press('ArrowUp');
      await t.press(' ');
      assert.deepEqual([await t.focus(), await t.checked()], ['q:q1:q1o0', ['q1o0', 'q1o1', 'q1o2']], 'Space ticks');
      await t.press(' ');
      assert.deepEqual(await t.checked(), ['q1o1', 'q1o2'], 'and unticks');
      await t.row('q0', 'q0o1').click(); await t.frame();
      await t.row('q2', 'q2o0').click(); await t.frame();
      await t.submit.click(); await t.frame();
      assert.deepEqual(answers(t), [{type: 'answer', requestId: 'rq_typed', optionId: 'submit',
        answers: [{question_id: 'q0', option_ids: ['q0o1']}, {question_id: 'q1', option_ids: ['q1o1', 'q1o2']}, {question_id: 'q2', option_ids: ['q2o0']}]}]);
      assert.equal(await t.status(), 'Answering · stdout · YAML, TOML · --verbose…');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: several choices by keyboard: Enter on a row of a question without an answer ticks it and goes on`, opts, async () => {
    const t = await typed();
    try {
      await t.row('q0', 'q0o0').click(); await t.frame();
      await t.row('q1', 'q1o1').focus();
      await t.press('Enter');
      assert.deepEqual([await t.focus(), await t.checked()], ['q:q2:q2o0', ['q0o0', 'q1o1']]);
      // Answered already: Enter goes on without ticking.
      await t.row('q1', 'q1o2').focus();
      await t.press('Enter');
      assert.deepEqual([await t.focus(), await t.checked()], ['q:q2:q2o0', ['q0o0', 'q1o1']]);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: types_text: a typed answer takes the place of a question's radio once typed or chosen; a radio again keeps the text; sent as typed`, opts, async () => {
    const t = await typed();
    try {
      assert.equal(await t.card.locator('.yq-typed').count(), 0, 'no line about the terminal');
      assert.deepEqual([await t.entry('q0').count(), await t.entry('q1').count(), await t.entry('q2').count()], [1, 1, 0], 'an entry where the question allows_text');
      assert.equal(await t.entry('q0').getAttribute('placeholder'), 'Other…');
      await t.row('q0', 'q0o0').click(); await t.frame();
      await t.entry('q0').click();
      assert.deepEqual(await t.checked(), ['q0o0'], 'into the entry: nothing changes yet');
      await t.page.keyboard.type('to a file');
      await t.page.keyboard.press('Shift+Enter');
      await t.page.keyboard.type('named x');
      await t.frame();
      assert.equal(await t.entry('q0').inputValue(), 'to a file\nnamed x', 'Shift+Enter: a line break');
      assert.deepEqual([await t.checked(), await t.on(t.other('q0')), await t.focus()], [[], true, 't:q0'], 'typed: the text is the answer, the keyboard still in it');
      await t.row('q0', 'q0o1').click(); await t.frame();
      assert.deepEqual([await t.checked(), await t.on(t.other('q0')), await t.entry('q0').inputValue()], [['q0o1'], false, 'to a file\nnamed x'], 'a radio again: the radio, the text kept');
      await t.mark('q0').click(); await t.frame(); await t.frame();
      assert.deepEqual([await t.checked(), await t.on(t.other('q0')), await t.focus()], [[], true, 't:q0'], 'its mark: the text again, the keyboard in it');
      await t.row('q1', 'q1o0').click(); await t.frame();
      await t.row('q2', 'q2o1').click(); await t.frame();
      await t.submit.click(); await t.frame();
      assert.deepEqual(answers(t).map(m => m.answers), [[{question_id: 'q0', option_ids: [], text: 'to a file\nnamed x'}, {question_id: 'q1', option_ids: ['q1o0']}, {question_id: 'q2', option_ids: ['q2o1']}]]);
      assert.equal(await t.status(), 'Answering · to a file · JSON · --debug…');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: types_text: on a question of several choices the typed text is one more choice, ticked while it holds text`, opts, async () => {
    const t = await typed();
    try {
      await t.row('q1', 'q1o1').click(); await t.frame();
      await t.entry('q1').click();
      await t.page.keyboard.type('INI');
      await t.frame();
      assert.deepEqual([await t.on(t.other('q1')), await t.checked()], [true, ['q1o1']], 'ticked beside the ticks');
      for (let i = 0; i < 3; i++) await t.page.keyboard.press('Backspace');
      await t.frame();
      assert.equal(await t.on(t.other('q1')), false, 'emptied: unticked');
      await t.page.keyboard.type('INI');
      await t.row('q0', 'q0o0').click(); await t.frame();
      await t.row('q2', 'q2o0').click(); await t.frame();
      await t.submit.click(); await t.frame();
      assert.deepEqual(answers(t)[0].answers[1], {question_id: 'q1', option_ids: ['q1o1'], text: 'INI'});
      assert.equal(await t.status(), 'Answering · stderr · YAML, INI · --verbose…');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: types_text: Submit waits for an option or text that is not blank in every question`, opts, async () => {
    const t = await typed();
    try {
      assert.equal(await t.submit.isDisabled(), true);
      await t.entry('q0').click(); await t.page.keyboard.type('   '); await t.frame();
      assert.equal(await t.on(t.other('q0')), true, 'typed into: chosen');
      await t.entry('q1').click(); await t.page.keyboard.type('INI'); await t.frame();
      await t.row('q2', 'q2o0').click(); await t.frame();
      assert.equal(await t.submit.isDisabled(), true, 'blank text answers nothing');
      assert.match(await t.submit.getAttribute('title'), /every question/);
      await t.entry('q0').click(); await t.page.keyboard.type('x'); await t.frame();
      assert.equal(await t.submit.isDisabled(), false, 'text on the first, text alone on the second, a radio on the third');
      await t.entry('q1').fill(''); await t.frame();
      assert.equal(await t.submit.isDisabled(), true, 'the second emptied: no answer');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a text entry's keys: Enter goes on, arrows leave it only at its ends, Tab goes from question to question`, opts, async () => {
    const t = await typed();
    try {
      await t.entry('q0').click();
      await t.page.keyboard.type('ab');
      await t.press('ArrowLeft');
      await t.press('ArrowDown');
      assert.equal(await t.focus(), 't:q0', 'the caret is not at the end: Down is the caret\'s');
      await t.press('ArrowDown');
      assert.deepEqual([await t.focus(), await t.checked()], ['q:q0:q0o0', ['q0o0']], 'at the end: to the first row, chosen');
      await t.press('ArrowUp');
      assert.deepEqual([await t.focus(), await t.checked(), await t.on(t.other('q0'))], ['t:q0', [], true], 'Up from the first row: the entry, chosen');
      await t.press('Enter');
      assert.equal(await t.focus(), 'q:q1:q1o0', 'Enter: the next question without an answer');
      await t.press('Shift+Tab');
      assert.equal(await t.focus(), 't:q0', 'Shift+Tab: back to the question before, its stop is the entry');
      await t.press('Tab');
      await t.press('Tab');
      assert.equal(await t.focus(), 'q:q2:q2o0');
      assert.equal(answers(t).length, 0);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: a decline is a quiet foot button, not red; it sends its option alone, without answers`, opts, async () => {
    const t = await typed();
    try {
      const d = t.card.locator('[data-act="answer"][data-opt="chat"]');
      assert.equal(await d.count(), 1);
      assert.equal((await d.innerText()).trim(), 'Chat about this');
      const cls = await d.getAttribute('class');
      assert.ok(/\bquiet\b/.test(cls) && !/\bdanger\b/.test(cls), cls);
      const [color, red] = await t.page.evaluate(() => {
        const b = document.createElement('button'); b.className = 'yx-btn danger'; document.querySelector('#dock-activity .yx-actions').appendChild(b);
        const c = getComputedStyle(b).color; b.remove();
        return [getComputedStyle(document.querySelector('[data-opt="chat"]')).color, c];
      });
      assert.notEqual(color, red);
      assert.equal(await d.isDisabled(), false, 'nothing needs choosing first');
      await t.row('q0', 'q0o0').click(); await t.frame();
      await d.click(); await t.frame();
      assert.deepEqual(answers(t), [{type: 'answer', requestId: 'rq_typed', optionId: 'chat'}]);
      assert.equal(await t.status(), 'Answering · Chat about this…');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: the card drawn again keeps the typed text, the keyboard in the entry, its caret and its height`, opts, async () => {
    const t = await typed();
    try {
      await t.entry('q1').click();
      // The first letter ticks the entry: the card is drawn again while it is typed.
      await t.page.keyboard.type('hello world');
      await t.frame();
      const h1 = await t.entry('q1').evaluate(x => x.getBoundingClientRect().height);
      await t.page.keyboard.press('Shift+Enter');
      await t.page.keyboard.type('second line');
      await t.frame();
      const h2 = await t.entry('q1').evaluate(x => x.getBoundingClientRect().height);
      assert.ok(h2 > h1 + 8, `it grows with its lines: ${h1} → ${h2}`);
      await t.entry('q1').evaluate(x => { x.setSelectionRange(3, 5); x.__before = true; });
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(typing(), 'waiting'));
      await t.frame();
      const s = await t.entry('q1').evaluate(x => ({same: !!x.__before, value: x.value, focused: document.activeElement === x, sel: [x.selectionStart, x.selectionEnd], h: x.getBoundingClientRect().height}));
      assert.deepEqual(s, {same: false, value: 'hello world\nsecond line', focused: true, sel: [3, 5], h: h2});
      await t.page.keyboard.type('X');
      assert.equal(await t.entry('q1').inputValue(), 'helX world\nsecond line');
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: an input method's composition in an entry is never cut: the card waits to be drawn again until it ends`, opts, async () => {
    const t = await typed();
    try {
      await t.entry('q0').click();
      // The events an input method sends (a real one cannot be driven here): the field is not replaced meanwhile.
      await t.entry('q0').evaluate(x => {
        x.__before = true;
        x.dispatchEvent(new CompositionEvent('compositionstart', {bubbles: true, data: ''}));
        x.value = 'ni';
        x.dispatchEvent(new InputEvent('input', {bubbles: true, isComposing: true, data: 'ni', inputType: 'insertCompositionText'}));
      });
      await t.page.evaluate(l => yahuiChat.apply({header: {live: l}}), live(typing(), 'waiting'));
      await t.frame();
      assert.deepEqual(await t.entry('q0').evaluate(x => [!!x.__before, x.value, document.activeElement === x]), [true, 'ni', true], 'not drawn again while composing');
      await t.entry('q0').evaluate(x => {
        x.value = '你';
        x.dispatchEvent(new CompositionEvent('compositionend', {bubbles: true, data: '你'}));
      });
      await t.frame();
      assert.deepEqual(await t.entry('q0').evaluate(x => [!!x.__before, x.value, document.activeElement === x]), [false, '你', true], 'drawn once it ends, the text kept');
      assert.equal(await t.on(t.other('q0')), true);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });

  test(`${engine}: 320 px and the phone: the entries stay inside the card; 16 px text on the phone`, opts, async () => {
    for (const setup of [{width: 320, height: 900}, {phone: true}]) {
      const t = await typed(setup);
      try {
        const m = await t.page.evaluate(() => {
          const card = document.querySelector('#dock-activity .yx-card.req'), c = card.getBoundingClientRect();
          const edge = c.right - parseFloat(getComputedStyle(card).borderRightWidth) + 0.5;
          return {over: [...card.querySelectorAll('.yq-other, .yq-text')].filter(x => x.getBoundingClientRect().right > edge).length, scroll: card.scrollWidth - card.clientWidth,
            font: parseFloat(getComputedStyle(card.querySelector('.yq-text')).fontSize), row: card.querySelector('.yq-other').getBoundingClientRect().height};
        });
        assert.ok(m.over === 0 && m.scroll <= 1, JSON.stringify(m));
        if (setup.phone) assert.ok(m.font >= 16 && m.row >= 44 - 0.5, JSON.stringify(m));
        assert.deepEqual(t.errors, []);
      } finally { await t.browser.close(); }
    }
  });

  test(`${engine}: while it is sent the entries, checkboxes and the decline are held; view only: no entry or checkbox, the choices as text`, opts, async () => {
    let t = await typed();
    try {
      await t.row('q0', 'q0o0').click(); await t.frame();
      await t.entry('q1').click(); await t.page.keyboard.type('INI'); await t.frame();
      await t.row('q2', 'q2o0').click(); await t.frame();
      await t.submit.click(); await t.frame();
      assert.deepEqual([await t.entry('q0').isDisabled(), await t.entry('q1').isDisabled()], [true, true]);
      assert.equal(await t.card.locator('[role="checkbox"][aria-disabled="true"]').count(), 3);
      assert.equal(await t.card.locator('[data-opt="chat"]').isDisabled(), true);
      await t.row('q1', 'q1o0').click({force: true}); await t.frame();
      assert.deepEqual(await t.checked(), ['q0o0', 'q2o0'], 'not changed while sending');
      assert.equal(answers(t).length, 1);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
    t = await typed({readOnly: true});
    try {
      assert.equal(await t.card.locator('textarea, [role="checkbox"], [role="radio"], .yx-choice, [data-act="answer"], [data-act="submit"]').count(), 0);
      assert.deepEqual(await t.card.locator('.yx-q.ro').nth(1).locator('li').evaluateAll(ls => ls.map(l => l.firstChild.textContent)), ['JSON', 'YAML', 'TOML']);
      assert.deepEqual(t.errors, []);
    } finally { await t.browser.close(); }
  });
}
